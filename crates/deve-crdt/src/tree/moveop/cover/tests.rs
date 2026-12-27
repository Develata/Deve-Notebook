//! What a replica stores and asks for the covers of its undos, and what a
//! wrong answer of `past` does. The results against the definitional oracle
//! are in `tests/tree_moveop.rs`.

use super::super::{LISTERS_SHIFTED, TIMESTAMPS_READ};
use super::*;
use crate::testkit::{
    Rng, TreeHistoryConfig, TreeUndoConfig, UNDO_KEYS, random_delivery_order, tree_undo_history,
};
use crate::tree::{TreeLoad, TreeReplica, TreeUpdate};
use deve_model::{Frontier, NodeId, NodeRef, TreeMove, TreeOp};
use std::collections::BTreeSet;

/// The replay pasts of a history, from its parents alone. `ask` may lie
/// about some questions, by their number.
struct Past {
    of: BTreeMap<OpId, BTreeSet<OpId>>,
    asked: usize,
    lies: Vec<(usize, Lie)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lie {
    Flip,
    Fail,
}

impl Past {
    fn of(events: &[TreeEvent]) -> Self {
        let mut of: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        for e in events {
            let mut past = BTreeSet::new();
            for p in e.parents.iter() {
                past.insert(*p);
                past.extend(&of[p]);
            }
            of.insert(e.id, past);
        }
        Self {
            of,
            asked: 0,
            lies: Vec::new(),
        }
    }
}

impl ReplayPast for Past {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        let truth = self.of[&event].contains(&candidate);
        let lie = self.lies.iter().find(|(at, _)| *at == self.asked);
        self.asked += 1;
        match lie {
            Some((_, Lie::Flip)) => Ok(!truth),
            Some((_, Lie::Fail)) => Err(LogCorrupt {
                event,
                reason: "a failed read",
            }),
            None => Ok(truth),
        }
    }
}

/// A history by index: op `i` has ID `i + 1`.
#[derive(Default)]
struct History(Vec<TreeEvent>);

impl History {
    fn push(&mut self, parents: &[usize], intent: u64, op: TreeOp) -> usize {
        let i = self.0.len();
        self.0.push(TreeEvent {
            id: OpId::from_u64(i as u64 + 1),
            author: UNDO_KEYS[0].author,
            intent: deve_model::IntentId::from_u64(intent),
            parents: parents.iter().map(|&p| self.id(p)).collect::<Frontier>(),
            op,
        });
        i
    }

    fn id(&self, i: usize) -> OpId {
        self.0[i].id
    }

    /// A move of `intent`.
    fn mv(&mut self, parents: &[usize], intent: u64) -> usize {
        let op = TreeOp::Move(TreeMove {
            child: NodeRef::New(deve_model::NodeKind::Dir),
            new_parent: NodeId::ROOT,
            name: "n".to_owned(),
        });
        self.push(parents, intent, op)
    }

    /// An undo of `intent`.
    fn undo(&mut self, parents: &[usize], intent: u64) -> usize {
        let target = IntentKey {
            author: UNDO_KEYS[0].author,
            intent: deve_model::IntentId::from_u64(intent),
        };
        self.push(parents, u64::MAX, TreeOp::Undo { target })
    }

    fn revert(&mut self, parents: &[usize], target: usize) -> usize {
        let targets = vec![self.id(target)];
        self.push(parents, u64::MAX, TreeOp::Revert { targets })
    }

    /// `n` moves in a line, of `intents` in turn.
    fn line(n: usize, intents: usize) -> Self {
        let mut h = Self::default();
        for i in 0..n {
            let parents: Vec<usize> = i.checked_sub(1).into_iter().collect();
            h.mv(&parents, (i % intents) as u64);
        }
        h
    }
}

/// What a replica keeps and did.
#[derive(PartialEq, Eq, Debug)]
struct Cost {
    /// Covers known by their size, and those of them that are not complete.
    long: usize,
    incomplete: usize,
    /// IDs in the listed covers.
    listed: usize,
    questions: u64,
    /// Events visited by the passes of a load.
    load: u64,
    /// Events visited by the pass of one live revert of the last undo.
    revert: u64,
}

fn cost(h: &mut History) -> Cost {
    let mut past = Past::of(&h.0);
    let mut tree = MoveTree::default();
    let mut load = TreeLoad::default();
    for e in &h.0 {
        tree.apply_checked(e, &mut past).unwrap().unwrap();
        load.apply_admitted(e, &mut past).unwrap();
    }
    let counters = tree.replay_counters();
    assert_eq!(counters.past_walk_steps.total(), 0);
    assert_eq!(
        load.replay_counters().past_questions,
        counters.past_questions
    );
    let loaded = load.finish().unwrap();
    assert!(loaded == tree);

    let (mut long, mut incomplete, mut listed) = (0, 0, 0);
    for control in tree.controls.values() {
        match &control.op {
            ControlOp::Undo {
                cover: Cover::Listed(moves),
            } => {
                // No room for more than it holds.
                assert!(moves.len() <= 8 && moves.capacity() == moves.len());
                listed += moves.len();
            }
            ControlOp::Undo {
                cover: Cover::Counted(cover),
            } => {
                assert!(cover.len >= 9);
                long += 1;
                incomplete += usize::from(tree.complete(cover).is_none());
            }
            ControlOp::Revert { .. } => {}
        }
    }

    let last = h.0.len() - 1;
    let before = counters.stored_cover_steps;
    assert!(matches!(h.0[last].op, TreeOp::Undo { .. }));
    h.revert(&[last], last);
    tree.apply(&h.0[last + 1]).unwrap();
    Cost {
        long,
        incomplete,
        listed,
        questions: counters.past_questions,
        load: loaded.replay_counters().stored_cover_steps,
        revert: tree.replay_counters().stored_cover_steps - before,
    }
}

/// `n` moves and `n` undos, in the shapes of the record of 2026-12-24
/// (`docs/research/2026-12-24-p5-charge-review.md`, N3).
#[test]
fn storage_and_questions_by_shape() {
    const N: usize = 100;
    let n = N as u64;

    // One line. The first undo asks about every move. Each later one has
    // the undo before it as its parent, so it asks nothing.
    let mut line = History::line(N, 1);
    for i in 0..N {
        line.undo(&[N + i - 1], 0);
    }
    let want = Cost {
        long: N,
        incomplete: 0,
        listed: 0,
        questions: n,
        load: 0,
        revert: 0,
    };
    assert_eq!(cost(&mut line), want, "one line");

    // The same with an event of another intent between any two: one question
    // each, about the undo before.
    let mut between = History::line(N, 1);
    for _ in 0..N {
        let last = between.0.len() - 1;
        let other = between.mv(&[last], 9);
        between.undo(&[other], 0);
    }
    let want = Cost {
        questions: 2 * n - 1,
        ..want
    };
    assert_eq!(cost(&mut between), want, "events between");

    // An undo, its revert, an undo again: the revert asks about its target.
    let mut redo = History::line(N, 1);
    for i in 0..N - 1 {
        let last = N + i - 1;
        if i % 2 == 0 {
            redo.undo(&[last], 0);
        } else {
            redo.revert(&[last], last);
        }
    }
    let want = Cost {
        long: N / 2,
        questions: n + (n / 2 - 1) * 2,
        ..want
    };
    assert_eq!(cost(&mut redo), want, "undo, revert, undo");

    // Ten intents in turn, ten moves each.
    let mut ten = History::line(N, 10);
    for i in 0..N {
        ten.undo(&[N + i - 1], i as u64 % 10);
    }
    let want = Cost {
        long: N,
        questions: n + (n - 10),
        ..want
    };
    assert_eq!(cost(&mut ten), want, "ten intents");

    // Twenty-five intents: covers of four moves, in lists.
    let mut short = History::line(N, 25);
    for i in 0..N {
        short.undo(&[N + i - 1], i as u64 % 25);
    }
    let want = Cost {
        long: 0,
        listed: 4 * N,
        questions: n + (n - 25),
        ..want
    };
    assert_eq!(cost(&mut short), want, "short covers");

    // The longest list, and the shortest cover known by its size. Numbers,
    // not the constant: they are what D114 decided.
    for (moves, long, listed) in [(8, 0, 24), (9, 3, 0)] {
        let mut edge = History::line(moves, 1);
        for i in 0..3 {
            edge.undo(&[moves + i - 1], 0);
        }
        let want = Cost {
            long,
            listed,
            questions: moves as u64,
            ..want
        };
        assert_eq!(cost(&mut edge), want, "{moves} moves");
    }

    // Edits go on between the undos. Every undo asks about the one before
    // it and about the move since, which is its parent.
    let mut on = History::line(N, 1);
    on.undo(&[N - 1], 0);
    for i in 1..N {
        let mv = on.mv(&[N + 2 * i - 2], 0);
        on.undo(&[mv], 0);
    }
    let want = Cost {
        long: N,
        listed: 0,
        questions: n + 2 * (n - 1),
        ..want
    };
    assert_eq!(cost(&mut on), want, "edits go on");

    // All undos from the last move, none in another's past: every one asks
    // about everything. The known loss of the form.
    let mut fan = History::line(N, 1);
    for _ in 0..N {
        fan.undo(&[N - 1], 0);
    }
    let want = Cost {
        questions: n + (n - 1) * (n + 1),
        ..want
    };
    assert_eq!(cost(&mut fan), want, "undos side by side");

    // Two branches that never merge. No cover is complete but the short
    // ones at the start of the order, so the load makes a pass for each.
    let mut two = History::default();
    let root = two.mv(&[], 9);
    let mut heads = [root; 2];
    for i in 0..2 * N {
        let at = &[heads[i % 2]];
        heads[i % 2] = if i < N {
            two.mv(at, 0)
        } else {
            two.undo(at, 0)
        };
    }
    let got = cost(&mut two);
    assert_eq!((got.long, got.incomplete, got.listed), (N, N, 0));
    // A pass visits the undo's branch down to its first move, no further.
    let visits: u64 = (0..n).map(|i| n / 2 + i / 2).sum();
    assert_eq!((got.load, got.revert), (visits, n - 1));
}

/// Late moves. A long cover loses its place in the order when a concurrent
/// move sorts into it, and its pass finds the same moves.
#[test]
fn a_late_move_inside_a_cover_makes_it_incomplete() {
    let mut h = History::line(10, 1);
    let undo = h.undo(&[9], 0);
    // Lamport 2 and the greatest ID: it sorts among the covered moves.
    let late = h.mv(&[0], 0);
    let after = h.undo(&[undo, late], 0);
    let ids = |n: usize| (0..n).map(|i| h.id(i)).collect::<Vec<_>>();
    let covered = |tree: &MoveTree, i: usize, visits: &mut u64| {
        let id = h.id(i);
        let ControlOp::Undo { cover } = &tree.controls[&id].op else {
            panic!("not an undo")
        };
        let mut metrics = ReplayMetrics::default();
        let mut covered = tree.covered_exactly(id, cover, &mut metrics).unwrap();
        *visits = metrics.0.stored_cover_steps;
        covered.sort_unstable();
        covered
    };

    let mut past = Past::of(&h.0);
    let mut tree = MoveTree::default();
    let mut visits = 0;
    for e in &h.0[..late] {
        tree.apply_admitted(e, &mut past).unwrap();
    }
    assert_eq!(covered(&tree, undo, &mut visits), ids(10));
    assert_eq!(visits, 0);
    tree.apply_admitted(&h.0[late], &mut past).unwrap();
    assert_eq!(covered(&tree, undo, &mut visits), ids(10));
    assert_eq!(visits, 10);
    // The next undo cannot take over the first one's cover without a pass,
    // so it asks about every move, and covers the late one too. The first
    // undo is its parent.
    past.asked = 0;
    tree.apply_admitted(&h.0[after], &mut past).unwrap();
    assert_eq!(past.asked, 11);
    let mut all = ids(10);
    all.push(h.id(late));
    assert_eq!(covered(&tree, after, &mut visits), all);
    assert_eq!(visits, 0);
}

/// The work of one pass is the parent edges it follows, not the events it
/// finds: layers of `b` undos, each naming the whole layer below, make `b²`
/// of them. Of the moves after the cover it reads as many as a binary search
/// does.
#[test]
fn a_pass_costs_edges_and_the_moves_up_to_the_newest() {
    for b in [2, 4, 8] {
        let mut h = History::line(9, 1);
        // Beside the second move, so it sorts inside every cover.
        h.mv(&[0], 0);
        let mut below = vec![8];
        for _ in 0..3 {
            below = (0..b).map(|_| h.undo(&below, 0)).collect();
        }
        let got = cost(&mut h);
        assert_eq!((got.long, got.incomplete), (3 * b, 3 * b));
        let b = b as u64;
        // One undo of the first, the second and the third layer: its
        // parents, theirs, and so on, then the nine moves.
        let of = [9, 2 * b + 8, b * b + 2 * b + 8];
        assert_eq!(got.load, b * of.iter().sum::<u64>());
        assert_eq!(got.revert, of[2]);
    }

    for newer in [0, 1_014] {
        let mut h = History::line(9, 1);
        let undo = h.undo(&[8], 0);
        h.mv(&[0], 0);
        let mut last = 8;
        for _ in 0..newer {
            last = h.mv(&[last], 0);
        }
        let mut tree = MoveTree::default();
        for e in &h.0 {
            tree.apply(e).unwrap();
        }
        let ControlOp::Undo { cover } = &tree.controls[&h.id(undo)].op else {
            panic!("not an undo")
        };
        let Cover::Counted(counted) = cover else {
            panic!("a list")
        };
        assert_eq!(tree.moves(&counted.target).len(), 10 + newer);
        assert_eq!(tree.up_to_newest(counted).len(), 10);
        let mut metrics = ReplayMetrics::default();
        let read = TIMESTAMPS_READ.get();
        let covered = tree.covered(h.id(undo), cover, &mut metrics);
        assert_eq!((covered.len(), metrics.0.stored_cover_steps), (9, 9));
        // The newest covered move itself, then the search among them all.
        let read = TIMESTAMPS_READ.get() - read;
        let search = u64::from((10 + newer).ilog2()) + 2;
        assert!(read <= 1 + search, "{newer} newer moves: {read} reads");
    }
}

/// The number of undos of a move goes on past 2³², in every place that
/// counts it. The histories are short: the counts start high.
#[cfg(target_pointer_width = "64")]
#[test]
fn undo_counts_have_no_32_bit_limit() {
    const HIGH: usize = u32::MAX as usize;
    // A list and a cover known by its size.
    for moves in [8, 9] {
        let mut h = History::line(moves, 1);
        for i in 0..3 {
            h.undo(&[moves + i - 1], 0);
        }
        let revert = h.revert(&[moves + 2], moves);
        let mut past = Past::of(&h.0);
        let mut live = MoveTree::default();
        let mut load = TreeLoad::default();
        for (i, e) in h.0.iter().enumerate() {
            live.apply_checked(e, &mut past).unwrap().unwrap();
            load.apply_admitted(e, &mut past).unwrap();
            if i + 1 == moves {
                for tree in [&mut live, &mut load.loading] {
                    for applied in tree.events.values_mut() {
                        applied.undone_by = HIGH;
                    }
                }
            }
        }
        assert_eq!(revert, moves + 3);
        for tree in [live, load.finish().unwrap()] {
            for i in 0..moves {
                assert_eq!(tree.events[&h.id(i)].undone_by, HIGH + 2);
            }
        }
    }
    // The covers that end at each move, and their sum on the way down.
    let mut h = History::line(3, 1);
    h.undo(&[2], 0);
    let mut tree = MoveTree::default();
    for e in &h.0[..3] {
        tree.apply(e).unwrap();
    }
    let TreeOp::Undo { target } = &h.0[3].op else {
        panic!("not an undo")
    };
    tree.sweep(target, vec![HIGH, HIGH, 1]).unwrap();
    let counts = [0, 1, 2].map(|i| tree.events[&h.id(i)].undone_by);
    assert_eq!(counts, [2 * HIGH + 1, HIGH + 1, 1]);
    // No replica gets there. If one did, it is an error, not a panic.
    let mut count = usize::MAX - 1;
    assert_eq!(add(&mut count, 1), Ok(()));
    assert_eq!(add(&mut count, 1), Err("tree undo: count overflow"));
}

/// A broken count fails outside the judgment, before placement. In
/// particular it cannot send a preview down the capacity-hold path.
#[test]
fn checked_tree_count_overflow_stops_before_placement() {
    let mut h = History::line(2, 1);
    let undo = h.undo(&[1], 0);
    let mut past = Past::of(&h.0);
    let mut tree = MoveTree::default();
    for e in &h.0[..undo] {
        tree.apply(e).unwrap();
    }
    let placed = tree.nodes();
    // An impossible count on the second move lets the first turn succeed.
    tree.events.get_mut(&h.id(1)).unwrap().undone_by = usize::MAX;
    assert_eq!(
        TreeUpdate::new(&mut tree).apply_checked(&h.0[undo], &mut past),
        Err(LogCorrupt {
            event: h.id(undo),
            reason: "tree undo: count overflow",
        })
    );
    // Inspect only. The caller must discard the failed replica.
    assert_eq!(tree.events[&h.id(0)].undone_by, 1);
    assert_eq!(tree.nodes(), placed);
}

/// `k` reverts of the same `k` undos arrive from the greatest ID down. A live
/// tree puts each before all earlier ones, `k` times `k(k - 1)/2` moves in all.
/// A load moves none, keeps the order of arrival until `finish`, so it has not
/// sorted before, and ends with the same lists.
#[test]
fn a_load_orders_listers_once() {
    for k in [6, 12, 24] {
        let mut h = History::line(1, 1);
        let undos: Vec<usize> = (0..k).map(|_| h.undo(&[0], 0)).collect();
        let targets: Vec<OpId> = undos.iter().map(|&u| h.id(u)).collect();
        for _ in 0..k {
            let targets = targets.clone();
            h.push(&undos, u64::MAX, TreeOp::Revert { targets });
        }
        for (down, moved) in [(true, (k * k * (k - 1) / 2) as u64), (false, 0)] {
            let mut events = h.0.clone();
            if down {
                events[k + 1..].reverse();
            }
            let mut past = Past::of(&events);
            let (mut live, mut load) = (MoveTree::default(), TreeLoad::default());
            let before = LISTERS_SHIFTED.get();
            for e in &events {
                live.apply_admitted(e, &mut past).unwrap();
            }
            let between = LISTERS_SHIFTED.get();
            assert_eq!(between - before, moved, "live, {k}, {down}");
            for e in &events {
                load.apply_admitted(e, &mut past).unwrap();
            }
            let arrived: Vec<OpId> = events[k + 1..].iter().map(|e| e.id).collect();
            for target in &targets {
                let listed_by = &load.loading.controls[target].listed_by;
                assert_eq!(*listed_by, arrived, "before finish, {k}, {down}");
            }
            let loaded = load.finish().unwrap();
            assert_eq!(LISTERS_SHIFTED.get(), between, "load, {k}, {down}");
            assert!(loaded == live, "{k}, {down}");
        }
    }
}

/// A full count stays full, for a lister that moves another one and for one
/// that is appended, and fails no event.
#[test]
fn the_count_of_shifted_listers_saturates() {
    let mut h = History::line(1, 1);
    let undo = h.undo(&[0], 0);
    let targets = vec![h.id(undo)];
    for _ in 0..2 {
        let targets = targets.clone();
        h.push(&[undo], u64::MAX, TreeOp::Revert { targets });
    }
    let mut events = h.0.clone();
    events[undo + 1..].reverse();
    let mut past = Past::of(&events);
    let (mut live, mut load) = (MoveTree::default(), TreeLoad::default());
    let before = LISTERS_SHIFTED.replace(u64::MAX);
    for e in &events {
        live.apply_admitted(e, &mut past).unwrap();
        assert_eq!(LISTERS_SHIFTED.get(), u64::MAX, "live, {:?}", e.id);
        load.apply_admitted(e, &mut past).unwrap();
        assert_eq!(LISTERS_SHIFTED.get(), u64::MAX, "load, {:?}", e.id);
    }
    LISTERS_SHIFTED.set(before);
    assert!(load.finish().unwrap() == live);
}

/// A load that fails at its end still reports what its passes visited.
#[test]
fn a_failed_load_keeps_its_counters() {
    let mut h = History::line(9, 1);
    let undo = h.undo(&[8], 0);
    h.mv(&[0], 0);
    let mut past = Past::of(&h.0);
    let mut load = TreeLoad::default();
    for e in &h.0 {
        load.apply_admitted(e, &mut past).unwrap();
    }
    let ControlOp::Undo {
        cover: Cover::Counted(cover),
    } = &mut load.loading.controls.get_mut(&h.id(undo)).unwrap().op
    else {
        panic!("a list")
    };
    cover.len = 8;
    let (tree, counters) = load.finish_counted();
    let error = tree.unwrap_err();
    assert_eq!(error.event, h.id(undo));
    assert_eq!(error.reason, "tree cover: length of a stored cover");
    assert_eq!(counters.stored_cover_steps, 9);
}

/// A failed answer leaves the replica as it was, and the same event applies
/// afterwards. A wrong one, or two in a row, give an error or a wrong cover,
/// never a panic, whatever is done with the replica then. Two can keep the
/// length of a cover right and its moves wrong.
#[test]
fn bad_answers_never_panic() {
    let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut same, mut other) = (0, 0);
    for seed in 0..40 {
        let config = TreeUndoConfig {
            tree: TreeHistoryConfig {
                steps: 40,
                ..TreeHistoryConfig::default()
            },
            keys: &UNDO_KEYS[..1],
            ..TreeUndoConfig::default()
        };
        let mut rng = Rng::new(0xd114_1000 + seed);
        let events = tree_undo_history(&mut rng, &config);
        let order = random_delivery_order(&events, &mut rng);
        let events: Vec<TreeEvent> = order.into_iter().map(|i| events[i].clone()).collect();
        crate::listed::with_listed(seed as usize % 3, || {
            let mut truth = MoveTree::default();
            let mut past = Past::of(&events);
            for e in &events {
                truth.apply_admitted(e, &mut past).unwrap();
            }
            for at in 0..past.asked {
                past.asked = 0;
                past.lies = vec![(at, Lie::Fail)];
                let mut tree = MoveTree::default();
                let mut failed = 0;
                for e in &events {
                    let before = tree.clone();
                    if let Err(error) = tree.apply_admitted(e, &mut past) {
                        assert_eq!(error.reason, "a failed read");
                        assert!(tree == before, "a failed answer changed the replica");
                        tree.apply_admitted(e, &mut past).unwrap();
                        failed += 1;
                    }
                }
                assert!(failed == 1 && tree == truth);

                for lies in [
                    vec![(at, Lie::Flip)],
                    vec![(at, Lie::Flip), (at + 1, Lie::Flip)],
                ] {
                    past.lies = lies;
                    past.asked = 0;
                    let mut tree = MoveTree::default();
                    let live = events
                        .iter()
                        .try_for_each(|e| tree.apply_admitted(e, &mut past));
                    match live {
                        Err(error) => *reasons.entry(error.reason).or_default() += 1,
                        Ok(()) if tree == truth => same += 1,
                        Ok(()) => other += 1,
                    }
                    let _ = (tree.undone(), tree.control(), tree.nodes());

                    past.asked = 0;
                    let mut load = TreeLoad::default();
                    let loaded = events
                        .iter()
                        .try_for_each(|e| load.apply_admitted(e, &mut past))
                        .and_then(|()| load.finish());
                    match loaded {
                        Err(error) => *reasons.entry(error.reason).or_default() += 1,
                        Ok(tree) => {
                            let _ = (tree.undone(), tree.control(), tree.nodes());
                        }
                    }
                }
            }
        });
    }
    for reason in [
        "tree cover: undo Lamport order",
        "tree cover: move Lamport order",
        "tree cover: empty cover",
        "tree cover: length of a stored cover",
        "tree undo: count underflow",
        "tree revert: target outside past",
    ] {
        assert!(reasons.contains_key(reason), "{reason}: {reasons:?}");
    }
    // A "no" about the newest undo costs questions, not the result.
    assert!(same > 0 && other > 0, "{same} {other}");
}
