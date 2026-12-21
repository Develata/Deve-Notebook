//! Product reads using short, fixed-cut ledger snapshots.

use crate::cache::ViewVersion;
use crate::version;
use crate::{At, Engine, Projection};
use deve_ledger::store::codec::{RequestKey, Section};
use deve_ledger::store::{PageAnswer, ReadCut, RequestStatus, StoreError, TextView, TreeView};
use deve_model::request::Command;
use deve_model::{
    ActorId, Anchor, BranchId, DocId, Frontier, IntentId, NodeId, NodeKind, Op, OpId, Payload,
    SignerKey, Target, alias_fingerprint,
};
use std::collections::BinaryHeap;
use std::num::NonZeroUsize;

/// A product read failure.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// Original storage failure.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A supplied head is absent, pending or invisible on this branch.
    #[error("UnknownBase")]
    UnknownBase,
    /// The ID does not name an admitted anchor.
    #[error("UnknownAnchor")]
    UnknownAnchor,
    /// The anchor belongs to another branch.
    #[error("AnchorBranchMismatch")]
    AnchorBranchMismatch,
    /// The supplied raw path component or root is invalid.
    #[error("InvalidPath")]
    InvalidPath {
        /// First invalid component, starting at zero. Zero for an invalid root.
        component: usize,
    },
    /// No node has the requested name under the parent.
    #[error("PathNotFound")]
    PathNotFound {
        /// Tree version used for the lookup.
        version: Frontier,
        /// Directory reached before the failed lookup.
        parent: NodeId,
        /// Zero-based index of the missing name.
        component: usize,
    },
    /// The path descends into a document.
    #[error("PathNotADirectory")]
    PathNotADirectory {
        /// Tree version used for the lookup.
        version: Frontier,
        /// Document reached before the failed descent.
        parent: NodeId,
        /// Zero-based index of the name looked up under the document.
        component: usize,
    },
    /// Several nodes match the same component.
    #[error("AmbiguousPath")]
    AmbiguousPath(Box<AmbiguousPath>),
    /// A positional continuation was used with a different query.
    #[error("PageCursorInvalid")]
    PageCursorInvalid,
    /// The fixed version is absent in this ledger instance.
    #[error("PageCursorInvalid: FrontierUnknown")]
    FrontierUnknown,
    /// The alias mapping changed between pages.
    #[error("PageCursorInvalid: AliasesChanged")]
    AliasesChanged,
}

/// Every candidate at an ambiguous path component in one fixed cut.
#[derive(Debug, Eq, PartialEq)]
pub struct AmbiguousPath {
    /// Requested branch.
    pub branch: BranchId,
    /// Tree version used for the lookup.
    pub version: Frontier,
    /// Parent under which the match was ambiguous.
    pub parent: NodeId,
    /// Index of the component, starting at zero.
    pub component: usize,
    /// Bare name.
    pub name: String,
    /// All candidates in raw ID order.
    pub candidates: Vec<(NodeId, NodeKind)>,
}

/// Snapshot or checkout scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    /// The tree.
    Tree,
    /// One document, by ID.
    Document(DocId),
}

impl Scope {
    pub(crate) fn target(self) -> version::ViewTarget {
        match self {
            Self::Tree => version::ViewTarget::Tree,
            Self::Document(doc) => version::ViewTarget::Doc(doc),
        }
    }
}

/// A placed node, with its immutable kind.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Node {
    /// Node identity.
    pub id: NodeId,
    /// Current parent.
    pub parent: NodeId,
    /// Raw name.
    pub name: String,
    /// Kind assigned at creation.
    pub kind: NodeKind,
}

/// One contiguous visible run of scalar IDs from an insertion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextRun {
    /// Insert op.
    pub op: OpId,
    /// First offset in the insert.
    pub offset: u32,
    /// Number of scalars.
    pub len: u32,
    /// Author of the insert.
    pub author: ActorId,
}

/// A page of document text and the identities of the scalars in it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentPage {
    /// Raw UTF-8 content in visible order.
    pub text: String,
    /// Runs in the same order as the text.
    pub runs: Vec<TextRun>,
}

/// Content of a snapshot or checkout page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SnapshotPage {
    /// Raw document page.
    Document(DocumentPage),
    /// Tree records in ascending ID order.
    Tree(Vec<Node>),
}

/// Position of a snapshot page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotPosition {
    /// Next scalar in the document.
    Scalar(usize),
    /// Last emitted node ID in a tree export.
    Node(NodeId),
}

/// The fixed version and optional continuation that accompany a page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page<T, P> {
    /// Version fixed by the first page.
    pub version: Frontier,
    /// Page content.
    pub items: T,
    /// Continuation, present if there are more items.
    pub next: Option<PageCursor<P>>,
}

/// An in-process continuation at a position in a fixed read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PageCursor<P> {
    version: Frontier,
    query: Query,
    position: P,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Query {
    Tree(BranchId, NodeId),
    Snapshot(BranchId, Scope),
    History(BranchId, DocId, HistoryFilter),
    Anchors(BranchId, Option<String>),
    Grants(Option<SignerKey>, Frontier),
}

impl<P> PageCursor<P> {
    /// The version installed by the first page.
    pub fn version(&self) -> &Frontier {
        &self.version
    }

    /// Position at which continuation starts.
    pub fn position(&self) -> &P {
        &self.position
    }
}

/// A continuation of a host-local alias listing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AliasCursor {
    fingerprint: [u8; 32],
    position: usize,
}

/// History filters.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HistoryFilter {
    /// If set, restrict to this author.
    pub author: Option<ActorId>,
    /// If set, restrict to this intent ID.
    pub intent: Option<IntentId>,
}

impl HistoryFilter {
    fn matches(self, op: &Op) -> bool {
        self.author.is_none_or(|author| author == op.author)
            && self.intent.is_none_or(|intent| intent == op.intent)
    }
}

/// Where a history page resumes, including an offset in variable payloads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryPosition {
    /// Ledger height and op ID, in history order.
    pub key: (u64, OpId),
    /// Offset in the insertion's scalars or the revert's targets.
    pub offset: usize,
}

/// One history row or fragment of its variable-length payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryFragment {
    /// Operation and the starting offset of this fragment.
    pub position: HistoryPosition,
    /// Host-local receive time, repeated on each fragment, absent without a clock.
    pub received_ms_local: Option<u64>,
    /// The envelope and payload, with the insertion or revert payload sliced.
    pub op: Op,
    /// Whether this fragment completes the row.
    pub last: bool,
}

/// One matching anchor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnchorRow {
    /// Anchor ID.
    pub id: OpId,
    /// Anchor's name, message and Frontier.
    pub anchor: Anchor,
}

/// An admitted grant or revocation, with its ID and envelope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantRow {
    /// Governance op ID.
    pub id: OpId,
    /// Grant or revocation.
    pub op: Op,
}

/// Inclusion relative to the version returned by this read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InclusionState {
    /// The version's ledger closure contains the op.
    Included,
    /// Admitted at the read cut, outside the returned version.
    CommittedAfter,
    /// Absent from the cut's admitted set.
    Unknown,
}

/// Admission, inclusion and branch visibility in one cut.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inclusion {
    /// Queried ID.
    pub id: OpId,
    /// Its relation to the returned version.
    pub state: InclusionState,
    /// Whether it is an admitted text or tree op visible on this branch.
    pub visible: bool,
}

type TreePage = Page<Vec<Node>, (String, NodeId)>;
type AliasPage = (Vec<(String, BranchId)>, Option<AliasCursor>);
type GrantsPage = (Page<Vec<GrantRow>, (u64, OpId)>, Frontier);

pub(crate) fn with_cut<T>(
    reader: &deve_ledger::store::Reader,
    read: impl FnOnce(ReadCut<'_>) -> Result<T, ReadError>,
) -> Result<T, ReadError> {
    reader.at_cut(|cut| match read(cut) {
        Err(ReadError::Store(error)) => Err(error),
        other => Ok(other),
    })?
}

fn page_version<P>(
    cut: &ReadCut<'_>,
    cursor: Option<&PageCursor<P>>,
    query: &Query,
    first: impl FnOnce() -> Result<Frontier, ReadError>,
) -> Result<Frontier, ReadError> {
    let Some(cursor) = cursor else { return first() };
    if cursor.query != *query {
        return Err(ReadError::PageCursorInvalid);
    }
    cursor_version(cut, cursor)
}

fn cursor_version<P>(cut: &ReadCut<'_>, cursor: &PageCursor<P>) -> Result<Frontier, ReadError> {
    for &id in cursor.version.iter() {
        if cut.header(id)?.is_none() {
            return Err(ReadError::FrontierUnknown);
        }
    }
    Ok(cursor.version.clone())
}

fn page<T, P>(version: Frontier, query: Query, items: T, next: Option<P>) -> Page<T, P> {
    let next = next.map(|position| PageCursor {
        version: version.clone(),
        query,
        position,
    });
    Page {
        version,
        items,
        next,
    }
}

fn kind(cut: &ReadCut<'_>, id: NodeId) -> deve_ledger::store::Result<NodeKind> {
    version::header(cut, OpId(id.0))?
        .creates
        .ok_or(StoreError::StoreCorrupt("missing node kind"))
}

fn tree_node(
    cut: &ReadCut<'_>,
    id: NodeId,
    parent: NodeId,
    name: &str,
) -> deve_ledger::store::Result<Node> {
    Ok(Node {
        id,
        parent,
        name: name.to_owned(),
        kind: kind(cut, id)?,
    })
}

pub(crate) fn document_page(
    view: &TextView,
    start: usize,
    limit: usize,
) -> Option<(DocumentPage, Option<usize>)> {
    let mut skip = start;
    let mut left = limit;
    let mut content = DocumentPage {
        text: String::new(),
        runs: Vec::new(),
    };
    for (op, offset, len) in view.visible_runs() {
        if skip >= len as usize {
            skip -= len as usize;
            continue;
        }
        if left == 0 {
            return Some((content, Some(start + limit)));
        }
        let end = offset + len;
        let count = (len - skip as u32).min(left.try_into().unwrap_or(u32::MAX));
        let offset = offset + skip as u32;
        let (author, chars) = view.text_of(op, offset, count).expect("visible text run");
        content.text.extend(chars);
        if let Some(prior) = content.runs.last_mut()
            && prior.op == op
            && prior.offset + prior.len == offset
        {
            prior.len += count;
        } else {
            content.runs.push(TextRun {
                op,
                offset,
                len: count,
                author,
            });
        }
        skip = 0;
        left -= count as usize;
        if offset + count < end {
            return Some((content, Some(start + limit)));
        }
    }
    (skip == 0).then_some((content, None))
}

pub(crate) fn tree_page(
    cut: &ReadCut<'_>,
    tree: &TreeView,
    after: Option<NodeId>,
    limit: NonZeroUsize,
) -> Result<(Vec<Node>, Option<NodeId>), ReadError> {
    if after.is_some_and(|id| tree.node(id).is_none()) {
        return Err(ReadError::PageCursorInvalid);
    }
    let mut entries = tree
        .iter()
        .skip_while(|(id, _)| after.is_some_and(|pos| *id <= pos));
    let nodes = entries
        .by_ref()
        .take(limit.get())
        .map(|(id, entry)| tree_node(cut, id, entry.parent, &entry.name))
        .collect::<deve_ledger::store::Result<Vec<_>>>()?;
    let next = entries
        .next()
        .map(|_| nodes.last().expect("nonzero page size").id);
    Ok((nodes, next))
}

impl Engine {
    /// Lists direct children of a node in raw name and ID order.
    pub fn tree_list(
        &mut self,
        branch: BranchId,
        at: &At,
        parent: NodeId,
        cursor: Option<&PageCursor<(String, NodeId)>>,
        limit: NonZeroUsize,
    ) -> Result<TreePage, ReadError> {
        let query = Query::Tree(branch, parent);
        with_cut(&self.reader, |cut| {
            let version = page_version(&cut, cursor, &query, || {
                version::branch_version(&cut, at, branch, None, false)
            })?;
            let cut = cut.for_frontier_l(&version);
            let view = ViewVersion::new(&version);
            let after = cursor.map(|c| (c.position.0.as_str(), c.position.1));
            let (nodes, more) = self.views.tree(&cut, &view, branch, |tree| {
                // ID order differs from listing order. Keep just the smallest
                // page of (name, ID) keys after the cursor, largest key on top.
                let mut keys = BinaryHeap::new();
                let mut more = false;
                for (id, entry) in tree.iter() {
                    let key = (entry.name.as_str(), id);
                    if entry.parent != parent || after.is_some_and(|pos| key <= pos) {
                        continue;
                    }
                    if keys.len() < limit.get() {
                        keys.push(key);
                    } else {
                        more = true;
                        let mut largest = keys.peek_mut().expect("nonzero page size");
                        if key < *largest {
                            *largest = key;
                        }
                    }
                }
                let nodes = keys
                    .into_sorted_vec()
                    .into_iter()
                    .map(|(name, id)| tree_node(&cut, id, parent, name))
                    .collect::<deve_ledger::store::Result<Vec<_>>>()?;
                Ok::<_, ReadError>((nodes, more))
            })??;
            let next = more.then(|| {
                let node = nodes.last().expect("nonzero page size");
                (node.name.clone(), node.id)
            });
            drop(cut);
            Ok(page(version, query, nodes, next))
        })
    }

    /// Resolves raw path components from ROOT or TRASH at one tree cut.
    pub fn tree_resolve(
        &mut self,
        branch: BranchId,
        at: &At,
        root: NodeId,
        components: &[&str],
    ) -> Result<(Frontier, NodeId, NodeKind), ReadError> {
        if !root.is_reserved() {
            return Err(ReadError::InvalidPath { component: 0 });
        }
        if let Some(component) = components.iter().position(|name| {
            name.is_empty()
                || name.len() > deve_ledger::MAX_NAME_LEN
                || matches!(*name, "." | "..")
                || name.contains(['/', '\0'])
        }) {
            return Err(ReadError::InvalidPath { component });
        }
        with_cut(&self.reader, |cut| {
            let version = version::branch_version(&cut, at, branch, None, false)?;
            let cut = cut.for_frontier_l(&version);
            let view = ViewVersion::new(&version);
            let (parent, node_kind) = self.views.tree(&cut, &view, branch, |tree| {
                let (mut parent, mut node_kind) = (root, NodeKind::Dir);
                for (component, &name) in components.iter().enumerate() {
                    if node_kind != NodeKind::Dir {
                        return Err(ReadError::PathNotADirectory {
                            version: version.clone(),
                            parent,
                            component,
                        });
                    }
                    let candidates = tree
                        .iter()
                        .filter(|(_, entry)| entry.parent == parent && entry.name == name)
                        .map(|(id, _)| Ok((id, kind(&cut, id)?)))
                        .collect::<deve_ledger::store::Result<Vec<_>>>()?;
                    match candidates.as_slice() {
                        [] => {
                            return Err(ReadError::PathNotFound {
                                version: version.clone(),
                                parent,
                                component,
                            });
                        }
                        &[(id, kind)] => (parent, node_kind) = (id, kind),
                        _ => {
                            return Err(ReadError::AmbiguousPath(Box::new(AmbiguousPath {
                                branch,
                                version: version.clone(),
                                parent,
                                component,
                                name: name.to_owned(),
                                candidates,
                            })));
                        }
                    }
                }
                Ok((parent, node_kind))
            })??;
            drop(cut);
            Ok((version, parent, node_kind))
        })
    }

    /// Reads a document or tree snapshot, carrying its first page's version.
    pub fn view_get(
        &mut self,
        branch: BranchId,
        at: &At,
        scope: Scope,
        cursor: Option<&PageCursor<SnapshotPosition>>,
        limit: NonZeroUsize,
    ) -> Result<Page<SnapshotPage, SnapshotPosition>, ReadError> {
        let query = Query::Snapshot(branch, scope);
        with_cut(&self.reader, |cut| {
            let doc = match scope {
                Scope::Document(doc) => Some(doc),
                Scope::Tree => None,
            };
            let version = page_version(&cut, cursor, &query, || {
                version::branch_version(&cut, at, branch, doc, false)
            })?;
            let cut = cut.for_frontier_l(&version);
            let view = ViewVersion::new(&version);
            let (items, next) = match scope {
                Scope::Document(doc) => {
                    let start = match cursor.map(|c| c.position) {
                        Some(SnapshotPosition::Scalar(pos)) => pos,
                        None => 0,
                        _ => return Err(ReadError::PageCursorInvalid),
                    };
                    let (content, next) =
                        self.views
                            .document(&cut, &view, branch, doc, start, limit.get())?;
                    (
                        SnapshotPage::Document(content),
                        next.map(SnapshotPosition::Scalar),
                    )
                }
                Scope::Tree => {
                    let after = match cursor.map(|c| c.position) {
                        Some(SnapshotPosition::Node(id)) => Some(id),
                        None => None,
                        _ => return Err(ReadError::PageCursorInvalid),
                    };
                    let (nodes, next) = self.views.tree(&cut, &view, branch, |tree| {
                        tree_page(&cut, tree, after, limit)
                    })??;
                    (SnapshotPage::Tree(nodes), next.map(SnapshotPosition::Node))
                }
            };
            drop(cut);
            Ok(page(version, query, items, next))
        })
    }

    /// Exports raw UTF-8 document slices or ordered tree records at a fixed version.
    pub fn view_checkout(
        &mut self,
        branch: BranchId,
        at: &At,
        scope: Scope,
        cursor: Option<&PageCursor<SnapshotPosition>>,
        limit: NonZeroUsize,
    ) -> Result<Page<SnapshotPage, SnapshotPosition>, ReadError> {
        self.view_get(branch, at, scope, cursor, limit)
    }

    /// Lists text history at a fixed version. The page size counts inserted
    /// scalars, revert targets, and one unit for each other operation.
    pub fn history_list(
        &self,
        branch: BranchId,
        at: &At,
        doc: DocId,
        filter: HistoryFilter,
        cursor: Option<&PageCursor<HistoryPosition>>,
        limit: NonZeroUsize,
    ) -> Result<Page<Vec<HistoryFragment>, HistoryPosition>, ReadError> {
        let query = Query::History(branch, doc, filter);
        with_cut(&self.reader, |cut| {
            let version = page_version(&cut, cursor, &query, || {
                version::branch_version(&cut, at, branch, Some(doc), false)
            })?;
            let mut items = Vec::new();
            let mut next = None;
            let mut left = limit.get();
            let position = cursor.map(|c| c.position);
            let mut membership = cut.frontier_l(&version);
            let mut visit = |key: (u64, OpId), offset| {
                let id = key.1;
                if membership.contains(id)? != Some(true) {
                    return Ok(true);
                }
                let mut op = version::op(&cut, id)?;
                if !deve_ledger::visible(&op, branch)
                    || !filter.matches(&op)
                    || !matches!(
                        op.payload,
                        Payload::Insert { .. }
                            | Payload::Delete { .. }
                            | Payload::Undo { .. }
                            | Payload::Revert { .. }
                    )
                {
                    return Ok(true);
                }
                if left == 0 {
                    next = Some(HistoryPosition { key, offset });
                    return Ok(false);
                }
                let (used, last) = slice_history(&mut op.payload, offset, left);
                items.push(HistoryFragment {
                    position: HistoryPosition { key, offset },
                    received_ms_local: cut.received(id)?,
                    op,
                    last,
                });
                left -= used;
                if !last {
                    next = Some(HistoryPosition {
                        key,
                        offset: offset + used,
                    });
                }
                Ok(last)
            };
            let proceed = match position {
                Some(pos) => visit(pos.key, pos.offset)?,
                None => true,
            };
            if proceed {
                cut.visit_history(Target::Doc(doc), position.map(|p| p.key), |h, id| {
                    visit((h, id), 0)
                })?;
            }
            drop(membership);
            Ok(page(version, query, items, next))
        })
    }

    /// Lists anchors at a repository cut, filtered by their branch and name.
    pub fn anchor_list(
        &self,
        branch: BranchId,
        at: &At,
        name: Option<&str>,
        cursor: Option<&PageCursor<(u64, OpId)>>,
        limit: NonZeroUsize,
    ) -> Result<Page<Vec<AnchorRow>, (u64, OpId)>, ReadError> {
        let query = Query::Anchors(branch, name.map(str::to_owned));
        with_cut(&self.reader, |cut| {
            let version = page_version(&cut, cursor, &query, || {
                version::repository_version(&cut, at, false)
            })?;
            let (items, next) = repository_page(&cut, &version, cursor, limit, |id, op| {
                if let Payload::Anchor(anchor) = op.payload
                    && op.branch == branch
                    && name.is_none_or(|name| name == anchor.name)
                {
                    return Ok(Some(AnchorRow { id, anchor }));
                }
                Ok(None)
            })?;
            Ok(page(version, query, items, next))
        })
    }

    /// Lists grants and revocations and returns the cut's governance heads separately.
    pub fn identity_grants(
        &self,
        at: &At,
        grantee: Option<SignerKey>,
        cursor: Option<&PageCursor<(u64, OpId)>>,
        limit: NonZeroUsize,
    ) -> Result<GrantsPage, ReadError> {
        with_cut(&self.reader, |cut| {
            let (version, governance) = match cursor {
                Some(c) => {
                    let Query::Grants(key, heads) = &c.query else {
                        return Err(ReadError::PageCursorInvalid);
                    };
                    if *key != grantee {
                        return Err(ReadError::PageCursorInvalid);
                    }
                    (cursor_version(&cut, c)?, heads.clone())
                }
                None => {
                    let version = version::repository_version(&cut, at, true)?;
                    let heads = match at {
                        At::Tip => version.clone(),
                        _ => version::repository_heads(&cut, Some(&version), true)?,
                    };
                    (version, heads)
                }
            };
            let (items, next) = repository_page(&cut, &version, cursor, limit, |id, op| {
                let matches = match &op.payload {
                    Payload::Grant(grant) => grantee.is_none_or(|key| key == grant.grantee),
                    Payload::Revocation(revoke) => match grantee {
                        None => true,
                        Some(key) => {
                            matches!(version::op(&cut, revoke.grant)?.payload, Payload::Grant(grant) if grant.grantee == key)
                        }
                    },
                    _ => false,
                };
                Ok(matches.then_some(GrantRow { id, op }))
            })?;
            let next = next.map(|position| PageCursor {
                version: version.clone(),
                query: Query::Grants(grantee, governance.clone()),
                position,
            });
            Ok((
                Page {
                    version,
                    items,
                    next,
                },
                governance,
            ))
        })
    }

    /// Lists host-local alias bindings in bare UTF-8 key order. Each page
    /// recomputes the whole table's fingerprint, including implicit `main`.
    pub fn branch_alias_list(
        &self,
        cursor: Option<&AliasCursor>,
        limit: NonZeroUsize,
    ) -> Result<AliasPage, ReadError> {
        with_cut(&self.reader, |cut| {
            let mut rows = Vec::new();
            cut.visit_aliases(|name, branch| {
                if name == "main" {
                    check_main_alias(branch)?;
                    return Ok(true);
                }
                rows.push((name.to_owned(), branch));
                Ok(true)
            })?;
            let main = rows.partition_point(|(name, _)| name.as_str() < "main");
            rows.insert(main, ("main".to_owned(), BranchId::MAIN));
            let fingerprint = alias_fingerprint(rows.iter().map(|(name, id)| (name.as_str(), *id)))
                .ok_or(StoreError::StoreCorrupt("invalid alias table"))?;
            let start = if let Some(cursor) = cursor {
                if cursor.fingerprint != fingerprint {
                    return Err(ReadError::AliasesChanged);
                }
                cursor.position
            } else {
                0
            };
            let end = start.saturating_add(limit.get()).min(rows.len());
            let next = (end < rows.len()).then_some(AliasCursor {
                fingerprint,
                position: end,
            });
            let items = rows.into_iter().take(end).skip(start).collect();
            Ok((items, next))
        })
    }

    /// Looks up a bare local alias. The reserved main branch is implicit.
    pub fn branch_alias_resolve(&self, name: &str) -> Result<Option<BranchId>, ReadError> {
        with_cut(&self.reader, |cut| {
            let mut result = None;
            cut.visit_aliases(|alias, branch| {
                if alias == name {
                    if name == "main" {
                        check_main_alias(branch)?;
                    }
                    result = Some(branch);
                }
                Ok(alias < name)
            })?;
            Ok(result.or_else(|| (name == "main").then_some(BranchId::MAIN)))
        })
    }

    /// Reads a terminal receipt or waiting status with the ledger's exact key and digest checks.
    pub fn request_status(
        &self,
        key: RequestKey,
        digest: [u8; 32],
    ) -> deve_ledger::store::Result<RequestStatus> {
        self.reader.request_status(key, digest)
    }

    /// Reads a receipt page omitted from the inline summary.
    pub fn request_detail(
        &self,
        key: RequestKey,
        digest: [u8; 32],
        fingerprint: [u8; 32],
        section: Section,
        number: u64,
    ) -> deve_ledger::store::Result<PageAnswer> {
        self.reader
            .request_detail_page(key, digest, fingerprint, section, number)
    }

    /// Classifies IDs against the returned branch version, with admission at this cut.
    pub fn view_inclusion(
        &self,
        branch: BranchId,
        at: &At,
        ids: &[OpId],
    ) -> Result<(Frontier, Vec<Inclusion>), ReadError> {
        with_cut(&self.reader, |cut| {
            let version = version::branch_version(&cut, at, branch, None, true)?;
            let mut membership = cut.frontier_l(&version);
            let mut items = Vec::with_capacity(ids.len());
            for &id in ids {
                let (state, visible) = match cut.header(id)? {
                    None => (InclusionState::Unknown, false),
                    Some(h) => {
                        let state = if membership.contains(id)? == Some(true) {
                            InclusionState::Included
                        } else {
                            InclusionState::CommittedAfter
                        };
                        (state, version::visible_header(&h, branch))
                    }
                };
                items.push(Inclusion { id, state, visible });
            }
            drop(membership);
            Ok((version, items))
        })
    }

    /// Derives a request-level next base from the original command and all
    /// the op IDs of its committed receipt, including any paged IDs.
    pub fn next_base(
        &self,
        command: &Command<'_>,
        ops: impl IntoIterator<Item = OpId>,
    ) -> Result<Option<Frontier>, ReadError> {
        use Command::*;
        with_cut(&self.reader, |cut| {
            let base = match command {
                BranchAliasPut { .. } | BranchAliasRemove { .. } => return Ok(None),
                AnchorCreate { base, .. } => return Ok(Some(base.base.clone())),
                DocCreate { base, .. }
                | DirCreate { base, .. }
                | TreeRename { base, .. }
                | TreeMove { base, .. }
                | TreeDelete { base, .. }
                | TreeRestore { base, .. }
                | DocEdit { base, .. }
                | UndoIntent { base, .. }
                | RedoOps { base, .. } => &base.base,
            };
            let mut ops = ops.into_iter().peekable();
            if ops.peek().is_none() {
                return Ok(Some(base.clone()));
            }
            let combined = base.iter().copied().chain(ops).collect();
            cut.maximal_l(&combined)?
                .map(Some)
                .ok_or(ReadError::UnknownBase)
        })
    }

    /// Projects a request-level next base through its closure and branch.
    pub fn project_base(
        &self,
        frontier: &Frontier,
        branch: BranchId,
        target: Target,
    ) -> Result<Projection, ReadError> {
        with_cut(&self.reader, |cut| {
            version::check_frontier(&cut, frontier, None)?;
            let parents = version::replay_heads(&cut, frontier, branch, target)?;
            let base = version::maximal(&cut, &parents)?;
            Ok(Projection { base, parents })
        })
    }
}

fn check_main_alias(branch: BranchId) -> deve_ledger::store::Result<()> {
    if branch != BranchId::MAIN {
        return Err(StoreError::StoreCorrupt("reserved main alias"));
    }
    Ok(())
}

fn slice_history(payload: &mut Payload, offset: usize, limit: usize) -> (usize, bool) {
    match payload {
        Payload::Insert { text, .. } => {
            let start = text
                .char_indices()
                .nth(offset)
                .map_or(text.len(), |(i, _)| i);
            let mut indices = text[start..].char_indices();
            let end = indices.nth(limit).map(|(i, _)| start + i);
            let used = if end.is_some() {
                limit
            } else {
                text[start..].chars().count()
            };
            let last = end.is_none();
            text.truncate(end.unwrap_or(text.len()));
            text.drain(..start);
            (used, last)
        }
        Payload::Revert { targets } => {
            let used = limit.min(targets.len() - offset);
            let last = offset + used == targets.len();
            targets.truncate(offset + used);
            targets.drain(..offset);
            (used, last)
        }
        _ => (1, true),
    }
}

type RepositoryPage<T> = (Vec<T>, Option<(u64, OpId)>);

fn repository_page<T>(
    cut: &ReadCut<'_>,
    version: &Frontier,
    cursor: Option<&PageCursor<(u64, OpId)>>,
    limit: NonZeroUsize,
    mut select: impl FnMut(OpId, Op) -> deve_ledger::store::Result<Option<T>>,
) -> deve_ledger::store::Result<RepositoryPage<T>> {
    let mut items = Vec::new();
    let mut last = None;
    let mut next = None;
    let mut membership = cut.frontier_l(version);
    cut.visit_history(
        Target::Repository,
        cursor.map(|cursor| cursor.position),
        |h, id| {
            if membership.contains(id)? == Some(true)
                && let Some(item) = select(id, version::op(cut, id)?)?
            {
                if items.len() == limit.get() {
                    next = last;
                    return Ok(false);
                }
                items.push(item);
                last = Some((h, id));
            }
            Ok(true)
        },
    )?;
    Ok((items, next))
}
