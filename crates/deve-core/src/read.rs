//! Product reads using short, fixed-cut ledger snapshots.

mod fields;
mod listings;
mod tree;
use crate::version;
use crate::{At, Engine, Projection};
use deve_ledger::store::codec::{RequestKey, Section};
use deve_ledger::store::{PageAnswer, ReadCut, RequestStatus, StoreError, TextView};
use deve_model::request::Command;
use deve_model::{
    ActorId, Anchor, BranchId, DocId, Frontier, IntentId, NodeId, NodeKind, Op, OpId, Payload,
    SignerKey, Target,
};
pub use listings::{
    AliasFragment, AliasPosition, AliasStart, AliasWirePage, GrantFragment, OpPosition,
};
use std::borrow::Cow;
use std::ops::Bound;
pub use tree::{Resolution, ResolvePosition, TreePosition, check_components};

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
    /// The anchor belongs to another branch, the one it carries.
    #[error("AnchorBranchMismatch")]
    AnchorBranchMismatch(BranchId),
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

/// A placed node. Its tree.list start is `(name.clone(), id)`, and its
/// snapshot start is `WidePosition::Tree { next: id }`.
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

/// First page or inclusive resume. Aliases use `()` and a table fingerprint
/// in place of the version selector and Frontier.
#[derive(Clone, Copy, Debug)]
pub enum Start<'v, P, V = Frontier, A = At> {
    /// Select the version in this cut.
    At(&'v A),
    /// Borrow the exact version and judge the next item in this cut.
    Continue(&'v V, P),
}

/// A page with no query state or serialized token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WirePage<'v, T, P, V: Clone = Frontier> {
    /// Selected version, borrowed on continuation.
    pub version: Cow<'v, V>,
    /// Rows or fragments in listing order.
    pub items: T,
    /// First item not yet sent.
    pub next: Option<P>,
}

// Only the local adapters can supply an exclusive lower bound.
pub(crate) enum Input<'v, P> {
    First(&'v At),
    Fixed(&'v Frontier, Bound<P>),
}

impl<'v, P> From<Start<'v, P>> for Input<'v, P> {
    fn from(start: Start<'v, P>) -> Self {
        match start {
            Start::At(at) => Self::First(at),
            Start::Continue(f, p) => Self::Fixed(f, Bound::Included(p)),
        }
    }
}

impl<'v, P> Input<'v, P> {
    fn local<Q>(
        at: &'v At,
        cursor: Option<&'v PageCursor<Q>>,
        query: &Query,
        lower: impl FnOnce(&Q) -> Bound<P>,
    ) -> Result<Self, ReadError> {
        match cursor {
            None => Ok(Self::First(at)),
            Some(c) if &c.query == query => Ok(Self::Fixed(&c.version, lower(&c.position))),
            _ => Err(ReadError::PageCursorInvalid),
        }
    }

    pub(crate) fn resolve(
        self,
        cut: &ReadCut<'_>,
        branch: Option<BranchId>,
        first: impl FnOnce(&'v At) -> Result<Cow<'v, Frontier>, ReadError>,
    ) -> Result<(Cow<'v, Frontier>, Bound<P>), ReadError> {
        match self {
            Self::First(at) => Ok((first(at)?, Bound::Unbounded)),
            Self::Fixed(f, lower) => {
                version::check_frontier(cut, f, branch).map_err(|e| match e {
                    ReadError::UnknownBase => ReadError::FrontierUnknown,
                    other => other,
                })?;
                Ok((Cow::Borrowed(f), lower))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Units {
    Local,
    Wire,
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
pub struct HistoryFragment<P = HistoryPosition> {
    /// Operation and the starting offset of this fragment.
    pub position: P,
    /// Host-local receive time, repeated on each fragment, absent without a clock.
    pub received_ms_local: Option<u64>,
    /// Slices of the op. Wire pages also slice parents and auth_deps.
    pub op: Op,
    /// Whether this fragment completes the row.
    pub last: bool,
}

/// One matching anchor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnchorRow {
    /// Start of this row in ledger order, including its real height.
    pub position: (u64, OpId),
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

pub(crate) fn tree_node(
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

impl Engine {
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

    /// Whether every head is admitted, and visible on `branch` when one is
    /// given: the check a continuation makes before it judges its position.
    /// A position that cannot even be parsed still has to meet it first, and
    /// a head that fails it is `FrontierUnknown`, as in every continuation.
    pub fn require_heads(
        &self,
        branch: Option<BranchId>,
        heads: &Frontier,
    ) -> Result<(), ReadError> {
        with_cut(&self.reader, |cut| {
            version::check_frontier(&cut, heads, branch)
        })
        .map_err(|error| match error {
            ReadError::UnknownBase => ReadError::FrontierUnknown,
            other => other,
        })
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

impl Engine {
    /// Reads a document or tree snapshot with a private query-bound cursor.
    pub fn view_get(
        &mut self,
        branch: BranchId,
        at: &At,
        scope: Scope,
        cursor: Option<&PageCursor<SnapshotPosition>>,
        limit: NonZeroUsize,
    ) -> Result<Page<SnapshotPage, SnapshotPosition>, ReadError> {
        use crate::{WidePart, WidePosition};
        use Bound::{Excluded, Included};
        let query = Query::Snapshot(branch, scope);
        let input = Input::local(at, cursor, &query, |p| match (scope, *p) {
            (Scope::Tree, SnapshotPosition::Node(next)) => Excluded(WidePosition::Tree { next }),
            (Scope::Document(doc), SnapshotPosition::Scalar(offset)) => {
                Included(WidePosition::Doc { doc, offset })
            }
            _ => unreachable!("private cursor bound to scope"),
        })?;
        let mut result = self.snapshot(branch, input, scope.into(), limit)?;
        let (items, next) = match result.items.pop().expect("one part per single scope") {
            WidePart::Tree(nodes) => {
                let next = result
                    .next
                    .map(|_| SnapshotPosition::Node(nodes.last().expect("nonempty tree").id));
                (SnapshotPage::Tree(nodes), next)
            }
            WidePart::Doc { content, .. } => {
                let next = result.next.map(|p| match p {
                    WidePosition::Doc { offset, .. } => SnapshotPosition::Scalar(offset),
                    _ => unreachable!("document continuation"),
                });
                (SnapshotPage::Document(content), next)
            }
        };
        Ok(page(result.version.into_owned(), query, items, next))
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
}
