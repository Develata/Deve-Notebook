//! Tree and document snapshots at one branch version.

use crate::cache::ViewVersion;
use crate::read::{tree_page, with_cut};
use crate::{At, DocumentPage, Engine, Node, ReadError, version};
use deve_ledger::store::ReadCut;
use deve_model::{BranchId, Frontier, NodeId, OpId};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;

/// A tree followed by documents in strictly increasing raw ID order.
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
    /// Resume after a placed tree node.
    Tree {
        /// Last emitted ID.
        after: NodeId,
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
// IDs that could fit, plus one for next and one for a possible start at EOF.
fn repository_docs(
    cut: &ReadCut<'_>,
    branch: BranchId,
    version: &Frontier,
    start: Option<NodeId>,
    left: usize,
) -> Result<BTreeSet<NodeId>, ReadError> {
    let keep = left.saturating_add(2);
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

impl Engine {
    /// Resolves one branch version for the tree and all selected documents.
    pub fn scope_version(
        &self,
        branch: BranchId,
        at: &At,
        scope: WideScope<'_>,
    ) -> Result<Frontier, ReadError> {
        with_cut(&self.reader, |cut| match scope {
            WideScope::Docs(docs) => {
                version::branch_version(&cut, at, branch, docs.iter().copied(), false)
            }
            WideScope::Repository => version::branch_version(&cut, at, branch, None, true),
        })
    }

    /// Reads a snapshot or checkout at an explicit version. Each node, text
    /// scalar or empty part costs one unit. A checkout can omit the runs.
    /// Positions must name a placed tree node or a selected document at
    /// this version. An offset equal to a nonempty document's length skips
    /// directly to the next document, if any.
    pub fn view_wide_page<'v>(
        &mut self,
        branch: BranchId,
        version: &'v Frontier,
        scope: WideScope<'_>,
        position: Option<WidePosition>,
        limit: NonZeroUsize,
    ) -> Result<WidePage<'v>, ReadError> {
        with_cut(&self.reader, |cut| {
            version::check_frontier(&cut, version, Some(branch))?;
            let cut = cut.for_frontier_l(version);
            let view = ViewVersion::new(version);
            let mut page = WidePage {
                version,
                parts: Vec::new(),
                next: None,
            };
            let mut left = limit.get();
            let (after, start) = match position {
                None => (None, None),
                Some(WidePosition::Tree { after }) => (Some(after), None),
                Some(WidePosition::Doc { doc, offset }) => (None, Some((doc, offset))),
            };
            if start.is_none() {
                let (nodes, next) = self.views.tree(&cut, &view, branch, |tree| {
                    tree_page(&cut, tree, after, limit)
                })??;
                if after.is_none() || !nodes.is_empty() {
                    left -= nodes.len().max(1);
                    page.parts.push(WidePart::Tree(nodes));
                }
                if let Some(after) = next {
                    page.next = Some(WidePosition::Tree { after });
                    return Ok(page);
                }
            }

            let repository;
            let docs = match scope {
                WideScope::Docs(docs) => docs,
                WideScope::Repository => {
                    repository =
                        repository_docs(&cut, branch, version, start.map(|(doc, _)| doc), left)?;
                    &repository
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
                let (content, next) = self
                    .views
                    .document(&cut, &view, branch, doc, offset, left)?;
                // An accepted position at the end of nonempty text has no
                // trailing fragment. An empty document at zero has one.
                if offset == 0 || !content.text.is_empty() {
                    let scalars: usize = content.runs.iter().map(|r| r.len as usize).sum();
                    left -= scalars.max(1);
                    page.parts.push(WidePart::Doc { doc, content });
                }
                if let Some(offset) = next {
                    page.next = Some(WidePosition::Doc { doc, offset });
                    break;
                }
                offset = 0;
            }
            Ok(page)
        })
    }
}
