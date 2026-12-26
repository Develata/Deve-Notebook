//! Tree and document snapshots at one branch version.

use crate::cache::ViewVersion;
use crate::read::{Input, tree_node, with_cut};
use crate::{At, DocumentPage, Engine, Node, ReadError, version};
use crate::{Scope, Start, WirePage};
use deve_ledger::store::ReadCut;
use deve_model::{BranchId, Frontier, NodeId, OpId};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::ops::{
    Bound,
    Bound::{Excluded, Included, Unbounded},
};

/// Documents in strictly increasing raw ID order. The repository's tree comes
/// before them; a chosen set has no tree part, and the tree's version all the
/// same.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WideScope<'a> {
    /// Explicit document IDs, including any absent at the selected version.
    Docs(&'a BTreeSet<NodeId>),
    /// All document creations visible on this branch at the selected version.
    Repository,
}

/// Continuation within a wide snapshot, independent of how its version is named.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidePosition {
    /// Resume at a placed tree node.
    Tree {
        /// First unsent ID.
        next: NodeId,
    },
    /// Resume in one of the scope's documents.
    Doc {
        /// Document ID.
        doc: NodeId,
        /// Next Unicode scalar, starting at zero.
        offset: usize,
    },
}

/// One tree or document slice in a wide snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WidePart {
    /// Placed nodes in ID order.
    Tree(Vec<Node>),
    /// A document's text and corresponding scalar identities.
    Doc {
        /// Requested ID, even if the document is absent.
        doc: NodeId,
        /// Content at the page's version.
        content: DocumentPage,
    },
}

/// A snapshot page borrowing the same version for every part.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidePage<'v> {
    /// Explicit version supplied by the caller.
    pub version: &'v Frontier,
    /// Tree first, then documents by ID.
    pub parts: Vec<WidePart>,
    /// Where to resume at this version, if more remains.
    pub next: Option<WidePosition>,
}

// Creation order is unrelated to ID order. Keep only the smallest remaining
// IDs that could fit, plus one for the next page.
fn repository_docs(
    cut: &ReadCut<'_>,
    branch: BranchId,
    version: &Frontier,
    start: Option<NodeId>,
    left: usize,
) -> Result<BTreeSet<NodeId>, ReadError> {
    let keep = left.saturating_add(1);
    let mut docs = BTreeSet::new();
    version::visit_documents(cut, branch, |doc| {
        if start.is_some_and(|first| doc < first)
            || (docs.len() == keep && docs.last().is_some_and(|&last| doc > last))
        {
            return Ok(());
        }
        if version::contains(cut, version, OpId(doc.0))? {
            docs.insert(doc);
            if docs.len() > keep {
                docs.pop_last();
            }
        }
        Ok(())
    })?;
    Ok(docs)
}

impl WidePart {
    /// Start for a byte-budget cut. Pass the incoming position (None on the
    /// first page). Only the initial document can have a nonzero offset.
    /// An empty tree is first-page only. Each tree node also starts at its ID.
    pub fn position(&self, incoming: Option<WidePosition>) -> Option<WidePosition> {
        match self {
            Self::Tree(nodes) => nodes.first().map(|n| WidePosition::Tree { next: n.id }),
            Self::Doc { doc, .. } => Some(WidePosition::Doc {
                doc: *doc,
                offset: match incoming {
                    Some(WidePosition::Doc { doc: first, offset }) if *doc == first => offset,
                    _ => 0,
                },
            }),
        }
    }
}

/// Both snapshot methods accept either Scope or WideScope.
#[derive(Clone, Copy, Debug)]
pub enum ViewScope<'a> {
    /// A single tree or document.
    Single(Scope),
    /// Selected documents, or the whole repository.
    Wide(WideScope<'a>),
}

impl From<Scope> for ViewScope<'_> {
    fn from(scope: Scope) -> Self {
        Self::Single(scope)
    }
}
impl<'a> From<WideScope<'a>> for ViewScope<'a> {
    fn from(scope: WideScope<'a>) -> Self {
        Self::Wide(scope)
    }
}

impl ViewScope<'_> {
    fn version(self, cut: &ReadCut<'_>, branch: BranchId, at: &At) -> Result<Frontier, ReadError> {
        match self {
            Self::Single(Scope::Tree) => version::branch_version(cut, at, branch, None, false),
            Self::Single(Scope::Document(doc)) => {
                version::branch_version(cut, at, branch, Some(doc), false)
            }
            Self::Wide(WideScope::Docs(docs)) => {
                version::branch_version(cut, at, branch, docs.iter().copied(), false)
            }
            Self::Wide(WideScope::Repository) => {
                version::branch_version(cut, at, branch, None, true)
            }
        }
    }
}

impl Engine {
    /// Resolves one branch version for the tree and all selected documents.
    pub fn scope_version(
        &self,
        branch: BranchId,
        at: &At,
        scope: WideScope<'_>,
    ) -> Result<Frontier, ReadError> {
        with_cut(&self.reader, |cut| {
            ViewScope::Wide(scope).version(&cut, branch, at)
        })
    }

    /// Reads one or multiple targets. Each node, scalar or empty part costs one unit.
    pub fn view_get_page<'v, 's>(
        &mut self,
        branch: BranchId,
        start: Start<'v, WidePosition>,
        scope: impl Into<ViewScope<'s>>,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<WidePart>, WidePosition>, ReadError> {
        self.snapshot(branch, start.into(), scope.into(), limit)
    }

    /// Reads the same parts as view_get_page. Exports omit the runs on the wire.
    pub fn view_checkout_page<'v, 's>(
        &mut self,
        branch: BranchId,
        start: Start<'v, WidePosition>,
        scope: impl Into<ViewScope<'s>>,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<WidePart>, WidePosition>, ReadError> {
        self.view_get_page(branch, start, scope, limit)
    }

    pub(crate) fn snapshot<'v>(
        &mut self,
        branch: BranchId,
        input: Input<'v, WidePosition>,
        scope: ViewScope<'_>,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<WidePart>, WidePosition>, ReadError> {
        with_cut(&self.reader, |cut| {
            let (version, lower) = input.resolve(&cut, Some(branch), |at| {
                scope.version(&cut, branch, at).map(std::borrow::Cow::Owned)
            })?;
            let page = parts(&mut self.views, &cut, branch, &version, scope, lower, limit)?;
            Ok(WirePage {
                items: page.parts,
                next: page.next,
                version,
            })
        })
    }

    /// Reads at an explicit version, which is taken as it is: no history is
    /// walked to derive it again. A position names the next node or scalar.
    /// Use view_get_page for token continuations with FrontierUnknown semantics.
    pub fn view_wide_page<'v, 's>(
        &mut self,
        branch: BranchId,
        version: &'v Frontier,
        scope: impl Into<ViewScope<'s>>,
        position: Option<WidePosition>,
        limit: NonZeroUsize,
    ) -> Result<WidePage<'v>, ReadError> {
        with_cut(&self.reader, |cut| {
            version::check_frontier(&cut, version, Some(branch))?;
            parts(
                &mut self.views,
                &cut,
                branch,
                version,
                scope.into(),
                position.map_or(Unbounded, Included),
                limit,
            )
        })
    }
}

#[cfg(feature = "testkit")]
thread_local! {
    static ENTRIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Testkit: the tree entries the pages on this thread have read, and no more.
#[cfg(feature = "testkit")]
pub(crate) fn take_entries() -> u64 {
    ENTRIES.replace(0)
}

fn parts<'v>(
    views: &mut crate::cache::Views,
    cut: &ReadCut<'_>,
    branch: BranchId,
    version: &'v Frontier,
    scope: ViewScope<'_>,
    lower: Bound<WidePosition>,
    limit: NonZeroUsize,
) -> Result<WidePage<'v>, ReadError> {
    let cut = cut.for_frontier_l(version);
    let view = ViewVersion::new(version);
    let mut page = WidePage {
        version,
        parts: Vec::new(),
        next: None,
    };
    let mut left = limit.get();
    let (tree_start, start) = match lower {
        Unbounded => (Unbounded, None),
        Included(WidePosition::Tree { next }) => (Included(next), None),
        Excluded(WidePosition::Tree { next }) => (Excluded(next), None),
        Included(WidePosition::Doc { doc, offset }) => (Unbounded, Some((doc, offset))),
        _ => return Err(ReadError::PageCursorInvalid),
    };
    if matches!(
        scope,
        ViewScope::Single(Scope::Document(_)) | ViewScope::Wide(WideScope::Docs(_))
    ) {
        if tree_start != Unbounded {
            return Err(ReadError::PageCursorInvalid);
        }
    } else if start.is_none() {
        let (nodes, next) = views.tree(&cut, &view, branch, |tree| {
            if let Included(id) | Excluded(id) = tree_start
                && tree.node(id).is_none()
            {
                return Err(ReadError::PageCursorInvalid);
            }
            let entries = tree.from(tree_start);
            #[cfg(feature = "testkit")]
            let entries = entries.inspect(|_| ENTRIES.set(ENTRIES.get() + 1));
            let mut entries = entries;
            let nodes = entries
                .by_ref()
                .take(left)
                .map(|(id, entry)| tree_node(&cut, id, entry.parent, &entry.name))
                .collect::<deve_ledger::store::Result<Vec<_>>>()?;
            Ok((
                nodes,
                entries.next().map(|(next, _)| WidePosition::Tree { next }),
            ))
        })??;
        left -= nodes.len().max(1);
        page.parts.push(WidePart::Tree(nodes));
        if next.is_some() {
            page.next = next;
            return Ok(page);
        }
    }

    let selected;
    let docs = match scope {
        ViewScope::Single(Scope::Tree) => {
            if start.is_some() {
                return Err(ReadError::PageCursorInvalid);
            }
            return Ok(page);
        }
        ViewScope::Single(Scope::Document(doc)) => {
            selected = BTreeSet::from([doc]);
            &selected
        }
        ViewScope::Wide(WideScope::Docs(docs)) => docs,
        ViewScope::Wide(WideScope::Repository) => {
            selected = repository_docs(&cut, branch, version, start.map(|(doc, _)| doc), left)?;
            &selected
        }
    };
    let (docs, mut offset) = match start {
        Some((doc, offset)) => {
            if !docs.contains(&doc) {
                return Err(ReadError::PageCursorInvalid);
            }
            (docs.range(doc..), offset)
        }
        None => (docs.range(..), 0),
    };
    for &doc in docs {
        if left == 0 {
            page.next = Some(WidePosition::Doc { doc, offset: 0 });
            break;
        }
        let (content, next) = views.document(&cut, &view, branch, doc, offset, left)?;
        if offset != 0 && content.text.is_empty() {
            return Err(ReadError::PageCursorInvalid);
        }
        let scalars: usize = content.runs.iter().map(|r| r.len as usize).sum();
        left -= scalars.max(1);
        page.parts.push(WidePart::Doc { doc, content });
        if let Some(offset) = next {
            page.next = Some(WidePosition::Doc { doc, offset });
            break;
        }
        offset = 0;
    }
    Ok(page)
}
