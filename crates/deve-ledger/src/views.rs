//! Stage 9 of `docs/work/1b-b5.md` §A.7: structure and references, with the
//! branch views, document existence and anchors of §B.3.
//!
//! Every rule reads only the op and its own past, never the rest of the
//! replica: `ledger_past(o)` (both dependency sets) for documents,
//! revocations and anchors, and `replay_past(o)` (own-DAG parents) for
//! `Revert` targets and tree nodes. Two copies of one history therefore give
//! the same answer in every arrival order. None of it needs a kernel replica,
//! so a held document still runs it (§A.7, "Holds within a DAG").

use crate::reject::{AnchorFault, Rejection};
use crate::state::{Past, Store};
use deve_model::{BranchId, NodeId, NodeKind, NodeRef, Op, OpId, Payload, Target, TreeMove};

/// `vis(p, b)` (§B.3): a text or tree op written on `MAIN` is visible on
/// every branch, and one written on a proposal branch only on that branch.
/// Rules v1 has no adoption (D33), so this depends on the op alone.
pub fn visible(op: &Op, branch: BranchId) -> bool {
    op.branch == BranchId::MAIN || op.branch == branch
}

/// Whether the op belongs to a text or tree DAG (the ops that have a
/// branch view), as opposed to the repository's governance DAG.
pub(crate) fn has_view(op: &Op) -> bool {
    matches!(op.target, Target::Doc(_) | Target::Tree)
}

/// The op under judgement with its pasts, each computed on first use and
/// then kept: `ledger_past(o)` when a rule asks whether an op is in it,
/// `replay_past(o)` when a rule asks about a `Revert` target or a tree node.
///
/// **Which ops walk.** A `Grant` never does: its stage 9 reads only its
/// direct parents' targets, and its stage 10 compares the signer with the
/// root key. A `Revocation` walks `ledger_past` for its named grant; every
/// other kind walks it for its grant (stage 10) and, for a text op, its
/// document (stage 9). So a chain of `n` grants costs Θ(n) in all, not
/// Θ(n²).
///
/// **Precondition:** the op passed stage 7, so all its dependencies are
/// admitted. Cost: at most one walk of each past, O(|past|) each.
pub(crate) struct Context<'a> {
    pub(crate) store: &'a Store,
    pub(crate) op: &'a Op,
    ledger: Option<Past>,
    replay: Option<Past>,
}

impl<'a> Context<'a> {
    /// No past is walked yet. O(1).
    pub(crate) fn new(store: &'a Store, op: &'a Op) -> Self {
        Self {
            store,
            op,
            ledger: None,
            replay: None,
        }
    }

    /// `ledger_past(o)`, computed on first use.
    pub(crate) fn ledger(&mut self) -> &Past {
        let (store, op) = (self.store, self.op);
        self.ledger.get_or_insert_with(|| store.ledger_past(op))
    }

    /// `replay_past(o)`, computed on first use.
    pub(crate) fn replay(&mut self) -> &Past {
        let (store, op) = (self.store, self.op);
        self.replay.get_or_insert_with(|| store.replay_past(op))
    }

    /// The position of `id` if it is in `ledger_past(o)`. A stored `id` is
    /// looked up first, so an `id` that is not stored walks nothing.
    pub(crate) fn in_ledger(&mut self, id: &OpId) -> Option<usize> {
        let i = self.store.lookup(id)?;
        self.ledger().contains(i).then_some(i)
    }

    /// The kind of `node` if a `New` move in `replay_past(o)` created it
    /// (V4). `None` for a reserved node or one not created there.
    pub(crate) fn created_in_replay(&mut self, node: NodeId) -> Option<NodeKind> {
        let i = self.store.lookup(&OpId(node.0))?;
        if !self.replay().contains(i) {
            return None;
        }
        match &self.store.records[i].op.payload {
            Payload::Move(TreeMove {
                child: NodeRef::New(kind),
                ..
            }) => Some(*kind),
            _ => None,
        }
    }
}

/// Stage 9 for the op of `cx`, in the spec's order: `WrongParentDag`,
/// `BranchViolation`, `UnknownDocument`, then the payload references
/// (`InvalidRevert` for a target's shape, `InvalidRevocation`,
/// `InvalidAnchor`).
///
/// Returns the positions of a `Revert`'s targets, which stage 10 reads for
/// the required level (undo spec V3), and an empty list for other kinds.
///
/// Cost: O(parents) for rules 1–2, which is all a `Grant` pays; rule 3 and
/// a `Revocation` or anchor walk `ledger_past` once (shared with stage 10);
/// a `Revert` walks `replay_past` once, then O(targets); an anchor's
/// antichain check walks the ledger past once more.
pub(crate) fn check_structure(cx: &mut Context<'_>) -> Result<Vec<usize>, Rejection> {
    let (store, op) = (cx.store, cx.op);
    let parents: Vec<&Op> = op
        .parents
        .iter()
        .map(|p| &store.records[store.admitted(p)].op)
        .collect();
    // Rule 1 (F4): every parent is in the op's own DAG.
    if parents.iter().any(|p| p.target != op.target) {
        return Err(Rejection::WrongParentDag);
    }
    // Rule 2: a text or tree op's parents are visible on its branch.
    if has_view(op) && parents.iter().any(|p| !visible(p, op.branch)) {
        return Err(Rejection::BranchViolation);
    }
    // Rule 3: the document's creating move is in the ledger past, creates
    // a `Doc`, and is visible on the op's branch.
    if let Target::Doc(d) = op.target {
        let exists = cx.in_ledger(&OpId(d.0)).is_some_and(|i| {
            let m = &store.records[i].op;
            matches!(
                m.payload,
                Payload::Move(TreeMove {
                    child: NodeRef::New(NodeKind::Doc),
                    ..
                })
            ) && visible(m, op.branch)
        });
        if !exists {
            return Err(Rejection::UnknownDocument);
        }
    }
    match &op.payload {
        Payload::Revert { targets } => revert_targets(cx, targets),
        Payload::Revocation(r) => {
            let named_grant = cx
                .in_ledger(&r.grant)
                .is_some_and(|i| matches!(store.records[i].op.payload, Payload::Grant(_)));
            if named_grant {
                Ok(Vec::new())
            } else {
                Err(Rejection::InvalidRevocation)
            }
        }
        Payload::Anchor(a) => check_anchor(cx, a.frontier.iter()).map(|()| Vec::new()),
        _ => Ok(Vec::new()),
    }
}

/// A `Revert`'s targets (undo spec V1, the part that needs the past): each
/// is a control op of the same DAG in `replay_past(o)`. Order, distinctness
/// and non-emptiness were checked at stage 3.
fn revert_targets(cx: &mut Context<'_>, targets: &[OpId]) -> Result<Vec<usize>, Rejection> {
    let (store, target) = (cx.store, cx.op.target);
    let replay = cx.replay();
    let mut found = Vec::with_capacity(targets.len());
    for t in targets {
        let i = store
            .lookup(t)
            .filter(|&i| replay.contains(i))
            .ok_or(Rejection::InvalidRevert)?;
        let r = &store.records[i].op;
        let control = matches!(r.payload, Payload::Undo { .. } | Payload::Revert { .. });
        if !control || r.target != target {
            return Err(Rejection::InvalidRevert);
        }
        found.push(i);
    }
    Ok(found)
}

/// §B.3, anchors, in order: `F ⊆ ledger_past(o)` (`NotInPast`), `F` an
/// antichain under ledger order (`NotAntichain`), and every text or tree
/// op of `F` visible on the anchor's branch (`NotVisible`). An empty `F`
/// passes all three (G10).
///
/// The antichain check walks once from the dependencies of every op of `F`:
/// one op of `F` is in the past of another iff the walk reaches it.
fn check_anchor<'a>(
    cx: &mut Context<'_>,
    frontier: impl Iterator<Item = &'a OpId>,
) -> Result<(), Rejection> {
    let store = cx.store;
    let ops: Vec<usize> = frontier
        .map(|f| cx.in_ledger(f))
        .collect::<Option<_>>()
        .ok_or(Rejection::InvalidAnchor(AnchorFault::NotInPast))?;
    let below = store.past(
        ops.iter()
            .flat_map(|&i| store.records[i].deps.iter().copied()),
        false,
    );
    if ops.iter().any(|&i| below.contains(i)) {
        return Err(Rejection::InvalidAnchor(AnchorFault::NotAntichain));
    }
    let invisible = ops.iter().any(|&i| {
        let f = &store.records[i].op;
        has_view(f) && !visible(f, cx.op.branch)
    });
    if invisible {
        return Err(Rejection::InvalidAnchor(AnchorFault::NotVisible));
    }
    Ok(())
}
