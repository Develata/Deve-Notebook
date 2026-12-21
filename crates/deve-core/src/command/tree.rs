//! Tree references resolve by ID in B. The field checks run in S2 §2.5
//! order against C, whose exact R heads parent the resulting Move.

use super::{Context, Decision, auth::Selection, base, graph::Graph, refuse};
use crate::version::visible_header;
use deve_ledger::store::{
    CommandCut, Prepared, Result, StoreError, TreeEntry, TreeView,
    codec::{Detail, Position, TreePositions},
};
use deve_model::{
    BranchId, Caps, Frontier, NodeId, NodeKind, NodeRef, OpId, Payload, Target, TreeMove,
    code::Code, request::CommandBase,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(crate) enum Action<'a> {
    Create(NodeId, &'a str, NodeKind),
    Rename(NodeId, &'a str),
    Move(NodeId, NodeId),
    Delete(NodeId),
    Restore(NodeId, NodeId),
}

enum Judgment {
    Apply(TreeMove),
    Achieved,
    Missing(NodeId),
    Reject(Code, Vec<NodeId>),
}
use Judgment::*;

pub(super) fn tree(cut: &CommandCut<'_>, heads: &Frontier, branch: BranchId) -> Result<TreeView> {
    cut.tree_view(heads, branch)?
        .ok_or(StoreError::StoreCorrupt("missing command tree"))
}

// A cold control preview consumes its private replica. Only its prior
// placements need to survive, not a second copy of the tree history.
pub(super) trait Placements {
    fn node(&self, id: NodeId) -> Option<&TreeEntry>;
    fn same_as(&self, tree: &TreeView) -> bool;
}
impl Placements for TreeView {
    fn same_as(&self, tree: &TreeView) -> bool {
        self.iter().eq(tree.iter())
    }
    fn node(&self, id: NodeId) -> Option<&TreeEntry> {
        self.node(id)
    }
}
impl Placements for std::collections::BTreeMap<NodeId, TreeEntry> {
    fn same_as(&self, tree: &TreeView) -> bool {
        self.iter().map(|(&id, e)| (id, e)).eq(tree.iter())
    }
    fn node(&self, id: NodeId) -> Option<&TreeEntry> {
        self.get(&id)
    }
}

fn position(tree: &dyn Placements, id: NodeId) -> Option<Position> {
    tree.node(id).map(|entry| Position {
        parent: entry.parent,
        name: entry.name.clone(),
    })
}

pub(super) fn broken_path(tree: &dyn Placements, node: NodeId) -> Option<NodeId> {
    path(tree, node, None)
}

// Memoize shared ancestors when judging several documents on one tree.
pub(super) fn path(
    tree: &dyn Placements,
    mut node: NodeId,
    cache: Option<&mut HashMap<NodeId, Option<NodeId>>>,
) -> Option<NodeId> {
    let mut trail = Vec::new();
    let broken = loop {
        if node == NodeId::ROOT {
            break None;
        }
        if let Some(&known) = cache.as_ref().and_then(|map| map.get(&node)) {
            break known;
        }
        let Some(entry) = tree.node(node) else {
            break Some(node);
        };
        if entry.parent == NodeId::TRASH {
            break Some(node);
        }
        if cache.is_some() {
            trail.push(node);
        }
        node = entry.parent;
    };
    if let Some(map) = cache {
        map.extend(trail.into_iter().map(|id| (id, broken)));
    }
    broken
}

pub(super) fn positions(
    before: &dyn Placements,
    current: &dyn Placements,
    mut nodes: Vec<NodeId>,
) -> Detail {
    nodes.sort_unstable();
    nodes.dedup();
    Detail::TreePositions(
        nodes
            .into_iter()
            .map(|node| TreePositions {
                node,
                base: position(before, node),
                current: position(current, node),
            })
            .collect(),
    )
}

pub(super) fn in_base(
    cut: &CommandCut<'_>,
    query: &mut deve_ledger::store::CommandFrontier<'_>,
    branch: BranchId,
    node: NodeId,
) -> Result<Option<NodeKind>> {
    if node.is_reserved() {
        return Ok(Some(NodeKind::Dir));
    }
    let id = OpId(node.0);
    let Some(header) = cut
        .header(id)?
        .filter(|h| h.creates.is_some() && visible_header(h, branch))
    else {
        return Ok(None);
    };
    Ok(if query.contains(id)? == Some(true) {
        header.creates
    } else {
        None
    })
}

// Under `TRASH`, itself or through an ancestor. A path that ends at a node
// without a position is broken too, but not in `TRASH`.
fn trashed(tree: &TreeView, node: NodeId) -> bool {
    broken_path(tree, node)
        .and_then(|broken| tree.node(broken))
        .is_some_and(|entry| entry.parent == NodeId::TRASH)
}

fn cycle(tree: &TreeView, node: NodeId, mut dst: NodeId) -> bool {
    while !dst.is_reserved() {
        if dst == node {
            return true;
        }
        let Some(entry) = tree.node(dst) else { break };
        dst = entry.parent;
    }
    false
}

// Index just the downward edges, once per tree. Iterative traversal also
// handles deep chains and subtrees whose own ancestors have no position.
fn descendants(tree: &TreeView, node: NodeId) -> Vec<NodeId> {
    let mut children: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for (id, entry) in tree.iter() {
        if !entry.parent.is_reserved() {
            children.entry(entry.parent).or_default().push(id);
        }
    }
    let mut found = children.remove(&node).unwrap_or_default();
    let mut i = 0;
    while i < found.len() {
        if let Some(mut more) = children.remove(&found[i]) {
            found.append(&mut more);
        }
        i += 1;
    }
    found
}

fn holders<'a>(
    entries: impl Iterator<Item = (NodeId, &'a TreeEntry)>,
    change: &TreeMove,
) -> Vec<NodeId> {
    entries
        .filter_map(|(id, entry)| {
            (change.child != NodeRef::Existing(id)
                && entry.parent == change.new_parent
                && entry.name == change.name)
                .then_some(id)
        })
        .collect()
}

fn destination(tree: &TreeView, change: TreeMove) -> Judgment {
    if let NodeRef::Existing(node) = change.child
        && cycle(tree, node, change.new_parent)
    {
        return Reject(Code::WouldCreateCycle, vec![node, change.new_parent]);
    }
    let mut conflicts = holders(tree.iter(), &change);
    if conflicts.is_empty() {
        return Apply(change);
    }
    if let NodeRef::Existing(node) = change.child {
        conflicts.push(node);
    }
    Reject(Code::NameExists, conflicts)
}

/// The base's tree, once something has asked for it.
enum Before {
    Unasked,
    Current,
    Stale(Box<TreeView>),
}

struct Trees<'a, 'txn> {
    cut: &'a CommandCut<'txn>,
    base: &'a CommandBase,
    parents: &'a Frontier,
    current: &'a TreeView,
    before: Before,
    query: deve_ledger::store::CommandFrontier<'a>,
}

impl Trees<'_, '_> {
    // Only field comparisons and refusal details need B's positions.
    fn before(&mut self) -> Result<&TreeView> {
        if matches!(self.before, Before::Unasked) {
            self.before = if base::covers(&mut self.query, self.parents)? {
                Before::Current
            } else {
                let known = base::maxima(self.cut, &self.base.base)?;
                Before::Stale(Box::new(tree(self.cut, &known, self.base.branch)?))
            };
        }
        Ok(match &self.before {
            Before::Stale(tree) => tree,
            _ => self.current,
        })
    }

    fn kind(&mut self, node: NodeId) -> Result<Option<NodeKind>> {
        in_base(self.cut, &mut self.query, self.base.branch, node)
    }

    fn check(&mut self, action: Action<'_>) -> Result<Judgment> {
        use Action::*;
        let current = self.current;
        let first = match action {
            Create(parent, ..) => parent,
            Rename(n, _) | Move(n, _) | Delete(n) | Restore(n, _) => n,
        };
        let Some(kind) = self.kind(first)? else {
            return Ok(Missing(first));
        };
        let (child, new_parent, name) = match action {
            Create(parent, name, new_kind) => {
                if let Some(broken) = broken_path(current, parent) {
                    return Ok(Reject(Code::NodeNotPlacedParent, vec![parent, broken]));
                }
                if kind != NodeKind::Dir {
                    return Ok(Reject(Code::NotADirectoryTargetParent, vec![parent]));
                }
                (NodeRef::New(new_kind), parent, name)
            }
            Delete(node) => return self.delete(node, kind),
            Rename(node, name) => {
                if let Some(broken) = broken_path(current, node) {
                    return Ok(Reject(Code::NodeNotPlacedNode, vec![node, broken]));
                }
                let entry = current
                    .node(node)
                    .ok_or(StoreError::StoreCorrupt("missing placed node"))?;
                if entry.name == name {
                    return Ok(Achieved);
                }
                if self
                    .before()?
                    .node(node)
                    .is_none_or(|old| old.name != entry.name)
                {
                    return Ok(Reject(Code::NodeChangedName, vec![node]));
                }
                (NodeRef::Existing(node), entry.parent, name)
            }
            Move(node, dst) | Restore(node, dst) => {
                let Some(dst_kind) = self.kind(dst)? else {
                    return Ok(Missing(dst));
                };
                let parent = current.node(node).map(|p| p.parent);
                if matches!(action, Restore(..)) {
                    if !trashed(self.before()?, node) {
                        return Ok(Reject(Code::NotTrashedInBase, vec![node]));
                    }
                    if !trashed(current, node) {
                        return Ok(if parent != Some(dst) {
                            Reject(Code::NodeChangedParent, vec![node])
                        } else if let Some(broken) = broken_path(current, dst) {
                            // In `dst`, and as hidden as `dst` is.
                            Reject(Code::NodeNotPlacedDst, vec![dst, broken])
                        } else {
                            Achieved
                        });
                    }
                } else if let Some(broken) = broken_path(current, node) {
                    return Ok(Reject(Code::NodeNotPlacedNode, vec![node, broken]));
                }
                if let Some(broken) = broken_path(current, dst) {
                    return Ok(Reject(Code::NodeNotPlacedDst, vec![dst, broken]));
                }
                if dst_kind != NodeKind::Dir {
                    return Ok(Reject(Code::NotADirectoryTargetDst, vec![dst]));
                }
                if matches!(action, Move(..)) {
                    if parent == Some(dst) {
                        return Ok(Achieved);
                    }
                    if self.before()?.node(node).map(|p| p.parent) != parent {
                        return Ok(Reject(Code::NodeChangedParent, vec![node]));
                    }
                }
                (
                    NodeRef::Existing(node),
                    dst,
                    current
                        .node(node)
                        .ok_or(StoreError::StoreCorrupt("missing placed or trashed node"))?
                        .name
                        .as_str(),
                )
            }
        };
        Ok(destination(
            current,
            TreeMove {
                child,
                new_parent,
                name: name.into(),
            },
        ))
    }

    fn delete(&mut self, node: NodeId, kind: NodeKind) -> Result<Judgment> {
        let current = self.current;
        if trashed(current, node) {
            return Ok(Achieved);
        }
        let before = self.before()?;
        let old = before.node(node);
        let now = current.node(node);
        if old.map(|p| p.parent) != now.map(|p| p.parent) {
            return Ok(Reject(Code::NodeChangedParent, vec![node]));
        }
        if old.map(|p| &p.name) != now.map(|p| &p.name) {
            return Ok(Reject(Code::NodeChangedName, vec![node]));
        }
        if kind == NodeKind::Dir
            && let Before::Stale(before) = &self.before
        {
            let prior: HashSet<_> = descendants(before, node).into_iter().collect();
            let mut gained = descendants(current, node);
            gained.retain(|id| !prior.contains(id));
            if !gained.is_empty() {
                gained.push(node);
                return Ok(Reject(Code::DescendantsChanged, gained));
            }
        }
        // Without a position in either tree there is no name to carry.
        let Some(entry) = now else {
            return Ok(Reject(Code::NodeNotPlacedNode, vec![node]));
        };
        Ok(Apply(TreeMove {
            child: NodeRef::Existing(node),
            new_parent: NodeId::TRASH,
            name: entry.name.clone(),
        }))
    }
}

impl<'a> Context<'a, '_, '_> {
    pub(super) fn tree(self, base: &CommandBase, action: Action<'_>) -> Result<Decision<'a>> {
        let parents = self.cut.heads(Target::Tree, base.branch)?;
        let cold;
        let current = if let Some(view) = self.views.current_tree(base.branch, &parents) {
            view
        } else {
            cold = tree(self.cut, &parents, base.branch)?;
            &cold
        };
        let mut trees = Trees {
            cut: self.cut,
            base,
            parents: &parents,
            current,
            before: Before::Unasked,
            query: self.cut.frontier_l(&base.base),
        };
        let change = match trees.check(action)? {
            // A missing ID cannot have a position in B. Its detail therefore
            // needs only C, even when the base is stale.
            Missing(node) => {
                return Ok(refuse(
                    Code::NodeNotInBase,
                    Detail::TreePositions(vec![TreePositions {
                        node,
                        base: None,
                        current: position(current, node),
                    }]),
                ));
            }
            Reject(code, nodes) => {
                return Ok(refuse(code, positions(trees.before()?, current, nodes)));
            }
            Achieved => None,
            Apply(change) => Some(change),
        };
        drop(trees);
        let grant = match self.signing(base.branch, Caps::TREE)? {
            Selection::Continue(id) => id,
            Selection::Break(answer) => return Ok(answer),
        };
        let Some(change) = change else {
            return Ok(Prepared::AlreadyAchieved);
        };
        let auth_deps = Graph::default().auth_deps(self.cut, &parents, &[grant].into())?;
        self.single(self.op(
            base,
            Target::Tree,
            grant,
            parents,
            auth_deps,
            Payload::Move(change),
        ))
    }
}

#[test]
fn holders_exclude_the_moving_node() {
    // Public commands short-circuit an unchanged destination as achieved.
    // Exercise the exclusion independently, including a concurrent duplicate.
    let node = NodeId([1; 32]);
    let other = NodeId([2; 32]);
    let entry = TreeEntry {
        parent: NodeId::ROOT,
        name: "x".into(),
    };
    let change = TreeMove {
        child: NodeRef::Existing(node),
        new_parent: entry.parent,
        name: entry.name.clone(),
    };
    assert_eq!(
        holders([(node, &entry), (other, &entry)].into_iter(), &change),
        [other]
    );
}
