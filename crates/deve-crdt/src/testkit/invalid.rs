//! Invalid events, for the trusted replay entry's tests
//! (`docs/work/2-p2c.md`, "Tests", groups A and C): each carries one named
//! [`Defect`], and `apply` refuses it on a replica that has applied exactly
//! the given events.
//!
//! The named defect is one the event carries, not always the only one: a
//! `Revert`'s targets, for instance, may also lie outside its past.
//!
//! The defects are those the spec's group C lists: duplicate IDs, missing
//! parents, positions past the end, empty inserts, zero-length deletes,
//! `Undo`s with an empty cover, `Revert`s with empty, unsorted, repeated,
//! unapplied, primary or out-of-past targets, tree moves of reserved,
//! uncreated or concurrently created nodes, and tree `Revert`s of a
//! concurrent control op. An insert longer than `u32::MAX` characters
//! (`InsertTooLong`) is not generated: it would allocate gigabytes.

use super::Rng;
use deve_model::{
    ActorId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, TextEvent, TextOp,
    TreeEvent, TreeMove, TreeOp,
};
use std::collections::BTreeSet;

/// The one defect an invalid event carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Defect {
    /// The ID of an applied event.
    DuplicateId,
    /// A parent no applied event has.
    MissingParent,
    /// An insert or delete position past the end of its parent version.
    PositionPastEnd,
    /// A delete running past the end of its parent version.
    DeletePastEnd,
    /// An insert of no characters.
    EmptyInsert,
    /// A delete of no characters.
    EmptyDelete,
    /// An `Undo` whose intent has no op.
    EmptyCover,
    /// A `Revert` of nothing.
    EmptyTargets,
    /// A `Revert` of an op no applied event has (its own ID included).
    UnappliedTarget,
    /// A `Revert` of a primary op.
    PrimaryTarget,
    /// A `Revert` with descending targets.
    UnsortedTargets,
    /// A `Revert` naming one target twice.
    RepeatedTargets,
    /// A `Revert` of an applied control op outside its replay past (no
    /// parents, so the target is concurrent and not below its Lamport
    /// number).
    TargetOutsidePast,
    /// A tree move of a reserved node.
    ReservedChild,
    /// A tree move of a node no applied move creates.
    UncreatedChild,
    /// A tree move, with no parents, of a node an applied move creates:
    /// the creator is outside the move's past and not below its Lamport
    /// number.
    ConcurrentChild,
}

fn text(id: u64, parents: Frontier, op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        text_parents: parents,
        auth_deps: Frontier::default(),
        op,
    }
}

fn tree(id: u64, parents: Frontier, op: TreeOp) -> TreeEvent {
    TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents,
        op,
    }
}

/// The IDs and intents of the applied events. Every sentinel is chosen
/// outside them, never assumed absent.
struct Used {
    ids: BTreeSet<OpId>,
    intents: BTreeSet<(ActorId, IntentId)>,
}

impl Used {
    fn new(events: impl Iterator<Item = (OpId, ActorId, IntentId)>) -> Self {
        let mut u = Used {
            ids: BTreeSet::new(),
            intents: BTreeSet::new(),
        };
        for (id, author, intent) in events {
            u.ids.insert(id);
            u.intents.insert((author, intent));
        }
        u
    }

    /// The next ID from `next_id` that no applied event has, wrapping past
    /// `u64::MAX` to 0 (the applied events are finitely many, so one is
    /// free).
    fn next(&self, next_id: &mut u64) -> u64 {
        loop {
            *next_id = next_id.wrapping_add(1);
            if !self.ids.contains(&OpId::from_u64(*next_id)) {
                return *next_id;
            }
        }
    }

    /// An ID no applied event has, other than `id`.
    fn unknown(&self, id: u64) -> u64 {
        (0xdead_0000..)
            .find(|&v| v != id && !self.ids.contains(&OpId::from_u64(v)))
            .expect("a free ID")
    }

    /// An intent no applied op has.
    fn unused_intent(&self) -> IntentKey {
        let author = ActorId::from_u64(0xdead);
        let intent = (0xdead..)
            .map(IntentId::from_u64)
            .find(|&i| !self.intents.contains(&(author, i)))
            .expect("a free intent");
        IntentKey { author, intent }
    }
}

fn pick<T: Copy>(v: &[T], rng: &mut Rng) -> T {
    v[rng.below(v.len() as u64) as usize]
}

/// An invalid text event after `applied`, which must be a valid sequence
/// in causal order. Its ID is the next of `next_id` that no applied event
/// has, unless the defect is [`Defect::DuplicateId`]. Its parents are the last applied event, unless
/// the defect is in the parents.
pub fn invalid_text_event(
    applied: &[TextEvent],
    rng: &mut Rng,
    next_id: &mut u64,
) -> (TextEvent, Defect) {
    let used = Used::new(applied.iter().map(|e| (e.id, e.author, e.intent)));
    let id = used.next(next_id);
    let unknown = used.unknown(id);
    let last: Frontier = applied.last().map(|e| e.id).into_iter().collect();
    let control: Vec<OpId> = applied
        .iter()
        .filter(|e| matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. }))
        .map(|e| e.id)
        .collect();
    let primary: Vec<OpId> = applied
        .iter()
        .filter(|e| matches!(e.op, TextOp::Insert { .. } | TextOp::Delete { .. }))
        .map(|e| e.id)
        .collect();
    let revert =
        |targets: Vec<OpId>, parents: Frontier| text(id, parents, TextOp::Revert { targets });
    let far = u32::MAX / 2;
    match rng.below(13) {
        0 if !applied.is_empty() => (
            applied[rng.below(applied.len() as u64) as usize].clone(),
            Defect::DuplicateId,
        ),
        1 => (
            text(
                id,
                [OpId::from_u64(unknown)].into_iter().collect(),
                TextOp::Insert {
                    pos: 0,
                    text: "q".into(),
                },
            ),
            Defect::MissingParent,
        ),
        2 => (
            text(
                id,
                last,
                TextOp::Insert {
                    pos: far,
                    text: "q".into(),
                },
            ),
            Defect::PositionPastEnd,
        ),
        3 => (
            text(id, last, TextOp::Delete { pos: far, len: 1 }),
            Defect::PositionPastEnd,
        ),
        4 => (
            text(id, last, TextOp::Delete { pos: 0, len: far }),
            Defect::DeletePastEnd,
        ),
        5 => (
            text(
                id,
                last,
                TextOp::Insert {
                    pos: 0,
                    text: String::new(),
                },
            ),
            Defect::EmptyInsert,
        ),
        6 => (
            text(id, last, TextOp::Delete { pos: 0, len: 0 }),
            Defect::EmptyDelete,
        ),
        7 => (
            text(
                id,
                last,
                TextOp::Undo {
                    target: used.unused_intent(),
                },
            ),
            Defect::EmptyCover,
        ),
        8 => (
            revert(vec![OpId::from_u64(unknown)], last),
            Defect::UnappliedTarget,
        ),
        9 if !primary.is_empty() => (
            revert(vec![pick(&primary, rng)], last),
            Defect::PrimaryTarget,
        ),
        10 if control.len() >= 2 => {
            let (a, b) = (pick(&control, rng), pick(&control, rng));
            if a == b {
                (revert(vec![a, a], last), Defect::RepeatedTargets)
            } else {
                (
                    revert(vec![a.max(b), a.min(b)], last),
                    Defect::UnsortedTargets,
                )
            }
        }
        11 if !control.is_empty() => {
            let c = pick(&control, rng);
            (revert(vec![c, c], last), Defect::RepeatedTargets)
        }
        12 if !control.is_empty() => (
            revert(vec![pick(&control, rng)], Frontier::default()),
            Defect::TargetOutsidePast,
        ),
        _ => (revert(Vec::new(), last), Defect::EmptyTargets),
    }
}

/// An invalid tree event, offered after `history[..k]`, which must be a
/// valid sequence in causal order. Its ID is the next of `next_id` that no
/// applied event has, unless the defect is [`Defect::DuplicateId`]. Its parents are those of
/// `history[k]` (if any), unless the defect is in the parents.
pub fn invalid_tree_event(
    history: &[TreeEvent],
    k: usize,
    rng: &mut Rng,
    next_id: &mut u64,
) -> (TreeEvent, Defect) {
    let applied = &history[..k.min(history.len())];
    let used = Used::new(applied.iter().map(|e| (e.id, e.author, e.intent)));
    let id = used.next(next_id);
    let unknown = used.unknown(id);
    let parents: Frontier = history
        .get(k)
        .map(|e| e.parents.clone())
        .unwrap_or_default();
    let control: Vec<OpId> = applied
        .iter()
        .filter(|e| matches!(e.op, TreeOp::Undo { .. } | TreeOp::Revert { .. }))
        .map(|e| e.id)
        .collect();
    let created: Vec<NodeId> = applied
        .iter()
        .filter(|e| matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
        .map(|e| NodeId(e.id.0))
        .collect();
    let move_of = |child: NodeId, parents: Frontier| {
        tree(
            id,
            parents,
            TreeOp::Move(TreeMove {
                child: NodeRef::Existing(child),
                new_parent: NodeId::ROOT,
                name: "q".into(),
            }),
        )
    };
    let revert =
        |targets: Vec<OpId>, parents: Frontier| tree(id, parents, TreeOp::Revert { targets });
    match rng.below(11) {
        0 if !applied.is_empty() => (
            applied[rng.below(applied.len() as u64) as usize].clone(),
            Defect::DuplicateId,
        ),
        1 => (
            tree(
                id,
                [OpId::from_u64(unknown)].into_iter().collect(),
                TreeOp::Move(TreeMove {
                    child: NodeRef::New(NodeKind::Dir),
                    new_parent: NodeId::ROOT,
                    name: "q".into(),
                }),
            ),
            Defect::MissingParent,
        ),
        2 => (
            revert(vec![OpId::from_u64(id)], parents),
            Defect::UnappliedTarget,
        ),
        3 => (
            move_of(NodeId(OpId::from_u64(unknown).0), parents),
            Defect::UncreatedChild,
        ),
        4 => (move_of(NodeId::TRASH, parents), Defect::ReservedChild),
        5 if control.len() >= 2 => {
            let (a, b) = (pick(&control, rng), pick(&control, rng));
            if a == b {
                (revert(vec![a, a], parents), Defect::RepeatedTargets)
            } else {
                (
                    revert(vec![a.max(b), a.min(b)], parents),
                    Defect::UnsortedTargets,
                )
            }
        }
        6 if !control.is_empty() => {
            let c = pick(&control, rng);
            (revert(vec![c, c], parents), Defect::RepeatedTargets)
        }
        // Root events have Lamport 1, so an applied control op or creator
        // is at or above it.
        7 if !control.is_empty() => (
            revert(vec![pick(&control, rng)], Frontier::default()),
            Defect::TargetOutsidePast,
        ),
        8 if !created.is_empty() => (
            move_of(pick(&created, rng), Frontier::default()),
            Defect::ConcurrentChild,
        ),
        9 => (
            tree(
                id,
                parents,
                TreeOp::Undo {
                    target: used.unused_intent(),
                },
            ),
            Defect::EmptyCover,
        ),
        _ => (revert(Vec::new(), parents), Defect::EmptyTargets),
    }
}
