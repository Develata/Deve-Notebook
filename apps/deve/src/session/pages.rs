//! A read at one version: its calls name that version, also after the host has dropped it,
//! and its pages fit together.

mod fragments;

use super::{CallError, Client, Refusal, Version, again, at, is, register, same, version_key};
use deve_model::{
    DocId, Frontier, NodeId,
    wire::{self, At, Call, ErrorCode, ExportPart, Reply, Token, ViewPart},
};
use deve_protocol::{client::Response, parts::UploadPlan};

/// Where something is read.
#[derive(Clone, Debug)]
pub struct Start<'a> {
    /// What the next call names.
    pub at: At,
    /// The version's heads, where they are known and a message cannot name them all. They
    /// are registered again if the host has dropped the version (S2 §5.6).
    pub heads: Option<&'a Frontier>,
    /// The version, where an earlier answer fixed it. `at` may be the tip all the same: that
    /// is the cheapest to read, and most often still this version.
    pub fixed: Option<wire::Version>,
}

impl From<At> for Start<'_> {
    fn from(at: At) -> Self {
        Self {
            at,
            heads: None,
            fixed: None,
        }
    }
}

impl<'a> Start<'a> {
    /// At the version that the user named.
    pub async fn of(client: &mut Client, version: &'a Version) -> Result<Self, CallError> {
        Ok(Self {
            heads: version.registered(),
            ..at(client, version).await?.into()
        })
    }

    /// The heads of `version`, if they are those that are known here.
    pub fn known(&self, version: &wire::Version) -> Option<&'a Frontier> {
        self.heads.filter(|heads| is(version, heads))
    }

    /// Name the version by a new reference, after a call was refused because the host had
    /// dropped the old one. Any other refusal is the answer, and so is this one where the
    /// version's heads are not known. That is found out before the host is asked for
    /// anything: what it says to a set that would not help is nobody's concern.
    async fn renew(&mut self, client: &mut Client, refusal: Refusal) -> Result<(), CallError> {
        let dropped = refusal.code == ErrorCode::FrontierRefExpired;
        let other = |heads: &&Frontier| self.fixed.as_ref().is_some_and(|fixed| !is(fixed, heads));
        let heads = self.heads.filter(|heads| dropped && !other(heads));
        // More heads than the plan takes have no other name than the host's own.
        match heads.and_then(UploadPlan::frontier) {
            None => Err(CallError::Refused(refusal)),
            Some(plan) => {
                let heads = heads.expect("the plan is of them");
                let version = register(client, &plan, heads).await?;
                self.at = At::FrontierRef(version.frontier_ref);
                Ok(())
            }
        }
    }
}

/// Make one call at the version of `start`, and take what is wanted from the answer. That the
/// version was dropped is an answer only if it cannot be named again.
pub async fn ask<'c, T>(
    client: &mut Client,
    start: &mut Start<'_>,
    call: impl Fn(At) -> Call<'c>,
    take: impl Fn(Response<'_>) -> Result<T, CallError>,
) -> Result<T, CallError> {
    let mut renewed = false;
    loop {
        let refusal = match client.call(&call(start.at.clone())).await? {
            Response::Error(error @ wire::Error::FrontierRefExpired(_)) if !renewed => {
                Refusal::from(error)
            }
            other => return take(other),
        };
        start.renew(client, refusal).await?;
        renewed = true;
    }
}

/// Read a listing to its end. `call` makes the call for one page, and `each` gets its
/// answer. Every page is at the version of `start`, or else at the first answer's.
pub async fn pages<'c, E: From<CallError>>(
    client: &mut Client,
    mut start: Start<'_>,
    call: impl Fn(At, Option<Token>) -> Call<'c>,
    mut each: impl FnMut(&Reply<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let mut page = None;
    let mut renewed = false;
    let mut listing = Listing::default();
    loop {
        let call = call(start.at.clone(), page.clone());
        let refusal = match client.call(&call).await.map_err(CallError::from)? {
            Response::Error(error) => Refusal::from(error),
            Response::Result(reply) => {
                let (version, next, rows) =
                    place(&reply).ok_or(CallError::Unexpected("the reply of another method"))?;
                if let Some(version) = version {
                    let fixed = start.fixed.get_or_insert_with(|| version.clone());
                    if same(fixed, version) {
                        // By the reference of this answer: the host may have dropped the
                        // first one's.
                        start.at = again(version);
                    } else if matches!(start.at, At::Tip) {
                        // Something is newer by now, so the version is named.
                        start.at = again(fixed);
                        continue;
                    } else {
                        return Err(CallError::Unexpected("a page at another version").into());
                    }
                }
                // All of it before anybody gets the page. Only the first can be empty, and then
                // it is the only one.
                let again = next.is_some() && next == page.as_ref();
                let empty = rows == 0 && page.is_some();
                if again || empty || !listing.goes_on(&call, &reply, next) {
                    return Err(CallError::Unexpected("pages that do not fit together").into());
                }
                each(&reply)?;
                page = next.cloned();
                renewed = false;
                if page.is_none() {
                    return Ok(());
                }
                continue;
            }
        };
        if std::mem::replace(&mut renewed, true) {
            return Err(CallError::Refused(refusal).into());
        }
        start.renew(client, refusal).await?;
    }
}

/// The version of a page, for a method that has one, where the next page starts, and how many
/// rows or parts this one has.
type Place<'r> = (Option<&'r wire::Version>, Option<&'r Token>, usize);

fn place<'r>(reply: &'r Reply<'_>) -> Option<Place<'r>> {
    let (version, next, rows) = match reply {
        Reply::TreeList(page) => (Some(&page.version), &page.next, page.nodes.len()),
        Reply::ViewGet(page) => (Some(&page.version), &page.next, page.parts.len()),
        Reply::ViewCheckout(page) => (Some(&page.version), &page.next, page.parts.len()),
        Reply::HistoryList(page) => (Some(&page.version), &page.next, page.rows.len()),
        Reply::AnchorList(page) => (Some(&page.version), &page.next, page.anchors.len()),
        Reply::IdentityGrants(page) => (Some(&page.version), &page.next, page.rows.len()),
        Reply::BranchAliasList(page) => (None, &page.next, page.aliases.len()),
        _ => return None,
    };
    Some((version, next.as_ref(), rows))
}

/// What the pages of a listing have to agree on with each other and with the question. The
/// client checks each page alone, so this holds the last thing of the page before. It takes
/// no more memory for a longer listing.
#[derive(Default)]
struct Listing {
    /// The last child of a directory.
    child: Option<(String, NodeId)>,
    /// The last part of a view or an export: the tree's, or a document's, and whether it was
    /// empty.
    part: Option<(Option<DocId>, bool)>,
    /// The last node of a tree.
    node: Option<NodeId>,
    /// Fixed fields and progress for one open history row.
    fragments: fragments::Fragments,
    /// Each page names the same set of governance heads.
    governance: Option<(u32, wire::Digest)>,
    /// The last row, by its op, or the last name of a branch; and whether it goes on.
    row: Option<([u8; 32], bool)>,
    /// The last name that came in one piece.
    name: Option<String>,
    /// One of the tokens before, how many came since, and after how many the next one is
    /// kept: twice as many each time (Brent's algorithm). So a host that answers a token in
    /// the same way each time is not followed round for ever. No more than that: one that
    /// makes up another token each time is not found out.
    token: Option<Token>,
    since: u64,
    keeps: u64,
}

impl Listing {
    /// Whether the page is what comes next.
    fn goes_on(&mut self, call: &Call<'_>, reply: &Reply<'_>, next: Option<&Token>) -> bool {
        let fits = match (call, reply) {
            (Call::TreeList(asked), Reply::TreeList(page)) => {
                let below = page.nodes.iter().all(|node| node.parent == asked.parent);
                let first = page.nodes.first().zip(self.child.as_ref());
                let after = first.is_none_or(|(first, (name, id))| {
                    (name.as_str(), *id) < (&*first.name, first.id)
                });
                if let Some(last) = page.nodes.last() {
                    self.child = Some((last.name.to_string(), last.id));
                }
                below && after
            }
            (Call::ViewGet(asked), Reply::ViewGet(page)) => {
                let mut parts = page.parts.iter();
                parts.all(|part| match part {
                    ViewPart::Tree(nodes) => self.tree(&asked.scope, nodes),
                    ViewPart::Doc(slice) => {
                        self.part(&asked.scope, Some(slice.doc), slice.text.is_empty())
                    }
                }) && (next.is_some() || self.part.is_some())
            }
            (Call::ViewCheckout(asked), Reply::ViewCheckout(page)) => {
                let mut parts = page.parts.iter();
                parts.all(|part| match part {
                    ExportPart::Tree(nodes) => self.tree(&asked.scope, nodes),
                    ExportPart::Doc(slice) => {
                        self.part(&asked.scope, Some(slice.doc), slice.text.is_empty())
                    }
                }) && (next.is_some() || self.part.is_some())
            }
            (_, Reply::HistoryList(page)) => page
                .rows
                .iter()
                .all(|row| self.row(row.op_id.0, row.more) && self.fragments.history(row)),
            (_, Reply::IdentityGrants(page)) => {
                let heads = version_key(&page.governance);
                *self.governance.get_or_insert(heads) == heads
                    && page.rows.iter().all(|row| self.row(row.op_id.0, row.more))
            }
            (_, Reply::AnchorList(page)) => {
                let mut rows = page.anchors.iter();
                rows.all(|row| self.row(row.id.0, false))
            }
            (_, Reply::BranchAliasList(page)) => {
                let mut rows = page.aliases.iter();
                rows.all(|row| self.alias(row))
            }
            _ => false,
        };
        fits && next.is_none_or(|next| self.is_new(next))
    }

    /// The tree comes in one or more parts, by ID.
    fn tree(&mut self, scope: &wire::Scope, nodes: &[wire::Node<'_>]) -> bool {
        let first = nodes.first().map(|node| node.id);
        let after = first.is_none_or(|first| self.node.is_none_or(|last| last < first));
        self.node = nodes.last().map(|node| node.id).or(self.node);
        after && self.part(scope, None, nodes.is_empty())
    }

    /// The tree first, then the documents by ID, and nothing that was not asked for. Only a
    /// tree or a document that is empty as a whole has an empty part.
    fn part(&mut self, scope: &wire::Scope, of: Option<DocId>, empty: bool) -> bool {
        let asked = match (scope, of) {
            (wire::Scope::Doc(doc), Some(of)) => *doc == of,
            (wire::Scope::Docs(docs), Some(of)) => docs.contains(&of),
            (wire::Scope::Tree, None) | (wire::Scope::Repository, _) => true,
            _ => false,
        };
        let whole = matches!(scope, wire::Scope::Repository);
        let next = match self.part.replace((of, empty)) {
            None => of.is_none() || !whole,
            Some((last, was_empty)) if last == of => !empty && !was_empty,
            Some((last, _)) => last < of,
        };
        asked && next
    }

    /// A row goes on until it says that it does not, and none comes twice in a row.
    fn row(&mut self, id: [u8; 32], more: bool) -> bool {
        let before = self.row.replace((id, more));
        before.is_none_or(|(last, open)| (last == id) == open)
    }

    /// The names are in order. One in pieces is not put together for that.
    fn alias(&mut self, row: &wire::AliasRow<'_>) -> bool {
        let mut branch = [0; 32];
        branch[..16].copy_from_slice(&row.branch.0);
        let before = self.row.replace((branch, row.more));
        if let Some((last, true)) = before {
            return last == branch;
        }
        let whole = (!row.more).then(|| row.name.to_string());
        let last = std::mem::replace(&mut self.name, whole);
        let name = self.name.as_ref();
        last.zip(name).is_none_or(|(last, name)| last < *name)
    }

    fn is_new(&mut self, next: &Token) -> bool {
        if self.token.as_ref() == Some(next) {
            return false;
        }
        self.since += 1;
        if self.since > self.keeps {
            (self.since, self.keeps) = (0, 2 * self.keeps + 1);
            self.token = Some(next.clone());
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{ActorId, BranchId, IntentId, NodeKind, OpId, SignerKey, wire::Scope};

    const MAIN: BranchId = BranchId::MAIN;

    fn version() -> wire::Version {
        wire::Version {
            count: 0,
            fingerprint: [0; 32],
            frontier_ref: [0; 16],
            heads: Some(Default::default()),
        }
    }

    fn token(n: u8) -> Token {
        wire::Bytes(vec![n])
    }

    /// How many of a listing's pages are taken. Each comes with its token.
    fn taken(call: &Call<'_>, pages: Vec<(Reply<'_>, Option<u8>)>) -> usize {
        let mut listing = Listing::default();
        let fits = |(reply, next): &&(Reply<'_>, Option<u8>)| {
            listing.goes_on(call, reply, next.map(token).as_ref())
        };
        pages.iter().take_while(fits).count()
    }

    fn nodes(parent: u64, names: &[(&'static str, u64)]) -> Vec<wire::Node<'static>> {
        let node = |&(name, id): &(&'static str, u64)| wire::Node {
            id: NodeId::from_u64(id),
            parent: NodeId::from_u64(parent),
            name: name.into(),
            kind: NodeKind::Doc,
        };
        names.iter().map(node).collect()
    }

    #[test]
    fn a_directory_is_listed_once_and_in_order() {
        let call = Call::TreeList(wire::TreeList {
            branch: MAIN,
            at: At::Tip,
            parent: NodeId::from_u64(1),
            page: None,
        });
        let page = |parent, names: &[(&'static str, u64)], next: Option<u8>| {
            let reply = Reply::TreeList(wire::TreeListResult {
                version: version(),
                nodes: nodes(parent, names),
                next: next.map(token),
            });
            (reply, next)
        };
        for (second, fits) in [
            (page(1, &[("b", 8), ("c", 1)], None), 2),
            // The same name is on two pages.
            (page(1, &[("a", 8)], None), 2),
            (page(1, &[("a", 7)], None), 1),
            (page(1, &[("a", 6)], None), 1),
            (page(1, &[("Z", 9)], None), 1),
            (page(2, &[("b", 8)], None), 1),
            (page(1, &[("b", 8)], Some(1)), 1),
        ] {
            let first = page(1, &[("a", 5), ("a", 7)], Some(1));
            assert_eq!(taken(&call, vec![first, second]), fits);
        }
        assert_eq!(taken(&call, vec![page(1, &[], None)]), 1);
    }

    #[test]
    fn a_view_has_what_was_asked_for_and_all_of_it() {
        let tree = |ids: &[u64]| {
            let ids: Vec<_> = ids.iter().map(|&id| ("n", id)).collect();
            ExportPart::Tree(nodes(1, &ids))
        };
        let doc = |id: u64, text: &'static str| {
            ExportPart::Doc(wire::ExportDoc {
                doc: NodeId::from_u64(id),
                text: text.into(),
            })
        };
        let one = || Scope::Doc(NodeId::from_u64(5));
        let (all, bare) = (|| Scope::Repository, || Scope::Tree);
        let cases = [
            (one(), vec![vec![doc(5, "a")], vec![doc(5, "b")]], 2),
            (one(), vec![vec![doc(5, "")]], 1),
            (one(), vec![vec![doc(5, "a")], vec![doc(5, "")]], 1),
            (one(), vec![vec![doc(5, "")], vec![doc(5, "a")]], 1),
            (one(), vec![vec![doc(6, "a")]], 0),
            (one(), vec![vec![doc(5, "a"), doc(6, "a")]], 0),
            (one(), vec![vec![tree(&[1])]], 0),
            (one(), vec![vec![]], 0),
            (bare(), vec![vec![tree(&[1, 2])], vec![tree(&[3])]], 2),
            (bare(), vec![vec![tree(&[])]], 1),
            (bare(), vec![vec![tree(&[1, 2])], vec![tree(&[2])]], 1),
            (bare(), vec![vec![tree(&[1])], vec![tree(&[])]], 1),
            (bare(), vec![vec![tree(&[1]), doc(5, "a")]], 0),
            (bare(), vec![vec![]], 0),
            (
                all(),
                vec![
                    vec![tree(&[1])],
                    vec![tree(&[2]), doc(5, "a")],
                    vec![doc(5, "b"), doc(6, "")],
                ],
                3,
            ),
            (all(), vec![vec![tree(&[])], vec![doc(5, "")]], 2),
            (all(), vec![vec![doc(5, "a")]], 0),
            (
                all(),
                vec![vec![tree(&[1]), doc(6, "a")], vec![doc(5, "a")]],
                1,
            ),
            (
                all(),
                vec![vec![tree(&[1]), doc(5, "a")], vec![tree(&[2])]],
                1,
            ),
        ];
        for (n, (scope, pages, fits)) in cases.into_iter().enumerate() {
            let call = Call::ViewCheckout(wire::ViewCheckout {
                branch: MAIN,
                at: At::Tip,
                scope,
                page: None,
            });
            let last = pages.len() - 1;
            let pages = pages.into_iter().enumerate().map(|(k, parts)| {
                let next = (k < last).then_some(k as u8);
                let reply = Reply::ViewCheckout(wire::ViewCheckoutResult {
                    version: version(),
                    parts,
                    next: next.map(token),
                });
                (reply, next)
            });
            assert_eq!(taken(&call, pages.collect()), fits, "case {n}");
        }
    }

    #[test]
    fn a_name_goes_on_until_it_is_whole_and_comes_once() {
        let call = Call::BranchAliasList(wire::BranchAliasList { page: None });
        let page = |(branch, name, more): (u8, &'static str, bool), next: Option<u8>| {
            let row = wire::AliasRow {
                branch: BranchId([branch; 16]),
                name: name.into(),
                more,
            };
            let reply = Reply::BranchAliasList(wire::BranchAliasListResult {
                aliases: vec![row],
                next: next.map(token),
            });
            (reply, next)
        };
        for (first, second, fits) in [
            ((1, "a", false), (1, "b", false), 2),
            ((1, "a", false), (1, "a", false), 1),
            ((1, "b", false), (2, "a", false), 1),
            ((1, "a", true), (1, "b", false), 2),
            ((1, "a", true), (2, "b", false), 1),
        ] {
            let pages = vec![page(first, Some(1)), page(second, None)];
            assert_eq!(taken(&call, pages), fits, "{first:?} {second:?}");
        }
    }

    #[test]
    fn a_listing_of_ops_does_not_go_round() {
        let call = Call::HistoryList(wire::HistoryList {
            branch: MAIN,
            at: At::Tip,
            doc: NodeId::from_u64(1),
            filter: None,
            page: None,
        });
        let page = |(id, more): (u8, bool), next: Option<u8>| {
            let row = wire::HistoryRow {
                op_id: OpId([id; 32]),
                branch: MAIN,
                author: ActorId([1; 32]),
                signer: SignerKey([1; 32]),
                grant: OpId([1; 32]),
                intent: IntentId([1; 16]),
                received_ms_local: None,
                parents: Default::default(),
                auth_deps: Default::default(),
                payload: wire::HistoryPayload::Insert(wire::InsertPayload {
                    pos: 0,
                    text: "a".into(),
                }),
                more,
            };
            let reply = Reply::HistoryList(wire::HistoryListResult {
                version: version(),
                rows: vec![row],
                next: next.map(token),
            });
            (reply, next)
        };
        for (first, second, fits) in [
            ((2, false), (1, false), 2),
            ((2, false), (2, false), 1),
            ((2, true), (2, false), 2),
            ((2, true), (1, false), 1),
        ] {
            let pages = vec![page(first, Some(1)), page(second, None)];
            assert_eq!(taken(&call, pages), fits, "{first:?} {second:?}");
        }
        // Ops have no order that a client could check, but the tokens come back soon.
        for round in 1..9_u8 {
            let pages = (0..99).map(|n| page((n, false), Some(n % round)));
            let read = taken(&call, pages.collect());
            assert!(read <= 4 * usize::from(round), "{round}: {read}");
        }
        // A listing that does not go round is read to its end.
        let pages = (0..99).map(|n| page((n, false), Some(n)));
        assert_eq!(taken(&call, pages.collect()), 99);
    }
}
