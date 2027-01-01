use super::*;
use deve_model::{
    Frontier, NodeKind, OpId, places,
    wire::{Scope, ViewPart},
};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, collections::VecDeque};

const TEXT_BYTES: usize = 32 << 20;
const HELD_BYTES: usize = 1 << 20;
type Hash = [u8; 32];
type TextEntry = ((NodeId, Hash), Box<str>);
type Held = ([u8; 16], Box<[OpId]>);

#[derive(Default)]
pub(super) struct Cache {
    texts: VecDeque<TextEntry>,
    bytes: usize,
    held: VecDeque<Held>,
    held_bytes: usize,
}

fn digest(heads: &Frontier) -> Hash {
    let mut hash = Sha256::new();
    for head in heads.iter() {
        hash.update(head.0);
    }
    hash.finalize().into()
}

impl Cache {
    pub(super) fn name(&mut self, heads: &Frontier) -> Result<String> {
        if heads.len() <= 64 {
            let ids = heads.iter().map(|h| spelled(h)).collect::<Vec<_>>();
            return Ok(format!("heads:{}", ids.join(",")));
        }
        let id: [u8; 16] = digest(heads)[..16].try_into().unwrap();
        let size = 32 * heads.len() + 16;
        if size > HELD_BYTES {
            return Err(Fault::new("BaseNotRepresentable"));
        }
        if let Some((_, old)) = self.held.iter().find(|(key, _)| *key == id) {
            if !old.iter().eq(heads.iter()) {
                return Err(Fault::new("BaseNotRepresentable"));
            }
        } else {
            while self.held_bytes + size > HELD_BYTES {
                let (_, old) = self.held.pop_front().unwrap();
                self.held_bytes -= 16 + old.len() * 32;
            }
            self.held.push_back((id, heads.iter().copied().collect()));
            self.held_bytes += size;
        }
        Ok(format!("held:{}", hex(&id)))
    }

    pub(super) fn base(&self, name: &str) -> Result<Frontier> {
        if let Some(s) = name.strip_prefix("held:") {
            let key = args::hex::<16>(s).ok_or_else(Fault::invalid)?;
            return self
                .held
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, heads)| heads.iter().copied().collect())
                .ok_or_else(|| Fault::new("FrontierRefExpired"));
        }
        if name.len() <= 6 + 65 * 64
            && let Ok(Version::Heads(h)) = args::version(name)
            && h.len() <= 64
        {
            return Ok(h);
        }
        Err(Fault::invalid())
    }

    fn reuse(&mut self, i: usize, max_bytes: usize) -> Result<&str> {
        if self.texts[i].1.len() > max_bytes {
            return Err(Fault::new("CapacityExceeded"));
        }
        let entry = self.texts.remove(i).unwrap();
        Ok(&self.texts.push_back_mut(entry).1)
    }

    // One tool runs at a time. It can borrow a cached note for the
    // duration of the call and keep an uncached one in its own String.
    fn remember(&mut self, key: (NodeId, Hash), text: String) -> Cow<'_, str> {
        if text.len() > TEXT_BYTES || text.is_empty() {
            return Cow::Owned(text);
        }
        // Bound metadata too, even when the documents contain a single scalar.
        while self.bytes + text.len() > TEXT_BYTES || self.texts.len() >= 4096 {
            self.bytes -= self.texts.pop_front().unwrap().1.len();
        }
        self.bytes += text.len();
        // Drop spare capacity so the charge covers the whole allocation.
        let entry = (key, text.into_boxed_str());
        Cow::Borrowed(&self.texts.push_back_mut(entry).1)
    }

    pub(super) async fn text(
        &mut self,
        client: &mut Client,
        branch: BranchId,
        id: NodeId,
        heads: &Frontier,
    ) -> Result<Cow<'_, str>> {
        self.bounded_text(client, branch, id, heads, usize::MAX)
            .await
    }

    async fn bounded_text(
        &mut self,
        client: &mut Client,
        branch: BranchId,
        id: NodeId,
        heads: &Frontier,
        max_bytes: usize,
    ) -> Result<Cow<'_, str>> {
        let key = (id, digest(heads));
        if let Some(i) = self.texts.iter().position(|(k, _)| *k == key) {
            return self.reuse(i, max_bytes).map(Cow::Borrowed);
        }
        let version = Version::Heads(heads.clone());
        let start = Start::of(client, &version).await?;
        let mut text = String::new();
        let mut count = 0u64;
        session::pages(
            client,
            start,
            |at, page| {
                Call::ViewGet(wire::ViewGet {
                    branch,
                    at,
                    page,
                    scope: Scope::Doc(id),
                })
            },
            |reply| -> Result<()> {
                let Reply::ViewGet(page) = reply else {
                    return Err(Fault::new("UnexpectedResponse"));
                };
                count += 1;
                if count > u64::from(u32::MAX) {
                    return Err(Fault::new("CapacityExceeded"));
                }
                for part in &page.parts {
                    if let ViewPart::Doc(doc) = part {
                        if doc.text.len() > max_bytes - text.len() {
                            return Err(Fault::new("CapacityExceeded"));
                        }
                        text.push_str(&doc.text);
                    }
                }
                Ok(())
            },
        )
        .await?;
        Ok(self.remember(key, text))
    }

    async fn find(
        &mut self,
        client: &mut Client,
        branch: BranchId,
        q: &tools::Find,
    ) -> Result<Value> {
        let mut start = Start::of(client, &Version::Tip).await?;
        let (id, heads) = locate(
            client,
            branch,
            &mut start,
            q.path.as_deref(),
            q.id.as_deref(),
            false,
        )
        .await?;
        let text = self
            .bounded_text(client, branch, id, &heads, places::MAX_TEXT_BYTES)
            .await?;
        let (stage, hits) = places::find(&text, &q.text, q.line, q.limit.unwrap_or(16))
            .ok_or_else(Fault::invalid)?;
        let stage = match stage {
            places::Stage::Exact => "exact",
            places::Stage::Folded => "folded",
            places::Stage::Near => "near",
            places::Stage::None => "none",
        };
        let places: Vec<_> = hits
            .into_iter()
            .map(|hit| {
                json!({
                    "row":hit.start.row,"column":hit.start.column,
                    "end_row":hit.end.row,"end_column":hit.end.column,"text":hit.excerpt
                })
            })
            .collect();
        Ok(json!({"id":spelled(&id),"version":self.name(&heads)?,"stage":stage,"places":places}))
    }

    pub(super) async fn read(
        &mut self,
        client: &mut Client,
        branch: BranchId,
        tool: &tools::Tool,
    ) -> Result<Value> {
        let (q, list) = match tool {
            tools::Tool::Change(_) => unreachable!("handled by settle"),
            tools::Tool::Find(q) => return self.find(client, branch, q).await,
            tools::Tool::Read(q) => (q, false),
            tools::Tool::List(q) => (q, true),
        };
        if list && (q.version.is_some() || q.line.is_some() || q.limit.is_some()) {
            return Err(Fault::invalid());
        }
        let mut path = q.path.as_deref();
        if list && path.is_none() && q.id.is_none() {
            path = Some("/");
        }
        let limit = q.limit.unwrap_or(16);
        let line = q.line.unwrap_or(1);
        if !(1..=64).contains(&limit) || line == 0 {
            return Err(Fault::invalid());
        }
        let query = serde_json::to_vec(&(
            hex(&client.host_key().unwrap().0),
            hex(&branch.0),
            list,
            path,
            &q.id,
            limit,
            line,
        ))
        .unwrap();
        let cursor = q.cursor.as_deref().map(|s| cursor(s, &query)).transpose()?;
        let name = cursor
            .as_ref()
            .map(|(v, _)| v.as_str())
            .or(q.version.as_deref());
        if q.version.is_some() && name != q.version.as_deref() {
            return Err(bad_cursor());
        }
        let version = match name {
            None => Version::Tip,
            Some(v) => Version::Heads(self.base(v)?),
        };
        let mut start = Start::of(client, &version).await?;
        let (id, heads) = match (&version, list) {
            // Resolving a path returns the tree projection. It cannot replace the
            // requested version, which also holds the document's text.
            (Version::Heads(heads), false) => {
                let node = target(path, q.id.as_deref())?;
                let id = match node {
                    session::Node::Id(id) => id,
                    session::Node::Path(root, names) => {
                        let found =
                            session::resolve(client, branch, &mut start, &root, &names).await?;
                        if found.kind == NodeKind::Dir {
                            return Err(Fault::new("PathNotADocument"));
                        }
                        found.id
                    }
                };
                (id, heads.clone())
            }
            _ => locate(client, branch, &mut start, path, q.id.as_deref(), list).await?,
        };
        let version = self.name(&heads)?;
        let mut result = json!({"version":version});
        let next = if list {
            let page = cursor.map(|(_, bytes)| wire::Bytes(bytes));
            let call = Call::TreeList(wire::TreeList {
                branch,
                parent: id,
                at: session::at(client, &Version::Heads(heads)).await?,
                page,
            });
            let answer = match client.call(&call).await? {
                Response::Result(Reply::TreeList(page)) => page,
                other => return Err(session::unexpected(other).into()),
            };
            result["children"]=Value::Array(answer.nodes.iter().map(|n|json!({
                "name":&*n.name,"id":spelled(&n.id),"kind":match n.kind{NodeKind::Doc=>"document",NodeKind::Dir=>"directory"}
            })).collect());
            answer.next.map(|page| page.0)
        } else {
            let text = self.text(client, branch, id, &heads).await?;
            let from = match cursor {
                Some((_, bytes)) => {
                    usize::from_be_bytes(bytes.try_into().map_err(|_| bad_cursor())?)
                }
                None => lines::start(&text, line)
                    .ok_or_else(||Fault(json!({"code":"InvalidParams","message":"line is past the end of the note."})))?,
            };
            let rest = text.get(from..).ok_or_else(bad_cursor)?;
            let page = page(rest, limit * 1024);
            result["id"] = json!(spelled(&id));
            result["text"] = json!(page);
            (page.len() < rest.len()).then(|| (from + page.len()).to_be_bytes().to_vec())
        };
        if let Some(next) = next {
            result["cursor"] = json!(encode(&query, &version, &next));
        }
        Ok(result)
    }
}

// Carry the position and version in the cursor. No server-side cursor table.
fn encode(query: &[u8], version: &str, next: &[u8]) -> String {
    let data = serde_json::to_string(&(version, next)).unwrap();
    let hash = Sha256::new()
        .chain_update(query)
        .chain_update(&data)
        .finalize();
    format!("{}:{data}", hex(&hash))
}

fn bad_cursor() -> Fault {
    Fault::new("PageCursorInvalid")
}

fn cursor(s: &str, query: &[u8]) -> Result<(String, Vec<u8>)> {
    let (_, data) = s.split_once(':').ok_or_else(bad_cursor)?;
    let (version, next): (String, Vec<u8>) =
        serde_json::from_str(data).map_err(|_| bad_cursor())?;
    if encode(query, &version, &next) != s {
        return Err(bad_cursor());
    }
    Ok((version, next))
}

fn page(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let prefix = &text[..text.floor_char_boundary(limit)];
    prefix.rfind('\n').map_or(prefix, |i| &prefix[..=i])
}

async fn locate(
    client: &mut Client,
    branch: BranchId,
    start: &mut Start<'_>,
    path: Option<&str>,
    id: Option<&str>,
    list: bool,
) -> Result<(NodeId, Frontier)> {
    let direct = target(path, id)?;
    if !list && let session::Node::Id(id) = direct {
        let doc = read::text_version(client, branch, start, id).await?;
        return Ok((id, session::heads(client, &doc).await?));
    }
    for _ in 0..32 {
        let (node, kind, tree) = session::node(client, branch, start, &direct).await?;
        if list {
            if kind == Some(NodeKind::Doc) {
                return Err(Fault::new("PathNotADirectory"));
            }
            return Ok((node, session::heads(client, &tree).await?));
        }
        if kind == Some(NodeKind::Dir) {
            return Err(Fault::new("PathNotADocument"));
        }
        let doc = read::text_version(client, branch, start, node).await?;
        if path.is_some() {
            let now = session::resolve(client, branch, start, &TreeRoot::Root, &[]).await?;
            if now.version.fingerprint != tree.fingerprint {
                continue;
            }
        }
        return Ok((node, session::heads(client, &doc).await?));
    }
    Err(Fault::new("CapacityExceeded"))
}

pub(super) fn target(path: Option<&str>, id: Option<&str>) -> Result<session::Node> {
    match (path, id) {
        (Some(p), None) => Ok(session::Node::Path(
            TreeRoot::Root,
            path::literal(p).map_err(|_| Fault::new("InvalidPath"))?,
        )),
        (None, Some(s)) => args::hex(s)
            .map(NodeId)
            .map(session::Node::Id)
            .ok_or_else(Fault::invalid),
        _ => Err(Fault::invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_heads_are_sorted_bounded_and_expire() {
        let heads = |n: u32| {
            (0..n)
                .rev()
                .map(|i| {
                    let mut id = [0; 32];
                    id[..4].copy_from_slice(&i.to_be_bytes());
                    OpId(id)
                })
                .collect::<Frontier>()
        };
        let mut cache = Cache::default();
        let short = cache.name(&heads(64)).unwrap();
        assert!(short.starts_with("heads:"));
        let wide = cache.name(&heads(65)).unwrap();
        assert_eq!(wide, "held:dff9547c2cace24bbb3d7d241e640147");
        assert_eq!(cache.base(&wide).unwrap(), heads(65));
        assert_eq!(
            Cache::default().base(&wide).unwrap_err().code(),
            "FrontierRefExpired"
        );
        let last = cache.name(&heads(32767)).unwrap();
        assert_eq!(cache.base(&wide).unwrap_err().code(), "FrontierRefExpired");
        assert_eq!(cache.base(&last).unwrap().len(), 32767);
        assert_eq!(
            cache.name(&heads(32768)).unwrap_err().code(),
            "BaseNotRepresentable"
        );
    }

    #[test]
    fn texts_are_bounded_and_oldest_go_first() {
        let mut cache = Cache::default();
        for i in 1..=33 {
            let _ = cache.remember((NodeId::ROOT, [i; 32]), "x".repeat(1 << 20));
            assert_eq!(cache.bytes, (i as usize).min(32) << 20);
        }
        assert_eq!(cache.texts.front().unwrap().0.1, [2; 32]);
        for i in 0..4097 {
            let _ = cache.remember((NodeId::from_u64(i), [0; 32]), "a".into());
        }
        assert_eq!(cache.texts.len(), 4096);
    }

    #[test]
    fn cached_text_is_borrowed_and_only_a_successful_hit_promotes_it() {
        let mut cache = Cache::default();
        let key = |i| (NodeId::ROOT, [i; 32]);
        let first = "文🙂".to_owned();
        let ptr = first.as_ptr();
        let saved = cache.remember(key(1), first);
        assert!(matches!(saved, Cow::Borrowed("文🙂")));
        assert_eq!(saved.as_ptr(), ptr);
        let mut spare = String::with_capacity(1024);
        spare.push('x');
        assert_eq!(cache.remember(key(2), spare), "x");
        assert_eq!(cache.bytes, 8);

        // A find with a tighter limit cannot promote a larger read.
        assert_eq!(cache.reuse(0, 6).unwrap_err().code(), "CapacityExceeded");
        assert_eq!(cache.texts[0].0, key(1));
        assert_eq!(cache.reuse(0, 7).unwrap().as_ptr(), ptr);
        assert_eq!(cache.texts[0].0, key(2));
        assert_eq!(cache.texts[1].0, key(1));
        assert_eq!(cache.bytes, 8);

        for text in [String::new(), "x".repeat(TEXT_BYTES + 1)] {
            let ptr = text.as_ptr();
            let uncached = cache.remember(key(3), text);
            assert!(matches!(uncached, Cow::Owned(_)));
            assert_eq!(uncached.as_ptr(), ptr);
            assert_eq!(cache.bytes, 8);
            assert_eq!(cache.texts.len(), 2);
        }
    }

    #[test]
    fn cursor_cannot_change_position_version_or_target() {
        let s = encode(b"q", "heads:", &[1]);
        assert_eq!(cursor(&s, b"q").unwrap(), ("heads:".into(), vec![1]));
        assert!(cursor(&s, b"other").is_err());
        assert!(cursor(&s.replace("[1]", "[2]"), b"q").is_err());
        assert!(cursor(&s.replace("heads:", "heads:a"), b"q").is_err());
    }
}
