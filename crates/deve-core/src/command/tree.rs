//! Tree references are resolved by ID in B. Creation uses C's placement,
//! duplicate names and exact R heads (S2 §2.5).

use super::{Context, Decision, Plan, Recipe, auth::Selection, graph::Graph, refuse};
use crate::version::visible_header;
use deve_ledger::store::{
    CommandCut, Prepared, Result, StoreError, TreeView,
    codec::{Detail, Position, TreePositions},
};
use deve_model::{
    BranchId, Caps, Frontier, NodeId, NodeKind, NodeRef, Op, OpId, Payload, Target, TreeMove,
    code::Code, request::CommandBase,
};

pub(super) fn tree(cut: &CommandCut<'_>, heads: &Frontier, branch: BranchId) -> Result<TreeView> {
    cut.tree_view(heads, branch)?
        .ok_or(StoreError::StoreCorrupt("missing command tree"))
}

pub(super) fn position(tree: &TreeView, id: NodeId) -> Option<Position> {
    tree.node(id).map(|entry| Position {
        parent: entry.parent,
        name: entry.name.clone(),
    })
}

pub(super) fn broken_path(tree: &TreeView, mut node: NodeId) -> Option<NodeId> {
    while node != NodeId::ROOT {
        let Some(entry) = tree.node(node) else {
            return Some(node);
        };
        if entry.parent == NodeId::TRASH {
            return Some(node);
        }
        node = entry.parent;
    }
    None
}

/// The maxima of an admitted base. A caller may list any number of their
/// ancestors, and every query against a version costs one probe per member.
pub(super) fn maxima(cut: &CommandCut<'_>, base: &Frontier) -> Result<Frontier> {
    cut.maximal_l(base)?
        .ok_or(StoreError::StoreCorrupt("missing base member"))
}

pub(super) fn in_base(
    cut: &CommandCut<'_>,
    base: &Frontier,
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
    for &head in base.iter() {
        if cut.covers_l(head, id)? == Some(true) {
            return Ok(header.creates);
        }
    }
    Ok(None)
}

impl<'a> Context<'a, '_, '_> {
    pub(super) fn create(
        self,
        base: &CommandBase,
        parent: NodeId,
        name: &str,
        kind: NodeKind,
    ) -> Result<Decision<'a>> {
        let branch = base.branch;
        for &id in base.base.iter() {
            if !self
                .cut
                .header(id)?
                .is_some_and(|h| visible_header(&h, branch))
            {
                return Ok(refuse(Code::UnknownBase, Detail::None));
            }
        }
        let parents = self.cut.heads(Target::Tree, branch)?;
        let cold;
        let current = match self.views.current_tree(branch, &parents) {
            Some(view) => view,
            None => {
                cold = tree(self.cut, &parents, branch)?;
                &cold
            }
        };
        // Only a refusal needs positions in B. An undone creating move
        // remains in the closure even if its node has no position.
        let reject = |code, mut nodes: Vec<NodeId>| {
            let stale;
            let known = maxima(self.cut, &base.base)?;
            let before = if known == parents {
                current
            } else {
                stale = tree(self.cut, &known, branch)?;
                &stale
            };
            nodes.sort_unstable();
            nodes.dedup();
            let rows = nodes
                .into_iter()
                .map(|node| TreePositions {
                    node,
                    base: position(before, node),
                    current: position(current, node),
                })
                .collect();
            Ok(refuse(code, Detail::TreePositions(rows)))
        };
        let Some(parent_kind) = in_base(self.cut, &base.base, branch, parent)? else {
            return reject(Code::NodeNotInBase, vec![parent]);
        };
        if let Some(broken) = broken_path(current, parent) {
            return reject(Code::NodeNotPlacedParent, vec![parent, broken]);
        }
        if parent_kind != NodeKind::Dir {
            return reject(Code::NotADirectoryTargetParent, vec![parent]);
        }
        let holders: Vec<_> = current
            .iter()
            .filter_map(|(id, entry)| (entry.parent == parent && entry.name == name).then_some(id))
            .collect();
        if !holders.is_empty() {
            return reject(Code::NameExists, holders);
        }

        let grant = match self.select(branch, Caps::TREE)? {
            Selection::Grant(id) => id,
            Selection::ClockUnavailable => return Ok(Prepared::Unrecorded(Code::ClockUnavailable)),
            Selection::Refused(code, reason, candidates) => {
                return Ok(refuse(code, Detail::SigningRefused { reason, candidates }));
            }
        };
        let mut graph = Graph::default();
        let auth_deps = graph.auth_deps(self.cut, &parents, &[grant].into())?;
        let op = Op {
            rules: deve_ledger::RULES_V1,
            repo: self.call.repo,
            target: Target::Tree,
            branch,
            signer: self.call.session.key,
            author: self.call.author,
            grant: Some(grant),
            intent: base.intent,
            parents,
            auth_deps,
            payload: Payload::Move(TreeMove {
                child: NodeRef::New(kind),
                new_parent: parent,
                name: name.to_owned(),
            }),
        };
        let detail = match graph.build(self.cut, &op, false)? {
            Ok(id) => Detail::Created(NodeId(id.0)),
            Err(too_wide) => return Ok(refuse(Code::BaseNotRepresentable, too_wide)),
        };
        Ok(Prepared::Plan {
            plan: Plan {
                signer: self.call.signer,
                recipe: Recipe::Create(Box::new(op)),
            },
            detail: detail.into(),
        })
    }
}
