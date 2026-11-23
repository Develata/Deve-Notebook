//! Tests for the Eg-walker replay (W2, `docs/work/1a.md`). Owned by W2.
//!
//! - the paper fixtures, in every causal delivery order, in both modes;
//! - error cases, and that an error leaves the replica unchanged;
//! - tests that exercise each optimization (fast path, clearing and
//!   rebuild from a critical version, run-length grouping);
//! - a fixed-seed `proptest` over random multi-replica histories that checks
//!   convergence across delivery orders, the optimized replay against the
//!   unoptimized one, and both against [`oracle`], a direct transcription of
//!   the definitional semantics written for this file.

mod common;

use common::order::delivery_orders;
use common::text_fixtures::{check_text_fixtures, del, ins, text_fixtures};
use deve_crdt::ReplayError;
use deve_crdt::text::{EgWalkerText, TextReplica, VisibleChar, to_string};
use deve_model::{ActorId, Frontier, IntentId, OpId, TextEvent, TextOp};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, FileFailurePersistence, RngSeed};

/// The unoptimized replay as a [`TextReplica`] whose `Default` is
/// [`EgWalkerText::without_optimizations`].
#[derive(Debug)]
struct Unoptimized(EgWalkerText);

impl Default for Unoptimized {
    fn default() -> Self {
        Self(EgWalkerText::without_optimizations())
    }
}

impl TextReplica for Unoptimized {
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        self.0.apply(event)
    }
    fn visible(&self) -> Vec<VisibleChar> {
        self.0.visible()
    }
    fn undone(&self) -> Vec<deve_crdt::UndoneOp> {
        self.0.undone()
    }
    fn control(&self) -> Vec<deve_crdt::ControlState> {
        self.0.control()
    }
}

fn apply_all<R: TextReplica>(replica: &mut R, events: &[TextEvent]) {
    for e in events {
        replica
            .apply(e)
            .unwrap_or_else(|err| panic!("{:?}: {err}", e.id));
    }
}

fn op(n: u64) -> OpId {
    OpId::from_u64(n)
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

#[test]
fn fixtures_in_every_delivery_order() {
    check_text_fixtures::<EgWalkerText>(10_000);
}

#[test]
fn fixtures_in_every_delivery_order_unoptimized() {
    check_text_fixtures::<Unoptimized>(10_000);
}

/// The oracle itself must reproduce the paper fixtures, or it proves
/// nothing.
#[test]
fn oracle_reproduces_the_fixtures() {
    for fixture in text_fixtures() {
        let got = oracle::fugue_max(&fixture.events);
        assert_eq!(to_string(&got), fixture.text, "{}", fixture.name);
        if let Some(ids) = &fixture.ids {
            let got: Vec<_> = got.iter().map(|c| c.id).collect();
            assert_eq!(&got, ids, "{}", fixture.name);
        }
    }
}

/// Every fixture with its invariants checked after every event, in every
/// delivery order, in both modes.
#[test]
fn fixtures_keep_the_internal_invariants() {
    for fixture in text_fixtures() {
        for order in delivery_orders(&fixture.events, 10_000) {
            for mut r in [EgWalkerText::new(), EgWalkerText::without_optimizations()] {
                for &i in &order {
                    r.apply(&fixture.events[i]).unwrap();
                    r.check_invariants()
                        .unwrap_or_else(|e| panic!("{}: {order:?}: {e}", fixture.name));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// `base` (two events) then the bad event: the replica must look exactly
/// like one that never saw it, now and after the `rest` of a history.
fn assert_rejected_without_effect(
    base: &[TextEvent],
    bad: &TextEvent,
    expected: ReplayError,
    rest: &[TextEvent],
) {
    for optimized in [true, false] {
        let fresh = || {
            if optimized {
                EgWalkerText::new()
            } else {
                EgWalkerText::without_optimizations()
            }
        };
        let mut r = fresh();
        apply_all(&mut r, base);
        // The Debug rendering covers every field: events, document,
        // critical prefixes, internal state (prepare version included) and
        // counters.
        let before = format!("{r:?}");
        assert_eq!(r.apply(bad), Err(expected.clone()), "optimized={optimized}");
        assert_eq!(format!("{r:?}"), before, "optimized={optimized}");
        r.check_invariants().unwrap();
        let mut control = fresh();
        apply_all(&mut control, base);
        apply_all(&mut r, rest);
        apply_all(&mut control, rest);
        assert_eq!(r.visible(), control.visible(), "optimized={optimized}");
        r.check_invariants().unwrap();
    }
}

fn base_history() -> Vec<TextEvent> {
    // "ab", then "xyz" appended: 5 characters now, 2 at version {1}.
    vec![ins(1, 1, &[], 0, "ab"), ins(2, 1, &[1], 2, "xyz")]
}

#[test]
fn duplicate_event_is_rejected() {
    let base = base_history();
    assert_rejected_without_effect(
        &base,
        &base[1],
        ReplayError::DuplicateEvent(op(2)),
        &[ins(3, 2, &[2], 1, "q")],
    );
    // Same ID, different content: still a duplicate.
    assert_rejected_without_effect(
        &base,
        &del(1, 1, &[], 0, 1),
        ReplayError::DuplicateEvent(op(1)),
        &[],
    );
}

#[test]
fn missing_parent_names_the_smallest_missing_one() {
    let base = base_history();
    let missing = ReplayError::MissingParent {
        event: op(9),
        parent: op(3),
    };
    assert_rejected_without_effect(&base, &ins(9, 1, &[5, 3], 0, "q"), missing, &[]);
    let missing = ReplayError::MissingParent {
        event: op(9),
        parent: op(4),
    };
    assert_rejected_without_effect(
        &base,
        &ins(9, 1, &[1, 7, 4, 2], 0, "q"),
        missing,
        &[ins(4, 2, &[1], 0, "w")],
    );
}

#[test]
fn positions_are_validated_against_the_parent_version() {
    let base = base_history();
    let rest = [ins(3, 2, &[1], 2, "!"), del(4, 3, &[2, 3], 0, 6)];
    // Version {1} has 2 visible characters, the replica has 5.
    let out = |pos, len, visible| ReplayError::OutOfRange {
        event: op(3),
        pos,
        len,
        visible,
    };
    assert_rejected_without_effect(&base, &ins(3, 2, &[1], 3, "q"), out(3, 0, 2), &rest);
    assert_rejected_without_effect(&base, &del(3, 2, &[1], 1, 2), out(1, 2, 2), &rest);
    assert_rejected_without_effect(&base, &del(3, 2, &[1], 2, 1), out(2, 1, 2), &rest);
    // The empty version has none.
    assert_rejected_without_effect(&base, &ins(3, 2, &[], 1, "q"), out(1, 0, 0), &rest);
    // At the current version (the fast path) there are 5.
    assert_rejected_without_effect(&base, &ins(3, 2, &[2], 6, "q"), out(6, 0, 5), &rest);
    assert_rejected_without_effect(&base, &del(3, 2, &[2], 4, 2), out(4, 2, 5), &rest);
    // Overflowing ranges are out of range, not a panic.
    assert_rejected_without_effect(
        &base,
        &del(3, 2, &[2], u32::MAX, u32::MAX),
        out(u32::MAX, u32::MAX, 5),
        &rest,
    );
    // With branches open, a kept internal state (based at {1}) exists. A bad
    // event that reuses it, or one that needs a rebuild from an earlier
    // base, must leave it as it was.
    let open = [base[0].clone(), base[1].clone(), ins(5, 2, &[1], 0, "q")];
    let mut r = EgWalkerText::new();
    apply_all(&mut r, &open);
    assert_eq!(r.internal_base(), Some(1));
    let out5 = |pos, len, visible| ReplayError::OutOfRange {
        event: op(3),
        pos,
        len,
        visible,
    };
    let rest = [ins(3, 3, &[2, 5], 6, "!")];
    assert_rejected_without_effect(&open, &ins(3, 3, &[1], 3, "!"), out5(3, 0, 2), &rest);
    assert_rejected_without_effect(&open, &del(3, 3, &[5], 1, 3), out5(1, 3, 3), &rest);
    assert_rejected_without_effect(&open, &ins(3, 3, &[], 1, "!"), out5(1, 0, 0), &rest);
    // The boundaries themselves are accepted.
    let mut r = EgWalkerText::new();
    apply_all(&mut r, &base);
    apply_all(&mut r, &[ins(3, 2, &[1], 2, "!"), del(4, 2, &[1], 0, 2)]);
    assert_eq!(to_string(&r.visible()), "xyz!");
}

#[test]
fn empty_operations_are_rejected() {
    let base = base_history();
    assert_rejected_without_effect(
        &base,
        &ins(3, 2, &[2], 0, ""),
        ReplayError::EmptyOperation(op(3)),
        &[ins(3, 2, &[2], 0, "q")],
    );
    assert_rejected_without_effect(
        &base,
        &del(3, 2, &[1], 0, 0),
        ReplayError::EmptyOperation(op(3)),
        &[],
    );
}

/// Error precedence (semantics doc §2): `DuplicateEvent`, then
/// `MissingParent`, then `EmptyOperation`, then `OutOfRange`. Each event
/// below fails every later check too.
#[test]
fn error_precedence() {
    let base = base_history();
    // Duplicate ID, missing parent, empty, and out of range.
    assert_rejected_without_effect(
        &base,
        &ins(2, 2, &[7], 99, ""),
        ReplayError::DuplicateEvent(op(2)),
        &[],
    );
    // Missing parent, empty, and out of range.
    assert_rejected_without_effect(
        &base,
        &del(3, 2, &[8, 7], u32::MAX, 0),
        ReplayError::MissingParent {
            event: op(3),
            parent: op(7),
        },
        &[],
    );
    // Empty and out of range, at the parent version and at the current one.
    for parents in [&[1u64][..], &[2]] {
        assert_rejected_without_effect(
            &base,
            &ins(3, 2, parents, 99, ""),
            ReplayError::EmptyOperation(op(3)),
            &[],
        );
        assert_rejected_without_effect(
            &base,
            &del(3, 2, parents, u32::MAX, 0),
            ReplayError::EmptyOperation(op(3)),
            &[],
        );
    }
}

/// Shared fixture added at integration (coordinator, 2026-11-21): x's right
/// origin is `end` and y's is `b`; `end` sorts after every character, so
/// x, as the right sibling with the later origin, comes first.
#[test]
fn right_origin_end_sorts_first_among_right_siblings() {
    let events = vec![
        ins(1, 1, &[], 0, "a"),
        ins(2, 2, &[], 0, "b"),
        ins(3, 1, &[1], 1, "x"),
        ins(4, 2, &[1, 2], 1, "y"),
    ];
    assert_eq!(to_string(&oracle::fugue_max(&events)), "axyb");
    for order in delivery_orders(&events, 1_000) {
        for mut r in [EgWalkerText::new(), EgWalkerText::without_optimizations()] {
            for &i in &order {
                r.apply(&events[i]).unwrap();
                r.check_invariants().unwrap();
            }
            assert_eq!(to_string(&r.visible()), "axyb", "order {order:?}");
        }
    }
}

/// A rejected event that forced a rebuild of the internal state still
/// leaves the replica's results unchanged, and its ID stays free.
#[test]
fn rejection_after_a_rebuild_has_no_effect() {
    let base = vec![
        ins(1, 1, &[], 0, "hello"),
        ins(2, 1, &[1], 5, " world"),
        ins(3, 1, &[2], 0, ">"),
    ];
    let mut r = EgWalkerText::new();
    apply_all(&mut r, &base);
    assert_eq!(r.internal_records(), None);
    let before = format!("{r:?}");
    let bad = ins(4, 2, &[1], 6, "!"); // version {1} has 5 characters
    assert!(matches!(r.apply(&bad), Err(ReplayError::OutOfRange { .. })));
    // The check needed a rebuild, but it was staged and dropped.
    assert_eq!(format!("{r:?}"), before);
    assert_eq!(r.stats().rebuilds, 0);
    assert_eq!(r.internal_records(), None);
    assert_eq!(to_string(&r.visible()), ">hello world");
    let good = ins(4, 2, &[1], 5, "!");
    r.apply(&good).unwrap();
    let mut control = EgWalkerText::without_optimizations();
    apply_all(&mut control, &base);
    control.apply(&good).unwrap();
    assert_eq!(r.visible(), control.visible());
    // " world" (op 2) and "!" (op 4) are both right children of `o` with
    // right origin `end`, so the smaller op comes first.
    assert_eq!(to_string(&r.visible()), ">hello world!");
}

// ---------------------------------------------------------------------------
// Optimizations
// ---------------------------------------------------------------------------

/// One actor typing: every event's parents are the current frontier, so
/// every event takes the fast path and no internal state is ever built.
#[test]
fn sequential_history_uses_only_the_fast_path() {
    let mut r = EgWalkerText::new();
    let mut parents = vec![];
    for (i, c) in "Hello, wörld 😀".chars().enumerate() {
        let id = i as u64 + 1;
        r.apply(&ins(id, 1, &parents, i as u32, &c.to_string()))
            .unwrap();
        parents = vec![id];
    }
    r.apply(&del(100, 1, &parents, 5, 1)).unwrap();
    let s = r.stats();
    assert_eq!(s.fast_path, 15, "14 inserts and a delete");
    assert_eq!((s.walked, s.rebuilds, s.replayed), (0, 0, 0));
    assert_eq!(r.internal_records(), None);
    assert_eq!(to_string(&r.visible()), "Hello wörld 😀");
}

/// A long sequential prefix, then a branch that forks two events before the
/// head: the rebuild replays only the events after the latest critical
/// version (one base run for the prefix), and the merge clears the state.
#[test]
fn rebuild_starts_at_the_latest_critical_version() {
    let mut events = vec![ins(1, 1, &[], 0, "abcdefgh")];
    for i in 2..=10u64 {
        events.push(ins(i, 1, &[i - 1], (i - 1) as u32, "x"));
    }
    // Two more local edits after event 10, then a concurrent edit made at
    // version {10}, and a merge.
    events.push(del(11, 1, &[10], 0, 3));
    events.push(ins(12, 1, &[11], 0, "AB"));
    let concurrent = ins(13, 2, &[10], 4, "Z");
    let merge = ins(14, 2, &[12, 13], 0, "<");

    let mut r = EgWalkerText::new();
    apply_all(&mut r, &events);
    assert_eq!(r.stats().fast_path, 12);
    r.apply(&concurrent).unwrap();
    let s = r.stats();
    assert_eq!(s.rebuilds, 1);
    assert_eq!(
        s.replayed, 2,
        "only events 11 and 12 follow the critical {{10}}"
    );
    assert_eq!(r.internal_base(), Some(10));
    r.check_invariants().unwrap();
    r.apply(&merge).unwrap();
    assert_eq!(r.internal_records(), None, "a single head clears the state");
    assert_eq!(r.stats().clears, 1);

    let mut all = events.clone();
    all.extend([concurrent, merge]);
    let mut control = EgWalkerText::without_optimizations();
    apply_all(&mut control, &all);
    assert_eq!(r.visible(), control.visible());
    assert_eq!(r.visible(), oracle::fugue_max(&all));
}

/// While two branches stay open, the kept internal state is reused: one
/// rebuild serves many concurrent events, and none is replayed twice.
#[test]
fn kept_state_is_reused_while_branches_are_open() {
    let mut events = vec![ins(1, 1, &[], 0, "base")];
    let (mut a, mut b) = (1u64, 1u64);
    for k in 0..6u64 {
        let ida = 10 + 2 * k;
        let idb = 11 + 2 * k;
        events.push(ins(ida, 1, &[a], 0, "a"));
        events.push(ins(idb, 2, &[b], 4 + k as u32, "b"));
        a = ida;
        b = idb;
    }
    let mut r = EgWalkerText::new();
    for e in &events {
        r.apply(e).unwrap();
        r.check_invariants().unwrap();
    }
    let s = r.stats();
    assert_eq!(s.fast_path, 2, "event 1 and branch a's first event");
    assert_eq!(s.rebuilds, 1);
    assert_eq!(s.replayed, 1, "the rebuild replays event 10 once");
    assert_eq!(s.walked, 11);
    assert!(s.retreats > 0 && s.advances > 0);
    assert_eq!(r.internal_base(), Some(1));
    assert_eq!(r.visible(), oracle::fugue_max(&events));
    assert_eq!(to_string(&r.visible()), "aaaaaabasebbbbbb");
}

/// The critical version has tombstones and a right child (`b` is the right
/// child of `a` inside one insert, then deleted). After clearing, concurrent
/// inserts next to the dropped tombstone go through the base run, which
/// treats `a` as having no right child. Every ID order and delivery order
/// must agree with the unoptimized replay and the oracle.
#[test]
fn clearing_drops_tombstones_safely() {
    let ids = [3u64, 4, 5, 6];
    for perm in permutations(&ids) {
        let [x, y, z, w] = [perm[0], perm[1], perm[2], perm[3]];
        let events = vec![
            ins(1, 1, &[], 0, "abc"),
            del(2, 1, &[1], 1, 1), // "ac", tombstone b: critical
            ins(x, 2, &[2], 1, "X"),
            ins(y, 3, &[2], 1, "Y"),
            ins(z, 4, &[2], 2, "Z"),
            ins(w, 3, &[2, y], 1, "W"),
        ];
        let expected = oracle::fugue_max(&events);
        for order in delivery_orders(&events, 1_000) {
            let ordered: Vec<_> = order.iter().map(|&i| events[i].clone()).collect();
            let mut r = EgWalkerText::new();
            apply_all(&mut r, &ordered);
            r.check_invariants().unwrap();
            assert_eq!(r.visible(), expected, "ids {perm:?}, order {order:?}");
            let mut u = EgWalkerText::without_optimizations();
            apply_all(&mut u, &ordered);
            assert_eq!(u.visible(), expected, "ids {perm:?}, order {order:?}");
        }
        // In the delivery order as listed, the second concurrent insert
        // rebuilds from the critical version {2}: base "ac", no tombstone.
        let mut r = EgWalkerText::new();
        apply_all(&mut r, &events[..4]);
        assert_eq!(r.internal_base(), Some(2));
        assert_eq!(r.stats().rebuilds, 1);
    }
}

/// Multi-character events are one record; splits happen only where needed
/// and runs merge back when their states agree again.
#[test]
fn run_length_grouping() {
    let mut r = EgWalkerText::without_optimizations();
    r.apply(&ins(1, 1, &[], 0, "abcdef")).unwrap();
    assert_eq!(r.internal_records(), Some(1));
    // Delete "bcde": a | bcde | f.
    r.apply(&del(2, 1, &[1], 1, 4)).unwrap();
    assert_eq!(r.internal_records(), Some(3));
    // Concurrently delete "c": its record splits off (a | b | c | de | f).
    r.apply(&del(3, 2, &[1], 2, 1)).unwrap();
    assert_eq!(r.internal_records(), Some(5));
    r.check_invariants().unwrap();
    // An event that sees only delete 2: retreating 3 makes b, c, de equal
    // again (prepare Del 1, effect Del), so they merge: a | bcde | f | !.
    r.apply(&ins(4, 1, &[2], 2, "!")).unwrap();
    assert_eq!(r.internal_records(), Some(4));
    r.check_invariants().unwrap();
    assert_eq!(to_string(&r.visible()), "af!");

    // A long insert, and the base run after clearing, are one record each.
    let long: String = "λ".repeat(1_000);
    let mut r = EgWalkerText::new();
    r.apply(&ins(1, 1, &[], 0, &long)).unwrap();
    r.apply(&ins(2, 1, &[1], 1_000, "!")).unwrap();
    r.apply(&ins(3, 2, &[1], 500, "?")).unwrap();
    // Rebuilt from {1}: base run [0, 500) | ? | base run [500, 1000) | !.
    assert_eq!(r.internal_base(), Some(1));
    assert_eq!(r.internal_records(), Some(4));
    r.check_invariants().unwrap();
}

/// `text_parents` need not be an antichain (`Frontier` docs): a redundant
/// ancestor names the same version. At the head that still takes the fast
/// path; concurrently it interprets positions in the same version.
#[test]
fn redundant_parents_name_the_same_version() {
    let events = vec![
        ins(1, 1, &[], 0, "ab"),
        ins(2, 1, &[1], 2, "c"),
        ins(3, 1, &[1, 2], 0, "<"), // = {2}, the head
        ins(4, 2, &[1, 2], 3, "!"), // = {2}, concurrent with 3
        ins(5, 3, &[1, 3], 1, "y"), // = {3}, concurrent with 4
    ];
    let mut r = EgWalkerText::new();
    apply_all(&mut r, &events[..3]);
    assert_eq!(r.stats().fast_path, 3);
    assert_eq!(to_string(&r.visible()), "<abc");
    let expected = oracle::fugue_max(&events);
    assert_eq!(to_string(&expected), "<yabc!");
    for order in delivery_orders(&events, 1_000) {
        for mut r in [EgWalkerText::new(), EgWalkerText::without_optimizations()] {
            for &i in &order {
                r.apply(&events[i]).unwrap();
                r.check_invariants().unwrap();
            }
            assert_eq!(r.visible(), expected, "order {order:?}");
        }
    }
}

/// Without optimizations, the internal state is never cleared or rebuilt.
#[test]
fn unoptimized_mode_keeps_one_state() {
    let mut r = EgWalkerText::without_optimizations();
    let events = [
        ins(1, 1, &[], 0, "ab"),
        ins(2, 1, &[1], 2, "c"),
        ins(3, 2, &[1], 0, "z"),
        ins(4, 1, &[2, 3], 0, "<"),
    ];
    for e in &events {
        r.apply(e).unwrap();
        assert_eq!(r.internal_base(), Some(0));
    }
    let s = r.stats();
    assert_eq!((s.fast_path, s.rebuilds, s.clears, s.walked), (0, 0, 0, 4));
    assert_eq!(r.visible(), oracle::fugue_max(&events));
}

// ---------------------------------------------------------------------------
// Random histories
// ---------------------------------------------------------------------------

/// One step of a random history, interpreted by [`build_history`].
#[derive(Clone, Debug)]
struct Step {
    replica: u8,
    kind: u8,
    a: u32,
    b: u32,
    text: Vec<u8>,
    salt: u16,
    other: u8,
}

fn step() -> impl Strategy<Value = Step> {
    (
        any::<u8>(),
        0u8..10,
        any::<u32>(),
        any::<u32>(),
        prop::collection::vec(any::<u8>(), 1..=3),
        any::<u16>(),
        any::<u8>(),
    )
        .prop_map(|(replica, kind, a, b, text, salt, other)| Step {
            replica,
            kind,
            a,
            b,
            text,
            salt,
            other,
        })
}

const ALPHABET: [char; 8] = ['a', 'b', 'c', 'ü', '中', '😀', 'e', '\u{301}'];

/// A simulated peer: both replay modes over the events it knows.
struct Peer {
    fast: EgWalkerText,
    slow: EgWalkerText,
    known: Vec<bool>,
    frontier: Vec<OpId>,
}

impl Peer {
    fn learn(&mut self, i: usize, e: &TextEvent) {
        self.fast.apply(e).unwrap();
        self.slow.apply(e).unwrap();
        assert_eq!(self.fast.visible(), self.slow.visible(), "{:?}", e.id);
        self.fast.check_invariants().unwrap();
        self.slow.check_invariants().unwrap();
        self.frontier.retain(|f| !e.text_parents.contains(f));
        self.frontier.push(e.id);
        self.known[i] = true;
    }
}

/// Interprets the steps: each peer edits against its own frontier, and
/// merges pull every event another peer knows. Returns all events in
/// creation order (a causal order) and the peers.
fn build_history(replicas: usize, steps: &[Step]) -> (Vec<TextEvent>, Vec<Peer>) {
    let mut peers: Vec<Peer> = (0..replicas)
        .map(|_| Peer {
            fast: EgWalkerText::new(),
            slow: EgWalkerText::without_optimizations(),
            known: Vec::new(),
            frontier: Vec::new(),
        })
        .collect();
    let mut events: Vec<TextEvent> = Vec::new();
    for (counter, s) in steps.iter().enumerate() {
        let me = s.replica as usize % replicas;
        let len = peers[me].fast.visible().len() as u32;
        let new_op = match s.kind {
            0..=4 => Some(TextOp::Insert {
                pos: s.a % (len + 1),
                text: s
                    .text
                    .iter()
                    .map(|&t| ALPHABET[t as usize % ALPHABET.len()])
                    .collect(),
            }),
            5..=7 if len > 0 => {
                let pos = s.a % len;
                Some(TextOp::Delete {
                    pos,
                    len: 1 + s.b % (len - pos).min(3),
                })
            }
            _ => None,
        };
        match new_op {
            Some(op) => {
                // Unique: the low byte is the step counter (< 256 steps).
                let n = ((s.salt as u64) << 8) | counter as u64;
                let id = OpId::from_u64(n);
                let e = TextEvent {
                    id,
                    author: ActorId::from_u64(me as u64 + 1),
                    intent: IntentId::from_u64(n),
                    text_parents: peers[me].frontier.iter().copied().collect(),
                    auth_deps: Frontier::root(),
                    op,
                };
                events.push(e.clone());
                for p in &mut peers {
                    p.known.push(false);
                }
                let i = events.len() - 1;
                peers[me].learn(i, &e);
            }
            None => {
                let from = s.other as usize % replicas;
                for (i, e) in events.iter().enumerate() {
                    if peers[from].known[i] && !peers[me].known[i] {
                        peers[me].learn(i, e);
                    }
                }
            }
        }
    }
    (events, peers)
}

/// A random causal delivery order: repeatedly pick a ready event.
fn random_order(events: &[TextEvent], mut seed: u64) -> Vec<usize> {
    let mut placed = vec![false; events.len()];
    let mut out = Vec::with_capacity(events.len());
    while out.len() < events.len() {
        let ready: Vec<usize> = (0..events.len())
            .filter(|&i| {
                !placed[i]
                    && events[i].text_parents.iter().all(|p| {
                        events
                            .iter()
                            .position(|e| e.id == *p)
                            .is_some_and(|j| placed[j])
                    })
            })
            .collect();
        // xorshift64
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let pick = ready[(seed % ready.len() as u64) as usize];
        placed[pick] = true;
        out.push(pick);
    }
    out
}

fn proptest_config() -> Config {
    Config {
        cases: 384,
        rng_seed: RngSeed::Fixed(0x00e9_3a1c_e2a1_0001),
        // Integration tests have no `lib.rs` beside them, so name the file.
        // The checked-in seeds include cases found by mutation runs.
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/text_egwalker.txt"
        )))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(proptest_config())]

    /// Convergence over random delivery orders, optimized against
    /// unoptimized, and both against the definitional oracle.
    #[test]
    fn random_histories_converge(
        replicas in 2usize..=5,
        steps in prop::collection::vec(step(), 1..=40),
        seeds in prop::collection::vec(1u64..u64::MAX, 4),
    ) {
        let (events, mut peers) = build_history(replicas, &steps);
        let expected = oracle::fugue_max(&events);

        // Each peer's own incremental state matches the oracle on what it
        // knows, and after learning everything it converges.
        for p in &mut peers {
            let known: Vec<TextEvent> = events
                .iter()
                .zip(&p.known)
                .filter(|(_, k)| **k)
                .map(|(e, _)| e.clone())
                .collect();
            prop_assert_eq!(p.fast.visible(), oracle::fugue_max(&known));
            for (i, e) in events.iter().enumerate() {
                if !p.known[i] {
                    p.learn(i, e);
                }
            }
            prop_assert_eq!(p.fast.visible(), expected.clone());
        }

        // Fresh replicas over random causal delivery orders.
        for &seed in &seeds {
            let order = random_order(&events, seed);
            let mut fast = EgWalkerText::new();
            let mut slow = EgWalkerText::without_optimizations();
            for &i in &order {
                fast.apply(&events[i]).unwrap();
                slow.apply(&events[i]).unwrap();
                prop_assert_eq!(fast.visible(), slow.visible());
            }
            fast.check_invariants().unwrap();
            slow.check_invariants().unwrap();
            prop_assert_eq!(fast.visible(), expected.clone());
        }

        // Small histories: every delivery order.
        if events.len() <= 7 {
            for order in delivery_orders(&events, 2_000) {
                let mut fast = EgWalkerText::new();
                for &i in &order {
                    fast.apply(&events[i]).unwrap();
                }
                prop_assert_eq!(fast.visible(), expected.clone());
            }
        }
    }
}

/// The proptest must actually reach the code paths it is meant to cover.
#[test]
fn random_histories_exercise_every_path() {
    let mut runner = proptest::test_runner::TestRunner::new(proptest_config());
    let strategy = (2usize..=5, prop::collection::vec(step(), 1..=40));
    let mut total = deve_crdt_stats::Totals::default();
    for _ in 0..200 {
        let (replicas, steps) = strategy.new_tree(&mut runner).unwrap().current();
        let (_, peers) = build_history(replicas, &steps);
        for p in &peers {
            total.add(&p.fast);
        }
    }
    assert!(total.fast_path > 0, "{total:?}");
    assert!(total.rebuilds > 0, "{total:?}");
    assert!(total.rebuilds_from_nonempty_base > 0, "{total:?}");
    assert!(total.clears > 0, "{total:?}");
    assert!(total.retreats > 0 && total.advances > 0, "{total:?}");
    assert!(total.reuses > 0, "{total:?}");
}

mod deve_crdt_stats {
    use deve_crdt::text::EgWalkerText;

    #[derive(Default, Debug)]
    pub struct Totals {
        pub fast_path: u64,
        pub rebuilds: u64,
        pub rebuilds_from_nonempty_base: u64,
        pub clears: u64,
        pub retreats: u64,
        pub advances: u64,
        /// Walked events that did not need a rebuild.
        pub reuses: u64,
    }

    impl Totals {
        pub fn add(&mut self, r: &EgWalkerText) {
            let s = r.stats();
            self.fast_path += s.fast_path;
            self.rebuilds += s.rebuilds;
            self.clears += s.clears;
            self.retreats += s.retreats;
            self.advances += s.advances;
            self.reuses += s.walked.saturating_sub(s.rebuilds);
            if r.internal_base().is_some_and(|b| b > 0) {
                self.rebuilds_from_nonempty_base += 1;
            }
        }
    }
}

fn permutations(items: &[u64]) -> Vec<Vec<u64>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut p in permutations(&rest) {
            p.insert(0, first);
            out.push(p);
        }
    }
    out
}

/// A direct transcription of the definitional semantics
/// (`docs/work/1a-semantics.md` §2; [F] Alg. 1 with §5.3), written for
/// these tests: an explicit tree, re-traversed for every event. Quadratic
/// or worse; independent of the implementation under test.
mod oracle {
    use deve_crdt::causal_order;
    use deve_crdt::text::VisibleChar;
    use deve_model::{CharId, OpId, TextEvent, TextOp};
    use std::cmp::Reverse;
    use std::collections::{BTreeMap, BTreeSet};

    const ROOT: usize = 0;

    struct Node {
        ch: Option<VisibleChar>, // None for the root
        /// Right origin (a node index), `None` = end. Right children only.
        right_origin: Option<usize>,
        left: Vec<usize>,
        right: Vec<usize>,
    }

    fn traverse(nodes: &[Node], n: usize, out: &mut Vec<usize>) {
        for &c in &nodes[n].left {
            traverse(nodes, c, out);
        }
        if n != ROOT {
            out.push(n);
        }
        for &c in &nodes[n].right {
            traverse(nodes, c, out);
        }
    }

    pub fn fugue_max(events: &[TextEvent]) -> Vec<VisibleChar> {
        let order = causal_order(events).expect("valid history");
        let mut past: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        let mut nodes = vec![Node {
            ch: None,
            right_origin: None,
            left: vec![],
            right: vec![],
        }];
        let mut deletes: Vec<(OpId, Vec<usize>)> = vec![];
        for e in order {
            // V = Events(text_parents).
            let mut v = BTreeSet::new();
            for p in e.text_parents.iter() {
                v.insert(*p);
                v.extend(past[p].iter().copied());
            }
            let mut list = vec![];
            traverse(&nodes, ROOT, &mut list);
            let in_v = |n: usize| v.contains(&nodes[n].ch.unwrap().id.op);
            let deleted_in_v =
                |n: usize| deletes.iter().any(|(d, t)| v.contains(d) && t.contains(&n));
            let visible: Vec<usize> = list
                .iter()
                .copied()
                .filter(|&n| in_v(n) && !deleted_in_v(n))
                .collect();
            match &e.op {
                TextOp::Insert { pos, text } => {
                    let pos = *pos as usize;
                    let left = if pos == 0 { ROOT } else { visible[pos - 1] };
                    let after = if left == ROOT {
                        0
                    } else {
                        list.iter().position(|&n| n == left).unwrap() + 1
                    };
                    let right = list[after..].iter().copied().find(|&n| in_v(n));
                    let has_right_child = nodes[left].right.iter().any(|&c| in_v(c));
                    let ro_pos = |ro: Option<usize>| {
                        ro.map_or(usize::MAX, |r| list.iter().position(|&x| x == r).unwrap())
                    };
                    let mut prev: Option<usize> = None;
                    for (k, value) in text.chars().enumerate() {
                        let id = CharId {
                            op: e.id,
                            offset: k as u32,
                        };
                        let n = nodes.len();
                        nodes.push(Node {
                            ch: Some(VisibleChar {
                                id,
                                value,
                                author: e.author,
                            }),
                            right_origin: right,
                            left: vec![],
                            right: vec![],
                        });
                        let (parent, is_left) = match prev {
                            Some(p) => (p, false),
                            None if !has_right_child => (left, false),
                            None => (right.expect("a right child implies a next node"), true),
                        };
                        if is_left {
                            // Left siblings: ascending CharId.
                            let sibs = &nodes[parent].left;
                            let at = sibs
                                .iter()
                                .position(|&s| nodes[s].ch.unwrap().id > id)
                                .unwrap_or(sibs.len());
                            nodes[parent].left.insert(at, n);
                        } else {
                            // Right siblings: right origin in reverse list
                            // order (end last in the list, so first here),
                            // then ascending CharId.
                            let key = |s: usize| {
                                (
                                    Reverse(ro_pos(nodes[s].right_origin)),
                                    nodes[s].ch.unwrap().id,
                                )
                            };
                            let mine = key(n);
                            let sibs = &nodes[parent].right;
                            let at = sibs
                                .iter()
                                .position(|&s| key(s) > mine)
                                .unwrap_or(sibs.len());
                            nodes[parent].right.insert(at, n);
                        }
                        prev = Some(n);
                    }
                }
                TextOp::Delete { pos, len } => {
                    let (pos, len) = (*pos as usize, *len as usize);
                    deletes.push((e.id, visible[pos..pos + len].to_vec()));
                }
                TextOp::Undo { .. } | TextOp::Revert { .. } => {
                    panic!("the oracle models insert and delete only")
                }
            }
            past.insert(e.id, v);
        }
        let mut list = vec![];
        traverse(&nodes, ROOT, &mut list);
        list.into_iter()
            .filter(|n| !deletes.iter().any(|(_, t)| t.contains(n)))
            .map(|n| nodes[n].ch.unwrap())
            .collect()
    }
}
// ---------------------------------------------------------------------------
// Undo (Phase 1b, B3, U2)
// ---------------------------------------------------------------------------

mod undo {
    use super::common::order::delivery_orders;
    use super::common::undo_fixtures::{
        A, B, C, H, chars, check_text_undo_errors, check_text_undo_fixtures, delete, e7,
        e7_rebuild_base, insert, parents, revert, text_undo_errors, text_undo_fixtures, undo,
    };
    use super::{Unoptimized, apply_all};
    use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, to_string};

    fn modes() -> [EgWalkerText; 4] {
        [
            EgWalkerText::new(),
            EgWalkerText::without_optimizations(),
            EgWalkerText::with_node_capacity(true, 3),
            EgWalkerText::with_node_capacity(false, 3),
        ]
    }

    #[test]
    fn undo_fixtures_in_every_delivery_order() {
        check_text_undo_fixtures::<EgWalkerText>(2_000);
    }

    #[test]
    fn undo_fixtures_in_every_delivery_order_unoptimized() {
        check_text_undo_fixtures::<Unoptimized>(2_000);
    }

    #[test]
    fn undo_errors() {
        check_text_undo_errors::<EgWalkerText>();
        check_text_undo_errors::<Unoptimized>();
    }

    /// Every undo fixture with the internal invariants checked after every
    /// event, in up to 500 delivery orders, in both modes and at the
    /// smallest node capacity.
    #[test]
    fn undo_fixtures_keep_the_internal_invariants() {
        for f in text_undo_fixtures() {
            let mut orders = delivery_orders(&f.events, 500);
            orders.push((0..f.events.len()).collect());
            for order in orders {
                for mut r in modes() {
                    for &i in &order {
                        r.apply(&f.events[i]).unwrap();
                        r.check_invariants()
                            .unwrap_or_else(|e| panic!("{}: {order:?}: {e}", f.name));
                    }
                    assert_eq!(r.visible(), f.expected.visible, "{}: {order:?}", f.name);
                }
            }
        }
    }

    /// A rejected control op leaves every field unchanged (the `Debug`
    /// rendering covers events, document, undo counts, critical prefixes,
    /// internal state and counters), in both modes.
    #[test]
    fn undo_errors_leave_no_trace() {
        for f in text_undo_errors() {
            for mut r in modes() {
                apply_all(&mut r, &f.setup);
                let before = format!("{r:?}");
                let got = r.apply(&f.probe);
                assert_eq!(got, f.expected, "{}", f.name);
                if got.is_err() {
                    assert_eq!(format!("{r:?}"), before, "{}", f.name);
                }
                r.check_invariants().unwrap();
            }
        }
    }

    /// E7 (spec §6, U13): the fixed base `{12}`, after `dw`, where `w` is
    /// not visible, is rejected by the base check, because the undo of
    /// `dw` reaches `w`, inserted below it. The rebuild that runs instead
    /// starts at the critical version `{2}`, just before `w`'s insert, so
    /// `w` is an inserted record of the state, not part of the base run.
    /// It is not the empty base.
    #[test]
    fn e7_rejects_the_fixed_base() {
        let f = e7();
        let mut r = EgWalkerText::new();
        apply_all(&mut r, &f.events[..15]);
        let undo_dw = &f.events[15];
        assert_eq!(
            r.base_is_admissible(&e7_rebuild_base(), undo_dw),
            Some(false)
        );
        assert_eq!(r.base_is_admissible(&parents(&[2]), undo_dw), Some(true));
        assert_eq!(r.base_is_admissible(&parents(&[3]), undo_dw), Some(false));
        let before = r.stats();
        assert_eq!(before.bases_rejected, 0, "no control op so far");
        assert_eq!(r.internal_records(), None, "a single head: cleared");
        r.apply(undo_dw).unwrap();
        let s = r.stats();
        // Critical prefixes 15, 14, 12, 11, 9, 8, 7, 5, 4, 3 are passed
        // over; prefix 2 (events 1 and 2) is the base, and events 3 to 15
        // are replayed.
        assert_eq!(s.bases_rejected, 10);
        assert_eq!(
            (s.rebuilds - before.rebuilds, s.replayed - before.replayed),
            (1, 13)
        );
        assert_eq!(s.chars_shown, 4, "w comes back");
        apply_all(&mut r, &f.events[16..]);
        r.check_invariants().unwrap();
        assert_eq!(r.visible(), f.expected.visible);
        assert_eq!(r.undone(), f.expected.undone);
        assert_eq!(r.control(), f.expected.control);

        // Clearing off: the unoptimized replay never rebuilds.
        let mut u = EgWalkerText::without_optimizations();
        apply_all(&mut u, &f.events);
        assert_eq!(u.stats().rebuilds, 0);
        assert_eq!(u.visible(), f.expected.visible);
    }

    /// E15 (spec §6): the probe `y` with parents `{r2}` is applied after the
    /// neutral merge `r3`, so the replay must retreat `r3` and `r1` to reach
    /// `{i, u, r2}`, and `u` must stay cancelled by `r2` there.
    #[test]
    fn e15_retreat_is_executed() {
        let f = text_undo_fixtures()
            .into_iter()
            .find(|f| f.name.starts_with("E15"))
            .unwrap();
        for mut r in modes() {
            apply_all(&mut r, &f.events[..5]);
            let before = r.stats();
            r.apply(&f.events[5]).unwrap();
            let after = r.stats();
            if after.rebuilds == before.rebuilds {
                // The kept state (unoptimized) moves from {r3} to {r2}:
                // exactly r3 and r1 are retreated, nothing is advanced.
                assert_eq!(
                    (
                        after.retreats - before.retreats,
                        after.advances - before.advances
                    ),
                    (2, 0)
                );
            } else {
                // Rebuilt from the empty base (every revert reaches x);
                // the replay's own moves count too.
                assert!(after.retreats >= before.retreats + 2, "{after:?}");
            }
            r.check_invariants().unwrap();
            assert_eq!(to_string(&r.visible()), "xy");
            assert_eq!(r.visible(), f.expected.visible);
        }
        // The kept-state case is reached.
        let mut u = EgWalkerText::without_optimizations();
        apply_all(&mut u, &f.events);
        assert_eq!(u.stats().rebuilds, 0);
    }

    /// Rejections whose prepare-version move crosses control ops, on a kept
    /// state: `x`, its undo, a revert of it, and `y` concurrent with the
    /// revert. Probe 1 retreats the undo, probe 2 advances the revert; both
    /// are out of range, so the state moves back. The logical state (the
    /// `Debug` rendering, which omits B-tree layout) and the counters must
    /// be as before; the layout itself is not observed (see
    /// `rejection_keeps_logical_state_and_later_behaviour`).
    #[test]
    fn rejections_across_control_ops_leave_no_trace() {
        let setup = [
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 90, &[1], A, 1),
            revert(3, A, 91, &[2], &[2]),
            insert(4, B, 1, &[2], 0, "y"),
        ];
        for mut r in modes() {
            apply_all(&mut r, &setup);
            assert!(r.internal_records().is_some(), "a kept state");
            let before = (format!("{r:?}"), r.stats());
            for (parents, pos) in [(&[1u64][..], 2), (&[3][..], 5)] {
                let probe = insert(5, B, 2, parents, pos, "!");
                assert!(matches!(
                    r.apply(&probe),
                    Err(deve_crdt::ReplayError::OutOfRange { .. })
                ));
                assert_eq!((format!("{r:?}"), r.stats()), before);
                r.check_invariants().unwrap();
            }
            assert_eq!(to_string(&r.visible()), "yx");
        }
    }

    /// `low` of a walked delete whose target is a base character: exact
    /// when the target is still visible (the document gives its number),
    /// 0 when a concurrent delete already hid it. The rebuild for an undo
    /// of the delete starts at the base that bound allows.
    #[test]
    fn walked_delete_lows() {
        // Exact: "ab" (1), "c" (2), and at {2} both "x" at 0 (3) and the
        // delete of c (4, walked from base {2}, where c is a base
        // character). c was inserted by event index 1, so the undo (5)
        // rebuilds from prefix {1}, replaying events 2 to 4.
        let exact = [
            insert(1, A, 1, &[], 0, "ab"),
            insert(2, A, 2, &[1], 2, "c"),
            insert(3, A, 3, &[2], 0, "x"),
            delete(4, B, 1, &[2], 2, 1),
            undo(5, B, 90, &[3, 4], B, 1),
        ];
        let mut r = EgWalkerText::new();
        apply_all(&mut r, &exact[..4]);
        assert_eq!(r.internal_base(), Some(2));
        let before = r.stats();
        r.apply(&exact[4]).unwrap();
        let s = r.stats();
        assert_eq!(
            (s.rebuilds - before.rebuilds, s.replayed - before.replayed),
            (1, 3)
        );
        assert_eq!(s.chars_shown - before.chars_shown, 1);
        r.check_invariants().unwrap();
        assert_eq!(to_string(&r.visible()), "xabc");

        // Fallback: two concurrent deletes of c at {2}. The first is on the
        // fast path (exact); the second is walked from base {2} and finds
        // c already hidden there, so its bound is 0, and undoing it
        // replays from the empty base, showing nothing: the first delete
        // still hides c. Undoing the first then shows c.
        let fallback = [
            insert(1, A, 1, &[], 0, "ab"),
            insert(2, A, 2, &[1], 2, "c"),
            delete(3, B, 1, &[2], 2, 1),
            delete(4, C, 1, &[2], 2, 1),
            undo(5, C, 90, &[3, 4], C, 1),
            undo(6, B, 90, &[5], B, 1),
        ];
        let mut r = EgWalkerText::new();
        apply_all(&mut r, &fallback[..4]);
        assert_eq!(r.internal_base(), Some(2));
        let before = r.stats();
        r.apply(&fallback[4]).unwrap();
        let s = r.stats();
        assert_eq!(
            (s.rebuilds - before.rebuilds, s.replayed - before.replayed),
            (1, 4)
        );
        assert_eq!(s.chars_shown - before.chars_shown, 0);
        assert_eq!(to_string(&r.visible()), "ab");
        r.apply(&fallback[5]).unwrap();
        assert_eq!(r.stats().chars_shown - before.chars_shown, 1);
        r.check_invariants().unwrap();
        assert_eq!(to_string(&r.visible()), "abc");

        for events in [&exact[..], &fallback[..]] {
            let want = super::undo_oracle::replay(events);
            for order in delivery_orders(events, 100) {
                for mut r in modes() {
                    for &i in &order {
                        r.apply(&events[i]).unwrap();
                    }
                    r.check_invariants().unwrap();
                    assert_eq!((r.visible(), r.undone(), r.control()), want, "{order:?}");
                }
            }
        }
    }

    /// E8: undoing `abc` together with the delete of `b` hides `a` and `c`
    /// and changes nothing for `b`; reverting shows `a` and `c` only. The
    /// counters count net changes per character.
    #[test]
    fn e8_emits_only_net_changes() {
        for mut r in modes() {
            apply_all(
                &mut r,
                &[insert(1, A, 1, &[], 0, "abc"), delete(2, A, 1, &[1], 1, 1)],
            );
            r.apply(&undo(3, A, 90, &[2], A, 1)).unwrap();
            assert_eq!((r.stats().chars_shown, r.stats().chars_hidden), (0, 2));
            r.apply(&revert(4, A, 91, &[3], &[3])).unwrap();
            assert_eq!((r.stats().chars_shown, r.stats().chars_hidden), (2, 2));
            r.check_invariants().unwrap();
            assert_eq!(to_string(&r.visible()), "ac");
        }
    }

    /// E13: an insert interpreted where `x` is visible (its undo reverted),
    /// applied after a concurrent undo hid `x` in the whole version. The
    /// prepare version sees `x`; the effect version does not.
    #[test]
    fn prepare_and_effect_undo_states_differ() {
        let events = [
            insert(1, A, 1, &[], 0, "x"),
            undo(2, H, 90, &[1], A, 1),
            revert(4, H, 91, &[2], &[2]),
            undo(3, A, 92, &[1], A, 1),
            // At {1, 2, 4}, x is visible: y goes right of it.
            insert(5, B, 1, &[4], 1, "y"),
            // Cancel the second undo: x comes back, left of y.
            revert(6, A, 93, &[3, 5], &[3]),
        ];
        for mut r in modes() {
            apply_all(&mut r, &events[..5]);
            r.check_invariants().unwrap();
            assert_eq!(to_string(&r.visible()), "y");
            r.apply(&events[5]).unwrap();
            r.check_invariants().unwrap();
            assert_eq!(to_string(&r.visible()), "xy");
        }
    }

    /// The right origin counts an inserted but hidden character (r4
    /// review): `x`, undo it, insert `y` at 0 (left child of the hidden
    /// `x`), revert the undo: `yx`.
    #[test]
    fn right_origin_counts_hidden_characters() {
        let events = [
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 90, &[1], A, 1),
            insert(3, B, 1, &[2], 0, "y"),
            revert(4, A, 91, &[3], &[2]),
        ];
        for order in delivery_orders(&events, 100) {
            for mut r in modes() {
                for &i in &order {
                    r.apply(&events[i]).unwrap();
                    r.check_invariants().unwrap();
                }
                assert_eq!(to_string(&r.visible()), "yx", "{order:?}");
            }
        }
    }

    /// Re-insertion into the document merges with the span on each side
    /// (D2): undoing deletes brings back one span per run of consecutive
    /// character numbers.
    #[test]
    fn document_reinsertion_merges_both_sides() {
        for mut r in modes() {
            // "abcde" is one span; deleting b and d (two intents) leaves
            // a | c | e.
            apply_all(
                &mut r,
                &[
                    insert(1, A, 1, &[], 0, "abcde"),
                    delete(2, B, 1, &[1], 1, 1),
                    delete(3, B, 2, &[2], 2, 1),
                ],
            );
            assert_eq!(r.document_spans(), 3);
            // Undo b's delete: b merges with a on its left and c on its
            // right.
            r.apply(&undo(4, B, 90, &[3], B, 1)).unwrap();
            r.check_invariants().unwrap();
            assert_eq!(
                (to_string(&r.visible()), r.document_spans()),
                ("abce".into(), 2)
            );
            r.apply(&undo(5, B, 91, &[4], B, 2)).unwrap();
            r.check_invariants().unwrap();
            assert_eq!(
                (to_string(&r.visible()), r.document_spans()),
                ("abcde".into(), 1)
            );
        }
        // One side only: the left (a + bc), then the right (ab + c).
        for (pos, len) in [(1, 2), (0, 2)] {
            for mut r in modes() {
                apply_all(
                    &mut r,
                    &[
                        insert(1, A, 1, &[], 0, "abc"),
                        delete(2, B, 1, &[1], pos, len),
                    ],
                );
                assert_eq!(r.document_spans(), 1);
                r.apply(&undo(3, B, 90, &[2], B, 1)).unwrap();
                r.check_invariants().unwrap();
                assert_eq!(
                    (to_string(&r.visible()), r.document_spans()),
                    ("abc".into(), 1)
                );
            }
        }
        // Neither side, inside a span: "b" (0), "a" (1) before it, "c" (2)
        // after it. Deleting b leaves a and c, numbered 1 and 2: one span,
        // which b's return splits.
        for mut r in modes() {
            apply_all(
                &mut r,
                &[
                    insert(1, A, 1, &[], 0, "b"),
                    insert(2, A, 2, &[1], 0, "a"),
                    insert(3, A, 3, &[2], 2, "c"),
                    delete(4, B, 1, &[3], 1, 1),
                ],
            );
            assert_eq!(r.document_spans(), 1);
            r.apply(&undo(5, B, 90, &[4], B, 1)).unwrap();
            r.check_invariants().unwrap();
            assert_eq!(
                (to_string(&r.visible()), r.document_spans()),
                ("abc".into(), 3)
            );
        }
    }

    /// A delete across several records, B-tree leaves and character storage
    /// chunks (4096 characters each), undone, redone and undone again: the
    /// exact ranges split and merge with the records around them. Every
    /// checkpoint asserts the exact surviving `(op, offset, author)` runs,
    /// derived by hand (U2 review, finding 8), not only their number.
    #[test]
    fn delete_ranges_split_across_runs_and_chunks() {
        let long: String = "λ".repeat(5_000);
        let events = [
            insert(1, A, 1, &[], 0, &long),
            // Concurrent inserts inside the run: it splits into records.
            insert(2, B, 2, &[1], 4_000, "XY"),
            insert(3, H, 3, &[1], 4_100, "Z"),
            insert(4, A, 4, &[2, 3], 10, "W"),
            // One delete over all of them, crossing character 4096.
            delete(5, B, 5, &[4], 5, 4_200),
            undo(6, B, 90, &[5], B, 5),
            revert(7, B, 91, &[6], &[6]),
            revert(8, B, 92, &[7], &[7]),
        ];
        // After 4, at visible positions: λ0..λ9, W, λ10..λ3999, XY,
        // λ4000..λ4099, Z, λ4100..λ4999 (5,004 characters). The delete takes
        // positions 5..4205: λ5..λ9, W, λ10..λ3999, XY, λ4000..λ4099, Z and
        // λ4100..λ4200, leaving λ0..λ4 and λ4201..λ4999.
        let l = |n: usize| "λ".repeat(n);
        let (l10, l3990, l100, l900) = (l(10), l(3_990), l(100), l(900));
        let (l5, l799, l4000, l1000, l5000) = (l(5), l(799), l(4_000), l(1_000), l(5_000));
        let all = chars(&[
            (1, 0, &l10, A),
            (4, 0, "W", A),
            (1, 10, &l3990, A),
            (2, 0, "XY", B),
            (1, 4_000, &l100, A),
            (3, 0, "Z", H),
            (1, 4_100, &l900, A),
        ]);
        let survivors = chars(&[(1, 0, &l5, A), (1, 4_201, &l799, A)]);
        let expected = [
            chars(&[(1, 0, &l5000, A)]),
            chars(&[(1, 0, &l4000, A), (2, 0, "XY", B), (1, 4_000, &l1000, A)]),
            chars(&[
                (1, 0, &l4000, A),
                (2, 0, "XY", B),
                (1, 4_000, &l100, A),
                (3, 0, "Z", H),
                (1, 4_100, &l900, A),
            ]),
            all.clone(),
            survivors.clone(),
            all.clone(),
            survivors,
            all,
        ];
        for mut r in modes() {
            let mut seen = Vec::new();
            for (step, e) in events.iter().enumerate() {
                r.apply(e).unwrap();
                r.check_invariants().unwrap();
                seen.push(r.visible().len());
                assert!(r.visible() == expected[step], "after event {}", step + 1);
            }
            assert_eq!(&seen[4..], &[804, 5_004, 804, 5_004]);
        }
    }

    /// A cover list that crosses a storage chunk of the control pool (4096
    /// entries; U2 review, finding 8): 65 single-character inserts of one
    /// intent, then 64 `Undo`s of it, each covering all 65 inserts, so the
    /// 64th cover occupies pool entries 4095..4160. A `Revert` of all 64
    /// then shows the text again. Compared with [`ReferenceText`] at both
    /// ends.
    #[test]
    fn cover_list_crosses_a_pool_chunk() {
        let mut events: Vec<_> = (1..=65u64)
            .map(|i| {
                let parents: Vec<u64> = (i > 1).then_some(i - 1).into_iter().collect();
                insert(i, A, 1, &parents, u32::try_from(i - 1).unwrap(), "x")
            })
            .collect();
        for i in 66..=129u64 {
            events.push(undo(i, A, 900, &[i - 1], A, 1));
        }
        let undos: Vec<u64> = (66..=129).collect();
        let undone_end = events.len();
        events.push(revert(130, A, 901, &[129], &undos));
        for end in [undone_end, events.len()] {
            let mut reference = ReferenceText::default();
            apply_all(&mut reference, &events[..end]);
            let want = (reference.visible(), reference.undone(), reference.control());
            if end == undone_end {
                assert!(want.0.is_empty());
                assert!(want.1.iter().all(|u| u.covered_by.len() == 64));
            } else {
                assert_eq!(want.0.len(), 65);
            }
            for mut r in modes() {
                apply_all(&mut r, &events[..end]);
                r.check_invariants().unwrap();
                assert!(
                    (r.visible(), r.undone(), r.control()) == want,
                    "{end} events"
                );
            }
        }
    }

    /// The effect rescan of U2 review finding 3: one insert, `m` concurrent
    /// deletes of all of it (one intent), and `u` single-character deletes
    /// of another intent, all on the insert. Undoing the small deletes
    /// changes nothing visible (the big ones still cover everything); undoing
    /// the big ones then shows everything. Compared with [`ReferenceText`]
    /// after every event.
    #[test]
    fn undo_inside_many_concurrent_deletes() {
        let (m, u) = (24u64, 24u64);
        let n = u32::try_from(2 * u).unwrap();
        let mut events = vec![insert(1, A, 1, &[], 0, &"λ".repeat(n as usize))];
        for k in 0..m {
            events.push(delete(2 + k, C, 8, &[1], 0, n));
        }
        for k in 0..u {
            let pos = u32::try_from(2 * k).unwrap();
            events.push(delete(2 + m + k, B, 7, &[1], pos, 1));
        }
        let heads: Vec<u64> = (2..2 + m + u).collect();
        events.push(undo(2 + m + u, B, 90, &heads, B, 7));
        events.push(undo(3 + m + u, C, 90, &[2 + m + u], C, 8));
        for mut r in modes() {
            let mut reference = ReferenceText::default();
            for e in &events {
                reference.apply(e).unwrap();
                r.apply(e).unwrap();
                assert!(r.visible() == reference.visible(), "{:?}", e.id);
            }
            r.check_invariants().unwrap();
            assert_eq!(r.visible().len(), n as usize);
            assert_eq!(
                (r.undone(), r.control()),
                (reference.undone(), reference.control())
            );
        }
    }

    /// A rejected event may leave the internal state's B-tree laid out
    /// differently, but not its logical state, counters or later behaviour
    /// (U2 review, finding 6). With nodes of 3 entries and a kept state,
    /// "abc", delete `b`, undo the delete, then "X" and "Y" leave one leaf
    /// `[abc, X, Y]`. An insert at 99 with parents `{delete b}` retreats the
    /// undo, which splits `abc` and, by the review's trace, the full leaf;
    /// it is out of range, and moving back merges `abc` again in a tree of
    /// two leaves. The layout is not observable here, so the test checks
    /// what is promised instead: the `Debug` rendering (logical only) and
    /// the counters are unchanged, and a valid event with the same ID then
    /// gives the same outputs as on a replica that never saw the rejected
    /// one.
    #[test]
    fn rejection_keeps_logical_state_and_later_behaviour() {
        let setup = [
            insert(1, A, 1, &[], 0, "abc"),
            delete(2, A, 2, &[1], 1, 1),
            undo(3, A, 90, &[2], A, 2),
            insert(4, A, 4, &[3], 3, "X"),
            insert(5, A, 5, &[4], 4, "Y"),
        ];
        let bad = insert(6, B, 1, &[2], 99, "!");
        let good = insert(6, B, 1, &[2], 1, "!");
        let after = insert(7, B, 2, &[5, 6], 0, "<");
        let fresh = || {
            let mut r = deve_crdt::text::EgWalkerText::with_node_capacity(false, 3);
            apply_all(&mut r, &setup);
            r
        };
        let mut r = fresh();
        let before = (format!("{r:?}"), r.stats());
        assert!(matches!(
            r.apply(&bad),
            Err(deve_crdt::ReplayError::OutOfRange { visible: 2, .. })
        ));
        assert_eq!((format!("{r:?}"), r.stats()), before);
        r.check_invariants().unwrap();
        let mut control = fresh();
        for e in [&good, &after] {
            r.apply(e).unwrap();
            control.apply(e).unwrap();
            r.check_invariants().unwrap();
            assert_eq!(
                (r.visible(), r.undone(), r.control(), r.stats()),
                (
                    control.visible(),
                    control.undone(),
                    control.control(),
                    control.stats()
                )
            );
        }
        assert_eq!(format!("{r:?}"), format!("{control:?}"));
    }

    /// Cost of `Revert` chains on a single head (U2 review, finding 4),
    /// measured by deterministic counters for chain lengths 64, 128 and
    /// 256: `x`, `c₁ = Undo(x)`, and `cⱼ = Revert(cⱼ₋₁)` with parent
    /// `cⱼ₋₁`. Every `low` is 0.
    ///
    /// - **Consecutive links.** The state a control op used is retained at
    ///   the single head and reused by the next control op, so only `c₁`
    ///   rebuilds (replaying `x`). Each link still cascades through the
    ///   whole chain, in the effect and the prepare counts: about `2j`
    ///   propagation edges for link `j`, `Θ(L²)` in all. Doubling `L` may
    ///   at most quadruple the edges (with a margin for lower-order terms).
    /// - **A fast-path insert between links.** The insert commits a
    ///   primary op, which drops the retained state, so every link rebuilds
    ///   from the empty base and replays the chain so far, each replayed
    ///   link cascading again: `Θ(L²)` replayed events and `Θ(L³)` edges.
    ///   Doubling `L` may at most multiply them by 4 and 8; the lower
    ///   bounds check that the documented growth is real.
    #[test]
    fn revert_chain_cost() {
        let measure = |len: u64, interleave: bool| {
            let mut r = EgWalkerText::new();
            let mut events = vec![insert(1, A, 1, &[], 0, "x")];
            let mut prev_control = 2;
            events.push(undo(2, A, 90, &[1], A, 1));
            let mut id = 3;
            for _ in 1..len {
                if interleave {
                    events.push(insert(id, B, id, &[id - 1], 0, "y"));
                    id += 1;
                }
                events.push(revert(id, A, 90 + id, &[id - 1], &[prev_control]));
                prev_control = id;
                id += 1;
            }
            apply_all(&mut r, &events);
            r.check_invariants().unwrap();
            let mut reference = ReferenceText::default();
            apply_all(&mut reference, &events);
            assert!(r.visible() == reference.visible(), "{len} {interleave}");
            let s = r.stats();
            (s.control_edges, s.replayed, s.rebuilds)
        };
        let lens = [64u64, 128, 256];
        let quad: Vec<_> = lens.iter().map(|&l| measure(l, false)).collect();
        for (&l, &(edges, replayed, rebuilds)) in lens.iter().zip(&quad) {
            assert_eq!((replayed, rebuilds), (1, 1), "L = {l}");
            assert!(edges <= 2 * l * l + 8 * l, "L = {l}: {edges} edges");
        }
        for w in quad.windows(2) {
            let ratio = w[1].0 as f64 / w[0].0 as f64;
            assert!((3.0..=4.5).contains(&ratio), "{quad:?}");
        }
        let cubic: Vec<_> = lens.iter().map(|&l| measure(l, true)).collect();
        for w in cubic.windows(2) {
            let edges = w[1].0 as f64 / w[0].0 as f64;
            let replayed = w[1].1 as f64 / w[0].1 as f64;
            assert!((6.0..=8.5).contains(&edges), "{cubic:?}");
            assert!((3.0..=4.5).contains(&replayed), "{cubic:?}");
        }
        eprintln!("revert chain (edges, replayed, rebuilds): {quad:?} {cubic:?}");
    }

    /// `base_is_admissible` judges the base only (U2 review, finding 7): on
    /// an empty replica, an insert at position 1 is out of range, yet the
    /// empty base is admissible for it.
    #[test]
    fn base_probe_does_not_check_positions() {
        let mut r = EgWalkerText::new();
        let e = insert(1, A, 1, &[], 1, "x");
        assert_eq!(r.base_is_admissible(&parents(&[]), &e), Some(true));
        assert!(matches!(
            r.apply(&e),
            Err(deve_crdt::ReplayError::OutOfRange { .. })
        ));
    }

    /// A concurrent primary op that needs a rebuild while a control op is
    /// in the suffix: the base check passes over the critical prefixes the
    /// undo reaches below.
    #[test]
    fn rebuild_with_control_ops_in_the_suffix() {
        // "hello" (1); "X" in intent (A, 2) (2); undo of (A, 2) (3); then an
        // insert concurrent with the undo, at {2}. k* is prefix {2}; the
        // undo after it reaches op 2, so the base is prefix {1}: non-empty,
        // with the control op replayed.
        let events = [
            insert(1, A, 1, &[], 0, "hello"),
            insert(2, A, 2, &[1], 5, "X"),
            undo(3, A, 90, &[2], A, 2),
            insert(4, B, 1, &[2], 6, "!"),
        ];
        let mut r = EgWalkerText::new();
        apply_all(&mut r, &events[..3]);
        let before = r.stats();
        r.apply(&events[3]).unwrap();
        let s = r.stats();
        assert_eq!(
            (
                s.rebuilds - before.rebuilds,
                s.bases_rejected - before.bases_rejected
            ),
            (1, 1),
            "{s:?}"
        );
        assert_eq!(r.internal_base(), Some(1));
        r.check_invariants().unwrap();
        assert_eq!(to_string(&r.visible()), "hello!");

        // A delete undone in the suffix reaches the insert of its targets:
        // the base is the empty prefix.
        let events = [
            insert(1, A, 1, &[], 0, "abc"),
            delete(2, B, 1, &[1], 1, 1),
            undo(3, B, 90, &[2], B, 1),
            insert(4, H, 1, &[2], 2, "!"),
        ];
        let mut r = EgWalkerText::new();
        apply_all(&mut r, &events[..3]);
        let before = r.stats();
        r.apply(&events[3]).unwrap();
        assert_eq!(r.internal_base(), Some(0));
        assert!(r.stats().bases_rejected > before.bases_rejected);
        r.check_invariants().unwrap();
        assert_eq!(chars(&[(1, 0, "abc", A), (4, 0, "!", H)]), r.visible());
        let mut u = EgWalkerText::without_optimizations();
        apply_all(&mut u, &events);
        assert_eq!(u.visible(), r.visible());
    }
}
// ---------------------------------------------------------------------------
// Undo: random histories against a definitional oracle
// ---------------------------------------------------------------------------

/// A direct transcription of `docs/work/1b-undo.md` §2–3.2 (rules v1) over
/// the FugueMax tree of `docs/work/1a-semantics.md` §2, written for this
/// file from the spec, not from any implementation: every version's undo
/// state is evaluated from scratch, in reverse causal order.
mod undo_oracle {
    use deve_crdt::text::VisibleChar;
    use deve_crdt::{ControlState, UndoneOp, causal_order};
    use deve_model::{ActorId, CharId, IntentId, OpId, TextEvent, TextOp};
    use std::cmp::Reverse;
    use std::collections::{BTreeMap, BTreeSet};

    const ROOT: usize = 0;

    struct Node {
        ch: Option<VisibleChar>,
        right_origin: Option<usize>,
        left: Vec<usize>,
        right: Vec<usize>,
    }

    fn traverse(nodes: &[Node], n: usize, out: &mut Vec<usize>) {
        for &c in &nodes[n].left {
            traverse(nodes, c, out);
        }
        if n != ROOT {
            out.push(n);
        }
        for &c in &nodes[n].right {
            traverse(nodes, c, out);
        }
    }

    enum Kind {
        Insert,
        Delete(Vec<usize>),
        Undo(BTreeSet<OpId>),
        Revert(Vec<OpId>),
    }

    struct Op {
        key: (ActorId, IntentId),
        author: ActorId,
        kind: Kind,
    }

    struct State {
        order: Vec<OpId>,
        ops: BTreeMap<OpId, Op>,
        nodes: Vec<Node>,
    }

    impl State {
        /// Effective control ops and undone primary ops at version `v`.
        fn undo_state(&self, v: &BTreeSet<OpId>) -> (BTreeSet<OpId>, BTreeSet<OpId>) {
            let mut cancelled = BTreeSet::new();
            let mut effective = BTreeSet::new();
            for id in self.order.iter().rev().filter(|id| v.contains(id)) {
                match &self.ops[id].kind {
                    Kind::Undo(_) | Kind::Revert(_) if !cancelled.contains(id) => {
                        effective.insert(*id);
                        if let Kind::Revert(t) = &self.ops[id].kind {
                            cancelled.extend(t.iter().copied());
                        }
                    }
                    _ => {}
                }
            }
            let mut undone = BTreeSet::new();
            for u in &effective {
                if let Kind::Undo(cover) = &self.ops[u].kind {
                    undone.extend(cover.iter().copied());
                }
            }
            (effective, undone)
        }

        fn visible_at(&self, v: &BTreeSet<OpId>, list: &[usize]) -> Vec<usize> {
            let (_, undone) = self.undo_state(v);
            list.iter()
                .copied()
                .filter(|&n| {
                    let ins = self.nodes[n].ch.unwrap().id.op;
                    v.contains(&ins)
                        && !undone.contains(&ins)
                        && !self.ops.iter().any(|(d, op)| {
                            matches!(&op.kind, Kind::Delete(t) if t.contains(&n))
                                && v.contains(d)
                                && !undone.contains(d)
                        })
                })
                .collect()
        }

        fn reach(&self, c: &OpId) -> BTreeSet<OpId> {
            match &self.ops[c].kind {
                Kind::Undo(cover) => cover.clone(),
                Kind::Revert(t) => t.iter().flat_map(|t| self.reach(t)).collect(),
                _ => unreachable!(),
            }
        }
    }

    /// The U9 output of the event set.
    pub fn replay(events: &[TextEvent]) -> (Vec<VisibleChar>, Vec<UndoneOp>, Vec<ControlState>) {
        let order = causal_order(events).expect("valid history");
        let mut past: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        let mut s = State {
            order: Vec::new(),
            ops: BTreeMap::new(),
            nodes: vec![Node {
                ch: None,
                right_origin: None,
                left: vec![],
                right: vec![],
            }],
        };
        for e in order {
            let mut v = BTreeSet::new();
            for p in e.text_parents.iter() {
                v.insert(*p);
                v.extend(past[p].iter().copied());
            }
            let mut list = vec![];
            traverse(&s.nodes, ROOT, &mut list);
            let visible = s.visible_at(&v, &list);
            let in_v = |n: usize| v.contains(&s.nodes[n].ch.unwrap().id.op);
            let kind = match &e.op {
                TextOp::Insert { pos, text } => {
                    let pos = *pos as usize;
                    let left = if pos == 0 { ROOT } else { visible[pos - 1] };
                    let after = if left == ROOT {
                        0
                    } else {
                        list.iter().position(|&n| n == left).unwrap() + 1
                    };
                    // §3.2: the next node after leftOrigin, counting every
                    // invisible node of tree(V).
                    let right = list[after..].iter().copied().find(|&n| in_v(n));
                    let has_right_child = s.nodes[left].right.iter().any(|&c| in_v(c));
                    let ro_pos = |ro: Option<usize>| {
                        ro.map_or(usize::MAX, |r| list.iter().position(|&x| x == r).unwrap())
                    };
                    let mut prev: Option<usize> = None;
                    for (k, value) in text.chars().enumerate() {
                        let id = CharId {
                            op: e.id,
                            offset: k as u32,
                        };
                        let n = s.nodes.len();
                        s.nodes.push(Node {
                            ch: Some(VisibleChar {
                                id,
                                value,
                                author: e.author,
                            }),
                            right_origin: right,
                            left: vec![],
                            right: vec![],
                        });
                        let (parent, is_left) = match prev {
                            Some(p) => (p, false),
                            None if !has_right_child => (left, false),
                            None => (right.unwrap(), true),
                        };
                        if is_left {
                            let at = s.nodes[parent]
                                .left
                                .iter()
                                .position(|&x| s.nodes[x].ch.unwrap().id > id)
                                .unwrap_or(s.nodes[parent].left.len());
                            s.nodes[parent].left.insert(at, n);
                        } else {
                            let key = |x: usize| {
                                (
                                    Reverse(ro_pos(s.nodes[x].right_origin)),
                                    s.nodes[x].ch.unwrap().id,
                                )
                            };
                            let mine = key(n);
                            let at = s.nodes[parent]
                                .right
                                .iter()
                                .position(|&x| key(x) > mine)
                                .unwrap_or(s.nodes[parent].right.len());
                            s.nodes[parent].right.insert(at, n);
                        }
                        prev = Some(n);
                    }
                    Kind::Insert
                }
                TextOp::Delete { pos, len } => {
                    Kind::Delete(visible[*pos as usize..(*pos + *len) as usize].to_vec())
                }
                TextOp::Undo { target } => {
                    let cover: BTreeSet<OpId> = v
                        .iter()
                        .filter(|o| {
                            let op = &s.ops[o];
                            matches!(op.kind, Kind::Insert | Kind::Delete(_))
                                && op.key == (target.author, target.intent)
                        })
                        .copied()
                        .collect();
                    assert!(!cover.is_empty(), "the generator makes valid undos");
                    Kind::Undo(cover)
                }
                TextOp::Revert { targets } => Kind::Revert(targets.clone()),
            };
            s.ops.insert(
                e.id,
                Op {
                    key: (e.author, e.intent),
                    author: e.author,
                    kind,
                },
            );
            s.order.push(e.id);
            past.insert(e.id, v);
        }
        let all: BTreeSet<OpId> = s.order.iter().copied().collect();
        let mut list = vec![];
        traverse(&s.nodes, ROOT, &mut list);
        let visible = s
            .visible_at(&all, &list)
            .into_iter()
            .map(|n| s.nodes[n].ch.unwrap())
            .collect();
        let (effective, undone) = s.undo_state(&all);
        let undone = undone
            .iter()
            .map(|o| UndoneOp {
                op: *o,
                covered_by: effective
                    .iter()
                    .filter(|u| matches!(&s.ops[u].kind, Kind::Undo(c) if c.contains(o)))
                    .copied()
                    .collect(),
            })
            .collect();
        let control = s
            .ops
            .iter()
            .filter(|(_, op)| matches!(op.kind, Kind::Undo(_) | Kind::Revert(_)))
            .map(|(id, op)| ControlState {
                id: *id,
                author: op.author,
                effective_on: if effective.contains(id) {
                    s.reach(id).into_iter().collect()
                } else {
                    Vec::new()
                },
            })
            .collect();
        (visible, undone, control)
    }
}

mod undo_random {
    use super::undo_oracle;
    use super::{Step, random_order, step};
    use deve_crdt::text::{EgWalkerText, TextReplica};
    use deve_crdt::{ControlState, UndoneOp};
    use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
    use proptest::prelude::*;
    use proptest::strategy::ValueTree;
    use proptest::test_runner::{Config, RngSeed, TestRunner};

    type Output = (
        Vec<deve_crdt::text::VisibleChar>,
        Vec<UndoneOp>,
        Vec<ControlState>,
    );

    fn output(r: &EgWalkerText) -> Output {
        (r.visible(), r.undone(), r.control())
    }

    fn modes() -> Vec<EgWalkerText> {
        vec![
            EgWalkerText::new(),
            EgWalkerText::without_optimizations(),
            EgWalkerText::with_node_capacity(true, 3),
        ]
    }

    struct Peer {
        replicas: Vec<EgWalkerText>,
        known: Vec<bool>,
        frontier: Vec<OpId>,
    }

    impl Peer {
        fn learn(&mut self, i: usize, e: &TextEvent) {
            for r in &mut self.replicas {
                r.apply(e).unwrap();
                r.check_invariants()
                    .unwrap_or_else(|err| panic!("{:?}: {err}", e.id));
            }
            let first = output(&self.replicas[0]);
            for r in &self.replicas[1..] {
                assert_eq!(output(r), first, "{:?}", e.id);
            }
            self.frontier.retain(|f| !e.text_parents.contains(f));
            self.frontier.push(e.id);
            self.known[i] = true;
        }
    }

    /// Like the 1a history builder, with undos and reverts: intents are
    /// shared (three per author), an `Undo` targets the intent of a primary
    /// op the peer knows, and a `Revert` lists one or two control ops it
    /// knows, sorted.
    fn build(replicas: usize, steps: &[Step]) -> (Vec<TextEvent>, Vec<Peer>) {
        let mut peers: Vec<Peer> = (0..replicas)
            .map(|_| Peer {
                replicas: modes(),
                known: Vec::new(),
                frontier: Vec::new(),
            })
            .collect();
        let mut events: Vec<TextEvent> = Vec::new();
        for (counter, s) in steps.iter().enumerate() {
            let me = s.replica as usize % replicas;
            let len = peers[me].replicas[0].visible().len() as u32;
            let known: Vec<usize> = (0..events.len()).filter(|&i| peers[me].known[i]).collect();
            let primary: Vec<usize> = known
                .iter()
                .copied()
                .filter(|&i| matches!(events[i].op, TextOp::Insert { .. } | TextOp::Delete { .. }))
                .collect();
            let control: Vec<usize> = known
                .iter()
                .copied()
                .filter(|&i| matches!(events[i].op, TextOp::Undo { .. } | TextOp::Revert { .. }))
                .collect();
            let new_op = match s.kind {
                0..=3 => Some(TextOp::Insert {
                    pos: s.a % (len + 1),
                    text: s
                        .text
                        .iter()
                        .map(|&t| super::ALPHABET[t as usize % super::ALPHABET.len()])
                        .collect(),
                }),
                4..=5 if len > 0 => {
                    let pos = s.a % len;
                    Some(TextOp::Delete {
                        pos,
                        len: 1 + s.b % (len - pos).min(3),
                    })
                }
                6..=7 if !primary.is_empty() => {
                    let t = &events[primary[s.a as usize % primary.len()]];
                    Some(TextOp::Undo {
                        target: IntentKey {
                            author: t.author,
                            intent: t.intent,
                        },
                    })
                }
                8 if !control.is_empty() => {
                    let mut targets: Vec<OpId> = [s.a, s.b]
                        .iter()
                        .take(1 + (s.other as usize % 2))
                        .map(|&x| events[control[x as usize % control.len()]].id)
                        .collect();
                    targets.sort_unstable();
                    targets.dedup();
                    Some(TextOp::Revert { targets })
                }
                _ => None,
            };
            match new_op {
                Some(op) => {
                    let n = ((s.salt as u64) << 8) | counter as u64;
                    let e = TextEvent {
                        id: OpId::from_u64(n),
                        author: ActorId::from_u64(me as u64 + 1),
                        intent: IntentId::from_u64(u64::from(s.salt % 3)),
                        text_parents: peers[me].frontier.iter().copied().collect(),
                        auth_deps: Frontier::root(),
                        op,
                    };
                    events.push(e.clone());
                    for p in &mut peers {
                        p.known.push(false);
                    }
                    let i = events.len() - 1;
                    peers[me].learn(i, &e);
                }
                None => {
                    let from = s.other as usize % replicas;
                    for (i, e) in events.iter().enumerate() {
                        if peers[from].known[i] && !peers[me].known[i] {
                            peers[me].learn(i, e);
                        }
                    }
                }
            }
        }
        (events, peers)
    }

    fn config(cases: u32) -> Config {
        Config {
            cases,
            rng_seed: RngSeed::Fixed(0x00e9_3a1c_b3a2_0002),
            failure_persistence: None,
            ..Config::default()
        }
    }

    proptest! {
        #![proptest_config(config(256))]

        /// Every peer's incremental state, and fresh replicas in random
        /// causal delivery orders, in every mode, give the oracle's three
        /// U9 outputs.
        #[test]
        fn random_undo_histories_match_the_oracle(
            replicas in 2usize..=4,
            steps in prop::collection::vec(step(), 1..=30),
            seeds in prop::collection::vec(1u64..u64::MAX, 3),
        ) {
            let (events, mut peers) = build(replicas, &steps);
            let expected = undo_oracle::replay(&events);
            for p in &mut peers {
                let known: Vec<TextEvent> = events
                    .iter()
                    .zip(&p.known)
                    .filter(|(_, k)| **k)
                    .map(|(e, _)| e.clone())
                    .collect();
                prop_assert_eq!(output(&p.replicas[0]), undo_oracle::replay(&known));
                for (i, e) in events.iter().enumerate() {
                    if !p.known[i] {
                        p.learn(i, e);
                    }
                }
                prop_assert_eq!(output(&p.replicas[0]), expected.clone());
            }
            for &seed in &seeds {
                let order = random_order(&events, seed);
                for mut r in modes() {
                    for &i in &order {
                        r.apply(&events[i]).unwrap();
                    }
                    r.check_invariants().unwrap();
                    prop_assert_eq!(output(&r), expected.clone());
                }
            }
        }
    }

    /// The oracle itself must reproduce the undo fixtures, or it proves
    /// nothing.
    #[test]
    fn oracle_reproduces_the_undo_fixtures() {
        use super::common::undo_fixtures::text_undo_fixtures;
        for f in text_undo_fixtures() {
            let (visible, undone, control) = undo_oracle::replay(&f.events);
            assert_eq!(visible, f.expected.visible, "{}", f.name);
            assert_eq!(undone, f.expected.undone, "{}", f.name);
            assert_eq!(control, f.expected.control, "{}", f.name);
            for cp in &f.checkpoints {
                let (visible, undone, control) = undo_oracle::replay(&f.events[..cp.after]);
                let got = (visible, undone, control);
                let want = (
                    cp.expected.visible.clone(),
                    cp.expected.undone.clone(),
                    cp.expected.control.clone(),
                );
                assert_eq!(got, want, "{}: after {}", f.name, cp.after);
            }
        }
    }

    /// The random histories reach the undo paths: rebuilds whose base check
    /// rejects a prefix, characters shown and hidden again, and retreats of
    /// control ops while a state is kept.
    #[test]
    fn random_undo_histories_exercise_the_undo_paths() {
        let mut runner = TestRunner::new(config(1));
        let strategy = (2usize..=4, prop::collection::vec(step(), 1..=30));
        let (mut rejected, mut shown, mut hidden, mut controls) = (0, 0, 0, 0);
        for _ in 0..100 {
            let (replicas, steps) = strategy.new_tree(&mut runner).unwrap().current();
            let (events, peers) = build(replicas, &steps);
            controls += events
                .iter()
                .filter(|e| matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. }))
                .count();
            for p in &peers {
                let s = p.replicas[0].stats();
                rejected += s.bases_rejected;
                shown += s.chars_shown;
                hidden += s.chars_hidden;
            }
        }
        assert!(controls > 100, "{controls}");
        assert!(
            rejected > 0 && shown > 0 && hidden > 0,
            "{rejected} {shown} {hidden}"
        );
    }
}
