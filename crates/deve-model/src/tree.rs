//! File-tree events: the Kleppmann et al. (2021) move operation.

use crate::{ActorId, Frontier, NodeId, OpId};

/// One move of one node, as the ledger stores it.
///
/// The move-op algorithm needs a total order consistent with causality. In
/// Phase 1a it is derived from the op graph rather than stored: see
/// `docs/work/1a-semantics.md` (an open format question for Phase 1b).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TreeEvent {
    /// The op's ID.
    pub id: OpId,
    /// The actor the move is attributed to.
    pub author: ActorId,
    /// The version the move was made against.
    pub parents: Frontier,
    /// The move itself.
    pub op: TreeMove,
}

/// Move `child` under `new_parent` with name `name`. Moving a node that is
/// not yet in the tree creates it; moving it under [`NodeId::TRASH`]
/// deletes it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TreeMove {
    /// The node being moved or created. Never a reserved node.
    pub child: NodeId,
    /// Its new parent.
    pub new_parent: NodeId,
    /// Its name under the new parent (the move-op metadata).
    pub name: String,
}
