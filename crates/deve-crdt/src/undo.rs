//! Compared undo output shared by the text and tree replicas
//! (`docs/work/1b-undo.md` U9).
//!
//! Under rules v1 the undo horizon is always empty (D31), so a control op is
//! either effective for every primary op it reaches or for none. Rules v2
//! introduces per-op freezing and with it the per-pair relation of §2;
//! `effective_on` already has the shape that relation needs.

use deve_model::{ActorId, OpId};

/// One undone primary op, with the effective `Undo`s that cover it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct UndoneOp {
    /// The undone insert, delete or move.
    pub op: OpId,
    /// The effective `Undo` ops covering it, ascending.
    pub covered_by: Vec<OpId>,
}

/// One control op (`Undo` or `Revert`) and where it takes effect.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ControlState {
    /// The control op.
    pub id: OpId,
    /// Its author: the undoer or redoer, attributed separately from the
    /// authors of the ops it acts on.
    pub author: ActorId,
    /// `{ o ∈ reach(c) | c is effective for o }`, ascending. `reach` of an
    /// `Undo` is the set of primary ops it covers; of a `Revert`, the union
    /// over its targets. Empty when the op is cancelled.
    pub effective_on: Vec<OpId>,
}
