//! File-tree events: the Kleppmann et al. (2021) move operation.

use crate::{ActorId, Frontier, IntentId, IntentKey, NodeId, OpId};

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
    /// The user action this op belongs to, scoped by `author`.
    pub intent: IntentId,
    /// The version the op was made against (tree DAG parents).
    pub parents: Frontier,
    /// The op itself.
    pub op: TreeOp,
}

/// A tree op (`docs/work/1b-undo.md` §4, §10).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TreeOp {
    /// Move or create a node.
    Move(TreeMove),
    /// Undo every move of `target` in this op's parents closure.
    Undo {
        /// The intent to undo.
        target: IntentKey,
    },
    /// Cancel the listed tree control ops. Non-empty, sorted, without
    /// duplicates.
    Revert {
        /// The control ops to cancel.
        targets: Vec<OpId>,
    },
}

/// The node a move acts on. A creating move cannot name its own ID, which
/// is the hash of its encoding (F7 as amended by D30), so it says `New`;
/// the node's ID is then the move's [`OpId`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeRef {
    /// The node this move creates, of the given kind; its ID is the move's
    /// `OpId`.
    New(NodeKind),
    /// An existing node, created by a move in this op's parents closure.
    Existing(NodeId),
}

/// What a node is, fixed when it is created (`docs/work/1b-b5.md` G3, D34).
/// The kernel ignores it; the ledger checks that text ops target a `Doc` and
/// that no move puts a node under a `Doc`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum NodeKind {
    /// A directory: it may have children and holds no text.
    Dir,
    /// A document: it holds text and has no children.
    Doc,
}

/// Move `child` under `new_parent` with name `name`. A move with
/// `child = NodeRef::New` creates a node whose ID is the move's `OpId`; an
/// `Existing` child and the new parent must be reserved or created by a
/// move in the op's past (V4, `docs/work/1b-undo.md` §5). Moving a node
/// under [`NodeId::TRASH`] deletes it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TreeMove {
    /// The node being moved or created. Never a reserved node.
    pub child: NodeRef,
    /// Its new parent.
    pub new_parent: NodeId,
    /// Its name under the new parent (the move-op metadata).
    pub name: String,
}
