//! P2d-1: the fallible first judgment `apply_checked` (and the text
//! kernel's `apply_reporting_checked`) against `apply` and
//! `apply_reporting` (`docs/work/2-p2d.md`, "P2d-1").
//!
//! Every test is named `apply_checked_*`, so `cargo test apply_checked_`
//! selects them (the part's acceptance command). Every comparison gives
//! the checked entries a reference `ReplayPast` computed by test code from
//! the test's own event list (`common::replay_past`), never by a kernel;
//! the critical-prefix cross-check the checked entries no longer run
//! (`reaches_all`) is made here, against that reference.

mod common;

use common::replay_past::{
    Applied, RefPast, WrongPast, asked_since, text_questions, tree_questions,
};
use common::tree_undo_fixtures::{
    create, mv, node, tree_revert, tree_undo, tree_undo_errors, tree_undo_fixtures,
};
use common::undo_fixtures::{
    delete, insert, op, revert, text_undo_errors, text_undo_fixtures, undo,
};
use common::watchdog::within;
use deve_crdt::testkit::{
    ReplayCounters, Rng, TextHistoryConfig, TextUndoConfig, TreeHistoryConfig, TreeUndoConfig,
    invalid_text_event, invalid_tree_event, random_delivery_order, text_history, text_undo_history,
    tree_history, tree_undo_history,
};
use deve_crdt::text::{EgWalkerText, TextReplica, VisibleChange, VisibleChar};
use deve_crdt::tree::{MoveTree, TreeLoad, TreeReplica};
use deve_crdt::{Event, LogCorrupt, ReplayError, ReplayPast};
use deve_model::{
    ActorId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, TextEvent, TextOp,
    TreeEvent, TreeMove, TreeOp,
};
use std::collections::{BTreeMap, BTreeSet};

const A: u64 = 1;
const B: u64 = 2;
const C: u64 = 3;
const H: u64 = 4;
const ROOT: NodeId = NodeId::ROOT;
/// First ID of generated invalid events, above every fixture's.
const NEW: u64 = 60_000_000;

type Checked = Result<Result<(), ReplayError>, LogCorrupt>;

// ----------------------------------------------------------------------
// Support
// ----------------------------------------------------------------------

type Maker = (&'static str, fn() -> EgWalkerText);

fn text_makers() -> [Maker; 3] {
    [
        ("new", EgWalkerText::new),
        ("cap3", || EgWalkerText::with_node_capacity(true, 3)),
        ("plain", EgWalkerText::without_optimizations),
    ]
}

/// Every observable of a text replica, its `Debug` rendering (the events,
/// the document, the critical prefixes and the internal state) included,
/// and both replicas' own invariant check.
fn compare_text(a: &EgWalkerText, b: &EgWalkerText, ctx: &str) {
    assert_eq!(a.visible(), b.visible(), "visible: {ctx}");
    assert_eq!(a.undone(), b.undone(), "undone: {ctx}");
    assert_eq!(a.control(), b.control(), "control: {ctx}");
    assert_eq!(
        a.applied_frontier(),
        b.applied_frontier(),
        "frontier: {ctx}"
    );
    assert_eq!(a.stats(), b.stats(), "stats: {ctx}");
    assert_eq!(a.internal_base(), b.internal_base(), "walker base: {ctx}");
    assert_eq!(
        a.internal_records(),
        b.internal_records(),
        "walker records: {ctx}"
    );
    assert_eq!(a.document_spans(), b.document_spans(), "spans: {ctx}");
    assert_eq!(format!("{a:?}"), format!("{b:?}"), "debug: {ctx}");
    a.check_invariants().unwrap();
    b.check_invariants().unwrap();
}

/// The whole `MoveTree` by `==`, and the replay count `==` ignores.
fn compare_tree(a: &MoveTree, b: &MoveTree, ctx: &str) {
    assert_eq!(a, b, "tree: {ctx}");
    assert_eq!(
        a.replayed_entries(),
        b.replayed_entries(),
        "replayed: {ctx}"
    );
}

/// A checked call walked nothing, from any source (`oracle` included),
/// and asked exactly `asked` questions.
fn assert_no_walk(before: ReplayCounters, after: ReplayCounters, asked: usize, ctx: &str) {
    assert_eq!(
        after.past_walk_steps, before.past_walk_steps,
        "checked entry walked: {ctx}"
    );
    assert_eq!(
        after.past_questions - before.past_questions,
        asked as u64,
        "questions: {ctx}"
    );
}

fn deliver<E: Event + Clone>(events: &[E], seed: u64) -> Vec<E> {
    random_delivery_order(events, &mut Rng::new(seed))
        .into_iter()
        .map(|i| events[i].clone())
        .collect()
}

fn class(e: &ReplayError) -> &'static str {
    match e {
        ReplayError::DuplicateEvent(_) => "DuplicateEvent",
        ReplayError::MissingParent { .. } => "MissingParent",
        ReplayError::OutOfRange { .. } => "OutOfRange",
        ReplayError::InsertTooLong(_) => "InsertTooLong",
        ReplayError::EmptyOperation(_) => "EmptyOperation",
        ReplayError::ReservedNode { .. } => "ReservedNode",
        ReplayError::EmptyUndo(_) => "EmptyUndo",
        ReplayError::InvalidRevert(_) => "InvalidRevert",
        ReplayError::UnknownNode { .. } => "UnknownNode",
        ReplayError::Cycle => "Cycle",
        ReplayError::CapacityExceeded(_) => "CapacityExceeded",
    }
}

fn corrupt(r: Checked, event: OpId) -> &'static str {
    match r {
        Err(e) => {
            assert_eq!(e.event, event, "LogCorrupt names the judged event");
            e.reason
        }
        Ok(answer) => panic!("expected LogCorrupt, got Ok({answer:?})"),
    }
}

fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<&str>()
        .map(|m| m.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

// ----------------------------------------------------------------------
// Equivalence on sound histories
// ----------------------------------------------------------------------

fn text_histories(seed: u64) -> [Vec<TextEvent>; 2] {
    let text = TextHistoryConfig {
        replicas: 2 + (seed % 3) as usize,
        steps: 12 + (seed % 13) as usize,
        ..Default::default()
    };
    [
        text_history(&mut Rng::new(0x2d10_0000 + seed), &text),
        text_undo_history(
            &mut Rng::new(0x2d11_0000 + seed),
            &TextUndoConfig {
                text,
                ..Default::default()
            },
        ),
    ]
}

fn tree_histories(seed: u64) -> [Vec<TreeEvent>; 2] {
    let tree = TreeHistoryConfig {
        replicas: 2 + (seed % 3) as usize,
        steps: 16 + (seed % 15) as usize,
        ..Default::default()
    };
    [
        tree_history(&mut Rng::new(0x2d12_0000 + seed), &tree),
        tree_undo_history(
            &mut Rng::new(0x2d13_0000 + seed),
            &TreeUndoConfig {
                tree,
                ..Default::default()
            },
        ),
    ]
}

/// One seed: two random text histories (one with control ops), each in a
/// random causal order, with an invalid event offered before every valid
/// one; on three replica shapes, four replicas each take every event:
/// `apply`, `apply_reporting`, `apply_checked` and
/// `apply_reporting_checked`. After every event the answers (errors
/// included), the edits, the questions asked, the walk counters and the
/// whole state must agree, and the critical prefix the checked entry
/// selects must be the reference's `k*`, which the reference past holds.
fn text_equivalence_case(seed: u64) -> (usize, usize) {
    let (mut events, mut asked_total) = (0, 0);
    for (h, history) in text_histories(seed).into_iter().enumerate() {
        let history = deliver(&history, 0x2d14_0000 + 2 * seed + h as u64);
        let mut rng = Rng::new(0x2d15_0000 + 2 * seed + h as u64);
        let mut next_id = NEW;
        let mut trials = Vec::new();
        for (i, e) in history.iter().enumerate() {
            let (bad, _) = invalid_text_event(&history[..i], &mut rng, &mut next_id);
            trials.push((bad, false));
            trials.push((e.clone(), true));
        }
        for (name, make) in text_makers() {
            let (mut plain, mut walking) = (make(), make());
            let (mut checked, mut reporting) = (make(), make());
            let mut past = RefPast::default();
            let (mut applied, mut kept) = (Applied::default(), Vec::<TextEvent>::new());
            let (mut expected, mut actual) = (Vec::new(), Vec::new());
            for (event, valid) in &trials {
                let ctx = format!("seed {seed}, history {h}, {name}, {:?}", event.id);
                let fresh = !past.knows(event.id);
                if fresh {
                    past.add_text(event);
                }
                let want = walking.apply_reporting(event, &mut expected);
                assert_eq!(want.is_ok(), *valid, "{ctx}: {want:?}");
                assert_eq!(plain.apply(event), want, "apply: {ctx}");
                if *valid {
                    // The cross-check `reaches_all` makes in `apply`: the
                    // selected `k*` is the reference's, and every event of
                    // it is in the event's replay past.
                    let parents: Vec<OpId> = event.text_parents.iter().copied().collect();
                    let k = applied.k_star(&parents);
                    assert_eq!(
                        checked.critical_prefix_for(&event.text_parents),
                        Some(k as u32),
                        "k*: {ctx}"
                    );
                    assert!(
                        kept[..k].iter().all(|o| past.in_past(event.id, o.id)),
                        "k* outside the past: {ctx}"
                    );
                }
                let (asked, before) = (past.asked.len(), checked.replay_counters());
                assert_eq!(
                    checked.apply_checked(event, &mut past),
                    Ok(want.clone()),
                    "apply_checked: {ctx}"
                );
                let questions = asked_since(&past, asked);
                if *valid {
                    assert_eq!(
                        questions,
                        text_questions(&applied, &kept, event),
                        "questions: {ctx}"
                    );
                }
                assert_no_walk(before, checked.replay_counters(), questions.len(), &ctx);
                let (asked, before) = (past.asked.len(), reporting.replay_counters());
                actual.push(VisibleChange::Delete { pos: 0, len: 1 });
                assert_eq!(
                    reporting.apply_reporting_checked(event, &mut past, &mut actual),
                    Ok(want),
                    "apply_reporting_checked: {ctx}"
                );
                assert_eq!(actual, expected, "edits: {ctx}");
                assert_eq!(asked_since(&past, asked), questions, "reporting: {ctx}");
                assert_no_walk(before, reporting.replay_counters(), questions.len(), &ctx);
                for r in [&plain, &checked, &reporting] {
                    compare_text(&walking, r, &ctx);
                }
                if *valid {
                    applied.push(event.id, &parents_of(event));
                    kept.push(event.clone());
                } else if fresh {
                    past.remove(event.id);
                }
                events += 1;
                asked_total += questions.len();
            }
        }
    }
    (events, asked_total)
}

fn parents_of(e: &TextEvent) -> Vec<OpId> {
    e.text_parents.iter().copied().collect()
}

#[test]
fn apply_checked_text_equivalence() {
    let (mut events, mut asked) = (0, 0);
    for seed in 0..24 {
        let (e, q) = within(120, move || text_equivalence_case(seed));
        events += e;
        asked += q;
    }
    assert!(asked > 0, "the histories ask questions");
    eprintln!(
        "text equivalence: 24 seeds, 48 histories, {events} events per entry, {asked} questions"
    );
}

/// The tree's counterpart of [`text_equivalence_case`]: `apply` and
/// `apply_checked` on two replicas; the questions are the cover
/// candidates, the `Revert` targets and V4's creators.
fn tree_equivalence_case(seed: u64) -> (usize, usize) {
    let (mut events, mut asked_total) = (0, 0);
    for (h, history) in tree_histories(seed).into_iter().enumerate() {
        let history = deliver(&history, 0x2d16_0000 + 2 * seed + h as u64);
        let (mut walking, mut checked) = (MoveTree::default(), MoveTree::default());
        let mut past = RefPast::default();
        let mut rng = Rng::new(0x2d17_0000 + 2 * seed + h as u64);
        let mut next_id = NEW;
        for (i, event) in history.iter().enumerate() {
            let (bad, _) = invalid_tree_event(&history, i, &mut rng, &mut next_id);
            for (event, valid) in [(&bad, false), (event, true)] {
                let ctx = format!("seed {seed}, history {h}, {:?}", event.id);
                let fresh = !past.knows(event.id);
                if fresh {
                    past.add_tree(event);
                }
                let want = walking.apply(event);
                assert_eq!(want.is_ok(), valid, "{ctx}: {want:?}");
                let (asked, before) = (past.asked.len(), checked.replay_counters());
                assert_eq!(
                    checked.apply_checked(event, &mut past),
                    Ok(want),
                    "apply_checked: {ctx}"
                );
                let questions = asked_since(&past, asked);
                if valid {
                    let mut expected = tree_questions(&history[..i], event);
                    if let TreeOp::Move(m) = &event.op {
                        if let NodeRef::Existing(child) = m.child {
                            expected.push((event.id, OpId(child.0)));
                        }
                        if !m.new_parent.is_reserved() {
                            expected.push((event.id, OpId(m.new_parent.0)));
                        }
                        expected.sort_unstable();
                    }
                    assert_eq!(questions, expected, "questions: {ctx}");
                }
                assert_no_walk(before, checked.replay_counters(), questions.len(), &ctx);
                compare_tree(&walking, &checked, &ctx);
                if !valid && fresh {
                    past.remove(event.id);
                }
                events += 1;
                asked_total += questions.len();
            }
        }
    }
    (events, asked_total)
}

#[test]
fn apply_checked_tree_equivalence() {
    let (mut events, mut asked) = (0, 0);
    for seed in 0..24 {
        let (e, q) = within(120, move || tree_equivalence_case(seed));
        events += e;
        asked += q;
    }
    assert!(asked > 0, "the histories ask questions");
    eprintln!("tree equivalence: 24 seeds, 48 histories, {events} events, {asked} questions");
}

/// The undo fixtures and the error fixtures (`common::undo_fixtures`,
/// `common::tree_undo_fixtures`), each event through `apply` and the
/// checked entries, with the same comparisons.
#[test]
fn apply_checked_fixture_equivalence() {
    within(120, || {
        for f in text_undo_fixtures() {
            for (name, make) in text_makers() {
                let (mut walking, mut checked, mut reporting) = (make(), make(), make());
                let mut past = RefPast::of_text(&f.events);
                let (mut expected, mut actual) = (Vec::new(), Vec::new());
                for e in &f.events {
                    let ctx = format!("{} {name} {:?}", f.name, e.id);
                    let want = walking.apply_reporting(e, &mut expected);
                    let before = checked.replay_counters();
                    let asked = past.asked.len();
                    assert_eq!(
                        checked.apply_checked(e, &mut past),
                        Ok(want.clone()),
                        "{ctx}"
                    );
                    let q = past.asked.len() - asked;
                    assert_no_walk(before, checked.replay_counters(), q, &ctx);
                    assert_eq!(
                        reporting.apply_reporting_checked(e, &mut past, &mut actual),
                        Ok(want),
                        "{ctx}"
                    );
                    assert_eq!(actual, expected, "{ctx}");
                    compare_text(&walking, &checked, &ctx);
                    compare_text(&walking, &reporting, &ctx);
                }
            }
        }
        for f in text_undo_errors() {
            let mut walking = EgWalkerText::new();
            for e in &f.setup {
                walking.apply(e).unwrap();
            }
            let mut checked = walking.clone();
            let mut past = RefPast::of_text(f.setup.iter().chain([&f.probe]));
            let want = walking.apply(&f.probe);
            assert_eq!(want, f.expected, "{}", f.name);
            assert_eq!(
                checked.apply_checked(&f.probe, &mut past),
                Ok(want),
                "{}",
                f.name
            );
            compare_text(&walking, &checked, &f.name);
        }
        for f in tree_undo_fixtures() {
            let (mut walking, mut checked) = (MoveTree::default(), MoveTree::default());
            let mut past = RefPast::of_tree(&f.events);
            for e in &f.events {
                let ctx = format!("{} {:?}", f.name, e.id);
                let want = walking.apply(e);
                assert_eq!(checked.apply_checked(e, &mut past), Ok(want), "{ctx}");
                compare_tree(&walking, &checked, &ctx);
            }
        }
        for f in tree_undo_errors() {
            let mut walking = MoveTree::default();
            for e in &f.setup {
                walking.apply(e).unwrap();
            }
            let mut checked = walking.clone();
            let mut past = RefPast::of_tree(f.setup.iter().chain([&f.probe]));
            let want = walking.apply(&f.probe);
            assert_eq!(want, f.expected, "{}", f.name);
            assert_eq!(
                checked.apply_checked(&f.probe, &mut past),
                Ok(want),
                "{}",
                f.name
            );
            compare_tree(&walking, &checked, &f.name);
        }
    });
}

// ----------------------------------------------------------------------
// Refusal leaves state
// ----------------------------------------------------------------------

/// Offers each probe to `r` through both checked entries: each must
/// answer `Ok(Err(e))` with `apply`'s error (taken on a clone), leave
/// the replica equal to its state before, and report no edit. Returns
/// the classes met.
fn text_refusals(
    r: &mut EgWalkerText,
    past: &RefPast,
    probes: &[TextEvent],
    ctx: &str,
) -> BTreeSet<&'static str> {
    let before = r.clone();
    let mut classes = BTreeSet::new();
    for e in probes {
        let ctx = format!("{ctx}: {e:?}");
        let want = before.clone().apply(e).expect_err("a refused probe");
        classes.insert(class(&want));
        let mut source = past.clone();
        if !source.knows(e.id) {
            source.add_text(e);
        }
        assert_eq!(
            r.apply_checked(e, &mut source),
            Ok(Err(want.clone())),
            "{ctx}"
        );
        compare_text(&before, r, &ctx);
        let mut edits = vec![VisibleChange::Delete { pos: 0, len: 1 }];
        assert_eq!(
            r.apply_reporting_checked(e, &mut source, &mut edits),
            Ok(Err(want)),
            "{ctx}"
        );
        assert!(edits.is_empty(), "{ctx}");
        compare_text(&before, r, &ctx);
    }
    classes
}

/// Every refusal class the text kernel has but `InsertTooLong` (exempt,
/// owner 2026-12-07: it needs a 4 GiB insert), on the three primary paths
/// a refusal can stop on after moving state: the fast path, a kept
/// internal state moved to the probe's version and back, and a rebuilt
/// state that is never installed.
#[test]
fn apply_checked_text_refusal_leaves_state() {
    within(60, || {
        let mut all = BTreeSet::new();
        for optimized in [true, false] {
            // Kept state: two heads after a control op.
            let setup = [
                insert(1, A, 1, &[], 0, "ab"),
                insert(2, B, 2, &[], 0, "x"),
                undo(3, C, 3, &[2], B, 2),
            ];
            let mut r = EgWalkerText::with_node_capacity(optimized, 3);
            let past = RefPast::of_text(&setup);
            for e in &setup {
                r.apply_checked(e, &mut past.clone()).unwrap().unwrap();
            }
            assert!(r.internal_base().is_some(), "a kept internal state");
            r.set_capacity_limit(6);
            let probes = [
                insert(1, A, 4, &[], 0, "dup"),
                insert(4, A, 4, &[90, 91], 0, "q"),
                insert(4, A, 4, &[1], 0, ""),
                delete(4, A, 4, &[1], 0, 0),
                insert(4, A, 4, &[1], 3, "q"),
                delete(4, A, 4, &[1], 1, 2),
                insert(4, A, 4, &[1], 0, "abc"),
                undo(4, C, 4, &[1], B, 2),
                revert(4, C, 4, &[1], &[]),
                revert(4, C, 4, &[1, 3], &[3, 3]),
                revert(4, C, 4, &[1, 3], &[3, 2]),
                revert(4, C, 4, &[1, 3], &[2]),
                revert(4, C, 4, &[1], &[99]),
                revert(4, C, 4, &[1], &[3]),
            ];
            let ctx = format!("kept, optimized {optimized}");
            all.extend(text_refusals(&mut r, &past, &probes, &ctx));
            // After the refusals the replica still takes the next event
            // exactly as `apply` does.
            let next = revert(4, C, 4, &[1, 3], &[3]);
            let mut source = past.clone();
            source.add_text(&next);
            let mut expected = r.clone();
            expected.apply(&next).unwrap();
            r.apply_checked(&next, &mut source).unwrap().unwrap();
            compare_text(&expected, &r, &ctx);
        }
        // The fast path: a single head, the probe at it.
        let first = insert(1, A, 1, &[], 0, "ab");
        let past = RefPast::of_text([&first]);
        let mut r = EgWalkerText::new();
        r.apply_checked(&first, &mut past.clone()).unwrap().unwrap();
        r.set_capacity_limit(4);
        let probes = [
            insert(2, A, 2, &[1], 3, "q"),
            delete(2, A, 2, &[1], 2, 1),
            insert(2, A, 2, &[1], 0, "qq"),
        ];
        all.extend(text_refusals(&mut r, &past, &probes, "fast"));
        // A rebuild: no kept state, a probe concurrent with the head.
        let events = [insert(1, A, 1, &[], 0, "ab"), insert(2, A, 2, &[1], 0, "c")];
        let past = RefPast::of_text(&events);
        let mut r = EgWalkerText::new();
        for e in &events {
            r.apply_checked(e, &mut past.clone()).unwrap().unwrap();
        }
        assert_eq!(r.internal_base(), None, "no kept internal state");
        r.set_capacity_limit(5);
        let probes = [
            insert(3, A, 3, &[1], 3, "q"),
            delete(3, A, 3, &[1], 1, 2),
            insert(3, A, 3, &[1], 0, "qq"),
        ];
        let stats = r.stats();
        all.extend(text_refusals(&mut r, &past, &probes, "rebuild"));
        assert_eq!(r.stats(), stats);
        let want: BTreeSet<_> = [
            "CapacityExceeded",
            "DuplicateEvent",
            "EmptyOperation",
            "EmptyUndo",
            "InvalidRevert",
            "MissingParent",
            "OutOfRange",
        ]
        .into();
        assert_eq!(all, want);
    });
}

/// Every refusal class of the tree kernel, each through `apply_checked`,
/// leaves the `MoveTree` equal (`==`, the whole state) to a clone taken
/// before; and the tree error fixtures.
#[test]
fn apply_checked_tree_refusal_leaves_state() {
    within(60, || {
        let setup = [
            create(1, A, 1, &[], ROOT, "a"),
            create(2, B, 2, &[], ROOT, "b"),
            tree_undo(3, C, 3, &[2], B, 2),
        ];
        let probes = [
            mv(1, A, 4, &[], ROOT, node(1), "duplicate"),
            mv(4, A, 4, &[90, 91], node(1), ROOT, "missing parent"),
            mv(4, A, 4, &[1], ROOT, node(1), "reserved child"),
            mv(4, A, 4, &[1], node(2), ROOT, "child outside past"),
            mv(4, A, 4, &[1], node(1), node(2), "parent outside past"),
            mv(4, A, 4, &[1], node(99), ROOT, "child never created"),
            mv(4, A, 4, &[1, 3], node(1), node(3), "parent not a creation"),
            tree_undo(4, A, 4, &[1], B, 2),
            tree_undo(4, A, 4, &[1], C, 77),
            tree_revert(4, A, 4, &[1], &[]),
            tree_revert(4, A, 4, &[1, 3], &[3, 3]),
            tree_revert(4, A, 4, &[1, 3], &[3, 2]),
            tree_revert(4, A, 4, &[1, 3], &[2]),
            tree_revert(4, A, 4, &[1], &[99]),
            tree_revert(4, A, 4, &[1], &[3]),
        ];
        let past = RefPast::of_tree(&setup);
        let mut tree = MoveTree::default();
        for e in &setup {
            tree.apply_checked(e, &mut past.clone()).unwrap().unwrap();
        }
        let before = tree.clone();
        let mut classes = BTreeSet::new();
        for e in &probes {
            let want = before.clone().apply(e).expect_err("a refused probe");
            classes.insert(class(&want));
            let mut source = past.clone();
            if !source.knows(e.id) {
                source.add_tree(e);
            }
            assert_eq!(tree.apply_checked(e, &mut source), Ok(Err(want)), "{e:?}");
            compare_tree(&before, &tree, &format!("{e:?}"));
        }
        let want: BTreeSet<_> = [
            "DuplicateEvent",
            "EmptyUndo",
            "InvalidRevert",
            "MissingParent",
            "ReservedNode",
            "UnknownNode",
        ]
        .into();
        assert_eq!(classes, want);
        for f in tree_undo_errors() {
            let mut tree = MoveTree::default();
            for e in &f.setup {
                tree.apply(e).unwrap();
            }
            let before = tree.clone();
            let mut past = RefPast::of_tree(f.setup.iter().chain([&f.probe]));
            assert_eq!(
                tree.apply_checked(&f.probe, &mut past),
                Ok(f.expected.clone()),
                "{}",
                f.name
            );
            if f.expected.is_err() {
                compare_tree(&before, &tree, &f.name);
            }
        }
    });
}

// ----------------------------------------------------------------------
// No walk
// ----------------------------------------------------------------------

/// A1's chain case (`docs/work/2-p2d.md`, "Scope", A1): a tree `Revert`
/// of an old `Undo` after a causal chain of `N` ops. Through
/// `apply_checked`: no walk step from any source and one question, at
/// every `N`. Through `apply` (the control): the `Revert` source walks
/// the chain, `N − 1` steps.
#[test]
fn apply_checked_no_walk_revert_chain() {
    // Every N is measured before any assertion, so a failure shows how the
    // counts grow with N.
    let mut rows = Vec::new();
    for n in [10, 100, 1_000, 10_000] {
        rows.push(within(300, move || {
            let first = create(1, A, 1, &[], ROOT, "old");
            let old_undo = tree_undo(2, A, 2, &[1], A, 1);
            let mut tree = MoveTree::default();
            let mut past = RefPast::of_tree([&first, &old_undo]);
            tree.apply(&first).unwrap();
            tree.apply(&old_undo).unwrap();
            for i in 3..=n {
                let e = create(i, B, i, &[i - 1], ROOT, "chain");
                past.add_tree(&e);
                tree.apply(&e).unwrap();
            }
            let e = tree_revert(n + 1, A, n + 1, &[n], &[2]);
            past.add_tree(&e);
            let before = tree.replay_counters();
            let mut walking = tree.clone();
            assert_eq!(tree.apply_checked(&e, &mut past), Ok(Ok(())));
            assert_eq!(walking.apply(&e), Ok(()));
            compare_tree(&walking, &tree, &format!("N = {n}"));
            let (checked, walked) = (tree.replay_counters(), walking.replay_counters());
            let checked_steps = checked.past_walk_steps.total() - before.past_walk_steps.total();
            let questions = checked.past_questions - before.past_questions;
            let steps = walked.past_walk_steps.revert - before.past_walk_steps.revert;
            let control_questions = walked.past_questions - before.past_questions;
            eprintln!(
                "tree Revert chain, N = {n}: apply_checked {checked_steps} walk steps, \
                 {questions} question(s); apply {steps} Revert walk steps"
            );
            (
                n,
                checked_steps,
                questions,
                past.asked == vec![(e.id, op(2))],
                steps,
                control_questions,
            )
        }));
    }
    for (n, checked_steps, questions, asked_target, steps, control_questions) in rows {
        assert_eq!(checked_steps, 0, "checked entry walked at N = {n}");
        assert_eq!(questions, 1, "N = {n}");
        assert!(asked_target, "the one question is (R, U) at N = {n}");
        assert_eq!(steps, n - 1, "the control walks the chain at N = {n}");
        assert_eq!(control_questions, 0, "N = {n}");
    }
}

/// The other walk sources at the same `N`, each judged once through the
/// checked entries and once through `apply`:
///
/// - text, an `Undo` whose cover needs the past: `R`, a concurrent root
///   `C0` (so every later `k*` is the empty prefix), a chain of `N`
///   inserts after `R`, then `Undo(intent(R))` after the chain;
/// - text, a `Revert` of an old `Undo` in the same shape;
/// - tree, V4: a node created, a chain of `N` creations, then a move of
///   the first node after the chain.
///
/// The text chain is built through `apply_admitted`, so the debug oracle
/// does not make the setup quadratic. `N = 10⁴` runs in release builds
/// only. The judgments rebuild nothing and take milliseconds; in debug
/// builds the setup (the walker's debug scan `has_right_child_by_scan`,
/// `O(N)` per insert of the chain, a scan of the sequence, not a past
/// walk) and the state comparison (`check_invariants` recomputes the
/// walker's invariants) take about 17 s and 67 s per text case at
/// `N = 10⁴` (measured, 2026-12-10).
#[test]
fn apply_checked_no_walk_chain_sources() {
    let sizes: &[u64] = if cfg!(debug_assertions) {
        &[10, 100, 1_000]
    } else {
        &[10, 100, 1_000, 10_000]
    };
    for &n in sizes {
        within(600, move || {
            for kind in ["cover", "revert"] {
                let mut events = vec![
                    insert(1, A, 1, &[], 0, "r"),
                    insert(2, B, 2, &[], 0, "c"),
                    undo(3, C, 3, &[1], A, 1),
                ];
                let mut tip = 3;
                for i in 4..4 + n {
                    events.push(insert(i, B, i, &[tip], 0, "x"));
                    tip = i;
                }
                let last = match kind {
                    "cover" => undo(tip + 1, H, tip + 1, &[tip], A, 1),
                    _ => revert(tip + 1, H, tip + 1, &[tip], &[3]),
                };
                let mut past = RefPast::of_text(events.iter().chain([&last]));
                let clock = std::time::Instant::now();
                let mut text = EgWalkerText::new();
                for e in &events {
                    text.apply_admitted(e, &mut past).unwrap();
                }
                let setup = clock.elapsed();
                let rebuilds = text.stats().rebuilds;
                let asked = past.asked.len();
                let (mut walking, mut reporting) = (text.clone(), text.clone());
                let before = text.replay_counters();
                let clock = std::time::Instant::now();
                assert_eq!(text.apply_checked(&last, &mut past), Ok(Ok(())));
                let judged = clock.elapsed();
                assert_eq!(past.asked.len() - asked, 1, "{kind}");
                assert_no_walk(before, text.replay_counters(), 1, kind);
                let mut edits = Vec::new();
                assert_eq!(
                    reporting.apply_reporting_checked(&last, &mut past, &mut edits),
                    Ok(Ok(()))
                );
                assert_no_walk(before, reporting.replay_counters(), 1, kind);
                let clock = std::time::Instant::now();
                walking.apply(&last).unwrap();
                let walked = clock.elapsed();
                let clock = std::time::Instant::now();
                compare_text(&walking, &text, kind);
                compare_text(&walking, &reporting, kind);
                let compared = clock.elapsed();
                let w = walking.replay_counters().past_walk_steps;
                let steps = match kind {
                    "cover" => w.cover - before.past_walk_steps.cover,
                    _ => w.revert - before.past_walk_steps.revert,
                };
                eprintln!(
                    "text {kind} chain, N = {n}: checked 0 walk steps, 1 question; \
                     apply {steps} {kind} walk steps; setup {setup:?}, \
                     apply_checked {judged:?}, rebuilds in apply_checked {}, \
                     apply {walked:?}, state comparison {compared:?}",
                    text.stats().rebuilds - rebuilds
                );
                assert!(steps > n, "the control walks the chain: {steps} at N = {n}");
            }
            let mut tree = MoveTree::default();
            tree.apply(&create(1, A, 1, &[], ROOT, "x")).unwrap();
            let mut past = RefPast::default();
            past.add(op(1), []);
            for i in 2..=n + 1 {
                let e = create(i, B, i, &[i - 1], ROOT, "chain");
                past.add_tree(&e);
                tree.apply(&e).unwrap();
            }
            let last = mv(n + 2, A, n + 2, &[n + 1], node(1), node(n + 1), "moved");
            past.add_tree(&last);
            let before = tree.replay_counters();
            let mut walking = tree.clone();
            assert_eq!(tree.apply_checked(&last, &mut past), Ok(Ok(())));
            assert_eq!(past.asked, vec![(last.id, op(1)), (last.id, op(n + 1))]);
            assert_no_walk(before, tree.replay_counters(), 2, "V4");
            walking.apply(&last).unwrap();
            compare_tree(&walking, &tree, "V4");
            let steps = walking.replay_counters().past_walk_steps.v4 - before.past_walk_steps.v4;
            eprintln!(
                "tree V4 chain, N = {n}: checked 0 walk steps, 2 questions; apply {steps} V4 walk steps"
            );
            assert!(
                steps >= n,
                "the control walks the chain: {steps} at N = {n}"
            );
        });
    }
}

/// The debug oracle: a text append whose only parent is an earlier insert,
/// with a concurrent event so that `latest_critical` tests a prefix the
/// parents do not hold. Through either checked entry no step of any
/// source; through `apply`, in debug builds, the `oracle` source walks
/// (`docs/work/2-p2d.md`, "The kernels' debug walks").
#[test]
fn apply_checked_no_walk_debug_oracle() {
    within(60, || {
        let events = [
            insert(1, A, 1, &[], 0, "a"),
            insert(2, B, 2, &[1], 1, "b"),
            insert(3, C, 3, &[], 0, "c"),
        ];
        let next = insert(4, A, 4, &[2], 2, "d");
        let mut past = RefPast::of_text(events.iter().chain([&next]));
        let mut walking = EgWalkerText::new();
        for e in &events {
            walking.apply(e).unwrap();
        }
        let (mut checked, mut reporting) = (walking.clone(), walking.clone());
        let before = walking.replay_counters();
        assert_eq!(checked.apply_checked(&next, &mut past), Ok(Ok(())));
        assert_no_walk(before, checked.replay_counters(), 0, "apply_checked");
        assert_eq!(
            reporting.apply_reporting_checked(&next, &mut past, &mut Vec::new()),
            Ok(Ok(()))
        );
        assert_no_walk(before, reporting.replay_counters(), 0, "reporting");
        walking.apply(&next).unwrap();
        compare_text(&walking, &checked, "oracle");
        let oracle =
            walking.replay_counters().past_walk_steps.oracle - before.past_walk_steps.oracle;
        eprintln!("text append: checked entries 0 walk steps; apply oracle {oracle} steps");
        if cfg!(debug_assertions) {
            assert!(
                oracle > 0,
                "the control: apply runs the oracle in debug builds"
            );
        } else {
            assert_eq!(oracle, 0);
        }
    });
}

// ----------------------------------------------------------------------
// The counters
// ----------------------------------------------------------------------

/// `ReplayCounters` are cumulative over every entry, refusals and
/// corruption included: around each call the difference is that call's
/// count, and it is never lost by a later call.
#[test]
fn apply_checked_counters_cumulative() {
    within(60, || {
        let walk = |c: ReplayCounters| c.past_walk_steps.total();
        let created = create(1, A, 1, &[], ROOT, "x");
        let undone = tree_undo(2, A, 2, &[1], A, 1);
        let outside = tree_revert(3, A, 3, &[1], &[2]);
        let later = tree_revert(4, A, 4, &[], &[2]);
        let mut past = WrongPast::default();
        for e in [&created, &undone, &outside, &later] {
            past.exact.add_tree(e);
        }
        past.set(later.id, op(2), true);
        let mut tree = MoveTree::default();
        let mut seen = vec![tree.replay_counters()];
        tree.apply(&created).unwrap();
        seen.push(tree.replay_counters());
        tree.apply(&undone).unwrap();
        seen.push(tree.replay_counters());
        // A walking refusal keeps the steps it walked.
        assert_eq!(tree.apply(&outside), Err(ReplayError::InvalidRevert(op(3))));
        seen.push(tree.replay_counters());
        // A checked refusal: one question, no step.
        assert_eq!(
            tree.apply_checked(&outside, &mut past),
            Ok(Err(ReplayError::InvalidRevert(op(3))))
        );
        seen.push(tree.replay_counters());
        // A checked call that answers `LogCorrupt` still counts.
        let mut broken = tree.clone();
        assert_eq!(
            corrupt(broken.apply_checked(&later, &mut past), later.id),
            "tree revert: target Lamport order"
        );
        let after_corrupt = broken.replay_counters();
        let steps: Vec<u64> = seen.windows(2).map(|w| walk(w[1]) - walk(w[0])).collect();
        let questions: Vec<u64> = seen
            .windows(2)
            .map(|w| w[1].past_questions - w[0].past_questions)
            .collect();
        eprintln!("tree per call: walk steps {steps:?}, questions {questions:?}");
        assert!(steps[1] > 0, "the Undo's cover walk");
        assert!(steps[2] > 0, "the refused Revert's walk is kept");
        assert_eq!(
            seen[3].past_walk_steps.revert - seen[2].past_walk_steps.revert,
            steps[2]
        );
        assert_eq!((steps[3], questions[3]), (0, 1), "the checked refusal");
        assert_eq!(walk(after_corrupt), walk(seen[4]));
        assert_eq!(after_corrupt.past_questions, seen[4].past_questions + 1);
        assert!(seen.windows(2).all(|w| w[1].judgments >= w[0].judgments));
        assert_eq!(
            walk(*seen.last().unwrap()),
            steps.iter().sum::<u64>(),
            "the sum of the per-call differences"
        );

        // Text: the oracle on `apply` and `apply_reporting`, nothing on
        // the checked entries or `apply_admitted`.
        let events = [
            insert(1, A, 1, &[], 0, "a"),
            insert(2, B, 2, &[], 0, "b"),
            insert(3, A, 3, &[1], 1, "c"),
            insert(4, B, 4, &[2], 1, "d"),
            insert(5, A, 5, &[3], 2, "e"),
        ];
        let mut past = RefPast::of_text(&events);
        let mut text = EgWalkerText::new();
        let mut seen = vec![text.replay_counters()];
        text.apply(&events[0]).unwrap();
        seen.push(text.replay_counters());
        text.apply_admitted(&events[1], &mut past).unwrap();
        seen.push(text.replay_counters());
        text.apply_reporting(&events[2], &mut Vec::new()).unwrap();
        seen.push(text.replay_counters());
        text.apply_checked(&events[3], &mut past).unwrap().unwrap();
        seen.push(text.replay_counters());
        text.apply_reporting_checked(&events[4], &mut past, &mut Vec::new())
            .unwrap()
            .unwrap();
        seen.push(text.replay_counters());
        let steps: Vec<u64> = seen.windows(2).map(|w| walk(w[1]) - walk(w[0])).collect();
        eprintln!(
            "text per call (apply, admitted, reporting, checked, reporting checked): {steps:?}"
        );
        assert_eq!((steps[1], steps[3], steps[4]), (0, 0, 0));
        if cfg!(debug_assertions) {
            assert!(steps[2] > 0, "apply_reporting runs the oracle");
        }
        assert_eq!(walk(*seen.last().unwrap()), steps.iter().sum::<u64>());
    });
}

/// Why a wrong answer about one **move**, one creator or one target leaves a
/// tree replica well formed (inferred, from `tree/moveop.rs`), and what a
/// later call can still find. Since D114 a cover of more than eight moves is
/// kept by its length, so a wrong answer about one of its moves can surface
/// later as `LogCorrupt`, or never:
/// [`apply_checked_tree_wrong_member_of_a_long_cover`]. One about an earlier
/// **`Undo`** brings in all that it covers:
/// [`apply_checked_tree_wrong_inherited_cover`].
///
/// - A membership answer decides three things a tree replica keeps: the
///   moves an `Undo` covers (`cover`), whether a `Revert` is accepted
///   (`check_revert`), and, on the checked entry, whether a move is
///   accepted (V4: a wrong "yes" keeps a move `apply` refuses). The
///   trusted entry asks nothing for V4.
/// - Whatever the answers, every judgment keeps, beside them, the facts
///   later steps need: a covered op is a registered move of the target
///   intent (`by_intent`); a `Revert` target is a registered control op
///   (`control(t)`); a move's new parent (unless reserved) and its
///   existing child are nodes whose creator is a registered `Create` (a
///   `NodeRef::New` child is the exception: the current event creates it,
///   so no answer is asked about it); and each has a Lamport number below
///   the judged event's (the three Lamport guards).
///   These are exactly what a legal history gives; causality beyond them
///   is used again in one place only: a cover of more than eight moves is
///   kept by its length (D114), and when a late move breaks its order, a
///   pass over the parents finds it again. A length that differs is
///   `LogCorrupt`.
/// - Every other step depends only on those facts: `record_revert` looks
///   up registered controls (`tree list: target control lookup`);
///   `propagate` pops the greatest timestamp first and pushes only
///   smaller ones (the Lamport guards), so it ends; `replay_prefix`
///   undoes and redoes logged moves, and `do_op` takes any child and
///   parent (a node under one that is not placed just hangs there; the
///   ancestor walk stops at a node with no entry) and skips a move that
///   would make a cycle, so `is_ancestor` meets no cycle; `cover` reads
///   only registered moves (`tree cover: move missing`).
///
/// So such a wrong answer changes which registered ops a control op lists,
/// or which moves are kept, not whether the replica's structure holds. Later
/// calls judge with a wrong state (P2c's owner item 4, not detectable without
/// re-validation). With covers of up to eight moves they find nothing broken;
/// with a longer one they may, by its length. Unlike text, the tree has no
/// position arithmetic that a wrong list can push past the document.
///
/// This test shows it on one case: `U` covers a concurrent move of its
/// target intent under a wrong "yes" (a cover `apply` would not
/// make), so move 3 is undone and the node is `n` where the sound replica
/// has `b`. Then a `Revert` of `U`, a move, a second `Undo`, a `Revert`
/// of the `Revert` and a join through `apply_checked` with an exact past
/// are each accepted (`Ok(Ok(()))`) on both replicas; after the first
/// `Revert`, neither undoes move 3 and the node is `b` on both. The continuation property
/// tallies the same on random histories (no later tree `LogCorrupt`).
#[test]
fn apply_checked_tree_wrong_cover_consumed_later() {
    within(60, || {
        let load = [
            create(1, A, 1, &[], ROOT, "n"),
            mv(2, A, 7, &[1], node(1), ROOT, "a"),
            mv(3, A, 7, &[1], node(1), ROOT, "b"),
            tree_undo(4, B, 4, &[2], A, 7),
        ];
        let follow = [
            tree_revert(5, B, 5, &[3, 4], &[4]),
            mv(6, C, 6, &[5], node(1), ROOT, "c"),
            tree_undo(7, C, 7, &[6], A, 7),
            tree_revert(8, B, 8, &[7], &[5]),
            create(9, C, 9, &[8], node(1), "j"),
        ];
        let mut wrong = WrongPast::default();
        for e in load.iter().chain(&follow) {
            wrong.exact.add_tree(e);
        }
        assert!(!wrong.exact.in_past(op(4), op(3)), "3 is concurrent with U");
        wrong.set(op(4), op(3), true);
        let (mut sound, mut broken) = (MoveTree::default(), MoveTree::default());
        for e in &load {
            sound.apply_admitted(e, &mut wrong.exact).unwrap();
            broken
                .apply_admitted(e, &mut wrong)
                .expect("the wrong cover loads");
        }
        assert_ne!(sound, broken, "the wrong cover changed the replica");
        let undone = |t: &MoveTree| -> Vec<OpId> { t.undone().into_iter().map(|u| u.op).collect() };
        let name = |t: &MoveTree| t.nodes()[&node(1)].name.clone();
        // Moves 2 and 3 share a Lamport number; 3 is later by ID, so it
        // names the node when it is not undone.
        assert_eq!((undone(&sound), name(&sound)), (vec![op(2)], "b".into()));
        assert_eq!(
            (undone(&broken), name(&broken)),
            (vec![op(2), op(3)], "n".into()),
            "the wrong cover undoes move 3 too"
        );
        for (i, e) in follow.iter().enumerate() {
            assert_eq!(
                sound.apply_checked(e, &mut wrong.exact),
                Ok(Ok(())),
                "sound: {e:?}"
            );
            assert_eq!(
                broken.apply_checked(e, &mut wrong.exact),
                Ok(Ok(())),
                "broken: {e:?}"
            );
            if i == 0 {
                // The `Revert` of `U` consumes the wrong cover: neither
                // side undoes move 3, and the node is `b` again.
                for t in [&sound, &broken] {
                    assert_eq!((undone(t), name(t)), (vec![], "b".into()));
                }
            }
        }
    });
}

/// A wrong answer about one move of a long cover, with no earlier `Undo`
/// (the second Codex review of 2026-12-25, finding 1). The cover is kept by
/// its newest move and its length, and a late move that sorts inside it makes
/// a later event find it again in the graph.
///
/// - **A wrong "yes".** Eight moves in a line, one beside them, and `U` undoes
///   the line. Nine moves are stored. The graph gives eight, so the `Revert`
///   of `U` and the end of a load answer `LogCorrupt`.
/// - **A wrong "no".** Ten moves in a line, then one of another intent, then
///   `U`, which leaves out the tenth. The pass ends its list at the ninth,
///   the newest it knows, and finds nine. Nobody notices that the tenth is
///   missing.
#[test]
fn apply_checked_tree_wrong_member_of_a_long_cover() {
    const X: u64 = 20;
    const U: u64 = 30;
    const LATE: u64 = 40;
    const R: u64 = 41;
    within(60, || {
        let undone = |t: &MoveTree| -> Vec<OpId> { t.undone().into_iter().map(|u| u.op).collect() };
        let line = |n: u64| -> Vec<TreeEvent> {
            let parent = |i: u64| -> Vec<u64> { (i > 1).then(|| i - 1).into_iter().collect() };
            let one = |i| create(i, A, 7, &parent(i), ROOT, "one");
            (1..=n).map(one).collect()
        };
        let late = create(LATE, A, 7, &[], ROOT, "late");
        let cancel = tree_revert(R, A, 51, &[U], &[U]);
        // The replica and the load of `events` and then `late`, with the wrong
        // answer `wrong` about `about`.
        let build = |events: &[TreeEvent], about: u64, wrong: bool| {
            let mut past = WrongPast::default();
            for e in events.iter().chain([&late, &cancel]) {
                past.exact.add_tree(e);
            }
            assert_eq!(past.exact.in_past(op(U), op(about)), !wrong);
            past.set(op(U), op(about), wrong);
            let (mut sound, mut broken) = (MoveTree::default(), MoveTree::default());
            let mut load = TreeLoad::default();
            for e in events {
                sound.apply_checked(e, &mut past.exact).unwrap().unwrap();
                broken.apply_checked(e, &mut past).unwrap().unwrap();
                load.apply_admitted(e, &mut past).unwrap();
            }
            // Before the late move, the load notices nothing.
            assert!(load.finish().unwrap() == broken);
            let stored = (undone(&sound).len(), undone(&broken).len());
            for tree in [&mut sound, &mut broken] {
                assert_eq!(tree.apply_checked(&late, &mut past.exact), Ok(Ok(())));
            }
            let mut load = TreeLoad::default();
            for e in events.iter().chain([&late]) {
                load.apply_admitted(e, &mut past).unwrap();
            }
            assert_eq!(sound.apply_checked(&cancel, &mut past.exact), Ok(Ok(())));
            assert_eq!(undone(&sound), vec![]);
            (stored, broken, load, past)
        };
        let mut events = line(8);
        events.push(create(X, A, 7, &[], ROOT, "beside"));
        events.push(tree_undo(U, A, 50, &[8], A, 7));
        let (stored, mut broken, load, mut past) = build(&events, X, true);
        assert_eq!(stored, (8, 9));
        assert_eq!(
            corrupt(broken.apply_checked(&cancel, &mut past.exact), op(R)),
            "tree cover: length of a stored cover"
        );
        let error = load.finish().unwrap_err();
        assert_eq!(
            (error.event, error.reason),
            (op(U), "tree cover: length of a stored cover")
        );

        let mut events = line(10);
        events.push(create(11, A, 100, &[10], ROOT, "between"));
        events.push(tree_undo(U, A, 50, &[11], A, 7));
        let (stored, mut broken, load, mut past) = build(&events, 10, false);
        assert_eq!(stored, (10, 9));
        let nine: Vec<OpId> = (1..=9).map(op).collect();
        assert_eq!(undone(&broken), nine);
        assert!(load.finish().unwrap() == broken);
        assert_eq!(broken.apply_checked(&cancel, &mut past.exact), Ok(Ok(())));
        assert_eq!(undone(&broken), vec![]);
    });
}

/// One wrong "yes" about an earlier `Undo` stands for all that it covers
/// (D114; the Codex review of 2026-12-25, B2). This records what happens
/// then. It does not say that it should.
///
/// Branch one: nine moves of one intent, `U` undoes them, a `Revert` cancels
/// `U`. Branch two: ten moves, only the tenth of that intent, and `V` undoes
/// the intent there. `V` covers one move. With a wrong "yes" for `(V, U)` it
/// takes over the nine of the other branch too.
///
/// - The replica loads, live and through a `TreeLoad`.
/// - A `Revert` of `V` cancels the same wrong cover, and nothing is noticed.
/// - After a concurrent move that sorts among them, the length no longer
///   fits the graph: the `Revert` of `V`, or the end of a load, answers
///   `LogCorrupt`.
/// - Where `V`'s branch has no move of the intent, `V` is accepted, and an
///   exact past refuses it (`EmptyUndo`).
#[test]
fn apply_checked_tree_wrong_inherited_cover() {
    const U: u64 = 10;
    const V: u64 = 31;
    /// The two branches, `V` last. The tenth move of the second is of
    /// `intent`.
    fn branches(intent: u64) -> Vec<TreeEvent> {
        let parent =
            |i: u64, first: u64| -> Vec<u64> { (i > first).then(|| i - 1).into_iter().collect() };
        let mut events: Vec<TreeEvent> = (1..=9)
            .map(|i| create(i, A, 7, &parent(i, 1), ROOT, "one"))
            .collect();
        events.push(tree_undo(U, A, 50, &[9], A, 7));
        events.push(tree_revert(11, A, 51, &[U], &[U]));
        events.extend((21..=30).map(|i| {
            let own = if i == 30 { intent } else { 100 + i };
            create(i, A, own, &parent(i, 21), ROOT, "two")
        }));
        events.push(tree_undo(V, A, 52, &[30], A, 7));
        events
    }
    fn source(events: &[TreeEvent]) -> WrongPast {
        let mut past = WrongPast::default();
        for e in events {
            past.exact.add_tree(e);
        }
        past.set(op(V), op(U), true);
        past
    }
    let undone = |t: &MoveTree| -> Vec<OpId> { t.undone().into_iter().map(|u| u.op).collect() };
    within(60, move || {
        let events = branches(7);
        let cancel = tree_revert(41, A, 53, &[V], &[V]);
        // Of the same intent, with no parents: Lamport number 1.
        let late = create(40, A, 7, &[], ROOT, "late");
        let mut all = events.clone();
        all.extend([late.clone(), cancel.clone()]);
        let mut past = source(&all);
        let (mut sound, mut broken) = (MoveTree::default(), MoveTree::default());
        let mut load = TreeLoad::default();
        for e in &events {
            sound.apply_checked(e, &mut past.exact).unwrap().unwrap();
            broken.apply_checked(e, &mut past).unwrap().unwrap();
            load.apply_admitted(e, &mut past).unwrap();
        }
        assert!(load.finish().unwrap() == broken);
        assert_eq!(undone(&sound), vec![op(30)]);
        let wrong: Vec<OpId> = (1..=9).chain([30]).map(op).collect();
        assert_eq!(undone(&broken), wrong);

        let mut unnoticed = broken.clone();
        assert_eq!(
            unnoticed.apply_checked(&cancel, &mut past.exact),
            Ok(Ok(()))
        );
        assert_eq!(undone(&unnoticed), vec![]);

        for tree in [&mut sound, &mut broken] {
            assert_eq!(tree.apply_checked(&late, &mut past.exact), Ok(Ok(())));
        }
        assert_eq!(sound.apply_checked(&cancel, &mut past.exact), Ok(Ok(())));
        assert_eq!(
            corrupt(broken.apply_checked(&cancel, &mut past.exact), op(41)),
            "tree cover: length of a stored cover"
        );
        let mut load = TreeLoad::default();
        for e in events.iter().chain([&late]) {
            load.apply_admitted(e, &mut past).unwrap();
        }
        let error = load.finish().unwrap_err();
        assert_eq!(
            (error.event, error.reason),
            (op(V), "tree cover: length of a stored cover")
        );

        // Nothing of the intent in `V`'s past.
        let events = branches(130);
        let (last, before) = events.split_last().unwrap();
        let mut past = source(&events);
        let mut tree = MoveTree::default();
        for e in before {
            tree.apply_checked(e, &mut past.exact).unwrap().unwrap();
        }
        let refused = Ok(Err(ReplayError::EmptyUndo(op(V))));
        assert_eq!(tree.clone().apply_checked(last, &mut past.exact), refused);
        assert_eq!(tree.apply_checked(last, &mut past), Ok(Ok(())));
    });
}

/// A wrong answer about one delete of a long cover, in a text. The tree's
/// form is [`apply_checked_tree_wrong_member_of_a_long_cover`]. Here the order
/// is that of arrival, so no later op changes what a length check will
/// find. Other checks depend on how the history continues.
///
/// An insert, something beside it so that every question is asked, a delete
/// of another intent, then deletes of one intent in a line, which `U` undoes
/// and a `Revert` cancels.
///
/// - **A wrong "yes"** about an insert beside the line, or about a delete
///   whose character nothing but the undone line deletes in the past of `U`:
///   `U` is an error at once.
/// - **A wrong "yes"** about a delete whose character the other intent also
///   deletes there passes the length check if the line and the wrong one are
///   all of the intent. Merging the wrong one's branch still fails at
///   `shift`. With one more delete rightly left out, the `Revert` finds 65
///   for 66 and answers `LogCorrupt`.
/// - **A wrong "no"** about a delete in the middle: 66 for 65, `LogCorrupt`.
///   About the newest or oldest one it moves the stored end, so that the
///   length check misses the error.
#[test]
fn apply_checked_text_wrong_member_of_a_long_cover() {
    const X: u64 = 101;
    const Y: u64 = 102;
    const U: u64 = 200;
    const R: u64 = 201;
    // `line` deletes, from op 4 on; `beside` arrive after the first of them.
    // How many ops the replica then calls undone, which it reads from the
    // graph for an incomplete cover, and the answer to the `Revert`.
    let run = |line: u64, beside: &[u64], about: u64, wrong: bool| {
        let last = line + 3;
        let mut events = vec![
            insert(1, A, 1, &[], 0, &"x".repeat(line as usize + 2)),
            insert(2, A, 2, &[1], 0, "y"),
            delete(3, A, 3, &[1], 0, 1),
        ];
        events.extend((4..=last).map(|i| delete(i, A, 7, &[i - 1], 0, 1)));
        let others = beside.iter().map(|&i| delete(i, A, 7, &[1], 0, 1));
        events.splice(4..4, others);
        events.push(undo(U, A, 50, &[last], A, 7));
        let cancel = revert(R, A, 51, &[U], &[U]);
        let mut past = WrongPast::default();
        for e in events.iter().chain([&cancel]) {
            past.exact.add_text(e);
        }
        assert_eq!(past.exact.in_past(op(U), op(about)), !wrong);
        past.set(op(U), op(about), wrong);
        let (mut sound, mut broken) = (EgWalkerText::new(), EgWalkerText::new());
        for e in &events {
            sound.apply_checked(e, &mut past.exact).unwrap().unwrap();
            broken.apply_checked(e, &mut past).unwrap().unwrap();
        }
        assert_eq!(sound.undone().len() as u64, line);
        let undone = broken.undone().len();
        if wrong && beside == [X] {
            // The same cover passes the length check below. Merging X
            // instead moves the prepare version over a primary whose count
            // should still be zero. The ordinary shift check catches that.
            let merge = revert(R + 1, A, 52, &[U, X], &[U]);
            past.exact.add_text(&merge);
            sound
                .clone()
                .apply_checked(&merge, &mut past.exact)
                .unwrap()
                .unwrap();
            assert_eq!(
                corrupt(
                    broken.clone().apply_checked(&merge, &mut past.exact),
                    merge.id
                ),
                "walker shift: moving primary is undone"
            );
        }
        let stored = if wrong { line + 1 } else { line - 1 };
        if undone as u64 != stored {
            let steps = broken.replay_counters().stored_cover_steps;
            let error = broken.check_invariants().unwrap_err();
            assert!(
                error.ends_with("store control: length of a stored cover"),
                "{error}"
            );
            assert_eq!(broken.replay_counters().stored_cover_steps, steps);
        }
        sound
            .apply_checked(&cancel, &mut past.exact)
            .unwrap()
            .unwrap();
        assert!(sound.undone().is_empty());
        let answer = broken.apply_checked(&cancel, &mut past.exact);
        if answer.is_ok() {
            assert!(broken.undone().is_empty());
        }
        (undone, answer)
    };
    let noticed = |(undone, answer): (usize, _), size| {
        assert_eq!(undone, size);
        let reason = corrupt(answer, op(R));
        assert_eq!(reason, "store control: length of a stored cover");
    };
    within(60, move || {
        assert_eq!(run(65, &[X], X, true), (66, Ok(Ok(()))));
        noticed(run(65, &[X, Y], X, true), 65);
        noticed(run(66, &[], 30, false), 66);
        assert_eq!(run(66, &[], 69, false), (65, Ok(Ok(()))));
        assert_eq!(run(66, &[], 4, false), (65, Ok(Ok(()))));

        // At once: an insert beside the line, and a delete whose character
        // only the line itself deletes.
        for (beside, reason) in [
            (
                insert(X, A, 7, &[1], 0, "z"),
                "walker prepare flips: insert absent",
            ),
            (
                delete(X, A, 7, &[1], 0, 1),
                "walker count targets: delete count underflow",
            ),
        ] {
            let mut events = vec![insert(1, A, 1, &[], 0, &"x".repeat(70)), beside];
            for i in 2..=66 {
                events.push(delete(i, A, 7, &[i - 1], 0, 1));
            }
            let last = undo(U, A, 50, &[66], A, 7);
            let mut past = WrongPast::default();
            for e in events.iter().chain([&last]) {
                past.exact.add_text(e);
            }
            past.set(op(U), op(X), true);
            let mut text = EgWalkerText::new();
            for e in &events {
                text.apply_checked(e, &mut past).unwrap().unwrap();
            }
            assert_eq!(
                text.clone().apply_checked(&last, &mut past.exact),
                Ok(Ok(()))
            );
            assert_eq!(corrupt(text.apply_checked(&last, &mut past), op(U)), reason);
        }
    });
}

/// The text's form of [`apply_checked_tree_wrong_inherited_cover`]. It
/// records what happens, and does not say that it should.
///
/// An insert of 66 characters. Branch one: 65 deletes of one intent, `U`
/// undoes them, a `Revert` cancels `U`. Branch two: one delete of 65
/// characters, of another intent, a delete of the last one, of the first
/// intent, and `V` undoes the first intent there. `V` covers one delete. With
/// a wrong "yes" for `(V, U)` it takes over the 65 of the other branch too.
///
/// - `V` is accepted, since every character has another delete there, and a
///   `Revert` of `V` cancels the same wrong cover: nothing is noticed.
/// - If a delete of the intent that neither branch has seen arrives between
///   them, the wrong cover is not all that came before its last delete. The
///   `Revert` looks for it in the graph, finds one delete, and answers
///   `LogCorrupt`.
/// - Where branch two has no delete of the intent, `V` is accepted, and an
///   exact past refuses it (`EmptyUndo`).
/// - If the ops are inserts, `V` is an error at once: their characters are
///   not in its past.
#[test]
fn apply_checked_text_wrong_inherited_cover() {
    const N: u64 = 65;
    const U: u64 = 100;
    const V: u64 = 210;
    /// All but the `Revert` of `V`. The last delete of branch two is of
    /// `intent`.
    fn branches(intent: u64, between: bool) -> Vec<TextEvent> {
        let mut events = vec![insert(1, A, 1, &[], 0, &"x".repeat(N as usize + 1))];
        events.extend((2..N + 2).map(|i| delete(i, A, 7, &[i - 1], 0, 1)));
        events.push(undo(U, A, 50, &[N + 1], A, 7));
        events.push(revert(U + 1, A, 51, &[U], &[U]));
        if between {
            events.push(delete(150, A, 7, &[1], 0, 1));
        }
        events.push(delete(200, A, 8, &[1], 0, N as u32));
        events.push(delete(201, A, intent, &[200], 0, 1));
        events.push(undo(V, A, 52, &[201], A, 7));
        events
    }
    fn source(events: &[TextEvent]) -> WrongPast {
        let mut past = WrongPast::default();
        for e in events {
            past.exact.add_text(e);
        }
        past.set(op(V), op(U), true);
        past
    }
    let undone = |t: &EgWalkerText| -> Vec<OpId> { t.undone().into_iter().map(|u| u.op).collect() };
    within(60, move || {
        for between in [false, true] {
            let events = branches(7, between);
            let cancel = revert(220, A, 53, &[V], &[V]);
            let mut past = source(&events);
            past.exact.add_text(&cancel);
            let (mut sound, mut broken) = (EgWalkerText::new(), EgWalkerText::new());
            for e in &events {
                sound.apply_checked(e, &mut past.exact).unwrap().unwrap();
                broken.apply_checked(e, &mut past).unwrap().unwrap();
            }
            assert_eq!(undone(&sound), vec![op(201)]);
            assert_eq!(sound.apply_checked(&cancel, &mut past.exact), Ok(Ok(())));
            assert_eq!(undone(&sound), vec![]);
            let answer = broken.clone().apply_checked(&cancel, &mut past.exact);
            if between {
                assert_eq!(
                    corrupt(answer, op(220)),
                    "store control: length of a stored cover"
                );
            } else {
                assert_eq!(undone(&broken).len() as u64, N + 1);
                assert_eq!(answer, Ok(Ok(())));
            }
        }

        // Nothing of the intent in `V`'s past.
        let events = branches(130, false);
        let (last, before) = events.split_last().unwrap();
        let mut past = source(&events);
        let mut text = EgWalkerText::new();
        for e in before {
            text.apply_checked(e, &mut past.exact).unwrap().unwrap();
        }
        let refused = Ok(Err(ReplayError::EmptyUndo(op(V))));
        assert_eq!(text.clone().apply_checked(last, &mut past.exact), refused);
        assert_eq!(text.apply_checked(last, &mut past), Ok(Ok(())));
        assert_eq!(undone(&text).len() as u64, N);

        // Inserts in place of the deletes.
        let mut events: Vec<TextEvent> = (1..=N)
            .map(|i| {
                let parents: Vec<u64> = (i > 1).then(|| i - 1).into_iter().collect();
                insert(i, A, 7, &parents, 0, "x")
            })
            .collect();
        events.push(undo(U, A, 50, &[N], A, 7));
        events.push(insert(201, A, 7, &[], 0, "y"));
        let last = undo(V, A, 52, &[201], A, 7);
        events.push(last.clone());
        let mut past = source(&events);
        let mut text = EgWalkerText::new();
        for e in &events[..events.len() - 1] {
            text.apply_checked(e, &mut past.exact).unwrap().unwrap();
        }
        assert_eq!(
            corrupt(text.apply_checked(&last, &mut past), op(V)),
            "walker prepare flips: insert absent"
        );
    });
}

// ----------------------------------------------------------------------
// Question order
// ----------------------------------------------------------------------

/// A source that keeps every question in the order asked (unsorted, unlike
/// `asked_since`) and answers one chosen pair with a chosen `LogCorrupt`;
/// every other question is answered exactly.
struct Recording {
    exact: RefPast,
    fail: Option<((OpId, OpId), LogCorrupt)>,
}

impl ReplayPast for Recording {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        match &self.fail {
            Some((pair, e)) if *pair == (event, candidate) => {
                self.exact.asked.push((event, candidate));
                Err(*e)
            }
            _ => self.exact.contains(event, candidate),
        }
    }
}

/// The question order the equivalence tests cannot see (they compare
/// sorted questions, and expected questions only on valid inputs): a tree
/// `R = Revert([U, missing])`, where `U` is a valid target and `missing`
/// is no op.
///
/// - `apply_checked` keeps `apply`'s order, every target looked up
///   before any is asked, so it refuses `InvalidRevert` having asked
///   nothing, even of a source that would fail on `(R, U)`.
/// - `apply_admitted` asks `U` first, then fails the lookup of
///   `missing`; a source error on `(R, U)` comes back unchanged.
/// - A valid `Revert([U])` through `apply_checked` also passes the
///   source's error through unchanged.
#[test]
fn apply_checked_tree_revert_question_order() {
    within(60, || {
        let first = create(1, A, 1, &[], ROOT, "x");
        let undone = tree_undo(2, A, 2, &[1], A, 1);
        let r = tree_revert(3, A, 3, &[2], &[2, 99]);
        let valid = tree_revert(4, A, 3, &[2], &[2]);
        let mut tree = MoveTree::default();
        tree.apply(&first).unwrap();
        tree.apply(&undone).unwrap();
        // The source's own error names an event of its own choosing (the
        // contract lets it), not the judged one: the entries must return
        // it whole, not rebuild it around the current event.
        let sentinel = LogCorrupt {
            event: op(77),
            reason: "source: sentinel",
        };
        let source = |fail: bool| {
            let mut exact = RefPast::of_tree([&first, &undone, &r, &valid]);
            exact.asked.clear();
            let fail = fail.then_some(((r.id, op(2)), sentinel));
            Recording { exact, fail }
        };
        let refused = Err(ReplayError::InvalidRevert(r.id));
        assert_eq!(tree.clone().apply(&r), refused);
        for fail in [false, true] {
            let mut past = source(fail);
            assert_eq!(
                tree.clone().apply_checked(&r, &mut past),
                Ok(refused.clone()),
                "fail = {fail}"
            );
            assert_eq!(
                past.exact.asked,
                vec![],
                "checked asks nothing, fail = {fail}"
            );
        }
        let mut past = source(false);
        assert_eq!(
            tree.clone().apply_admitted(&r, &mut past),
            Err(LogCorrupt {
                event: r.id,
                reason: "tree revert: target control lookup",
            })
        );
        assert_eq!(
            past.exact.asked,
            vec![(r.id, op(2))],
            "admitted asks U first"
        );
        let mut past = source(true);
        assert_eq!(
            tree.clone().apply_admitted(&r, &mut past),
            Err(sentinel),
            "the source's error, unchanged"
        );
        assert_eq!(past.exact.asked, vec![(r.id, op(2))]);
        let mut past = source(false);
        past.fail = Some(((valid.id, op(2)), sentinel));
        assert_eq!(
            tree.clone().apply_checked(&valid, &mut past),
            Err(sentinel),
            "the source's error, unchanged"
        );
        assert_eq!(past.exact.asked, vec![(valid.id, op(2))]);
    });
}

// ----------------------------------------------------------------------
// Corrupt replicas
// ----------------------------------------------------------------------

/// P2c-0's `trusted_text_shift_after_incorrect_cover`, extended: `I`
/// inserts `x`; `D1`, `D2` each delete it, of different intents;
/// `U = Undo(intent(D2))` with parents `{D1}` loads `Ok` under an
/// incorrect positive answer for `D2`; then `R = Revert([U])` with parents
/// `{U, D2}`. The checked entries answer `LogCorrupt` at `shift`, where
/// `apply` and `apply_reporting` panic. A panic inside `apply_reporting`
/// leaves the edit log on, which the reporting entry then refuses.
///
/// What it shows: a wrong membership answer builds a replica that fails
/// later. Not that a store reaches it from a legal history: with an exact
/// past, `U`'s cover is empty (`EmptyUndo`), since `D2` is outside `U`'s
/// parents' closure.
#[test]
fn apply_checked_text_corrupt_shift_after_incorrect_cover() {
    within(60, || {
        let first = [
            insert(1, A, 1, &[], 0, "x"),
            delete(2, B, 2, &[1], 0, 1),
            delete(3, C, 3, &[1], 0, 1),
            undo(4, H, 90, &[2], C, 3),
        ];
        let second = revert(5, H, 91, &[3, 4], &[4]);
        let mut wrong = WrongPast::default();
        for e in first.iter().chain([&second]) {
            wrong.exact.add_text(e);
        }
        // With an exact past, `U` is refused.
        let mut sound = EgWalkerText::new();
        for e in &first[..3] {
            sound.apply_checked(e, &mut wrong.exact).unwrap().unwrap();
        }
        assert_eq!(
            sound.apply_checked(&first[3], &mut wrong.exact),
            Ok(Err(ReplayError::EmptyUndo(op(4))))
        );
        wrong.set(op(4), op(3), true);
        let mut r = EgWalkerText::new();
        for e in &first {
            r.apply_admitted(e, &mut wrong)
                .expect("the incorrect cover loads Ok");
        }
        let reason = "walker shift: moving primary is undone";
        // Through the checked entry, with the exact past for `R`.
        let mut checked = r.clone();
        assert_eq!(
            corrupt(checked.apply_checked(&second, &mut wrong.exact), op(5)),
            reason
        );
        // Through the reporting form: no edit.
        let mut reporting = r.clone();
        let mut edits = vec![VisibleChange::Delete { pos: 0, len: 1 }];
        assert_eq!(
            corrupt(
                reporting.apply_reporting_checked(&second, &mut wrong.exact, &mut edits),
                op(5)
            ),
            reason
        );
        assert!(edits.is_empty());
        // `apply` panics at the same point.
        let mut walking = r.clone();
        let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| walking.apply(&second)))
            .expect_err("apply panics");
        assert_eq!(
            panic_message(p),
            format!("validated materialization failed: {reason}")
        );
        // `apply_reporting` panics too and leaves its edit log on.
        let mut left_on = r.clone();
        let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            left_on.apply_reporting(&second, &mut Vec::new())
        }))
        .expect_err("apply_reporting panics");
        assert!(panic_message(p).contains(reason));
        let next = insert(6, A, 6, &[1], 0, "y");
        wrong.exact.add_text(&next);
        assert_eq!(
            corrupt(
                left_on.apply_reporting_checked(&next, &mut wrong.exact, &mut edits),
                op(6)
            ),
            "text reporting: edit log already on"
        );
        assert!(edits.is_empty());
    });
}

/// The tree's same-call guards, each reached by an incorrect positive
/// answer through `apply_checked`, where `apply` refuses (it walks): V4's
/// creator, an `Undo`'s cover and a `Revert`'s target, each with a Lamport
/// number at or above the judged event's.
///
/// The spec (`docs/work/2-p2d.md`, P2d-1, "The corrupt case") also asks
/// for a tree case of the text kind: a wrong answer lets the replica load,
/// and a later checked call finds it broken. Since D114 there are two:
/// [`apply_checked_tree_wrong_member_of_a_long_cover`] and
/// [`apply_checked_tree_wrong_inherited_cover`].
#[test]
fn apply_checked_tree_corrupt_lamport_guards() {
    within(60, || {
        // `X` at Lamport 1, `Y` after it at 2, `Z` (a node) after `Y` at 3.
        let setup = [
            create(10, A, 10, &[], ROOT, "x"),
            create(11, A, 11, &[10], ROOT, "y"),
            create(12, A, 12, &[11], ROOT, "z"),
            tree_undo(13, B, 13, &[12], A, 11),
        ];
        let cases = [
            (
                mv(20, C, 20, &[10], node(12), ROOT, "moved"),
                op(12),
                ReplayError::UnknownNode {
                    event: op(20),
                    node: node(12),
                },
                "tree move: creator Lamport order",
            ),
            (
                mv(20, C, 20, &[10], node(10), node(12), "under"),
                op(12),
                ReplayError::UnknownNode {
                    event: op(20),
                    node: node(12),
                },
                "tree move: creator Lamport order",
            ),
            (
                tree_undo(20, C, 20, &[10], A, 12),
                op(12),
                ReplayError::EmptyUndo(op(20)),
                "tree cover: move Lamport order",
            ),
            (
                tree_revert(20, C, 20, &[10], &[13]),
                op(13),
                ReplayError::InvalidRevert(op(20)),
                "tree revert: target Lamport order",
            ),
        ];
        let mut tree = MoveTree::default();
        for e in &setup {
            tree.apply(e).unwrap();
        }
        for (e, asked, refusal, reason) in cases {
            let mut past = WrongPast::default();
            for s in setup.iter().chain([&e]) {
                past.exact.add_tree(s);
            }
            assert_eq!(tree.clone().apply(&e), Err(refusal.clone()), "{e:?}");
            assert_eq!(
                tree.clone().apply_checked(&e, &mut past.exact),
                Ok(Err(refusal)),
                "{e:?}"
            );
            past.set(e.id, asked, true);
            assert_eq!(
                corrupt(tree.clone().apply_checked(&e, &mut past), e.id),
                reason
            );
        }
    });
}

// ----------------------------------------------------------------------
// The continuation property
// ----------------------------------------------------------------------

/// What happened in one kernel's continuation runs.
#[derive(Default, Debug)]
struct Tally {
    flips: usize,
    loads_ok: usize,
    loads_corrupt: usize,
    /// Loads that answered `Ok` although the lie was a false "yes".
    loads_ok_false_yes: usize,
    /// Why loads answered `LogCorrupt`, by the lie's direction (`true`:
    /// a false "yes") and reason.
    load_reasons: BTreeMap<(bool, &'static str), usize>,
    calls: usize,
    accepted: usize,
    /// Control ops (`Undo`, `Revert`) the entry accepted.
    controls_accepted: usize,
    /// Accepted control ops whose reported edits changed the visible text
    /// (reporting entry only).
    controls_shown: usize,
    /// Flipped loads whose follow-up steps differ between the exact source
    /// and the one that keeps the lie (text only).
    sources_differ: usize,
    refused: usize,
    corrupt: BTreeMap<&'static str, usize>,
}

impl Tally {
    fn add(&mut self, other: Tally) {
        self.flips += other.flips;
        self.loads_ok += other.loads_ok;
        self.loads_corrupt += other.loads_corrupt;
        self.loads_ok_false_yes += other.loads_ok_false_yes;
        for (k, v) in other.load_reasons {
            *self.load_reasons.entry(k).or_default() += v;
        }
        self.calls += other.calls;
        self.accepted += other.accepted;
        self.controls_accepted += other.controls_accepted;
        self.controls_shown += other.controls_shown;
        self.sources_differ += other.sources_differ;
        self.refused += other.refused;
        for (k, v) in other.corrupt {
            *self.corrupt.entry(k).or_default() += v;
        }
    }

    /// Records one entry answer for an event that is a control op or not;
    /// `false` once the replica is to be dropped.
    fn record(&mut self, r: Checked, control: bool) -> bool {
        self.calls += 1;
        match r {
            Ok(Ok(())) => {
                self.accepted += 1;
                self.controls_accepted += usize::from(control);
            }
            Ok(Err(_)) => self.refused += 1,
            Err(e) => {
                *self.corrupt.entry(e.reason).or_default() += 1;
                return false;
            }
        }
        true
    }
}

/// The heads after `events`, given with their parents in a causal order.
fn heads(events: &[(OpId, Vec<OpId>)]) -> Frontier {
    let mut heads = BTreeSet::new();
    for (id, parents) in events {
        for p in parents {
            heads.remove(p);
        }
        heads.insert(*id);
    }
    heads.into_iter().collect()
}

/// A text event of author `C` with its own intent, for the continuation.
fn text_event(id: u64, text_parents: Frontier, op: TextOp) -> TextEvent {
    TextEvent {
        id: op_id(id),
        author: ActorId::from_u64(C),
        intent: IntentId::from_u64(id),
        text_parents,
        auth_deps: Frontier::root(),
        op,
    }
}

/// A tree event of author `C` with its own intent, for the continuation.
fn tree_event(id: u64, parents: Frontier, op: TreeOp) -> TreeEvent {
    TreeEvent {
        id: op_id(id),
        author: ActorId::from_u64(C),
        intent: IntentId::from_u64(id),
        parents,
        op,
    }
}

fn op_id(n: u64) -> OpId {
    OpId::from_u64(n)
}

/// The old `Undo` of `first`'s intent after `tip`, a `Revert` of that
/// `Undo`, and a fork: an insert at 0 (text) or a creation (tree) whose
/// only parent is `first`. IDs from [`NEW`], which no history uses.
fn text_extra(first: &TextEvent, tip: Frontier) -> Vec<TextEvent> {
    let target = IntentKey {
        author: first.author,
        intent: first.intent,
    };
    vec![
        text_event(NEW, tip, TextOp::Undo { target }),
        text_event(
            NEW + 1,
            [op_id(NEW)].into_iter().collect(),
            TextOp::Revert {
                targets: vec![op_id(NEW)],
            },
        ),
        text_event(
            NEW + 2,
            [first.id].into_iter().collect(),
            TextOp::Insert {
                pos: 0,
                text: "f".into(),
            },
        ),
    ]
}

fn tree_extra(first: &TreeEvent, tip: Frontier) -> Vec<TreeEvent> {
    let target = IntentKey {
        author: first.author,
        intent: first.intent,
    };
    vec![
        tree_event(NEW, tip, TreeOp::Undo { target }),
        tree_event(
            NEW + 1,
            [op_id(NEW)].into_iter().collect(),
            TreeOp::Revert {
                targets: vec![op_id(NEW)],
            },
        ),
        tree_event(NEW + 2, [first.id].into_iter().collect(), creation("fork")),
    ]
}

fn creation(name: &str) -> TreeOp {
    TreeOp::Move(TreeMove {
        child: NodeRef::New(NodeKind::Dir),
        new_parent: ROOT,
        name: name.into(),
    })
}

/// One text case: `history` (a legal admitted history, in a causal order)
/// split at `split`. The prefix is loaded through `apply_admitted` with an
/// exact past, recording every question; then, for each question asked,
/// the prefix is loaded again with that one answer flipped (a [`Lie`] that
/// lies to that question only, so every follow-up starts from the same
/// replica). A replica that loads `Ok` is cloned four times and each clone
/// driven by one follow-up source and one entry:
///
/// - source 0 answers exactly; source 1 keeps lying to every later event
///   above the flipped one, so a difference between them comes from the
///   lie after the load;
/// - entry 0 is `apply_checked`, entry 1 `apply_reporting_checked`, each
///   taking every follow-up event.
///
/// The follow-ups: the rest of the history, an old `Undo`, a `Revert` of
/// it, a fork from the first event, the events aimed at the flipped pair
/// ([`text_aimed`]), and a join of every head; an invalid event
/// (`invalid_text_event`) before each but the join. Every answer must be
/// an answer, or `LogCorrupt`, after which the clone is dropped; a panic
/// fails the case (the watchdog). Returns the loads' tally and the
/// follow-ups' tallies, by source and entry.
fn text_continuation_case(history: Vec<TextEvent>, split: usize) -> (Tally, [[Tally; 2]; 2]) {
    let (load, rest) = history.split_at(split);
    let mut exact = RefPast::of_text(&history);
    let mut base = EgWalkerText::new();
    for e in load {
        base.apply_admitted(e, &mut exact).unwrap();
    }
    let asked: BTreeSet<(OpId, OpId)> = exact.asked.iter().copied().collect();
    let first = load.iter().find(|e| matches!(e.op, TextOp::Insert { .. }));
    let mut loads = Tally::default();
    let mut arms: [[Tally; 2]; 2] = Default::default();
    for &(event, candidate) in &asked {
        loads.flips += 1;
        let mut wrong = Lie::new(RefPast::of_text(&history), (event, candidate), false);
        let mut r = EgWalkerText::new();
        if let Some(e) = load
            .iter()
            .find_map(|e| r.apply_admitted(e, &mut wrong).err())
        {
            loads.loads_corrupt += 1;
            *loads
                .load_reasons
                .entry((wrong.answer, e.reason))
                .or_default() += 1;
            continue;
        }
        loads.loads_ok += 1;
        loads.loads_ok_false_yes += usize::from(wrong.answer);
        let tip = text_heads(load);
        let mut steps: Vec<TextEvent> = rest.to_vec();
        steps.extend(first.map_or_else(Vec::new, |f| text_extra(f, tip.clone())));
        steps.extend(text_aimed(&history, (event, candidate), tip));
        let seed = 0x2d1c_0000 ^ split as u64 ^ ((loads.flips as u64) << 20);
        let mut by_source = Vec::new();
        for (source, arm) in arms.iter_mut().enumerate() {
            let mut traces = Vec::new();
            for (reporting, tally) in arm.iter_mut().enumerate() {
                let mut past = if source == 0 {
                    Lie::exact(RefPast::of_text(&history))
                } else {
                    Lie::new(RefPast::of_text(&history), (event, candidate), true)
                };
                let r = r.clone();
                traces.push(drive_text(
                    r,
                    load,
                    &steps,
                    &mut past,
                    reporting == 1,
                    seed,
                    tally,
                ));
            }
            // The two entries must agree step by step: the whole answer
            // (error kind and event included) and the text after it.
            assert_eq!(
                traces[0], traces[1],
                "the text entries differ: flip ({event:?}, {candidate:?}), source {source}"
            );
            by_source.push(traces.swap_remove(0));
        }
        loads.sources_differ += usize::from(by_source[0] != by_source[1]);
    }
    (loads, arms)
}

/// One step of a follow-up run: the event, the entry's whole answer, and
/// the visible text after it.
type Step = (OpId, Checked, Vec<VisibleChar>);

/// Drives `r` (loaded from `load`) through `steps` and a final join, by
/// one entry, as [`text_continuation_case`] describes, and returns every
/// step. On the reporting entry it also checks each call's edits: empty
/// unless the answer is `Ok(Ok(()))`, and then, applied to the visible
/// text before the call, they give the text after it; a control op whose
/// edits change the text counts in `controls_shown`.
fn drive_text(
    mut r: EgWalkerText,
    load: &[TextEvent],
    steps: &[TextEvent],
    past: &mut Lie,
    reporting: bool,
    seed: u64,
    tally: &mut Tally,
) -> Vec<Step> {
    let mut rng = Rng::new(seed);
    let mut next_id = NEW + 100;
    let mut applied = load.to_vec();
    let mut trace = Vec::new();
    // `false` once the replica is dropped.
    let mut run = |r: &mut EgWalkerText, e: &TextEvent, past: &mut Lie, tally: &mut Tally| {
        if !past.exact.knows(e.id) {
            past.exact.add_text(e);
        }
        let control = matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. });
        let before = r.visible();
        let answer = if reporting {
            let mut edits = vec![VisibleChange::Delete { pos: 0, len: 1 }];
            let answer = r.apply_reporting_checked(e, past, &mut edits);
            let after = r.visible();
            if answer == Ok(Ok(())) {
                assert_eq!(
                    replay_changes(before.clone(), &edits),
                    after,
                    "{e:?}: the edits rebuild the text"
                );
                tally.controls_shown += usize::from(control && before != after);
            } else {
                assert!(edits.is_empty(), "{e:?}: {answer:?} reported {edits:?}");
            }
            answer
        } else {
            r.apply_checked(e, past)
        };
        trace.push((e.id, answer.clone(), r.visible()));
        let ok = answer == Ok(Ok(()));
        (tally.record(answer, control), ok)
    };
    for e in steps {
        // Before each valid event an invalid one, to meet refusals on a
        // replica built under a wrong answer.
        let (bad, _) = invalid_text_event(&applied, &mut rng, &mut next_id);
        for e in [&bad, e] {
            let (alive, ok) = run(&mut r, e, past, tally);
            if !alive {
                return trace;
            }
            if ok {
                applied.push(e.clone());
            }
        }
    }
    let join = text_event(
        NEW + 3,
        text_heads(&applied),
        TextOp::Insert {
            pos: 0,
            text: "j".into(),
        },
    );
    run(&mut r, &join, past, tally);
    trace
}

/// `changes` applied in order to `text`.
fn replay_changes(mut text: Vec<VisibleChar>, changes: &[VisibleChange]) -> Vec<VisibleChar> {
    for c in changes {
        match c {
            VisibleChange::Insert { pos, chars } => {
                let at = *pos as usize;
                text.splice(at..at, chars.iter().copied());
            }
            VisibleChange::Delete { pos, len } => {
                text.drain(*pos as usize..(*pos + *len) as usize);
            }
        }
    }
    text
}

/// The heads of applied text events.
fn text_heads(applied: &[TextEvent]) -> Frontier {
    heads(
        &applied
            .iter()
            .map(|e| (e.id, parents_of(e)))
            .collect::<Vec<_>>(),
    )
}

/// A past with one wrong answer: `candidate` is answered `answer` for
/// `event`, and, if `persist`, for every event whose exact past holds
/// `event` too, so the lie reaches later calls (a corrupt index row that
/// keeps reading the same way). Every other question is answered exactly,
/// and every question if not `active`.
struct Lie {
    exact: RefPast,
    event: OpId,
    candidate: OpId,
    answer: bool,
    persist: bool,
    active: bool,
}

impl Lie {
    fn new(exact: RefPast, (event, candidate): (OpId, OpId), persist: bool) -> Self {
        let answer = !exact.in_past(event, candidate);
        Self {
            exact,
            event,
            candidate,
            answer,
            persist,
            active: true,
        }
    }

    /// A source that answers every question exactly.
    fn exact(exact: RefPast) -> Self {
        Self {
            active: false,
            ..Self::new(exact, (OpId::from_u64(0), OpId::from_u64(0)), false)
        }
    }
}

impl ReplayPast for Lie {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        let lied = event == self.event || (self.persist && self.exact.in_past(event, self.event));
        if self.active && candidate == self.candidate && lied {
            return Ok(self.answer);
        }
        self.exact.contains(event, candidate)
    }
}

/// The events aimed at one flipped pair `(event, candidate)`, IDs from
/// `NEW + 4`: a `Revert` of `event` whose parents add `candidate`, if
/// `event` is a control op (P2c-0's shift case has this shape); an `Undo`
/// of `candidate`'s intent after `tip`; and one op after `candidate` alone
/// and one after `event` alone.
fn text_aimed(
    history: &[TextEvent],
    (event, candidate): (OpId, OpId),
    tip: Frontier,
) -> Vec<TextEvent> {
    let find = |id| history.iter().find(|e| e.id == id);
    let mut out = Vec::new();
    if find(event).is_some_and(|e| matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. })) {
        out.push(text_event(
            NEW + 4,
            [event, candidate].into_iter().collect(),
            TextOp::Revert {
                targets: vec![event],
            },
        ));
    }
    if let Some(c) = find(candidate) {
        let target = IntentKey {
            author: c.author,
            intent: c.intent,
        };
        out.push(text_event(NEW + 5, tip, TextOp::Undo { target }));
    }
    for (id, after) in [(NEW + 6, candidate), (NEW + 7, event)] {
        let op = TextOp::Insert {
            pos: 0,
            text: "a".into(),
        };
        out.push(text_event(id, [after].into_iter().collect(), op));
    }
    out
}

fn tree_aimed(
    history: &[TreeEvent],
    (event, candidate): (OpId, OpId),
    tip: Frontier,
) -> Vec<TreeEvent> {
    let find = |id| history.iter().find(|e| e.id == id);
    let mut out = Vec::new();
    if find(event).is_some_and(|e| matches!(e.op, TreeOp::Undo { .. } | TreeOp::Revert { .. })) {
        out.push(tree_event(
            NEW + 4,
            [event, candidate].into_iter().collect(),
            TreeOp::Revert {
                targets: vec![event],
            },
        ));
    }
    if let Some(c) = find(candidate) {
        let target = IntentKey {
            author: c.author,
            intent: c.intent,
        };
        out.push(tree_event(NEW + 5, tip, TreeOp::Undo { target }));
    }
    for (id, after) in [(NEW + 6, candidate), (NEW + 7, event)] {
        out.push(tree_event(
            id,
            [after].into_iter().collect(),
            creation("aimed"),
        ));
    }
    out
}

/// The tree's counterpart of [`text_continuation_case`]: one flipped
/// load, then the loaded replica cloned for each follow-up source (exact,
/// and the lie kept), each driven by `apply_checked`.
fn tree_continuation_case(history: Vec<TreeEvent>, split: usize) -> (Tally, [Tally; 2]) {
    let (load, rest) = history.split_at(split);
    let mut exact = RefPast::of_tree(&history);
    let mut base = MoveTree::default();
    for e in load {
        base.apply_admitted(e, &mut exact).unwrap();
    }
    let asked: BTreeSet<(OpId, OpId)> = exact.asked.iter().copied().collect();
    let first = load.iter().find(|e| matches!(e.op, TreeOp::Move(_)));
    let mut loads = Tally::default();
    let mut arms: [Tally; 2] = Default::default();
    for &(event, candidate) in &asked {
        loads.flips += 1;
        let mut wrong = Lie::new(RefPast::of_tree(&history), (event, candidate), false);
        let mut r = MoveTree::default();
        if let Some(e) = load
            .iter()
            .find_map(|e| r.apply_admitted(e, &mut wrong).err())
        {
            loads.loads_corrupt += 1;
            *loads
                .load_reasons
                .entry((wrong.answer, e.reason))
                .or_default() += 1;
            continue;
        }
        loads.loads_ok += 1;
        loads.loads_ok_false_yes += usize::from(wrong.answer);
        let tip = tree_heads(load);
        let mut steps: Vec<TreeEvent> = rest.to_vec();
        steps.extend(first.map_or_else(Vec::new, |f| tree_extra(f, tip.clone())));
        steps.extend(tree_aimed(&history, (event, candidate), tip));
        let seed = 0x2d1d_0000 ^ split as u64 ^ ((loads.flips as u64) << 20);
        for (source, tally) in arms.iter_mut().enumerate() {
            let mut past = if source == 0 {
                Lie::exact(RefPast::of_tree(&history))
            } else {
                Lie::new(RefPast::of_tree(&history), (event, candidate), true)
            };
            drive_tree(r.clone(), load, &steps, &mut past, seed, tally);
        }
    }
    (loads, arms)
}

/// Drives `r` (loaded from `load`) through `steps` and a final join by
/// `apply_checked`, an invalid event before each step but the join.
fn drive_tree(
    mut r: MoveTree,
    load: &[TreeEvent],
    steps: &[TreeEvent],
    past: &mut Lie,
    seed: u64,
    tally: &mut Tally,
) {
    let mut rng = Rng::new(seed);
    let mut next_id = NEW + 100;
    let mut applied = load.to_vec();
    let run = |r: &mut MoveTree, e: &TreeEvent, past: &mut Lie| {
        if !past.exact.knows(e.id) {
            past.exact.add_tree(e);
        }
        r.apply_checked(e, past)
    };
    for e in steps {
        // The generator takes the next event's parents.
        let mut with_next = applied.clone();
        with_next.push(e.clone());
        let (bad, _) = invalid_tree_event(&with_next, applied.len(), &mut rng, &mut next_id);
        for e in [&bad, e] {
            let answer = run(&mut r, e, past);
            let ok = answer == Ok(Ok(()));
            let control = matches!(e.op, TreeOp::Undo { .. } | TreeOp::Revert { .. });
            if !tally.record(answer, control) {
                return;
            }
            if ok {
                applied.push(e.clone());
            }
        }
    }
    let join = tree_event(NEW + 3, tree_heads(&applied), creation("join"));
    tally.record(run(&mut r, &join, past), false);
}

/// The heads of applied tree events.
fn tree_heads(applied: &[TreeEvent]) -> Frontier {
    let list: Vec<_> = applied
        .iter()
        .map(|e| (e.id, e.parents.iter().copied().collect()))
        .collect();
    heads(&list)
}

/// The continuation property (`docs/work/2-p2d.md`, "The residuals"):
/// fixed seeds, legal histories with control ops in random causal orders,
/// each split at three points, each flipped load cloned and continued under
/// an exact source and under one that keeps the lie, through every checked
/// entry (text: `apply_checked` and `apply_reporting_checked`, each on its
/// own clone), each case under its own watchdog.
///
/// Asserted: both text entries give the same whole answer and the same
/// text after every step, per flip and source; every reporting call's
/// edits are empty unless it accepted, and otherwise rebuild the text
/// after it from the text before it; the reporting entry accepted control
/// ops that changed the text; in tree, keeping the lie after the load
/// changes later answers from the same loaded replicas.
///
/// What the seeds show (release, 2026-12-11): in text, every false "yes"
/// already fails its load with `LogCorrupt` (`walker prepare flips:
/// insert absent` and the like). Replicas that load `Ok` under a false
/// "no" never fail later: the kept lie changes the later steps of 49 of
/// the 73 such loads (asserted non-zero), yet no answer is `LogCorrupt`.
/// So no later-call failure appears here; P2c-0's shift case, which needs
/// a false "yes" that loads `Ok`, is the fixed test
/// `apply_checked_text_corrupt_shift_after_incorrect_cover`. In tree, no
/// follow-up answer is `LogCorrupt`.
#[test]
fn apply_checked_continuation_property() {
    // Loads, and follow-ups by source (0 exact, 1 lie kept) and, for
    // text, entry (0 `apply_checked`, 1 `apply_reporting_checked`).
    let (mut text_loads, mut tree_loads) = (Tally::default(), Tally::default());
    let mut text: [[Tally; 2]; 2] = Default::default();
    let mut tree: [Tally; 2] = Default::default();
    for seed in 0..40u64 {
        let cfg = TextUndoConfig {
            text: TextHistoryConfig {
                replicas: 2 + (seed % 3) as usize,
                steps: 14 + (seed % 9) as usize,
                ..Default::default()
            },
            ..Default::default()
        };
        let history = deliver(
            &text_undo_history(&mut Rng::new(0x2d18_0000 + seed), &cfg),
            0x2d19_0000 + seed,
        );
        let tree_cfg = TreeUndoConfig {
            tree: TreeHistoryConfig {
                replicas: 2 + (seed % 3) as usize,
                steps: 16 + (seed % 11) as usize,
                ..Default::default()
            },
            ..Default::default()
        };
        let tree_history = deliver(
            &tree_undo_history(&mut Rng::new(0x2d1a_0000 + seed), &tree_cfg),
            0x2d1b_0000 + seed,
        );
        let fresh = |id: &OpId| (NEW..NEW + 8).all(|n| *id != op_id(n));
        assert!(history.iter().map(|e| &e.id).all(fresh));
        assert!(tree_history.iter().map(|e| &e.id).all(fresh));
        for split in [history.len() / 3, 2 * history.len() / 3, history.len()] {
            let h = history.clone();
            let (loads, arms) = within(120, move || text_continuation_case(h, split));
            text_loads.add(loads);
            for (sum, arm) in text.iter_mut().zip(arms) {
                for (sum, t) in sum.iter_mut().zip(arm) {
                    sum.add(t);
                }
            }
        }
        for split in [
            tree_history.len() / 3,
            2 * tree_history.len() / 3,
            tree_history.len(),
        ] {
            let h = tree_history.clone();
            let (loads, arms) = within(120, move || tree_continuation_case(h, split));
            tree_loads.add(loads);
            for (sum, t) in tree.iter_mut().zip(arms) {
                sum.add(t);
            }
        }
    }
    let sources = ["exact after the load", "lie kept"];
    let entries = ["apply_checked", "apply_reporting_checked"];
    eprintln!("text loads: {text_loads:?}");
    eprintln!("tree loads: {tree_loads:?}");
    for (source, arm) in sources.iter().zip(&text) {
        for (entry, t) in entries.iter().zip(arm) {
            eprintln!("text follow-ups, {source}, {entry}: {t:?}");
        }
    }
    for (source, t) in sources.iter().zip(&tree) {
        eprintln!("tree follow-ups, {source}, apply_checked: {t:?}");
    }
    for (kernel, loads) in [("text", &text_loads), ("tree", &tree_loads)] {
        assert!(
            loads.flips > 0 && loads.loads_ok > 0,
            "{kernel}: no flipped load to drive"
        );
    }
    let driven = text.iter().flatten().chain(&tree);
    for t in driven {
        assert!(
            t.calls > text_loads.loads_ok.min(tree_loads.loads_ok),
            "replicas were driven: {t:?}"
        );
    }
    // Both text entries answered alike step by step (asserted in each
    // case); the reporting one accepted control ops whose reported edits
    // changed the text (and rebuilt it, checked per call), under both
    // sources.
    for arm in &text {
        assert!(
            arm[1].controls_accepted > 0 && arm[1].controls_shown > 0,
            "no control op reported a visible change: {arm:?}"
        );
    }
    // The lie after the load reaches later text calls too: for some
    // flipped loads the two sources' steps differ (answers or text).
    assert!(
        text_loads.sources_differ > 0,
        "the lie kept after the load changed no text step"
    );
    // The lie after the load reaches later tree calls: from the same loaded
    // replicas, the source that keeps lying answers differently.
    assert_ne!(
        (tree[0].accepted, tree[0].refused),
        (tree[1].accepted, tree[1].refused),
        "the lie kept after the load changed no tree answer"
    );
}
