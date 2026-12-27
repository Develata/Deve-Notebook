//! A scan can create directories before naming their children. The
//! reference is local to this build pass and never goes in an op.
use super::{
    CommandCut, Frontier, NodeId, NodeRef, Payload, Plan, Recipe, Result, Signing, StoreError,
    Target, graph::Graph,
};
use deve_model::{TreeMove, code::Code};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Parent {
    Existing(NodeId),
    Created(usize),
}

impl Parent {
    pub(crate) fn resolve(self, nodes: &[NodeId]) -> Result<NodeId> {
        match self {
            Self::Existing(id) => Ok(id),
            Self::Created(step) => nodes
                .get(step)
                .copied()
                .ok_or(StoreError::FolderRefused("missing directory creation")),
        }
    }
}

pub(crate) struct Movement {
    pub child: NodeRef,
    pub parent: Parent,
    pub name: String,
}

/// The same graph and body-size checks as a tree command. No path
/// lookup or name-availability judgment: the ledger can have two
/// different children whose names coincide.
pub(crate) fn moves<'a>(
    cut: &CommandCut<'_>,
    by: Signing<'a>,
    mut parents: Frontier,
    changes: Vec<Movement>,
) -> Result<std::result::Result<(Plan<'a>, Vec<NodeId>), Code>> {
    let mut graph = Graph::default();
    let mut ops = Vec::with_capacity(changes.len());
    let mut nodes = Vec::with_capacity(changes.len());
    let mut auth = graph.auth_deps(cut, &parents, &[by.grant].into())?;
    for change in changes {
        let child = change.child;
        let op = by.op(
            Target::Tree,
            parents,
            auth,
            Payload::Move(TreeMove {
                child,
                new_parent: change.parent.resolve(&nodes)?,
                name: change.name,
            }),
        );
        let Ok(id) = graph.build_bounded(cut, &op, true, deve_ledger::MAX_BODY_LEN)? else {
            return Ok(Err(Code::BaseNotRepresentable));
        };
        nodes.push(match child {
            NodeRef::Existing(id) => id,
            NodeRef::New(_) => NodeId(id.0),
        });
        parents = [id].into();
        auth = Frontier::root();
        ops.push(op);
    }
    Ok(Ok((
        Plan {
            signer: by.signer,
            recipe: Recipe::Ops(ops.into_boxed_slice()),
        },
        nodes,
    )))
}
