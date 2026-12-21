//! Children by (name, ID) and path candidates by ID.
use super::*;
use crate::cache::ViewVersion;
use deve_ledger::store::TreeView;
use std::collections::BinaryHeap;
use std::ops::{
    Bound::{Excluded, Included, Unbounded},
    RangeBounds,
};

/// Next bare name and placed node ID.
pub type TreePosition = (String, NodeId);
/// Zero-based ambiguous component and next candidate ID.
pub type ResolvePosition = (usize, NodeId);

/// A resolved node or a page of the first ambiguity, at the page's version.
#[derive(Debug, Eq, PartialEq)]
pub enum Resolution {
    /// The path resolved uniquely.
    Found(NodeId, NodeKind),
    /// Each candidate starts at `(component, candidate.0)`.
    AmbiguousPath {
        /// Directory containing all matches.
        parent: NodeId,
        /// First ambiguous component, starting at zero.
        component: usize,
        /// Bare name.
        name: String,
        /// Candidates by ID. The enclosing page holds the next position.
        candidates: Vec<(NodeId, NodeKind)>,
    },
}

/// The first check of a path read, before any version is named: every
/// component is a legal raw name. The error holds the first that is not.
pub fn check_components<'a>(
    components: impl IntoIterator<Item = &'a str>,
) -> Result<(), ReadError> {
    match components.into_iter().position(|name| {
        name.is_empty()
            || name.len() > deve_ledger::MAX_NAME_LEN
            || matches!(name, "." | "..")
            || name.contains(['/', '\0'])
    }) {
        Some(component) => Err(ReadError::InvalidPath { component }),
        None => Ok(()),
    }
}

impl Engine {
    /// Lists direct children in raw name and ID order.
    pub fn tree_list(
        &mut self,
        branch: BranchId,
        at: &At,
        parent: NodeId,
        cursor: Option<&PageCursor<TreePosition>>,
        limit: NonZeroUsize,
    ) -> Result<TreePage, ReadError> {
        let query = Query::Tree(branch, parent);
        let input = Input::local(at, cursor, &query, |p| Excluded(p.clone()))?;
        let result = self.children(branch, input, parent, limit)?;
        let next = result.next.map(|_| {
            let last = result.items.last().expect("nonempty page");
            (last.name.clone(), last.id)
        });
        Ok(page(result.version.into_owned(), query, result.items, next))
    }

    /// Lists direct children starting at an exact (name, ID) key.
    pub fn tree_list_page<'v>(
        &mut self,
        branch: BranchId,
        start: Start<'v, TreePosition>,
        parent: NodeId,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<Node>, TreePosition>, ReadError> {
        self.children(branch, start.into(), parent, limit)
    }

    fn children<'v>(
        &mut self,
        branch: BranchId,
        input: Input<'v, TreePosition>,
        parent: NodeId,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<Node>, TreePosition>, ReadError> {
        with_cut(&self.reader, |cut| {
            let (version, lower) = input.resolve(&cut, Some(branch), |at| {
                version::branch_version(&cut, at, branch, None, false).map(Cow::Owned)
            })?;
            let cut = cut.for_frontier_l(&version);
            let view = ViewVersion::new(&version);
            let (items, next) = self.views.tree(&cut, &view, branch, |tree| {
                let lower = lower.as_ref().map(|(name, id)| (name.as_str(), *id));
                if let Included((name, id)) = lower
                    && !tree
                        .node(id)
                        .is_some_and(|e| e.parent == parent && e.name == name)
                {
                    return Err(ReadError::PageCursorInvalid);
                }
                // Traversal is in ID order. Keep the smallest page and one lookahead.
                let mut keys = BinaryHeap::new();
                for (id, entry) in tree.iter() {
                    let key = (entry.name.as_str(), id);
                    if entry.parent == parent && (lower, Unbounded).contains(&key) {
                        if keys.len() <= limit.get() {
                            keys.push(key);
                        } else if key < *keys.peek().unwrap() {
                            *keys.peek_mut().unwrap() = key;
                        }
                    }
                }
                let next = (keys.len() > limit.get()).then(|| {
                    let (name, id) = keys.pop().unwrap();
                    (name.to_owned(), id)
                });
                let nodes = keys
                    .into_sorted_vec()
                    .into_iter()
                    .map(|(name, id)| tree_node(&cut, id, parent, name))
                    .collect::<deve_ledger::store::Result<Vec<_>>>()?;
                Ok((nodes, next))
            })??;
            drop(cut);
            Ok(WirePage {
                version,
                items,
                next,
            })
        })
    }

    /// Resolves a path, returning every candidate on ambiguity.
    pub fn tree_resolve(
        &mut self,
        branch: BranchId,
        at: &At,
        root: NodeId,
        components: &[&str],
    ) -> Result<(Frontier, NodeId, NodeKind), ReadError> {
        let result =
            self.tree_resolve_page(branch, Start::At(at), root, components, NonZeroUsize::MAX)?;
        let version = result.version.into_owned();
        match result.items {
            Resolution::Found(id, kind) => Ok((version, id, kind)),
            Resolution::AmbiguousPath {
                parent,
                component,
                name,
                candidates,
            } => Err(ReadError::AmbiguousPath(Box::new(AmbiguousPath {
                branch,
                version,
                parent,
                component,
                name,
                candidates,
            }))),
        }
    }

    /// Resolves a path or pages its first ambiguity. Only ambiguity can resume.
    pub fn tree_resolve_page<'v>(
        &mut self,
        branch: BranchId,
        start: Start<'v, ResolvePosition>,
        root: NodeId,
        components: &[&str],
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Resolution, ResolvePosition>, ReadError> {
        if !root.is_reserved() {
            return Err(ReadError::InvalidPath { component: 0 });
        }
        check_components(components.iter().copied())?;
        with_cut(&self.reader, |cut| {
            let (version, lower) = Input::from(start).resolve(&cut, Some(branch), |at| {
                version::branch_version(&cut, at, branch, None, false).map(Cow::Owned)
            })?;
            let cut = cut.for_frontier_l(&version);
            let view = ViewVersion::new(&version);
            let outcome = self.views.tree(&cut, &view, branch, |tree| {
                resolve(&cut, tree, root, components, lower, limit)
            })??;
            drop(cut);
            match outcome {
                Path::Page(items, next) => Ok(WirePage {
                    version,
                    items,
                    next,
                }),
                _ if lower != Unbounded => Err(ReadError::PageCursorInvalid),
                Path::Missing(parent, component) => Err(ReadError::PathNotFound {
                    version: version.into_owned(),
                    parent,
                    component,
                }),
                Path::Document(parent, component) => Err(ReadError::PathNotADirectory {
                    version: version.into_owned(),
                    parent,
                    component,
                }),
            }
        })
    }
}

enum Path {
    Page(Resolution, Option<ResolvePosition>),
    Missing(NodeId, usize),
    Document(NodeId, usize),
}

fn resolve(
    cut: &ReadCut<'_>,
    tree: &TreeView,
    root: NodeId,
    components: &[&str],
    lower: Bound<ResolvePosition>,
    limit: NonZeroUsize,
) -> Result<Path, ReadError> {
    let (mut parent, mut node_kind) = (root, NodeKind::Dir);
    for (component, &name) in components.iter().enumerate() {
        if node_kind != NodeKind::Dir {
            return Ok(Path::Document(parent, component));
        }
        let mut matches = tree
            .iter()
            .filter(|(_, entry)| entry.parent == parent && entry.name == name)
            .map(|(id, _)| id)
            .peekable();
        let Some(first) = matches.next() else {
            return Ok(Path::Missing(parent, component));
        };
        if matches.peek().is_none() {
            (parent, node_kind) = (first, kind(cut, first)?);
            continue;
        }
        let mut ids = std::iter::once(first).chain(matches).peekable();
        if let Included((index, id)) = lower {
            while ids.next_if(|candidate| *candidate < id).is_some() {}
            if index != component || ids.peek() != Some(&id) {
                return Err(ReadError::PageCursorInvalid);
            }
        }
        let candidates = ids
            .by_ref()
            .take(limit.get())
            .map(|id| Ok((id, kind(cut, id)?)))
            .collect::<deve_ledger::store::Result<_>>()?;
        let next = ids.next().map(|id| (component, id));
        return Ok(Path::Page(
            Resolution::AmbiguousPath {
                parent,
                component,
                name: name.into(),
                candidates,
            },
            next,
        ));
    }
    if lower != Unbounded {
        return Err(ReadError::PageCursorInvalid);
    }
    Ok(Path::Page(Resolution::Found(parent, node_kind), None))
}
