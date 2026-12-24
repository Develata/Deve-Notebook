//! What a replica stores and asks for the covers of its undos, and what a
//! wrong answer of `past` does. The results against the definitional oracle
//! are in `tests/tree_moveop.rs`.

use super::*;
use crate::testkit::{
    Rng, TreeHistoryConfig, TreeUndoConfig, UNDO_KEYS, random_delivery_order, tree_undo_history,
};
use crate::tree::{TreeLoad, TreeReplica};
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
                assert!(moves.len() <= LISTED && moves.capacity() == moves.len());
                listed += moves.len();
            }
            ControlOp::Undo {
                cover: Cover::Counted(cover),
            } => {
                assert!(cover.len > LISTED);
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

    // The longest list, and the shortest cover known by its size.
    for (moves, long, listed) in [(LISTED, 0, 3 * LISTED), (LISTED + 1, 3, 0)] {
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
    let mut h = History::line(LISTED + 2, 1);
    let undo = h.undo(&[LISTED + 1], 0);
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
    assert_eq!(covered(&tree, undo, &mut visits), ids(LISTED + 2));
    assert_eq!(visits, 0);
    tree.apply_admitted(&h.0[late], &mut past).unwrap();
    assert_eq!(covered(&tree, undo, &mut visits), ids(LISTED + 2));
    assert_eq!(visits, LISTED as u64 + 2);
    // The next undo cannot take over the first one's cover without a pass,
    // so it asks about every move, and covers the late one too. The first
    // undo is its parent.
    past.asked = 0;
    tree.apply_admitted(&h.0[after], &mut past).unwrap();
    assert_eq!(past.asked, LISTED + 3);
    let mut all = ids(LISTED + 2);
    all.push(h.id(late));
    assert_eq!(covered(&tree, after, &mut visits), all);
    assert_eq!(visits, 0);
}

/// The undo count lies in the padding of an event's record.
#[test]
fn the_undo_count_costs_no_memory() {
    use crate::tree::moveop::{Applied, Kind};
    #[allow(dead_code)]
    struct WithoutCount {
        lamport: u64,
        parents: Frontier,
        kind: Kind,
    }
    assert_eq!(size_of::<Applied>(), size_of::<WithoutCount>());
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
        with_listed(seed as usize % 3, || {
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
