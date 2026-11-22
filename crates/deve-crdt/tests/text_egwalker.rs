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
