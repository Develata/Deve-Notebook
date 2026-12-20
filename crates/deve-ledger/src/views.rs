//! Stage 9 of `docs/work/1b-b5.md` §A.7: structure and references, with the
//! branch views, document existence and anchors of §B.3.
//!
//! The rules read only the op and its own past through `OpId` probes.
//! Documents, revocations and anchors use the ledger past (both dependency
//! sets), and `Revert` targets use the replay past (own-DAG parents).
//! No rule needs a kernel replica, so a held document still runs them
//! (§A.7, "Holds within a DAG").

mod context;

pub(crate) use context::Context;

use crate::reject::{AnchorFault, Rejection};
use crate::rules::{Decision, OpKind, Probes};
use deve_model::{BranchId, Frontier, NodeKind, Op, OpId, Payload, Target};

/// `vis(p, b)` (§B.3): a text or tree op written on `MAIN` is visible on
/// every branch, and one written on a proposal branch only on that branch.
/// Rules v1 has no adoption (D33), so this depends on the op alone.
pub fn visible(op: &Op, branch: BranchId) -> bool {
    branch_visible(op.branch, branch)
}

pub(crate) fn branch_visible(written_on: BranchId, branch: BranchId) -> bool {
    written_on == BranchId::MAIN || written_on == branch
}

/// Whether a DAG has a branch view (§B.3).
pub(crate) fn has_view(target: Target) -> bool {
    matches!(target, Target::Doc(_) | Target::Tree)
}

/// Stage 9, in order: `WrongParentDag`, `BranchViolation`,
/// `UnknownDocument`, then the payload references (`InvalidRevert` for a
/// target's shape, `InvalidRevocation`, `InvalidAnchor`).
///
/// Returns the validated target IDs borrowed from a `Revert` for stage
/// 10 (undo spec V3), or an empty slice for other kinds.
pub(crate) fn check_structure<'op, P: Probes>(
    probes: &P,
    id: &OpId,
    op: &'op Op,
) -> Decision<&'op [OpId], P::Error> {
    // Rules 1–2: read each parent once, but prefer any wrong DAG to an
    // invisible parent.
    let mut branch_violation = false;
    for p in op.parents.iter() {
        let parent = probes
            .header(p)?
            .expect("stage 7: an admitted parent has a header");
        if parent.target != op.target {
            return Ok(Err(Rejection::WrongParentDag));
        }
        branch_violation |= has_view(op.target) && !branch_visible(parent.branch, op.branch);
    }
    if branch_violation {
        return Ok(Err(Rejection::BranchViolation));
    }

    // Rule 3: the document's creating move is in the ledger past, creates
    // a `Doc`, and is visible on the op's branch.
    if let Target::Doc(d) = op.target {
        let create = OpId(d.0);
        if !probes.in_ledger_past(id, &create)? {
            return Ok(Err(Rejection::UnknownDocument));
        }
        let header = probes
            .header(&create)?
            .expect("every member of the ledger past has a header");
        if header.creates != Some(NodeKind::Doc) || !branch_visible(header.branch, op.branch) {
            return Ok(Err(Rejection::UnknownDocument));
        }
    }

    match &op.payload {
        Payload::Revert { targets } => {
            return Ok(
                check_revert_targets(probes, id, op.target, targets)?.map(|()| targets.as_slice())
            );
        }
        Payload::Revocation(r) => {
            if !probes.in_ledger_past(id, &r.grant)? {
                return Ok(Err(Rejection::InvalidRevocation));
            }
            let header = probes
                .header(&r.grant)?
                .expect("every member of the ledger past has a header");
            if header.kind != OpKind::Grant {
                return Ok(Err(Rejection::InvalidRevocation));
            }
        }
        Payload::Anchor(a) => {
            if let Err(rejection) =
                probes.with_anchor_check(|| check_anchor(probes, id, op.branch, &a.frontier))?
            {
                return Ok(Err(rejection));
            }
        }
        _ => {}
    }
    Ok(Ok(&[]))
}

/// Each target is a control op of the same DAG in the replay past (undo
/// spec V1). Order, distinctness and non-emptiness were checked at stage 3.
fn check_revert_targets<P: Probes>(
    probes: &P,
    id: &OpId,
    target: Target,
    targets: &[OpId],
) -> Decision<(), P::Error> {
    for t in targets {
        if !probes.in_replay_past(id, t)? {
            return Ok(Err(Rejection::InvalidRevert));
        }
        let header = probes
            .header(t)?
            .expect("every member of the replay past has a header");
        if !matches!(header.kind, OpKind::Undo | OpKind::Revert) || header.target != target {
            return Ok(Err(Rejection::InvalidRevert));
        }
    }
    Ok(Ok(()))
}

/// §B.3, anchors, in order: `F ⊆ ledger_past(o)` (`NotInPast`), `F` an
/// antichain under ledger order (`NotAntichain`), and every text or tree
/// op of `F` visible on the anchor's branch (`NotVisible`). An empty `F`
/// passes all three (G10).
fn check_anchor<P: Probes>(
    probes: &P,
    id: &OpId,
    branch: BranchId,
    frontier: &Frontier,
) -> Decision<(), P::Error> {
    for f in frontier.iter() {
        if !probes.in_ledger_past(id, f)? {
            return Ok(Err(Rejection::InvalidAnchor(AnchorFault::NotInPast)));
        }
    }
    if !probes.is_antichain(frontier)? {
        return Ok(Err(Rejection::InvalidAnchor(AnchorFault::NotAntichain)));
    }
    for f in frontier.iter() {
        let header = probes
            .header(f)?
            .expect("every member of the ledger past has a header");
        if has_view(header.target) && !branch_visible(header.branch, branch) {
            return Ok(Err(Rejection::InvalidAnchor(AnchorFault::NotVisible)));
        }
    }
    Ok(Ok(()))
}
