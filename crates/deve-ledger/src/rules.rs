//! Stage 7–10 rules shared under D55, together with P2a's pure checks at
//! stage 11 (`docs/work/2-p2a.md`). Backends supply facts by `OpId`.
//! Scheduling, past walks and replica effects belong to the caller.

use crate::reject::{Hold, Rejection, State};
use crate::state::Level;
use deve_crdt::ReplayError;
use deve_model::{
    ActorId, BranchId, Frontier, Grant, NodeKind, NodeRef, Op, OpId, Payload, SignerKey, Target,
    TreeMove,
};
use std::borrow::Borrow;

/// The header of a stored op (S1 §3). The author of a control op is
/// retained separately with its level.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpHeader {
    pub(crate) rules: u16,
    pub(crate) target: Target,
    pub(crate) branch: BranchId,
    pub(crate) kind: OpKind,
    pub(crate) creates: Option<NodeKind>,
}

/// The payload kind in a stored header.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpKind {
    Insert,
    Delete,
    Move,
    Undo,
    Revert,
    Anchor,
    Grant,
    Revocation,
}

/// Read-only facts from a consistent store view during one judgment.
/// Absence is a value; read failures use the backend's error type. Past
/// probes require stage 7 to have passed. A positive membership result
/// implies that the member has a stored header.
///
/// **When `Ok(None)` is allowed** (a backend must hold to this, or a
/// damaged row becomes a wrong, recorded verdict or a panic):
///
/// - `op_state`, `header`: `None` only for an `OpId` that is not stored.
///   A stored op whose row cannot be read is `Err`, never `None`.
/// - `grant`: `None` only when the stored op is not a `Grant` (stage 10
///   then reports `NotAGrant`). A grant whose frame cannot be read is
///   `Err`.
/// - `retained_control_level`: for an admitted `Undo` or `Revert`, `Some`
///   or `Err`, never `None`; the rules `expect` it.
/// - `created_in_replay`: `None` when the node was not created in the
///   judged op's replay past, or is reserved.
pub(crate) trait Probes {
    type Error;

    /// Run the three frontier checks as one operation on this backend.
    fn with_anchor_check<T>(&self, check: impl FnOnce() -> T) -> T {
        check()
    }

    fn op_state(&self, id: &OpId) -> Result<Option<State>, Self::Error>;
    fn header(&self, id: &OpId) -> Result<Option<OpHeader>, Self::Error>;
    /// An in-memory store can lend the grant; a frame decoder can own it.
    fn grant(&self, id: &OpId) -> Result<Option<impl Borrow<Grant>>, Self::Error>;
    fn in_ledger_past(&self, op: &OpId, id: &OpId) -> Result<bool, Self::Error>;
    fn in_replay_past(&self, op: &OpId, id: &OpId) -> Result<bool, Self::Error>;
    fn revoked_in_ledger_past(&self, op: &OpId, grant: &OpId) -> Result<bool, Self::Error>;
    fn retained_control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>, Self::Error>;
    /// The caller has already checked that every frontier ID is admitted.
    fn is_antichain(&self, frontier: &Frontier) -> Result<bool, Self::Error>;
    /// The kind created by this ID in the judged op's replay past.
    fn created_in_replay(&self, op: &OpId, id: &OpId) -> Result<Option<NodeKind>, Self::Error>;
}

/// The outer result is the store read; the inner result is the rule's
/// verdict for this op.
pub(crate) type Decision<T, E, R = Rejection> = Result<Result<T, R>, E>;

/// Decisions shared by both backends, in B5 stage order. On success
/// the caller applies the op to its own replica.
pub(crate) fn before_apply<P: Probes>(
    probes: &P,
    id: &OpId,
    op: &Op,
    root: &SignerKey,
) -> Decision<Option<Level>, P::Error, State> {
    if let Some(state) = stage7(probes, op)? {
        return Ok(Err(state));
    }
    if let Err(reason) = check_rules_version(probes, op)? {
        return Ok(Err(State::Rejected(reason)));
    }
    let targets = match crate::views::check_structure(probes, id, op)? {
        Ok(targets) => targets,
        Err(reason) => return Ok(Err(State::Rejected(reason))),
    };
    let level = match crate::authz::authorize(probes, id, op, root, targets)? {
        Ok(level) => level,
        Err(reason) => return Ok(Err(State::Rejected(reason.into()))),
    };
    if let Payload::Move(m) = &op.payload
        && let Err(reason) = check_move_parent(probes, id, m)?
    {
        return Ok(Err(State::Rejected(reason)));
    }
    Ok(Ok(level))
}

/// Stage 7: rank a recorded rejection above a held dependency, and a
/// held dependency above a missing or parked one. Stages 2–4 do not
/// record rejections, so those dependencies count as missing (G10).
/// Returns `None` when every dependency is admitted.
pub(crate) fn stage7<P: Probes>(probes: &P, op: &Op) -> Result<Option<State>, P::Error> {
    let (mut held, mut missing) = (false, false);
    for d in op.parents.iter().chain(op.auth_deps.iter()) {
        match probes.op_state(d)? {
            Some(State::Rejected(_)) => {
                return Ok(Some(State::Rejected(Rejection::DependsOnRejected)));
            }
            Some(State::Held(_)) => held = true,
            Some(State::Admitted) => {}
            Some(State::Parked) | None => missing = true,
        }
    }
    Ok(if held {
        Some(State::Held(Hold::DependsOnHeld))
    } else if missing {
        Some(State::Parked)
    } else {
        None
    })
}

/// Stage 8: every direct dependency's rules version is at most the op's.
/// By induction this holds over the whole past. Stage 7 established that
/// every dependency is admitted.
pub(crate) fn check_rules_version<P: Probes>(probes: &P, op: &Op) -> Decision<(), P::Error> {
    for d in op.parents.iter().chain(op.auth_deps.iter()) {
        let header = probes
            .header(d)?
            .expect("stage 7: an admitted dependency has a header");
        if header.rules > op.rules {
            return Ok(Err(Rejection::RulesVersionRegression));
        }
    }
    Ok(Ok(()))
}

/// Stage 11's tree move pre-check. The kernel judges `UnknownNode` for
/// the child and then for the new parent. Report `NotADirectory` only
/// when the child is known and the new parent is known to be a document.
pub(crate) fn check_move_parent<P: Probes>(
    probes: &P,
    id: &OpId,
    m: &TreeMove,
) -> Decision<(), P::Error> {
    let child_known = match m.child {
        NodeRef::New(_) => true,
        NodeRef::Existing(n) => probes.created_in_replay(id, &OpId(n.0))?.is_some(),
    };
    let parent_is_doc = !m.new_parent.is_reserved()
        && probes.created_in_replay(id, &OpId(m.new_parent.0))? == Some(NodeKind::Doc);
    if child_known && parent_is_doc {
        return Ok(Err(Rejection::NotADirectory));
    }
    Ok(Ok(()))
}

/// The stage-11 rejection for a kernel validity error.
///
/// The ledger's earlier stages exclude every other error: stage 5 and the
/// replica invariants rule out `DuplicateEvent`, stage 7 `MissingParent`,
/// stage 3 `EmptyOperation`, `ReservedNode` and (by the 1 MiB body bound)
/// `InsertTooLong`, and `apply` never reports `Cycle`. Stage 9 already
/// checked a `Revert`'s targets, so the kernel's `InvalidRevert` would mean
/// the two disagree. Capacity errors are handled by the backend.
pub(crate) fn kernel_rejection(e: ReplayError) -> Rejection {
    match e {
        ReplayError::OutOfRange { .. } => Rejection::OutOfRange,
        ReplayError::EmptyUndo(_) => Rejection::EmptyUndo,
        ReplayError::UnknownNode { .. } => Rejection::UnknownNode,
        ReplayError::InvalidRevert(_) => {
            debug_assert!(false, "stage 9 and the kernel disagree on a Revert");
            Rejection::InvalidRevert
        }
        other => unreachable!("excluded by stages 3, 5 and 7: {other}"),
    }
}
