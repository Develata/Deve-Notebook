//! B6.7 (D41, `docs/work/1b-b6.md`): the contract of
//! [`EgWalkerText::apply_reporting`], differentially against `visible()`.
//!
//! For every event of every history below, on `EgWalkerText::new()` and on
//! `EgWalkerText::without_optimizations()`:
//!
//! - **On `Ok`:** the reported changes, applied in order to `visible()` as
//!   it was before the call ([`apply_changes`]), give `visible()` after it,
//!   character IDs and authors included. An insert reports exactly one
//!   change, an `Insert` of its own characters; a delete reports only
//!   `Delete`s, exactly one per maximal run of characters it removed that
//!   is contiguous in the text before it (counted independently, by
//!   `CharId`, from `visible()` before and after), possibly none; no
//!   change is empty, and no two consecutive changes break the kernel's
//!   coalescing rules (invariant C of `apply_reporting`).
//! - **On `Err`:** the changes are empty (the vector is passed in
//!   non-empty, so it must be cleared), and `visible()`, `undone()`,
//!   `control()` and `stats()` are unchanged. The rejected event is offered
//!   to the replica the history then continues on, so every later step
//!   also checks that it left nothing behind.
//!
//! # Histories
//!
//! - **Concurrent primary histories:** `testkit::text_history`, 2–5
//!   replicas, 1–40 steps, 200 fixed seeds, in creation order and two
//!   random causal orders.
//! - **Histories with `Undo` and `Revert`:** `testkit::text_undo_history`,
//!   same shape, 300 fixed seeds, same orders.
//! - Both kinds again at node capacity 3 (`with_node_capacity`), so that
//!   the B-trees split and collapse (60 seeds each, creation order).
//! - **The exhaustive bounds of `tests/exhaustive.rs`,** enumerated by a
//!   walk of this file ([`walk`]) with the same pinned numbers of delivery
//!   paths: every text history of up to 3 events with every insert text,
//!   every text history of 4 events with `"a"`/`"ab"`, and every history
//!   with one or two control ops of up to 4 events (the U11 bound). See the
//!   "Exhaustive bounds" section below for what is counted.
//!
//! # Errors
//!
//! Before each event of the random histories, at the same parents as that
//! event: an out-of-range insert and an out-of-range delete for a primary
//! event, an invalid `Revert` for a control op, an unknown parent, and, on
//! a clone with the capacity limit lowered to 0, the event itself
//! (`CapacityExceeded`). The clone then gets its limit back and applies the
//! event, which must report correctly and give the same text.
//!
//! Each rejection is counted at the stage that rejects it ([`stage`]): an
//! unknown parent and an invalid `Revert` in validation, before any path is
//! chosen; a control op's capacity before its internal state is chosen;
//! and a primary op's range and capacity checks on its path. A primary
//! op's path depends only on its parents and the replica's state (fast iff
//! optimized and `k*` is the whole graph, kept iff the kept state's base is
//! at most `k*`, else a rebuild), and a rejected event changes neither, so
//! an out-of-range or over-capacity primary op takes the path of the valid
//! event with its parents, which the test observes right after. The tests
//! assert that every stage rejected something.
//!
//! # Path coverage
//!
//! Each event is classified by the change of `stats()` it caused ([`Path`]):
//! on the optimized replica, a primary op on the fast path, walked on a
//! kept state or walked after a rebuild, and a control op on a reused
//! (kept or retained) state or after a rebuild; every event of the
//! unoptimized replica is its own class. The random sweeps with control ops
//! and every 4-event undo shard assert that every class occurs (the 3-event
//! undo layer has no kept-state primary op). The sweeps also assert that
//! some delete reported two or more changes and some none, that some
//! control op reported several, and that control ops showed and hid
//! characters.

use deve_crdt::ReplayError;
use deve_crdt::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, UNDO_KEYS, UndoTextModel, random_delivery_order,
    text_history, text_undo_history,
};
use deve_crdt::text::{EgWalkerStats, EgWalkerText, TextReplica, VisibleChange, VisibleChar};
use deve_model::{ActorId, CharId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Instant;

// ===========================================================================
// The change application helper
// ===========================================================================

/// Applies `changes` to `text` in order, each at positions in the sequence
/// as it stands then (the semantics of [`VisibleChange`]).
///
/// Panics on an empty change or a position out of range, instead of
/// clamping, so that a wrong report cannot pass by accident.
fn apply_changes(text: &mut Vec<VisibleChar>, changes: &[VisibleChange]) {
    for (k, change) in changes.iter().enumerate() {
        match change {
            VisibleChange::Insert { pos, chars } => {
                let pos = usize::try_from(*pos).unwrap();
                assert!(!chars.is_empty(), "change {k}: empty insert");
                assert!(
                    pos <= text.len(),
                    "change {k}: insert at {pos} past the end {}",
                    text.len()
                );
                text.splice(pos..pos, chars.iter().copied());
            }
            VisibleChange::Delete { pos, len } => {
                let (pos, len) = (
                    usize::try_from(*pos).unwrap(),
                    usize::try_from(*len).unwrap(),
                );
                assert!(len > 0, "change {k}: empty delete");
                assert!(
                    pos.checked_add(len).is_some_and(|end| end <= text.len()),
                    "change {k}: delete of {len} at {pos} past the end {}",
                    text.len()
                );
                text.drain(pos..pos + len);
            }
        }
    }
}

fn vc(op: u64, offset: u32, value: char) -> VisibleChar {
    VisibleChar {
        id: CharId {
            op: OpId::from_u64(op),
            offset,
        },
        value,
        author: ActorId::from_u64(op),
    }
}

fn word(op: u64, s: &str) -> Vec<VisibleChar> {
    s.chars()
        .enumerate()
        .map(|(k, c)| vc(op, u32::try_from(k).unwrap(), c))
        .collect()
}

#[test]
fn helper_inserts_at_start_middle_and_end() {
    let mut text = word(1, "ac");
    apply_changes(
        &mut text,
        &[
            VisibleChange::Insert {
                pos: 1,
                chars: word(2, "b"),
            },
            VisibleChange::Insert {
                pos: 0,
                chars: word(3, "<"),
            },
            VisibleChange::Insert {
                pos: 4,
                chars: word(4, ">"),
            },
        ],
    );
    let want = vec![
        vc(3, 0, '<'),
        vc(1, 0, 'a'),
        vc(2, 0, 'b'),
        vc(1, 1, 'c'),
        vc(4, 0, '>'),
    ];
    assert_eq!(text, want);
}

#[test]
fn helper_positions_are_sequential() {
    // "abcd": delete "b" (→ "acd"), then position 1 is "c", not "b".
    let mut text = word(1, "abcd");
    apply_changes(
        &mut text,
        &[
            VisibleChange::Delete { pos: 1, len: 1 },
            VisibleChange::Delete { pos: 1, len: 1 },
            VisibleChange::Insert {
                pos: 2,
                chars: word(2, "xy"),
            },
        ],
    );
    assert_eq!(
        text,
        vec![vc(1, 0, 'a'), vc(1, 3, 'd'), vc(2, 0, 'x'), vc(2, 1, 'y')]
    );
    apply_changes(&mut text, &[VisibleChange::Delete { pos: 0, len: 4 }]);
    assert!(text.is_empty());
    apply_changes(&mut text, &[]);
    assert!(text.is_empty());
}

#[test]
#[should_panic(expected = "past the end")]
fn helper_rejects_an_insert_past_the_end() {
    apply_changes(
        &mut word(1, "ab"),
        &[VisibleChange::Insert {
            pos: 3,
            chars: word(2, "x"),
        }],
    );
}

#[test]
#[should_panic(expected = "past the end")]
fn helper_rejects_a_delete_past_the_end() {
    apply_changes(
        &mut word(1, "ab"),
        &[VisibleChange::Delete { pos: 1, len: 2 }],
    );
}

#[test]
#[should_panic(expected = "empty delete")]
fn helper_rejects_an_empty_delete() {
    apply_changes(
        &mut word(1, "ab"),
        &[VisibleChange::Delete { pos: 0, len: 0 }],
    );
}

#[test]
#[should_panic(expected = "empty insert")]
fn helper_rejects_an_empty_insert() {
    apply_changes(
        &mut word(1, "ab"),
        &[VisibleChange::Insert {
            pos: 0,
            chars: Vec::new(),
        }],
    );
}

// ===========================================================================
// The contract, per event
// ===========================================================================

/// A non-empty vector to pass in, so that clearing is checked.
fn stale() -> Vec<VisibleChange> {
    vec![VisibleChange::Delete { pos: 7, len: 7 }]
}

/// How an event was applied, from the change of `stats()` it caused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    /// Optimized, primary op, fast path.
    Fast,
    /// Optimized, primary op, walked on the kept internal state.
    Kept,
    /// Optimized, primary op, walked after a rebuild.
    Rebuilt,
    /// Optimized, control op, on the kept or the retained state.
    ControlReused,
    /// Optimized, control op, after a rebuild.
    ControlRebuilt,
    /// Unoptimized: every event walks the one state from the empty version.
    Unoptimized,
}

const PATHS: [Path; 6] = [
    Path::Fast,
    Path::Kept,
    Path::Rebuilt,
    Path::ControlReused,
    Path::ControlRebuilt,
    Path::Unoptimized,
];

/// The index in [`PATHS`] of how `event` was applied.
fn classify(
    optimized: bool,
    event: &TextEvent,
    before: &EgWalkerStats,
    after: &EgWalkerStats,
) -> usize {
    assert_eq!(
        after.walked + after.fast_path,
        before.walked + before.fast_path + 1
    );
    let rebuilt = after.rebuilds > before.rebuilds;
    let path = if !optimized {
        assert!(!rebuilt, "the unoptimized replica rebuilt");
        Path::Unoptimized
    } else if is_control(&event.op) {
        if rebuilt {
            Path::ControlRebuilt
        } else {
            Path::ControlReused
        }
    } else if after.fast_path > before.fast_path {
        Path::Fast
    } else if rebuilt {
        Path::Rebuilt
    } else {
        Path::Kept
    };
    PATHS.iter().position(|&q| q == path).unwrap()
}

/// What the sweeps saw.
#[derive(Default, Debug)]
struct Tally {
    /// Events per path.
    paths: [u64; 6],
    /// Deletes that reported no change, and two or more.
    deletes_none: u64,
    deletes_several: u64,
    /// Control ops that reported two or more changes.
    controls_several: u64,
    /// Rejected events by the stage that rejected them ([`stage`]).
    rejected: BTreeMap<&'static str, u64>,
    /// Characters control ops showed and hid.
    shown: u64,
    hidden: u64,
}

impl Tally {
    fn add_stats(&mut self, s: &EgWalkerStats) {
        self.shown += s.chars_shown;
        self.hidden += s.chars_hidden;
    }

    /// Asserts that every stage in `stages` rejected something.
    fn assert_rejected_at(&self, stages: &[&str]) {
        for st in stages {
            assert!(
                self.rejected.get(st).is_some_and(|&n| n > 0),
                "nothing rejected at stage {st:?}: {:?}",
                self.rejected
            );
        }
    }

    fn assert_covers_everything(&self) {
        eprintln!("{self:?}");
        for (k, path) in PATHS.iter().enumerate() {
            assert!(self.paths[k] > 0, "no event on path {path:?}");
        }
        self.assert_rejected_at(&PRIMARY_STAGES);
        self.assert_rejected_at(&CONTROL_STAGES);
        assert!(self.deletes_none > 0, "no delete reported nothing");
        assert!(
            self.deletes_several > 0,
            "no delete reported several changes"
        );
        assert!(
            self.controls_several > 0,
            "no control op reported several changes"
        );
        assert!(
            self.shown > 0 && self.hidden > 0,
            "control ops showed or hid nothing"
        );
    }
}

/// The stages a primary op can be rejected at.
const PRIMARY_STAGES: [&str; 9] = [
    "validation: unknown parent",
    "range check: fast path",
    "range check: kept state, moved back",
    "range check: rebuilt state, dropped",
    "range check: unoptimized state, moved back",
    "capacity: fast path",
    "capacity: kept state, moved back",
    "capacity: rebuilt state, dropped",
    "capacity: unoptimized state, moved back",
];

/// The stages only a control op can be rejected at.
const CONTROL_STAGES: [&str; 2] = [
    "validation: invalid Revert",
    "capacity: control op, before its state is chosen",
];

/// The stage that rejected `err`, for an event offered with the parents of
/// a valid event that then took `path` (module docs, "Errors").
fn stage(err: &ReplayError, control: bool, path: Path) -> &'static str {
    match (err, control, path) {
        (ReplayError::MissingParent { .. }, ..) => PRIMARY_STAGES[0],
        (ReplayError::InvalidRevert(_), ..) => CONTROL_STAGES[0],
        (ReplayError::CapacityExceeded(_), true, _) => CONTROL_STAGES[1],
        (ReplayError::OutOfRange { .. }, false, Path::Fast) => PRIMARY_STAGES[1],
        (ReplayError::OutOfRange { .. }, false, Path::Kept) => PRIMARY_STAGES[2],
        (ReplayError::OutOfRange { .. }, false, Path::Rebuilt) => PRIMARY_STAGES[3],
        (ReplayError::OutOfRange { .. }, false, Path::Unoptimized) => PRIMARY_STAGES[4],
        (ReplayError::CapacityExceeded(_), false, Path::Fast) => PRIMARY_STAGES[5],
        (ReplayError::CapacityExceeded(_), false, Path::Kept) => PRIMARY_STAGES[6],
        (ReplayError::CapacityExceeded(_), false, Path::Rebuilt) => PRIMARY_STAGES[7],
        (ReplayError::CapacityExceeded(_), false, Path::Unoptimized) => PRIMARY_STAGES[8],
        _ => panic!("unexpected rejection {err:?} of a control op {control} on {path:?}"),
    }
}

/// The number of maximal runs of characters of `before` that are missing
/// from `after`, by `CharId`: what a delete must report, independently of
/// the kernel (review, finding 3).
fn removed_runs(before: &[VisibleChar], after: &[VisibleChar]) -> usize {
    let kept: HashSet<CharId> = after.iter().map(|c| c.id).collect();
    let mut runs = 0;
    let mut in_run = false;
    for c in before {
        let gone = !kept.contains(&c.id);
        runs += usize::from(gone && !in_run);
        in_run = gone;
    }
    runs
}

/// Everything an `Err` must leave unchanged that the API shows.
type Observed = (
    Vec<VisibleChar>,
    Vec<deve_crdt::UndoneOp>,
    Vec<deve_crdt::ControlState>,
    EgWalkerStats,
);

fn observe(r: &EgWalkerText) -> Observed {
    (r.visible(), r.undone(), r.control(), r.stats())
}

/// `apply_reporting` of `event`, which must succeed, checked against
/// `before` (`r.visible()` now). Returns the changes and `visible()` after.
fn report_ok(
    r: &mut EgWalkerText,
    before: &[VisibleChar],
    event: &TextEvent,
    context: &dyn Fn() -> String,
) -> (Vec<VisibleChange>, Vec<VisibleChar>) {
    let mut changes = stale();
    if let Err(e) = r.apply_reporting(event, &mut changes) {
        panic!("rejected a valid event: {e}\n{}", context());
    }
    let after = r.visible();
    let mut text = before.to_vec();
    apply_changes(&mut text, &changes);
    assert!(
        text == after,
        "the changes do not give the new text\nchanges {changes:?}\nbefore {before:?}\n\
         got {text:?}\nwant {after:?}\n{}",
        context()
    );
    // Invariant C: no two consecutive changes merge by the kernel's rules.
    for pair in changes.windows(2) {
        let one = match pair {
            [
                VisibleChange::Insert { pos: a, chars },
                VisibleChange::Insert { pos: b, .. },
            ] => u64::from(*a) + chars.len() as u64 == u64::from(*b),
            [
                VisibleChange::Delete { pos: a, .. },
                VisibleChange::Delete { pos: b, len },
            ] => a == b || u64::from(*b) + u64::from(*len) == u64::from(*a),
            _ => false,
        };
        assert!(!one, "changes not coalesced: {pair:?}\n{}", context());
    }
    // Edits per op.
    match &event.op {
        TextOp::Insert { text: s, .. } => {
            let [VisibleChange::Insert { chars, .. }] = changes.as_slice() else {
                panic!("an insert reported {changes:?}\n{}", context());
            };
            let values: String = chars.iter().map(|c| c.value).collect();
            assert!(
                values == *s && chars.iter().all(|c| c.id.op == event.id),
                "an insert reported other characters: {changes:?}\n{}",
                context()
            );
        }
        TextOp::Delete { len, .. } => {
            let runs = removed_runs(before, &after);
            assert!(
                changes.len() == runs,
                "a delete removed {runs} runs in {} changes: {changes:?}\n{}",
                changes.len(),
                context()
            );
            let mut total = 0u64;
            for c in &changes {
                let VisibleChange::Delete { len, .. } = c else {
                    panic!("a delete reported an insert: {changes:?}\n{}", context());
                };
                total += u64::from(*len);
            }
            assert!(
                total <= u64::from(*len),
                "a delete removed too much\n{}",
                context()
            );
        }
        TextOp::Undo { .. } | TextOp::Revert { .. } => {}
    }
    (changes, after)
}

/// Offers `bad`, which must fail with an error `is_expected` accepts,
/// report nothing, and change nothing observable.
fn report_err(
    r: &mut EgWalkerText,
    bad: &TextEvent,
    is_expected: impl Fn(&ReplayError) -> bool,
    context: &dyn Fn() -> String,
) -> ReplayError {
    let was = observe(r);
    let mut changes = stale();
    let err = match r.apply_reporting(bad, &mut changes) {
        Ok(()) => panic!("accepted an invalid event {bad:?}\n{}", context()),
        Err(e) => {
            assert!(is_expected(&e), "unexpected error {e:?}\n{}", context());
            e
        }
    };
    assert!(
        changes.is_empty(),
        "an error reported {changes:?}\n{}",
        context()
    );
    assert!(
        observe(r) == was,
        "an error changed the replica\n{}",
        context()
    );
    err
}

/// A fresh op ID, outside every generated history's `1..=steps`.
fn fresh_id(n: &mut u64) -> OpId {
    *n += 1;
    OpId::from_u64((1 << 40) + *n)
}

fn with_op(event: &TextEvent, id: OpId, op: TextOp) -> TextEvent {
    TextEvent {
        id,
        op,
        ..event.clone()
    }
}

/// Applies `events` in `order` to `r`, checking the contract at every step
/// and offering the invalid events of the module docs first.
fn check_history(
    mut r: EgWalkerText,
    optimized: bool,
    events: &[TextEvent],
    order: &[usize],
    label: &str,
    tally: &mut Tally,
) {
    let mut ids = 0u64;
    let mut before = r.visible();
    for (step, &i) in order.iter().enumerate() {
        let event = &events[i];
        let context = || format!("{label}, order {order:?}, step {step}, event {event:?}");
        let control = matches!(event.op, TextOp::Undo { .. } | TextOp::Revert { .. });

        // Errors at the same parents, on the replica itself.
        let mut errors = Vec::new();
        // Each bad op with the one error it must get: out of range for a
        // primary op (an insert past the end, a delete longer than the
        // text), an invalid `Revert` only for a control op.
        let invalid: Vec<TextOp> = if control {
            vec![TextOp::Revert {
                targets: Vec::new(),
            }]
        } else {
            vec![
                TextOp::Insert {
                    pos: u32::MAX,
                    text: "z".into(),
                },
                TextOp::Delete {
                    pos: 0,
                    len: u32::MAX,
                },
            ]
        };
        for op in invalid {
            let bad = with_op(event, fresh_id(&mut ids), op);
            let expected = |e: &ReplayError| match (&bad.op, e) {
                (TextOp::Revert { .. }, ReplayError::InvalidRevert(id)) => control && *id == bad.id,
                (
                    TextOp::Insert { .. },
                    ReplayError::OutOfRange {
                        event, pos, len: 0, ..
                    },
                ) => !control && *event == bad.id && *pos == u32::MAX,
                (
                    TextOp::Delete { .. },
                    ReplayError::OutOfRange {
                        event, pos: 0, len, ..
                    },
                ) => !control && *event == bad.id && *len == u32::MAX,
                _ => false,
            };
            errors.push(report_err(&mut r, &bad, expected, &context));
        }
        let missing = fresh_id(&mut ids);
        let orphan = TextEvent {
            text_parents: Frontier::from_iter([missing]),
            ..with_op(event, fresh_id(&mut ids), event.op.clone())
        };
        errors.push(report_err(
            &mut r,
            &orphan,
            |e| {
                *e == ReplayError::MissingParent {
                    event: orphan.id,
                    parent: missing,
                }
            },
            &context,
        ));

        // Capacity, on a clone, which then applies the event after all.
        let mut full = r.clone();
        full.set_capacity_limit(0);
        errors.push(report_err(
            &mut full,
            event,
            |e| *e == ReplayError::CapacityExceeded(event.id),
            &context,
        ));
        full.set_capacity_limit(u32::MAX as usize);

        // The event itself.
        let stats = r.stats();
        let (changes, after) = report_ok(&mut r, &before, event, &context);
        let p = classify(optimized, event, &stats, &r.stats());
        tally.paths[p] += 1;
        for e in &errors {
            *tally
                .rejected
                .entry(stage(e, control, PATHS[p]))
                .or_default() += 1;
        }
        match event.op {
            TextOp::Delete { .. } if changes.is_empty() => tally.deletes_none += 1,
            TextOp::Delete { .. } if changes.len() >= 2 => tally.deletes_several += 1,
            TextOp::Undo { .. } | TextOp::Revert { .. } if changes.len() >= 2 => {
                tally.controls_several += 1;
            }
            _ => {}
        }
        let (_, again) = report_ok(&mut full, &before, event, &context);
        assert!(
            again == after,
            "the clone diverged after a capacity error\n{}",
            context()
        );

        before = after;
    }
    tally.add_stats(&r.stats());
    r.check_invariants()
        .unwrap_or_else(|e| panic!("{label}, order {order:?}: {e}"));
}

/// Both modes, in creation order and two random causal orders.
fn check_in_orders(events: &[TextEvent], seed: u64, tally: &mut Tally) {
    let mut orders = vec![(0..events.len()).collect::<Vec<_>>()];
    let mut rng = Rng::new(seed ^ 0x0b67_0bde_5eed);
    for _ in 0..2 {
        orders.push(random_delivery_order(events, &mut rng));
    }
    for order in &orders {
        check_history(EgWalkerText::new(), true, events, order, "optimized", tally);
        check_history(
            EgWalkerText::without_optimizations(),
            false,
            events,
            order,
            "unoptimized",
            tally,
        );
    }
}

fn shape(seed: u64) -> TextHistoryConfig {
    TextHistoryConfig {
        replicas: 2 + usize::try_from(seed % 4).unwrap(),
        steps: 1 + usize::try_from(seed * 7 % 40).unwrap(),
        ..TextHistoryConfig::default()
    }
}

fn concurrent_history(seed: u64) -> Vec<TextEvent> {
    text_history(&mut Rng::new(0x0b67_c0c0_0000 + seed), &shape(seed))
}

fn undo_history(seed: u64) -> Vec<TextEvent> {
    let cfg = TextUndoConfig {
        text: shape(seed),
        ..TextUndoConfig::default()
    };
    text_undo_history(&mut Rng::new(0x0b67_d0d0_0000 + seed), &cfg)
}

/// Concurrent primary histories. Control ops never occur, so the control
/// path is not asserted here.
#[test]
fn concurrent_histories_report_their_changes() {
    let mut tally = Tally::default();
    for seed in 0..200 {
        check_in_orders(&concurrent_history(seed), seed, &mut tally);
    }
    eprintln!("{tally:?}");
    assert_eq!(tally.paths[3] + tally.paths[4], 0, "control ops");
    for k in [0, 1, 2, 5] {
        assert!(tally.paths[k] > 0, "no event on path {:?}", PATHS[k]);
    }
    tally.assert_rejected_at(&PRIMARY_STAGES);
    assert!(tally.deletes_none > 0 && tally.deletes_several > 0);
}

/// Histories with `Undo` and `Revert`: every path, every error on every
/// path, and control ops that show and hide characters.
#[test]
fn undo_histories_report_their_changes() {
    let mut tally = Tally::default();
    for seed in 0..300 {
        check_in_orders(&undo_history(seed), seed, &mut tally);
    }
    tally.assert_covers_everything();
}

/// Both kinds of history at node capacity 3, so that the document's and
/// the internal state's B-trees split and collapse.
#[test]
fn small_nodes_report_their_changes() {
    let mut tally = Tally::default();
    for seed in 0..60 {
        for events in [concurrent_history(seed), undo_history(seed)] {
            let order: Vec<usize> = (0..events.len()).collect();
            for optimized in [true, false] {
                let r = EgWalkerText::with_node_capacity(optimized, 3);
                check_history(r, optimized, &events, &order, "capacity 3", &mut tally);
            }
        }
    }
    tally.assert_covers_everything();
}

/// The example behind the "how many edits" rule: a delete of "ab" made
/// concurrently with an insert of "x" between them reports two deletes,
/// on both modes.
#[test]
fn a_delete_around_a_concurrent_insert_reports_two_changes() {
    let ev = |id: u64, parents: &[u64], op: TextOp| TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        text_parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        auth_deps: Frontier::root(),
        op,
    };
    let events = [
        ev(
            1,
            &[],
            TextOp::Insert {
                pos: 0,
                text: "ab".into(),
            },
        ),
        ev(
            2,
            &[1],
            TextOp::Insert {
                pos: 1,
                text: "x".into(),
            },
        ),
        ev(3, &[1], TextOp::Delete { pos: 0, len: 2 }),
    ];
    for mut r in [EgWalkerText::new(), EgWalkerText::without_optimizations()] {
        let mut changes = Vec::new();
        r.apply_reporting(&events[0], &mut changes).unwrap();
        r.apply_reporting(&events[1], &mut changes).unwrap();
        r.apply_reporting(&events[2], &mut changes).unwrap();
        assert_eq!(
            changes,
            [
                VisibleChange::Delete { pos: 0, len: 1 },
                VisibleChange::Delete { pos: 1, len: 1 },
            ]
        );
        assert_eq!(
            r.visible(),
            word(2, "x")
                .into_iter()
                .map(|c| VisibleChar {
                    author: ActorId::from_u64(1),
                    ..c
                })
                .collect::<Vec<_>>()
        );
    }
}

fn ev(id: u64, key: IntentKey, parents: &[u64], op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: key.author,
        intent: key.intent,
        text_parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        auth_deps: Frontier::root(),
        op,
    }
}

fn ins(pos: u32, text: &str) -> TextOp {
    TextOp::Insert {
        pos,
        text: text.into(),
    }
}

/// Review, finding 3: `abc`, then concurrently an insert of `x` at 2 and a
/// delete of `abc`, the insert delivered first. Before the delete the text
/// is `abxc`, and its targets are the two runs `ab` and `c`: two changes,
/// on both modes.
#[test]
fn a_delete_of_two_runs_reports_two_changes() {
    let k = UNDO_KEYS[0];
    let events = [
        ev(1, k, &[], ins(0, "abc")),
        ev(2, k, &[1], ins(2, "x")),
        ev(3, k, &[1], TextOp::Delete { pos: 0, len: 3 }),
    ];
    for mut r in [EgWalkerText::new(), EgWalkerText::without_optimizations()] {
        let mut changes = Vec::new();
        for e in &events {
            r.apply_reporting(e, &mut changes).unwrap();
        }
        assert_eq!(
            changes,
            [
                VisibleChange::Delete { pos: 0, len: 2 },
                VisibleChange::Delete { pos: 1, len: 1 },
            ]
        );
        assert_eq!(r.visible().len(), 1);
    }
}

/// Review, finding 1: `k` single-character appends of one intent, an
/// `Undo` of it and a `Revert` of the `Undo`. The `Revert` shows the `k`
/// characters again through `k` separate document edits (the walker keeps
/// one record per insert), and reports one `Insert` of all `k`. Reporting
/// must add no character-number lookup to what plain `apply` makes, on
/// both modes; before the fix it added `k`.
#[test]
fn reporting_a_revert_makes_no_lookup() {
    const K: u64 = 300;
    let (typist, undoer) = (UNDO_KEYS[0], UNDO_KEYS[2]);
    let mut events: Vec<TextEvent> = (1..=K)
        .map(|i| {
            let parents: &[u64] = if i == 1 { &[] } else { &[i - 1] };
            ev(i, typist, parents, ins(u32::try_from(i - 1).unwrap(), "a"))
        })
        .collect();
    events.push(ev(K + 1, undoer, &[K], TextOp::Undo { target: typist }));
    events.push(ev(
        K + 2,
        undoer,
        &[K + 1],
        TextOp::Revert {
            targets: vec![OpId::from_u64(K + 1)],
        },
    ));
    let (revert, history) = events.split_last().unwrap();
    for optimized in [true, false] {
        let mut r = if optimized {
            EgWalkerText::new()
        } else {
            EgWalkerText::without_optimizations()
        };
        for e in history {
            r.apply(e).unwrap();
        }
        assert!(r.visible().is_empty());
        let mut plain = r.clone();
        let base = plain.char_lookups();
        plain.apply(revert).unwrap();
        let by_apply = plain.char_lookups() - base;
        let base = r.char_lookups();
        let mut changes = Vec::new();
        r.apply_reporting(revert, &mut changes).unwrap();
        let by_reporting = r.char_lookups() - base;
        assert_eq!(
            by_reporting, by_apply,
            "optimized {optimized}: reporting added lookups"
        );
        let [VisibleChange::Insert { pos: 0, chars }] = changes.as_slice() else {
            panic!("optimized {optimized}: {changes:?}");
        };
        assert_eq!(*chars, r.visible());
        assert_eq!(chars.len() as u64, K);
        assert_eq!(r.stats().chars_shown, K);
    }
}

/// Review, finding 4: an intent inserts `a` at 0, then `b` at 0; an `Undo`
/// and a `Revert` show them again in character-number order, `a` then `b`,
/// both at 0. That is two inserts (a merge would prepend); the contract
/// holds, and the API docs say such changes are not merged.
#[test]
fn a_revert_may_report_inserts_that_could_be_merged() {
    let (typist, undoer) = (UNDO_KEYS[0], UNDO_KEYS[2]);
    let events = [
        ev(1, typist, &[], ins(0, "a")),
        ev(2, typist, &[1], ins(0, "b")),
        ev(3, undoer, &[2], TextOp::Undo { target: typist }),
        ev(
            4,
            undoer,
            &[3],
            TextOp::Revert {
                targets: vec![OpId::from_u64(3)],
            },
        ),
    ];
    for mut r in [EgWalkerText::new(), EgWalkerText::without_optimizations()] {
        let mut changes = Vec::new();
        let mut text = Vec::new();
        for e in &events {
            r.apply_reporting(e, &mut changes).unwrap();
            apply_changes(&mut text, &changes);
            assert_eq!(text, r.visible());
        }
        assert_eq!(changes.len(), 2, "{changes:?}");
    }
}

// ===========================================================================
// Exhaustive bounds
// ===========================================================================

/// Whether the positions in `mask` form an antichain (as in
/// `tests/exhaustive.rs`).
fn is_antichain(closure: &[u8], mask: u8) -> bool {
    (0..closure.len()).all(|i| mask & (1 << i) == 0 || closure[i] & !(1 << i) & mask == 0)
}

/// The down-set named by the antichain `mask`.
fn down_set(closure: &[u8], mask: u8) -> u8 {
    (0..closure.len())
        .filter(|&i| mask & (1 << i) != 0)
        .fold(0, |d, i| d | closure[i])
}

/// Most events in a history.
const EVENTS: usize = 4;
/// The 2-event prefixes are numbered in walk order for sharding.
const SPLIT_DEPTH: usize = 2;

/// One exhaustive bound: the 1a text bound of `tests/exhaustive.rs`
/// (`controls = 0`, authors and intents derived from the op ID) or its
/// U11 text-undo bound (`controls = 2`, primary ops under every key of
/// [`UNDO_KEYS`], a control op's key derived from its ID).
#[derive(Clone, Copy)]
struct Bound {
    /// Paths of exactly this many events end the walk.
    target: usize,
    texts: &'static [&'static str],
    /// Most control ops; 0 for the 1a bound.
    controls: usize,
    /// `Some((shard, of))`: only below the 2-event prefixes whose index is
    /// `shard` modulo `of`.
    shard: Option<(usize, usize)>,
}

/// Delivery paths per length: all of them for the 1a bound, those with a
/// control op for the undo bound (the numbers `tests/exhaustive.rs` pins).
#[derive(Default)]
struct Walked {
    paths: [u64; EVENTS + 1],
    tally: Tally,
}

struct Node {
    model: UndoTextModel,
    replicas: [EgWalkerText; 2],
    /// `visible()` of both replicas, which agree.
    text: Vec<VisibleChar>,
}

#[derive(Default)]
struct Trail {
    events: Vec<TextEvent>,
    closure: Vec<u8>,
    ids: Vec<u64>,
    controls: usize,
}

fn is_control(op: &TextOp) -> bool {
    matches!(op, TextOp::Undo { .. } | TextOp::Revert { .. })
}

/// The ops of one new event at the version `down`, whose undo-aware text
/// is `visible` (as `tests/exhaustive.rs` enumerates them).
fn candidates(b: Bound, t: &Trail, down: u8, visible: usize, last: bool) -> Vec<TextOp> {
    let in_down = |i: usize| down & (1 << i) != 0;
    let mut ops = Vec::new();
    // In the undo bound, the last event of a history with no control op
    // must be one, since that history is not counted.
    if !(b.controls > 0 && last && t.controls == 0) {
        let len = u32::try_from(visible).unwrap();
        for pos in 0..=len {
            for text in b.texts {
                ops.push(TextOp::Insert {
                    pos,
                    text: (*text).to_owned(),
                });
            }
        }
        for l in [1, 2] {
            for pos in 0..(len + 1).saturating_sub(l) {
                ops.push(TextOp::Delete { pos, len: l });
            }
        }
    }
    if t.controls < b.controls {
        for target in UNDO_KEYS {
            let covers = (0..t.events.len()).any(|i| {
                in_down(i)
                    && !is_control(&t.events[i].op)
                    && IntentKey {
                        author: t.events[i].author,
                        intent: t.events[i].intent,
                    } == target
            });
            if covers {
                ops.push(TextOp::Undo { target });
            }
        }
        let controls: Vec<OpId> = (0..t.events.len())
            .filter(|&i| in_down(i) && is_control(&t.events[i].op))
            .map(|i| t.events[i].id)
            .collect();
        for subset in 1u32..(1 << controls.len()) {
            let mut targets: Vec<OpId> = (0..controls.len())
                .filter(|&j| subset & (1 << j) != 0)
                .map(|j| controls[j])
                .collect();
            targets.sort_unstable();
            ops.push(TextOp::Revert { targets });
        }
    }
    ops
}

/// The events with ID `id` and operation `op`.
fn events_for(b: Bound, op: &TextOp, id: u64, parents: &Frontier) -> Vec<TextEvent> {
    let event = |author: ActorId, intent: IntentId| TextEvent {
        id: OpId::from_u64(id),
        author,
        intent,
        text_parents: parents.clone(),
        auth_deps: Frontier::root(),
        op: op.clone(),
    };
    if b.controls == 0 {
        vec![event(ActorId::from_u64(1 + id % 2), IntentId::from_u64(id))]
    } else if is_control(op) {
        let k = UNDO_KEYS[usize::try_from(id % 3).unwrap()];
        vec![event(k.author, k.intent)]
    } else {
        UNDO_KEYS
            .into_iter()
            .map(|k| event(k.author, k.intent))
            .collect()
    }
}

fn trace(events: &[TextEvent]) -> String {
    events
        .iter()
        .map(|e| format!("  {e:?}\n"))
        .collect::<String>()
}

/// The depth-first walk over delivery sequences of `tests/exhaustive.rs`:
/// every child appends one in-bound event whose parents are applied, and
/// both replicas apply it through `apply_reporting`, checked against the
/// parent node's text.
fn walk(b: Bound, t: &mut Trail, node: &Node, split: &mut usize, out: &mut Walked) {
    let k = t.events.len();
    if b.controls == 0 || t.controls > 0 {
        out.paths[k] += 1;
    }
    if k == b.target {
        return;
    }
    if k == SPLIT_DEPTH {
        let index = *split;
        *split += 1;
        if let Some((shard, of)) = b.shard
            && index % of != shard
        {
            return;
        }
    }
    for mask in 0u8..(1 << k) {
        if !is_antichain(&t.closure, mask) {
            continue;
        }
        let down = down_set(&t.closure, mask);
        let version: BTreeSet<OpId> = (0..k)
            .filter(|&i| down & (1 << i) != 0)
            .map(|i| t.events[i].id)
            .collect();
        let visible = node.model.visible_at(&version).len();
        let parents: Frontier = (0..k)
            .filter(|&i| mask & (1 << i) != 0)
            .map(|i| t.events[i].id)
            .collect();
        for op in candidates(b, t, down, visible, k + 1 == b.target) {
            for id in 1..=EVENTS as u64 {
                if t.ids.contains(&id) {
                    continue;
                }
                for event in events_for(b, &op, id, &parents) {
                    let context = || {
                        let mut all = t.events.clone();
                        all.push(event.clone());
                        trace(&all)
                    };
                    let mut model = node.model.clone();
                    model.apply(&event).unwrap();
                    let mut replicas = node.replicas.clone();
                    let mut texts = Vec::with_capacity(2);
                    for (r, optimized) in replicas.iter_mut().zip([true, false]) {
                        let stats = r.stats();
                        let (changes, after) = report_ok(r, &node.text, &event, &context);
                        let p = classify(optimized, &event, &stats, &r.stats());
                        out.tally.paths[p] += 1;
                        match event.op {
                            TextOp::Delete { .. } if changes.is_empty() => {
                                out.tally.deletes_none += 1;
                            }
                            TextOp::Delete { .. } if changes.len() >= 2 => {
                                out.tally.deletes_several += 1;
                            }
                            _ => {}
                        }
                        texts.push(after);
                    }
                    assert!(texts[0] == texts[1], "the modes disagree\n{}", context());
                    let child = Node {
                        model,
                        replicas,
                        text: texts.pop().unwrap(),
                    };
                    t.controls += usize::from(is_control(&event.op));
                    t.events.push(event);
                    t.closure.push(down | (1 << k));
                    t.ids.push(id);
                    walk(b, t, &child, split, out);
                    let event = t.events.pop().unwrap();
                    t.closure.pop();
                    t.ids.pop();
                    t.controls -= usize::from(is_control(&event.op));
                }
            }
        }
    }
}

fn run(b: Bound) -> Walked {
    let started = Instant::now();
    let mut out = Walked::default();
    let root = Node {
        model: UndoTextModel::default(),
        replicas: [EgWalkerText::new(), EgWalkerText::without_optimizations()],
        text: Vec::new(),
    };
    walk(b, &mut Trail::default(), &root, &mut 0, &mut out);
    eprintln!(
        "target {}, controls {}, shard {:?}: paths {:?}, paths {:?} per path kind, {:?}",
        b.target,
        b.controls,
        b.shard,
        out.paths,
        out.tally.paths,
        started.elapsed()
    );
    out
}

/// Every insert text of 1–2 characters over `{a, b}`.
const ALL_TEXTS: [&str; 6] = ["a", "b", "aa", "ab", "ba", "bb"];
/// One text per length.
const TEXTS: [&str; 2] = ["a", "ab"];

/// The 1a bound up to 3 events with every text: 24, 1,752 and 208,368
/// delivery paths of 1, 2 and 3 events (`TEXT_VALUE_SIZES`).
#[test]
fn every_text_history_up_to_3_events() {
    let w = run(Bound {
        target: 3,
        texts: &ALL_TEXTS,
        controls: 0,
        shard: None,
    });
    assert_eq!(w.paths, [1, 24, 1_752, 208_368, 0]);
    assert!([0, 1, 2, 5].iter().all(|&k| w.tally.paths[k] > 0));
    assert!(w.tally.deletes_none > 0 && w.tally.deletes_several > 0);
}

/// The 1a bound at 4 events with `"a"`/`"ab"`: 436,824 delivery paths in
/// the two shards of `tests/exhaustive.rs` (218,412 each).
fn text_4_events(shard: usize) {
    let w = run(Bound {
        target: 4,
        texts: &TEXTS,
        controls: 0,
        shard: Some((shard, 2)),
    });
    assert_eq!(w.paths[4], 218_412);
}

#[test]
fn every_text_history_of_4_events_shard_0() {
    text_4_events(0);
}

#[test]
fn every_text_history_of_4_events_shard_1() {
    text_4_events(1);
}

/// The U11 bound up to 3 events: 72 and 16,416 delivery paths with a
/// control op, of 2 and 3 events (`text_undo::SIZES`).
#[test]
fn every_undo_history_up_to_3_events() {
    let w = run(Bound {
        target: 3,
        texts: &TEXTS,
        controls: 2,
        shard: None,
    });
    assert_eq!(&w.paths[..4], [0, 0, 72, 16_416]);
    // A kept state needs a primary op walked after another walked event
    // without a single head between them; at 3 events with a control op
    // last, none is (the 4-event shards have them).
    assert!(
        [0, 2, 3, 4, 5].iter().all(|&k| w.tally.paths[k] > 0),
        "{:?}",
        w.tally.paths
    );
}

/// Shards of the U11 bound at 4 events: 3,067,920 delivery paths with a
/// control op in all (`text_undo::SHARD_SIZES`, by the same 16 shards).
const UNDO_SHARDS: usize = 16;
const UNDO_SHARD_PATHS: [u64; UNDO_SHARDS] = [
    182_554, 205_882, 186_554, 206_908, 183_578, 198_348, 179_966, 202_772, 180_988, 197_556,
    176_988, 196_530, 179_964, 205_090, 183_576, 200_666,
];

fn undo_4_events(shard: usize) {
    let w = run(Bound {
        target: 4,
        texts: &TEXTS,
        controls: 2,
        shard: Some((shard, UNDO_SHARDS)),
    });
    assert_eq!(w.paths[4], UNDO_SHARD_PATHS[shard]);
    assert!(w.tally.paths.iter().all(|&n| n > 0), "{:?}", w.tally.paths);
}

macro_rules! undo_shards {
    ($($n:literal: $name:ident;)*) => {$(
        #[test]
        fn $name() {
            undo_4_events($n);
        }
    )*};
}

undo_shards! {
    0: every_undo_history_of_4_events_shard_0;
    1: every_undo_history_of_4_events_shard_1;
    2: every_undo_history_of_4_events_shard_2;
    3: every_undo_history_of_4_events_shard_3;
    4: every_undo_history_of_4_events_shard_4;
    5: every_undo_history_of_4_events_shard_5;
    6: every_undo_history_of_4_events_shard_6;
    7: every_undo_history_of_4_events_shard_7;
    8: every_undo_history_of_4_events_shard_8;
    9: every_undo_history_of_4_events_shard_9;
    10: every_undo_history_of_4_events_shard_10;
    11: every_undo_history_of_4_events_shard_11;
    12: every_undo_history_of_4_events_shard_12;
    13: every_undo_history_of_4_events_shard_13;
    14: every_undo_history_of_4_events_shard_14;
    15: every_undo_history_of_4_events_shard_15;
}

// ===========================================================================
// Timing (release, ignored)
// ===========================================================================

/// The cost check of D41, run by hand:
/// `cargo test --release -p deve-crdt --test text_reporting -- --ignored
/// --nocapture`. A 500,000-character document typed as 50,000 inserts of
/// 10 characters at scattered positions on one chain (about 100,000
/// spans), then 2,000 one-character inserts in the middle, each through
/// `apply` on one replica and `apply_reporting` on a clone, compared with
/// one `visible()`. On an Apple-silicon Mac (2026-11-30): `apply` 239 ns,
/// `apply_reporting` 310 ns, `visible()` 6.1 ms per call.
#[test]
#[ignore = "release-mode timing, run by hand"]
fn timing_one_keystroke_on_a_long_document() {
    let ten: String = "abcdefghij".into();
    let mut events = Vec::new();
    let mut prev: Option<OpId> = None;
    let mut id = 0u64;
    let mut push = |pos: u32, text: &str, prev: &mut Option<OpId>| {
        id += 1;
        let e = TextEvent {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1 + id % 3),
            intent: IntentId::from_u64(id),
            text_parents: prev.iter().copied().collect(),
            auth_deps: Frontier::root(),
            op: TextOp::Insert {
                pos,
                text: text.into(),
            },
        };
        *prev = Some(e.id);
        e
    };
    for k in 0..50_000u32 {
        // Scattered positions, so the document has many spans.
        let pos = (k * 7_919) % (k * 10 + 1);
        events.push(push(pos, &ten, &mut prev));
    }
    let mut base = EgWalkerText::new();
    for e in &events {
        base.apply(e).unwrap();
    }
    let keys: Vec<TextEvent> = (0..2_000u32)
        .map(|k| push(250_000 + k, "x", &mut prev))
        .collect();
    let mut plain = base.clone();
    let mut reporting = base;
    let t = Instant::now();
    for e in &keys {
        plain.apply(e).unwrap();
    }
    let apply = t.elapsed() / 2_000;
    let mut changes = Vec::new();
    let t = Instant::now();
    for e in &keys {
        reporting.apply_reporting(e, &mut changes).unwrap();
        assert_eq!(changes.len(), 1);
    }
    let report = t.elapsed() / 2_000;
    let t = Instant::now();
    let text = reporting.visible();
    let visible = t.elapsed();
    assert_eq!(text, plain.visible());
    eprintln!(
        "{} characters, {} spans: apply {apply:?}, apply_reporting {report:?}, visible() {visible:?}",
        text.len(),
        reporting.document_spans()
    );
}
