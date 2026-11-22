//! Tests for the move-op tree (W3, `docs/work/1a.md`). Owned by W3.
//!
//! The oracle is [`sorted_replay`], written here from the definitional
//! semantics of `docs/work/1a-semantics.md` §3 and independent of
//! `MoveTree`'s code: sort the events by `(lamport, id)` and run `do_op`
//! only, with no undo or redo.

mod common;

use common::order::delivery_orders;
use common::tree_fixtures::tree_fixtures;
use deve_crdt::ReplayError;
use deve_crdt::causal_order;
use deve_crdt::tree::{MoveTree, TreeEntry, TreeReplica};
use deve_model::{ActorId, Frontier, IntentId, NodeId, NodeRef, OpId, TreeEvent, TreeMove, TreeOp};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, FileFailurePersistence, RngAlgorithm, RngSeed, TestRunner};
use std::collections::{BTreeMap, BTreeSet};

type Tree = BTreeMap<NodeId, TreeEntry>;

const ROOT: NodeId = NodeId::ROOT;
const TRASH: NodeId = NodeId::TRASH;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn mv(id: u64, parents: &[u64], child: NodeId, new_parent: NodeId, name: &str) -> TreeEvent {
    TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        op: TreeOp::Move(TreeMove {
            child: NodeRef::Existing(child),
            new_parent,
            name: name.to_owned(),
        }),
    }
}

/// `(child, new_parent, name)` of a move event; a creating move's node is
/// its own `OpId`. The oracle models moves only.
fn move_parts(e: &TreeEvent) -> (NodeId, NodeId, &str) {
    match &e.op {
        TreeOp::Move(m) => {
            let child = match m.child {
                NodeRef::Existing(id) => id,
                NodeRef::New => NodeId(e.id.0),
            };
            (child, m.new_parent, m.name.as_str())
        }
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => {
            panic!("the oracle models move-only histories")
        }
    }
}

fn at(parent: NodeId, name: &str) -> TreeEntry {
    TreeEntry {
        parent,
        name: name.to_owned(),
    }
}

fn node(n: u64) -> NodeId {
    NodeId::from_u64(n)
}

/// The oracle: the sorted-replay tree of `events` (1a-semantics §3).
///
/// Lamport numbers are computed over the set (`1 + max` over parents);
/// events are then taken in increasing `(lamport, id)` and each goes through
/// `do_op`: skipped if `child == new_parent` or `child` is an ancestor of
/// `new_parent`, otherwise `child ↦ (new_parent, name)`.
fn sorted_replay(events: &[TreeEvent]) -> Tree {
    let order = causal_order(events).expect("oracle input is a valid event set");
    let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
    for e in &order {
        let l = 1 + e.parents.iter().map(|p| lamport[p]).max().unwrap_or(0);
        lamport.insert(e.id, l);
    }
    let mut sorted = order;
    sorted.sort_by_key(|e| (lamport[&e.id], e.id));

    let mut tree = Tree::new();
    for e in sorted {
        let (child, new_parent, name) = move_parts(e);
        if !walks_up_to(&tree, new_parent, child) {
            tree.insert(child, at(new_parent, name));
        }
    }
    tree
}

/// Whether walking up from `from` (inclusive) reaches `target`.
fn walks_up_to(tree: &Tree, from: NodeId, target: NodeId) -> bool {
    let mut seen = BTreeSet::new();
    let mut cur = from;
    loop {
        if cur == target {
            return true;
        }
        assert!(seen.insert(cur), "oracle tree has a cycle");
        match tree.get(&cur) {
            Some(entry) => cur = entry.parent,
            None => return false,
        }
    }
}

/// The tree invariants of `docs/work/1a.md` W3, checked on `nodes()`:
///
/// - one parent per node: holds by the map type, so we check instead that no
///   reserved node is listed (a reserved node has no parent);
/// - no cycle, and every parent chain ends at `ROOT`, `TRASH` or an ID that
///   is not placed (in this state, so never placed by the sorted replay).
fn check_invariants(tree: &Tree) {
    assert!(!tree.contains_key(&ROOT), "ROOT is listed");
    assert!(!tree.contains_key(&TRASH), "TRASH is listed");
    for &start in tree.keys() {
        let mut seen = BTreeSet::from([start]);
        let mut cur = tree[&start].parent;
        while let Some(entry) = tree.get(&cur) {
            assert!(seen.insert(cur), "cycle through {start:?}");
            cur = entry.parent;
        }
        // `cur` has no entry: ROOT, TRASH or a never-placed ID.
        assert!(!tree.contains_key(&cur));
    }
}

/// Applies `events` in `order` to a fresh `MoveTree`, checking after every
/// prefix that the replica equals the sorted replay of that prefix and that
/// the invariants hold. With `inject_errors`, also tries three invalid
/// events at every prefix and checks that each fails with the right error
/// and leaves the whole replica (tree, log, lamports) unchanged.
fn run_order(events: &[TreeEvent], order: &[usize], inject_errors: bool) -> Tree {
    let mut replica = MoveTree::default();
    let mut applied: Vec<TreeEvent> = Vec::new();
    let mut applied_ids: BTreeSet<OpId> = BTreeSet::new();
    for (step, &i) in order.iter().enumerate() {
        if inject_errors {
            inject_invalid(&mut replica, events, &applied_ids, step);
        }
        replica
            .apply(&events[i])
            .unwrap_or_else(|e| panic!("order {order:?}, step {step}: {e}"));
        applied.push(events[i].clone());
        applied_ids.insert(events[i].id);
        let got = replica.nodes();
        assert_eq!(
            got,
            sorted_replay(&applied),
            "order {order:?}, prefix {step}"
        );
        check_invariants(&got);
    }
    if inject_errors {
        inject_invalid(&mut replica, events, &applied_ids, order.len());
    }
    replica.nodes()
}

/// Tries up to three invalid events against `replica`; each must fail with
/// its error and change nothing:
///
/// - a duplicate, only if some event is applied already;
/// - a not-yet-ready event, only if some unapplied event has an unapplied
///   parent;
/// - a reserved child, always (a fresh ID with applied parents).
fn inject_invalid(
    replica: &mut MoveTree,
    events: &[TreeEvent],
    applied: &BTreeSet<OpId>,
    step: usize,
) {
    let before = replica.clone();

    // Duplicate: re-apply an applied event (the one with the largest ID).
    if let Some(dup) = events
        .iter()
        .filter(|e| applied.contains(&e.id))
        .max_by_key(|e| e.id)
    {
        assert_eq!(replica.apply(dup), Err(ReplayError::DuplicateEvent(dup.id)));
        assert_eq!(*replica, before, "duplicate changed the replica");
    }

    // Not ready: an unapplied event with an unapplied parent.
    if let Some(early) = events
        .iter()
        .find(|e| !applied.contains(&e.id) && e.parents.iter().any(|p| !applied.contains(p)))
    {
        let smallest = *early.parents.iter().find(|p| !applied.contains(p)).unwrap();
        assert_eq!(
            replica.apply(early),
            Err(ReplayError::MissingParent {
                event: early.id,
                parent: smallest
            })
        );
        assert_eq!(*replica, before, "missing parent changed the replica");
    }

    // Reserved child, with a fresh ID and applied parents.
    let reserved = if step.is_multiple_of(2) { ROOT } else { TRASH };
    let bad = TreeEvent {
        id: OpId::from_u64(1_000_000 + step as u64),
        author: ActorId::from_u64(9),
        intent: IntentId::from_u64(1_000_000 + step as u64),
        parents: applied.iter().copied().collect(),
        op: TreeOp::Move(TreeMove {
            child: NodeRef::Existing(reserved),
            new_parent: node(1),
            name: "x".to_owned(),
        }),
    };
    assert_eq!(
        replica.apply(&bad),
        Err(ReplayError::ReservedNode {
            event: bad.id,
            node: reserved
        })
    );
    assert_eq!(*replica, before, "reserved child changed the replica");
}

/// Checks `events` in every causal delivery order (up to `limit`), with
/// error injection, and returns the common final tree.
fn check_all_orders(events: &[TreeEvent], limit: usize) -> Tree {
    let expected = sorted_replay(events);
    let orders = delivery_orders(events, limit);
    assert!(!orders.is_empty());
    for order in orders {
        assert_eq!(run_order(events, &order, true), expected);
    }
    expected
}

// ---------------------------------------------------------------------------
// Paper fixtures and small exhaustive histories
// ---------------------------------------------------------------------------

#[test]
fn paper_fixtures_in_every_delivery_order() {
    common::tree_fixtures::check_tree_fixtures::<MoveTree>(10_000);
}

/// The oracle agrees with the paper's expected trees, and the incremental
/// replica agrees with the oracle after every prefix of every delivery
/// order of every fixture (the "every causal delivery order of small
/// histories" differential of `docs/work/1a.md` W3).
#[test]
fn fixtures_match_sorted_replay_after_every_prefix() {
    for fixture in tree_fixtures() {
        assert_eq!(
            sorted_replay(&fixture.events),
            fixture.expected,
            "oracle vs paper: {}",
            fixture.name
        );
        assert_eq!(
            check_all_orders(&fixture.events, 10_000),
            fixture.expected,
            "{}",
            fixture.name
        );
    }
}

/// A node can disappear from `nodes()` when a lower-timestamp move arrives
/// late: here `C` is created under `P` by m3, but m2 (lower timestamp) moved
/// `P` under the then never-placed `C`, so m3 is a cycle and is skipped.
#[test]
fn late_lower_move_can_unplace_a_node() {
    let (p, c) = (node(1), node(2));
    let events = vec![
        mv(1, &[], p, ROOT, "P"),
        mv(3, &[1], c, p, "C"),
        mv(2, &[1], p, c, "P"),
    ];
    let expected = BTreeMap::from([(p, at(c, "P"))]);
    assert_eq!(check_all_orders(&events, 10_000), expected);

    // Delivering m3 before m2 shows C placed, then gone.
    let mut replica = MoveTree::default();
    replica.apply(&events[0]).unwrap();
    replica.apply(&events[1]).unwrap();
    assert_eq!(replica.nodes()[&c], at(p, "C"));
    replica.apply(&events[2]).unwrap();
    assert_eq!(replica.nodes(), expected);
}

/// Three replicas, three-way concurrent cycle among A, B, C (all under
/// ROOT). In timestamp order, 4 (B under C) and 5 (C under A) are applied,
/// and only 6 (A under B), which would close the cycle, is skipped.
#[test]
fn three_way_cycle_in_every_order() {
    let (a, b, c) = (node(1), node(2), node(3));
    let events = vec![
        mv(1, &[], a, ROOT, "A"),
        mv(2, &[1], b, ROOT, "B"),
        mv(3, &[2], c, ROOT, "C"),
        mv(6, &[3], a, b, "A"), // A under B
        mv(4, &[3], b, c, "B"), // B under C (lowest)
        mv(5, &[3], c, a, "C"), // C under A
    ];
    // Sorted: B under C, then C under A, then A under B (cycle A→B→C→A:
    // A is an ancestor of B, skipped).
    let expected = BTreeMap::from([(a, at(ROOT, "A")), (b, at(c, "B")), (c, at(a, "C"))]);
    assert_eq!(check_all_orders(&events, 10_000), expected);
}

/// Late lower-timestamp events must force redo to recompute the undo
/// record. All three events are concurrent (lamport 1), so the order is by
/// ID: 1 puts X under A, 2 (A under X) is skipped as a cycle, 3 puts X under
/// B. A is never placed.
///
/// Delivered as 3, 1, 2: event 1 makes redo of 3 record `Was(X under A)`.
/// If redo kept 3's stale `Unplaced` record instead, applying 2 would undo
/// 3 by removing X, accept "A under X", and wrongly list A.
#[test]
fn redo_recomputes_the_undo_record() {
    let (x, a, b) = (node(1), node(2), node(3));
    let events = vec![
        mv(1, &[], x, a, "X"),
        mv(2, &[], a, x, "A"),
        mv(3, &[], x, b, "X"),
    ];
    let expected = BTreeMap::from([(x, at(b, "X"))]);
    assert_eq!(run_order(&events, &[2, 0, 1], true), expected);
    assert_eq!(check_all_orders(&events, 10_000), expected);
}

/// Trash and never-placed parents: moving under TRASH keeps the subtree,
/// and a move under a never-placed node is applied as is.
#[test]
fn trash_and_never_placed_parents() {
    let (a, b, ghost) = (node(1), node(2), node(77));
    let events = vec![
        mv(1, &[], a, ROOT, "A"),
        mv(2, &[1], b, a, "B"),
        mv(3, &[2], a, TRASH, "A"),
        mv(4, &[2], b, ghost, "B"),
        mv(5, &[2], a, a, "self"),
    ];
    let expected = BTreeMap::from([(a, at(TRASH, "A")), (b, at(ghost, "B"))]);
    assert_eq!(check_all_orders(&events, 10_000), expected);
}

// ---------------------------------------------------------------------------
// Error cases
// ---------------------------------------------------------------------------

fn seeded() -> MoveTree {
    let mut r = MoveTree::default();
    r.apply(&mv(1, &[], node(1), ROOT, "A")).unwrap();
    r.apply(&mv(2, &[1], node(2), node(1), "B")).unwrap();
    r
}

#[test]
fn duplicate_event_is_rejected_and_changes_nothing() {
    let mut r = seeded();
    let before = r.clone();
    assert_eq!(
        r.apply(&mv(2, &[1], node(2), node(1), "B")),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(2)))
    );
    // Same ID, different content: still a duplicate.
    assert_eq!(
        r.apply(&mv(1, &[], node(9), ROOT, "other")),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(1)))
    );
    assert_eq!(r, before);
}

#[test]
fn missing_parent_names_the_smallest_missing_parent() {
    let mut r = seeded();
    let before = r.clone();
    assert_eq!(
        r.apply(&mv(9, &[5, 3], node(3), ROOT, "C")),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(3)
        })
    );
    assert_eq!(
        r.apply(&mv(9, &[1, 7, 4, 2], node(3), ROOT, "C")),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(4)
        })
    );
    // An event naming itself as a parent.
    assert_eq!(
        r.apply(&mv(8, &[8], node(3), ROOT, "C")),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(8),
            parent: OpId::from_u64(8)
        })
    );
    assert_eq!(r, before);
}

#[test]
fn reserved_child_is_rejected_and_changes_nothing() {
    let mut r = seeded();
    let before = r.clone();
    for reserved in [ROOT, TRASH] {
        assert_eq!(
            r.apply(&mv(3, &[2], reserved, node(1), "R")),
            Err(ReplayError::ReservedNode {
                event: OpId::from_u64(3),
                node: reserved
            })
        );
    }
    assert_eq!(r, before);
}

#[test]
fn error_precedence_is_duplicate_then_missing_then_reserved() {
    let mut r = seeded();
    let before = r.clone();
    // Duplicate + missing parent + reserved child.
    assert_eq!(
        r.apply(&mv(2, &[5], ROOT, node(1), "R")),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(2)))
    );
    // Missing parent + reserved child.
    assert_eq!(
        r.apply(&mv(3, &[5], TRASH, node(1), "R")),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(3),
            parent: OpId::from_u64(5)
        })
    );
    assert_eq!(r, before);
}

#[test]
fn replica_still_works_after_errors() {
    let mut r = seeded();
    let _ = r.apply(&mv(2, &[1], node(2), node(1), "B"));
    let _ = r.apply(&mv(9, &[5], node(3), ROOT, "C"));
    let _ = r.apply(&mv(3, &[2], ROOT, node(1), "R"));
    let tail = [
        mv(3, &[2], node(1), node(2), "A"),
        mv(4, &[2], node(3), node(2), "C"),
    ];
    for e in &tail {
        r.apply(e).unwrap();
    }
    let all = vec![
        mv(1, &[], node(1), ROOT, "A"),
        mv(2, &[1], node(2), node(1), "B"),
        tail[0].clone(),
        tail[1].clone(),
    ];
    assert_eq!(r.nodes(), sorted_replay(&all));
}

// ---------------------------------------------------------------------------
// Randomized multi-replica histories
// ---------------------------------------------------------------------------

/// Node pool for generated moves. Starts at 1: `from_u64(0)` is ROOT.
const POOL: u64 = 7;
/// A parent that no generated move ever places.
const GHOST: NodeId = NodeId::from_u64(99);
/// Most events per history.
const MAX_EVENTS: usize = 40;
/// Random delivery orders sampled per history (plus the creation order).
const ORDERS: usize = 4;

/// One generator step, read by [`build_history`].
#[derive(Clone, Debug)]
struct Step {
    replica: usize,
    kind: u8,
    a: u64,
    b: u64,
}

/// A generated history: the events in creation order (a causal order) and
/// seeds for random delivery orders.
#[derive(Clone, Debug)]
struct History {
    events: Vec<TreeEvent>,
    order_seeds: Vec<u64>,
}

/// Turns generator steps into a multi-replica history.
///
/// Each replica knows a causally closed set of events. A move step makes an
/// event whose parents are that replica's heads (its known events that are
/// no known event's parent; in a closed set these are the maximal ones).
/// A sync step merges another replica's known set. Move steps choose:
///
/// - `kind` 0–4: a pool node under a pool node, ROOT, TRASH or GHOST
///   (self-moves included);
/// - `kind` 5–6: a cycle attempt: a node under one of its descendants in the
///   replica's current view, or under itself if it has none;
/// - `kind` 7–9: sync from replica `b`.
///
/// Op IDs come from `ids`, a permutation, so ID order is unrelated to
/// creation order.
fn build_history(replicas: usize, steps: &[Step], ids: &[u64], order_seeds: Vec<u64>) -> History {
    let mut events: Vec<TreeEvent> = Vec::new();
    let mut known: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); replicas];
    for step in steps {
        if events.len() == MAX_EVENTS {
            break;
        }
        let r = step.replica % replicas;
        if step.kind >= 7 {
            let from = known[(step.b % replicas as u64) as usize].clone();
            known[r].extend(from);
            continue;
        }
        let child = node(1 + step.a % POOL);
        let new_parent = if step.kind >= 5 {
            let view_events: Vec<TreeEvent> = known[r].iter().map(|&i| events[i].clone()).collect();
            let view = sorted_replay(&view_events);
            let below: Vec<NodeId> = view
                .keys()
                .copied()
                .filter(|&n| n != child && walks_up_to(&view, n, child))
                .collect();
            if below.is_empty() {
                child
            } else {
                below[(step.b % below.len() as u64) as usize]
            }
        } else {
            match step.b % (POOL + 3) {
                n if n < POOL => node(1 + n),
                n if n == POOL => ROOT,
                n if n == POOL + 1 => TRASH,
                _ => GHOST,
            }
        };
        let parent_idx: BTreeSet<usize> = known[r]
            .iter()
            .copied()
            .filter(|&i| {
                known[r]
                    .iter()
                    .all(|&j| !events[j].parents.contains(&events[i].id))
            })
            .collect();
        let id = events.len();
        events.push(TreeEvent {
            id: OpId::from_u64(ids[id]),
            author: ActorId::from_u64(r as u64),
            intent: IntentId::from_u64(ids[id]),
            parents: parent_idx
                .iter()
                .map(|&i| events[i].id)
                .collect::<Frontier>(),
            op: TreeOp::Move(TreeMove {
                child: NodeRef::Existing(child),
                new_parent,
                name: format!("n{}", ids[id]),
            }),
        });
        known[r].insert(id);
    }
    History {
        events,
        order_seeds,
    }
}

/// SplitMix64, for sampling delivery orders from a proptest-chosen seed
/// without a `rand` dependency.
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A uniformly chosen ready event at each step: a random linear extension.
fn sample_order(events: &[TreeEvent], seed: u64) -> Vec<usize> {
    let index: BTreeMap<OpId, usize> = events.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let mut placed = vec![false; events.len()];
    let mut order = Vec::with_capacity(events.len());
    let mut state = seed;
    while order.len() < events.len() {
        let ready: Vec<usize> = (0..events.len())
            .filter(|&i| !placed[i] && events[i].parents.iter().all(|p| placed[index[p]]))
            .collect();
        let pick = ready[(splitmix(&mut state) % ready.len() as u64) as usize];
        placed[pick] = true;
        order.push(pick);
    }
    order
}

fn history_strategy() -> impl Strategy<Value = History> {
    (3usize..=6)
        .prop_flat_map(|replicas| {
            let step = (0..replicas, 0u8..10, any::<u64>(), any::<u64>()).prop_map(
                |(replica, kind, a, b)| Step {
                    replica,
                    kind,
                    a,
                    b,
                },
            );
            (
                Just(replicas),
                prop::collection::vec(step, 1..=64),
                Just((1..=MAX_EVENTS as u64).collect::<Vec<u64>>()).prop_shuffle(),
                prop::collection::vec(any::<u64>(), ORDERS),
            )
        })
        .prop_map(|(replicas, steps, ids, seeds)| build_history(replicas, &steps, &ids, seeds))
}

/// Pinned proptest configuration: fixed seed and algorithm, so every run
/// explores the same cases; failures persist to
/// `crates/deve-crdt/proptest-regressions/tree_moveop.txt` (cargo runs
/// integration tests from the crate directory).
fn pinned_config(cases: u32) -> Config {
    Config {
        cases,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(0x6d6f_7665_6f70_0001),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "proptest-regressions/tree_moveop.txt",
        ))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(pinned_config(512))]

    /// Incremental undo–do–redo equals sorted replay after every prefix of
    /// several causal delivery orders; invariants hold after every prefix;
    /// invalid events fail and change nothing; all orders converge.
    #[test]
    fn incremental_equals_sorted_replay(history in history_strategy()) {
        let events = &history.events;
        let expected = sorted_replay(events);
        let creation: Vec<usize> = (0..events.len()).collect();
        prop_assert_eq!(run_order(events, &creation, true), expected.clone());
        for &seed in &history.order_seeds {
            let order = sample_order(events, seed);
            prop_assert_eq!(run_order(events, &order, true), expected.clone());
        }
    }
}

/// The generator reaches the paths that matter: skipped moves (cycles and
/// self-moves), concurrency, and delivery orders that are not in timestamp
/// order (so `apply` must undo and redo). Sampled with the pinned seed.
#[test]
fn generator_covers_skips_concurrency_and_reordering() {
    let mut runner = TestRunner::new(pinned_config(1));
    let strategy = history_strategy();
    let (mut skipped, mut concurrent, mut reordered, mut cycles) = (0, 0, 0, 0);
    let samples = 200;
    for _ in 0..samples {
        let history = strategy.new_tree(&mut runner).unwrap().current();
        let events = &history.events;

        let order = causal_order(events).unwrap();
        let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
        for e in &order {
            let l = 1 + e.parents.iter().map(|p| lamport[p]).max().unwrap_or(0);
            lamport.insert(e.id, l);
        }
        let mut sorted = order.clone();
        sorted.sort_by_key(|e| (lamport[&e.id], e.id));
        let mut tree = Tree::new();
        let (mut any_skip, mut any_cycle) = (false, false);
        for e in &sorted {
            let (child, new_parent, name) = move_parts(e);
            if walks_up_to(&tree, new_parent, child) {
                any_skip = true;
                any_cycle |= new_parent != child;
            } else {
                tree.insert(child, at(new_parent, name));
            }
        }
        skipped += usize::from(any_skip);
        cycles += usize::from(any_cycle);

        let ts = |i: usize| (lamport[&events[i].id], events[i].id);
        // Concurrency: some lamport level holds two events.
        let mut levels = BTreeMap::<u64, usize>::new();
        for l in lamport.values() {
            *levels.entry(*l).or_default() += 1;
        }
        concurrent += usize::from(levels.values().any(|&n| n > 1));
        // Reordering: a sampled order delivers a greater timestamp first.
        let o = sample_order(events, history.order_seeds[0]);
        reordered += usize::from(o.windows(2).any(|w| ts(w[0]) > ts(w[1])));
    }
    eprintln!(
        "of {samples} histories: skipped {skipped}, cycles {cycles}, concurrent {concurrent}, reordered {reordered}"
    );
    assert!(skipped * 2 > samples, "too few skipped moves: {skipped}");
    assert!(cycles * 4 > samples, "too few cycle skips: {cycles}");
    assert!(
        concurrent * 2 > samples,
        "too little concurrency: {concurrent}"
    );
    assert!(
        reordered * 2 > samples,
        "too little reordering: {reordered}"
    );
}
