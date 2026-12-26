//! `TreeLoad` against `MoveTree` (`docs/work/2-p5.md`, "The tree's load
//! without redone moves"): the same state, the same questions and errors,
//! and one placement per move.
//!
//! `==` on `MoveTree` ignores `replayed_entries()`, so the counts have their
//! own assertions.

mod common;
#[path = "tree_load/incomparable.rs"]
mod incomparable;
#[path = "tree_load/net.rs"]
mod net;

use common::replay_past::RefPast;
use common::tree_undo_fixtures::{create, mv, node, tree_revert, tree_undo};
use common::undo_fixtures::{A, B};
use deve_crdt::LogCorrupt;
use deve_crdt::testkit::{
    Rng, TreeHistoryConfig, TreeUndoConfig, invalid_tree_event, random_delivery_order,
    tree_history, tree_undo_history,
};
use deve_crdt::tree::{MoveTree, TreeLoad, TreeReplica};
use deve_model::{NodeId, TreeEvent, TreeOp};

const ROOT: NodeId = NodeId::ROOT;

fn load(events: &[TreeEvent]) -> MoveTree {
    let mut past = RefPast::of_tree(events);
    let mut load = TreeLoad::default();
    for e in events {
        load.apply_admitted(e, &mut past).unwrap();
    }
    load.finish().unwrap()
}

fn live(events: &[TreeEvent]) -> MoveTree {
    let mut tree = MoveTree::default();
    for e in events {
        tree.apply(e).unwrap();
    }
    tree
}

fn moves(events: &[TreeEvent]) -> u64 {
    let moves = events.iter().filter(|e| matches!(e.op, TreeOp::Move(_)));
    moves.count() as u64
}

/// Two histories per seed, one with undos and reverts, each in a random
/// causal order.
fn histories(seed: u64) -> Vec<Vec<TreeEvent>> {
    let mut rng = Rng::new(0x5e10_0000 + seed);
    [
        tree_history(
            &mut Rng::new(0x5e11_0000 + seed),
            &TreeHistoryConfig::default(),
        ),
        tree_undo_history(
            &mut Rng::new(0x5e12_0000 + seed),
            &TreeUndoConfig::default(),
        ),
    ]
    .iter()
    .map(|events| {
        random_delivery_order(events, &mut rng)
            .into_iter()
            .map(|i| events[i].clone())
            .collect()
    })
    .collect()
}

/// Every prefix of every history: the state of `apply`, and one placement
/// per move of the log, undone ones included.
#[test]
fn load_equals_apply_and_places_each_move_once() {
    let (mut undone, mut redone) = (0, 0);
    for seed in 0..60 {
        for (h, events) in histories(seed).iter().enumerate() {
            let mut tree = MoveTree::default();
            for k in 0..=events.len() {
                let ctx = format!("seed {seed}, history {h}, prefix {k}");
                let loaded = load(&events[..k]);
                assert!(loaded == tree, "state: {ctx}");
                assert_eq!(loaded.nodes(), tree.nodes(), "nodes: {ctx}");
                assert_eq!(loaded.control(), tree.control(), "control: {ctx}");
                assert_eq!(loaded.replayed_entries(), moves(&events[..k]), "{ctx}");
                undone += loaded.undone().len();
                redone += tree.replayed_entries() - loaded.replayed_entries();
                if let Some(e) = events.get(k) {
                    tree.apply(e).unwrap();
                }
            }
        }
    }
    // The histories do have undone moves, and `apply` does redo moves.
    assert!(undone > 0 && redone > 0, "{undone} {redone}");
}

/// After a load, each later op adds to the count what it adds on a replica
/// built live, whichever entry applies it.
#[test]
fn load_then_live_counts_as_before() {
    let (mut late, mut control, mut silent) = (0, 0, 0);
    for seed in 0..60 {
        for (h, events) in histories(seed).iter().enumerate() {
            let k = events.len() / 2;
            let (prefix, rest) = events.split_at(k);
            let mut past = RefPast::of_tree(events);
            let (mut a, mut b) = (live(prefix), load(prefix));
            for (i, e) in rest.iter().enumerate() {
                let ctx = format!("seed {seed}, history {h}, step {i}");
                let before = (a.replayed_entries(), b.replayed_entries());
                a.apply(e).unwrap();
                match i % 3 {
                    0 => b.apply(e).unwrap(),
                    1 => b.apply_admitted(e, &mut past).unwrap(),
                    _ => b.apply_checked(e, &mut past).unwrap().unwrap(),
                }
                let added = a.replayed_entries() - before.0;
                assert_eq!(b.replayed_entries() - before.1, added, "count: {ctx}");
                assert!(a == b, "state: {ctx}");
                match e.op {
                    TreeOp::Move(_) if added > 1 => late += 1,
                    TreeOp::Move(_) => {}
                    _ if added > 0 => control += 1,
                    _ => silent += 1,
                }
            }
        }
    }
    assert!(
        late > 0 && control > 0 && silent > 0,
        "{late} {control} {silent}"
    );
}

/// The same, by hand. The loaded log has moves `1` to `4` at `(1,1)` to
/// `(4,4)`.
#[test]
fn load_then_live_counts_by_hand() {
    let mut tree = load(&[
        create(1, A, 1, &[], ROOT, "x"),
        create(2, A, 2, &[1], ROOT, "y"),
        create(3, A, 3, &[2], ROOT, "z"),
        mv(4, A, 4, &[3], node(1), node(2), "x"),
    ]);
    assert_eq!(tree.replayed_entries(), 4);
    for (e, added) in [
        // The entries from `(2,2)` on.
        (tree_undo(5, B, 90, &[4], A, 2), 3),
        // A second undo of the same move changes no bit, and neither does
        // the revert of one of the two.
        (tree_undo(6, B, 91, &[4], A, 2), 0),
        (tree_revert(7, A, 92, &[5], &[5]), 0),
        (tree_revert(8, A, 93, &[6, 7], &[6]), 3),
        // A move at `(2,10)` has two newer entries.
        (mv(10, A, 10, &[1], node(1), ROOT, "late"), 3),
        // The newest move replays itself.
        (create(11, A, 11, &[8, 10], ROOT, "new"), 1),
    ] {
        let before = tree.replayed_entries();
        tree.apply(&e).unwrap();
        assert_eq!(tree.replayed_entries() - before, added, "{:?}", e.id);
    }
}

/// The histories that made a load quadratic: concurrent creations, and a
/// chain whose oldest moves are undone, then brought back.
#[test]
fn load_redoes_nothing_on_long_histories() {
    const N: u64 = 500;
    // IDs in no order, so that arrival is not timestamp order. 7919 is
    // prime, so they are distinct.
    let id = |i: u64| 1 + i * 7919 % N;
    let concurrent: Vec<_> = (0..N)
        .map(|i| create(id(i), A, i, &[], ROOT, "n"))
        .collect();

    let mut chain: Vec<_> = (1..=N)
        .map(|i| match i {
            1 => create(1, A, 1, &[], ROOT, "n"),
            _ => create(i, A, i, &[i - 1], node(i - 1), "n"),
        })
        .collect();
    for i in 1..=100 {
        chain.push(tree_undo(N + i, B, N + i, &[N + i - 1], A, i));
    }
    let undone = chain.clone();
    for i in 1..=100 {
        let (id, target) = (N + 100 + i, N + 101 - i);
        chain.push(tree_revert(id, B, id, &[id - 1], &[target]));
    }

    for (name, events, is_undone) in [
        ("concurrent", &concurrent, 0),
        ("undone", &undone, 100),
        ("reverted", &chain, 0),
    ] {
        let (loaded, live) = (load(events), live(events));
        assert!(loaded == live, "{name}");
        assert_eq!(loaded.undone().len(), is_undone, "{name}");
        assert_eq!(loaded.replayed_entries(), N, "{name}");
        assert!(live.replayed_entries() > 50 * N, "{name}");
    }
}

/// The load asks `past` what `apply_admitted` asks, in the same order, and
/// answers a bad event with the same error.
#[test]
fn load_asks_and_refuses_as_apply_admitted() {
    let mut reasons = std::collections::BTreeSet::new();
    for seed in 0..60 {
        let mut rng = Rng::new(0x5e13_0000 + seed);
        for events in histories(seed) {
            let k = rng.below(events.len() as u64) as usize;
            let (mut past_a, mut past_b) = (RefPast::default(), RefPast::default());
            let (mut tree, mut load) = (MoveTree::default(), TreeLoad::default());
            for e in &events[..k] {
                past_a.add_tree(e);
                past_b.add_tree(e);
                tree.apply_admitted(e, &mut past_a).unwrap();
                load.apply_admitted(e, &mut past_b).unwrap();
            }
            let mut next_id = 30_000_000;
            let bad = invalid_tree_event(&events, k, &mut rng, &mut next_id).0;
            if !past_a.knows(bad.id) {
                past_a.add_tree(&bad);
                past_b.add_tree(&bad);
            }
            let want: Result<(), LogCorrupt> = tree.apply_admitted(&bad, &mut past_a);
            assert_eq!(load.apply_admitted(&bad, &mut past_b), want, "seed {seed}");
            assert_eq!(past_a.asked, past_b.asked, "seed {seed}");
            let (a, b) = (tree.replay_counters(), load.replay_counters());
            assert_eq!(a, b, "seed {seed}");
            assert_eq!((b.judgments, b.past_walk_steps.total()), (0, 0));
            reasons.extend(want.err().map(|e| e.reason));
        }
    }
    assert!(reasons.len() >= 5, "{reasons:?}");
}

#[test]
fn an_empty_load_is_the_empty_tree() {
    let tree = TreeLoad::default().finish().unwrap();
    assert!(tree == MoveTree::default());
    assert_eq!(tree.replayed_entries(), 0);
}

/// A range is the part of the whole iteration that lies in its bounds.
#[test]
fn a_range_is_the_part_of_the_tree_in_its_bounds() {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let mut sought = 0;
    for seed in 0..20 {
        for events in histories(seed) {
            let tree = live(&events);
            let ids: Vec<NodeId> = tree.iter().map(|(id, _)| id).collect();
            for &at in ids.iter().chain([&ROOT, &NodeId([0xff; 32])]) {
                for bounds in [(Included(at), Unbounded), (Excluded(at), Unbounded)] {
                    let part: Vec<_> = tree.range(bounds).collect();
                    let whole = tree
                        .iter()
                        .filter(|(id, _)| std::ops::RangeBounds::contains(&bounds, id));
                    assert_eq!(part, whole.collect::<Vec<_>>(), "seed {seed}");
                    sought += part.len();
                }
            }
        }
    }
    assert!(sought > 0);
}
