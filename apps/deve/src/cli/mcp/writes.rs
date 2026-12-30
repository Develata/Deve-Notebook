//! Decode arguments against the supplied frontier. The host alone decides
//! whether the resulting command is admissible at the writer's cut.
use super::*;
use deve_model::{
    IntentId, NodeKind, RepoId,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
};
use serde::Deserialize;
use tools::Change;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    old: String,
    new: String,
    #[serde(default, deserialize_with = "tools::present")]
    line: Option<usize>,
}

fn edit_start(text: &str, edit: &Edit) -> Result<usize> {
    let old = edit.old.as_str();
    let Some(first) = old.chars().next() else {
        return Err(Fault::invalid());
    };
    if edit.line == Some(0) {
        return Err(Fault::invalid());
    }
    // Advance only one scalar: a second match may overlap the first.
    let unique = |s: &str, start| !s[start + first.len_utf8()..].contains(old);
    let start = text
        .find(old)
        .ok_or_else(|| Fault::new("OldTextNotFound"))?;
    if unique(text, start) {
        return Ok(start);
    }
    let ambiguous = || Fault::new("OldTextNotUnique");
    let from = edit
        .line
        .and_then(|n| reads::line_start(text, n))
        .ok_or_else(ambiguous)?;
    let tail = &text[from..];
    // Include the LF as a possible start and enough bytes *past* it
    // to match a multi-line old string, but no start on the next line.
    let window = match tail.find('\n') {
        Some(lf) => &tail[..tail.floor_char_boundary(lf + old.len())],
        None => tail,
    };
    let at = window
        .find(old)
        .filter(|&i| unique(window, i))
        .ok_or_else(ambiguous)?;
    Ok(from + at)
}

fn splices<'a>(text: &str, edits: &'a [Edit], until: Instant) -> Result<Vec<Splice<'a>>> {
    if edits.is_empty() {
        return Err(Fault::invalid());
    }
    let mut found = Vec::with_capacity(edits.len());
    for edit in edits {
        if Instant::now() >= until {
            return Err(Fault::new("DeadlineExceeded"));
        }
        found.push((edit_start(text, edit)?, edit));
    }
    found.sort_unstable_by_key(|(start, _)| *start);
    let (mut end, mut pos) = (0, 0);
    let mut result = Vec::with_capacity(edits.len());
    for (start, edit) in found {
        if start < end {
            return Err(Fault::new("EditsOverlap"));
        }
        pos += text[end..start].chars().count();
        let len = edit.old.chars().count();
        let scalar = |n| u32::try_from(n).map_err(|_| Fault::new("CapacityExceeded"));
        result.push(Splice {
            pos: scalar(pos)?,
            len: scalar(len)?,
            text: &edit.new,
        });
        end = start + edit.old.len();
        pos += len;
    }
    Ok(result)
}

async fn resolve(
    client: &mut Client,
    base: &CommandBase,
    path: Option<&str>,
    id: Option<&str>,
    want: Option<NodeKind>,
) -> Result<NodeId> {
    let (root, names) = match reads::target(path, id)? {
        session::Node::Id(id) => return Ok(id),
        session::Node::Path(root, names) => (root, names),
    };
    let version = Version::Heads(base.base.clone());
    let mut start = Start::of(client, &version).await?;
    let found = session::resolve(client, base.branch, &mut start, &root, &names).await?;
    match (want, found.kind) {
        (Some(NodeKind::Dir), NodeKind::Doc) => Err(Fault::new("PathNotADirectory")),
        (Some(NodeKind::Doc), NodeKind::Dir) => Err(Fault::new("PathNotADocument")),
        _ => Ok(found.id),
    }
}

pub(super) async fn prepare<'a>(
    repo: RepoId,
    author: Option<ActorId>,
    client: &mut Client,
    cache: &mut reads::Cache,
    branch: BranchId,
    change: &'a Change,
    until: Instant,
) -> Result<RequestV1<'a>> {
    let author = author.ok_or_else(|| Fault::new("AuthorNotBound"))?;
    let version = change.version();
    let base = CommandBase {
        branch,
        base: cache.base(version)?,
        intent: IntentId([0; 16]),
    };
    let command = match change {
        Change::Create {
            path,
            parent,
            name,
            kind,
            ..
        } => {
            let (parent, name) = match (path.as_deref(), parent.as_deref(), name.as_deref()) {
                (Some(p), None, None) => {
                    path::literal(p).map_err(|_| Fault::new("InvalidPath"))?;
                    let (dir, name) = p
                        .rsplit_once('/')
                        .filter(|(_, s)| !s.is_empty())
                        .ok_or_else(Fault::invalid)?;
                    let dir = if dir.is_empty() { "/" } else { dir };
                    (
                        resolve(client, &base, Some(dir), None, Some(NodeKind::Dir)).await?,
                        name,
                    )
                }
                (None, Some(id), Some(name)) => {
                    (resolve(client, &base, None, Some(id), None).await?, name)
                }
                _ => return Err(Fault::invalid()),
            };
            match kind.as_str() {
                "document" => Command::DocCreate { parent, base, name },
                "directory" => Command::DirCreate { parent, base, name },
                _ => return Err(Fault::invalid()),
            }
        }
        Change::Move {
            path,
            id,
            to_path,
            to_id,
            name,
            ..
        } => {
            let node = resolve(client, &base, path.as_deref(), id.as_deref(), None).await?;
            if let Some(name) = name {
                if to_path.is_some() || to_id.is_some() {
                    return Err(Fault::invalid());
                }
                Command::TreeRename { node, base, name }
            } else {
                let dst = resolve(
                    client,
                    &base,
                    to_path.as_deref(),
                    to_id.as_deref(),
                    Some(NodeKind::Dir),
                )
                .await?;
                Command::TreeMove { node, base, dst }
            }
        }
        Change::Delete { path, id, .. } => {
            let node = resolve(client, &base, path.as_deref(), id.as_deref(), None).await?;
            Command::TreeDelete { node, base }
        }
        Change::Undo { intent, .. } => Command::UndoIntent {
            base,
            target_author: author,
            target_intent: IntentId(args::hex(intent).ok_or_else(Fault::invalid)?),
        },
        Change::Edit {
            path, id, edits, ..
        } => {
            let doc = resolve(
                client,
                &base,
                path.as_deref(),
                id.as_deref(),
                Some(NodeKind::Doc),
            )
            .await?;
            let text = cache.text(client, branch, doc, &base.base).await?;
            let input = EditInput::Splices(splices(&text, edits, until)?);
            Command::DocEdit {
                doc,
                base,
                merge: false,
                input,
            }
        }
        Change::Write { path, id, text, .. } => {
            let doc = resolve(
                client,
                &base,
                path.as_deref(),
                id.as_deref(),
                Some(NodeKind::Doc),
            )
            .await?;
            Command::DocEdit {
                doc,
                base,
                merge: false,
                input: EditInput::Whole(text),
            }
        }
    };
    RequestV1::command(repo, author, command).map_err(|_| Fault::new("RequestTooLarge"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_overlapping_matches_touch_and_scalar_offsets() {
        let until = Instant::now() + Duration::from_secs(5);
        let edit = |s: &str| Edit {
            old: s.to_owned(),
            new: String::new(),
            line: None,
        };
        let code =
            |text: &str, edits: &[Edit]| splices(text, edits, until).unwrap_err().code().to_owned();
        assert_eq!(code("aaa", &[edit("aa")]), "OldTextNotUnique");
        assert_eq!(code("文文文", &[edit("文文")]), "OldTextNotUnique");
        assert_eq!(code("abc", &[edit("ab"), edit("bc")]), "EditsOverlap");
        assert_eq!(code("abc", &[edit("d")]), "OldTextNotFound");
        assert_eq!(code("abc", &[edit("")]), "InvalidParams");
        assert_eq!(code("abc", &[]), "InvalidParams");
        let edits = [edit("🙂"), edit("文\r\n")];
        let actual = splices("\u{feff}文\r\n🙂", &edits, until).unwrap();
        assert_eq!(
            actual,
            [
                Splice {
                    pos: 1,
                    len: 3,
                    text: ""
                },
                Splice {
                    pos: 4,
                    len: 1,
                    text: ""
                }
            ]
        );
    }
}
