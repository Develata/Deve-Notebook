//! What a replica stores and asks for the covers of its undos, and what a
//! wrong answer of `past` does. The results against the reference
//! interpreter are in `tests/text_differential.rs`.

use super::*;
use crate::listed::with_listed;
use crate::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, UNDO_KEYS, random_delivery_order, text_undo_history,
};
use crate::text::{EgWalkerText, TextReplica, VisibleChar};
use crate::{ControlState, LogCorrupt, ReplayPast, UndoneOp};
use deve_model::{Frontier, IntentId, OpId, TextEvent, TextOp};
use std::collections::{BTreeMap, BTreeSet};

/// The replay pasts of a history, from its parents alone. `ask` may lie
/// about some questions, by their number.
struct Answers {
    of: BTreeMap<OpId, BTreeSet<OpId>>,
    asked: usize,
    lies: Vec<(usize, Lie)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lie {
    Flip,
    Fail,
}

impl Answers {
    fn of(events: &[TextEvent]) -> Self {
        let mut of: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        for e in events {
            let mut past = BTreeSet::new();
            for p in e.text_parents.iter() {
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

impl ReplayPast for Answers {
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

/// A history by index, which is also the order of arrival: op `i` has ID
/// `i + 1`.
#[derive(Default)]
struct History(Vec<TextEvent>);

impl History {
    fn push(&mut self, parents: &[usize], intent: u64, op: TextOp) -> usize {
        let i = self.0.len();
        self.0.push(TextEvent {
            id: OpId::from_u64(i as u64 + 1),
            author: UNDO_KEYS[0].author,
            intent: IntentId::from_u64(intent),
            text_parents: parents.iter().map(|&p| self.0[p].id).collect(),
            auth_deps: Frontier::root(),
            op,
        });
        i
    }

    /// An insert of `intent`.
    fn ins(&mut self, parents: &[usize], intent: u64) -> usize {
        let text = "x".to_owned();
        self.push(parents, intent, TextOp::Insert { pos: 0, text })
    }

    fn undo(&mut self, parents: &[usize], intent: u64) -> usize {
        let target = IntentKey {
            author: UNDO_KEYS[0].author,
            intent: IntentId::from_u64(intent),
        };
        self.push(parents, u64::MAX, TextOp::Undo { target })
    }

    fn revert(&mut self, parents: &[usize], target: usize) -> usize {
        let targets = vec![self.0[target].id];
        self.push(parents, u64::MAX, TextOp::Revert { targets })
    }

    /// An old root that nobody merges, so that no prefix is critical and
    /// every question is asked. Then `n` inserts in a line, of `intents` in
    /// turn.
    fn line(n: usize, intents: usize) -> Self {
        let mut h = Self::default();
        h.ins(&[], u64::MAX - 1);
        for i in 0..n {
            let parents: Vec<usize> = (i > 0).then_some(i).into_iter().collect();
            h.ins(&parents, (i % intents) as u64);
        }
        h
    }

    fn last(&self) -> usize {
        self.0.len() - 1
    }
}

/// What a replica keeps and did.
#[derive(PartialEq, Eq, Debug)]
struct Cost {
    /// Covers known by their ends, and those of them that are not complete.
    long: usize,
    incomplete: usize,
    /// Indices in the listed covers.
    listed: usize,
    questions: u64,
    /// Parent links followed by the passes, up to the last undo.
    passes: u64,
    /// And by one live revert of the last undo.
    revert: u64,
}

/// Runs a history that ends with an undo, and checks every cover against
/// the graph.
fn cost(h: &mut History) -> Cost {
    let mut past = Answers::of(&h.0);
    let mut text = EgWalkerText::new();
    for e in &h.0 {
        text.apply_checked(e, &mut past).unwrap().unwrap();
    }
    let counters = text.replay_counters();
    assert_eq!(counters.past_walk_steps.total(), 0);

    let store = &text.store;
    let (mut long, mut incomplete, mut listed) = (0, 0, 0);
    for k in 0..store.control_count() {
        let u = store.control_at(k);
        let TextOp::Undo { target } = &h.0[u as usize].op else {
            continue;
        };
        let covered: Vec<u32> = (0..u)
            .filter(|&o| {
                let e = &h.0[o as usize];
                !store.rec(o).kind.is_control()
                    && (e.author, e.intent) == (target.author, target.intent)
                    && past.of[&store.id(u)].contains(&e.id)
            })
            .collect();
        let len = store.rec(u).len as usize;
        match store.stored_ctl(u).unwrap() {
            Stored::List(range) => {
                assert!(range.len() <= 64);
                listed += range.len();
            }
            Stored::Ends([_, newest]) => {
                assert!(len >= 65);
                long += 1;
                incomplete += usize::from(store.complete(newest, len).is_none());
            }
        }
        assert_eq!(store.try_ctl(u).unwrap().collect::<Vec<_>>(), covered);
    }
    assert_eq!(store.ctl_pool_len(), {
        let targets = |e: &TextEvent| match &e.op {
            TextOp::Revert { targets } => targets.len(),
            _ => 0,
        };
        listed + 2 * long + h.0.iter().map(targets).sum::<usize>()
    });

    let last = h.last();
    assert!(matches!(h.0[last].op, TextOp::Undo { .. }));
    let before = text.replay_counters().stored_cover_steps;
    h.revert(&[last], last);
    text.apply(&h.0[last + 1]).unwrap();
    Cost {
        long,
        incomplete,
        listed,
        questions: counters.past_questions,
        passes: counters.stored_cover_steps,
        revert: text.replay_counters().stored_cover_steps - before,
    }
}

/// `n` inserts and `n` undos, in the shapes of the record of 2026-12-24
/// (`docs/research/2026-12-24-p5-charge-review.md`, N3).
#[test]
fn storage_and_questions_by_shape() {
    const N: usize = 100;
    let n = N as u64;

    // One line beside an old branch. The first undo asks about every insert.
    // Each later one has the undo before it as its parent: it asks nothing.
    let mut line = History::line(N, 1);
    for _ in 0..N {
        line.undo(&[line.last()], 0);
    }
    let want = Cost {
        long: N,
        incomplete: 0,
        listed: 0,
        questions: n,
        passes: 0,
        revert: 0,
    };
    assert_eq!(cost(&mut line), want, "one line");

    // Without the branch the critical prefix answers everything.
    let mut alone = History::default();
    alone.ins(&[], 0);
    for i in 1..N {
        alone.ins(&[i - 1], 0);
    }
    for _ in 0..N {
        alone.undo(&[alone.last()], 0);
    }
    let want = Cost {
        questions: 0,
        ..want
    };
    assert_eq!(cost(&mut alone), want, "no branch");

    // An event of another intent between any two: one question each, about
    // the undo before.
    let mut between = History::line(N, 1);
    for _ in 0..N {
        let other = between.ins(&[between.last()], 9);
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
        let last = redo.last();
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

    // Ten intents in turn, ten inserts each: lists.
    let mut ten = History::line(N, 10);
    for i in 0..N {
        ten.undo(&[ten.last()], i as u64 % 10);
    }
    let want = Cost {
        long: 0,
        listed: 10 * N,
        questions: n + (n - 10),
        ..want
    };
    assert_eq!(cost(&mut ten), want, "ten intents");

    // The longest list, and the shortest cover known by its ends. Numbers,
    // not the constant: they are what D114 decided.
    for (inserts, long, listed) in [(64, 0, 192), (65, 3, 0)] {
        let mut edge = History::line(inserts, 1);
        for _ in 0..3 {
            edge.undo(&[edge.last()], 0);
        }
        let want = Cost {
            long,
            listed,
            questions: inserts as u64,
            ..want
        };
        assert_eq!(cost(&mut edge), want, "{inserts} inserts");
    }

    // Edits go on between the undos. Every undo asks about the one before
    // it and about the insert since, which is its parent.
    let mut on = History::line(N, 1);
    on.undo(&[on.last()], 0);
    for _ in 1..N {
        let ins = on.ins(&[on.last()], 0);
        on.undo(&[ins], 0);
    }
    let want = Cost {
        long: N,
        listed: 0,
        questions: n + 2 * (n - 1),
        ..want
    };
    assert_eq!(cost(&mut on), want, "edits go on");

    // All undos from the last insert, none in another's past: every one asks
    // about everything. The known loss of the form.
    let mut fan = History::line(N, 1);
    for _ in 0..N {
        fan.undo(&[N], 0);
    }
    let want = Cost {
        questions: n + (n - 1) * (n + 1),
        ..want
    };
    assert_eq!(cost(&mut fan), want, "undos side by side");
}

/// Two branches of one intent that never merge. No long cover is complete
/// but the first, so each time one is turned on or off its branch is walked
/// down to the first insert, no further.
#[test]
fn a_pass_goes_down_to_the_oldest_op() {
    for inserts in [65, 100] {
        let mut h = History::default();
        // What lies below the oldest op costs nothing.
        let mut below = h.ins(&[], 9);
        for _ in 0..50 {
            below = h.ins(&[below], 9);
        }
        let mut heads = [below; 2];
        for i in 0..2 * inserts {
            heads[i % 2] = h.ins(&[heads[i % 2]], 0);
        }
        for head in heads {
            h.undo(&[head], 0);
        }
        let got = cost(&mut h);
        assert_eq!((got.long, got.incomplete, got.listed), (2, 2, 0));
        // The first undo is turned off in the prepare version when the
        // second arrives. The revert turns the second off in the effect
        // version and in the prepare version.
        assert_eq!(got.passes, inserts as u64);
        assert_eq!(got.revert, 2 * inserts as u64);
    }
}

/// Diagnostics may read each of two incomplete covers several times. None of
/// those reads is replay work. A live Revert still pays for both versions.
#[test]
fn diagnostics_do_not_charge_stored_cover_steps() {
    let mut h = History::line(65, 1);
    // The other root has the same intent, outside both undos' pasts.
    h.0[0].intent = h.0[1].intent;
    let last = h.last();
    h.undo(&[last], 0);
    let v = h.undo(&[last], 0);
    let r = h.revert(&[v], v);
    let mut past = Answers::of(&h.0);
    let mut text = EgWalkerText::new();
    for e in &h.0[..r] {
        text.apply_checked(e, &mut past).unwrap().unwrap();
    }
    // The second Undo retreated the first in the prepare version.
    let before = text.replay_counters().stored_cover_steps;
    assert_eq!(before, 65);
    assert_eq!(text.undone().len(), 65);
    assert_eq!(text.control().len(), 2);
    assert!(!format!("{text:?}").is_empty());
    text.check_invariants().unwrap();
    assert_eq!(text.replay_counters().stored_cover_steps - before, 0);
    text.apply_checked(&h.0[r], &mut past).unwrap().unwrap();
    text.check_invariants().unwrap();
    assert_eq!(text.replay_counters().stored_cover_steps - before, 2 * 65);
}

/// The work of one pass is the parent links it follows, not the events it
/// finds: layers of `b` undos, each naming the whole layer below, make `b²`
/// of them.
#[test]
fn a_pass_costs_links() {
    for b in [2, 4, 8] {
        let mut h = History::line(1, 1);
        // Beside the first insert, and before the others in the order.
        h.ins(&[], 0);
        let mut last = 1;
        for _ in 0..64 {
            last = h.ins(&[last], 0);
        }
        let mut below = vec![last];
        for _ in 0..3 {
            below = (0..b).map(|_| h.undo(&below, 0)).collect();
        }
        let last_undo = h.last();
        let r = h.revert(&[last_undo], last_undo);
        let mut past = Answers::of(&h.0);
        let mut text = EgWalkerText::new();
        for e in &h.0[..r] {
            text.apply_checked(e, &mut past).unwrap().unwrap();
        }
        let b = b as u64;
        let first = last as u32 + 1;
        // One undo of the first, the second and the third layer: its
        // parents, theirs, and so on, then the 65 inserts.
        for (layer, visits) in [(0, 65), (1, 2 * b + 64), (2, b * b + 2 * b + 64)] {
            let before = text.store.cover_steps();
            let cover = text.store.try_ctl(first + layer * b as u32).unwrap();
            assert_eq!(cover.count(), 65);
            assert_eq!(text.store.cover_steps() - before, visits);
        }
        // A live Revert has the same 1 + 65 entries per cascade for every
        // b, but reconstructs the last Undo once in each version.
        let steps = text.store.cover_steps();
        let edges = text.stats().control_edges;
        text.apply_checked(&h.0[r], &mut past).unwrap().unwrap();
        assert_eq!(text.stats().control_edges - edges, 2 * (1 + 65));
        assert_eq!(text.store.cover_steps() - steps, 2 * (b * b + 2 * b + 64));
    }
}

fn output(t: &EgWalkerText) -> (Vec<VisibleChar>, Vec<UndoneOp>, Vec<ControlState>) {
    (t.visible(), t.undone(), t.control())
}

/// A failed answer leaves the replica as it was, and the same event applies
/// afterwards. A wrong one, or two in a row, give an error or a wrong cover,
/// never a panic, whatever is read of the replica then.
#[test]
fn bad_answers_never_panic() {
    let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut same, mut other) = (0, 0);
    for seed in 0..40 {
        let config = TextUndoConfig {
            text: TextHistoryConfig {
                steps: 40,
                ..TextHistoryConfig::default()
            },
            keys: &UNDO_KEYS[..1],
            ..TextUndoConfig::default()
        };
        let mut rng = Rng::new(0xd114_2000 + seed);
        let events = text_undo_history(&mut rng, &config);
        let order = random_delivery_order(&events, &mut rng);
        let events: Vec<TextEvent> = order.into_iter().map(|i| events[i].clone()).collect();
        with_listed(seed as usize % 4, || {
            let mut truth = EgWalkerText::new();
            let mut past = Answers::of(&events);
            for e in &events {
                truth.apply_admitted(e, &mut past).unwrap();
            }
            for at in 0..past.asked {
                past.asked = 0;
                past.lies = vec![(at, Lie::Fail)];
                let mut text = EgWalkerText::new();
                let mut failed = 0;
                for e in &events {
                    let before = format!("{text:?}");
                    if let Err(error) = text.apply_admitted(e, &mut past) {
                        assert_eq!(error.reason, "a failed read");
                        assert_eq!(format!("{text:?}"), before);
                        text.apply_admitted(e, &mut past).unwrap();
                        failed += 1;
                    }
                }
                assert!(failed == 1 && output(&text) == output(&truth));

                for lies in [
                    vec![(at, Lie::Flip)],
                    vec![(at, Lie::Flip), (at + 1, Lie::Flip)],
                ] {
                    past.lies = lies;
                    past.asked = 0;
                    let mut text = EgWalkerText::new();
                    let applied = events
                        .iter()
                        .try_for_each(|e| text.apply_admitted(e, &mut past));
                    let got = output(&text);
                    match applied {
                        Err(error) => *reasons.entry(error.reason).or_default() += 1,
                        Ok(()) if got == output(&truth) => same += 1,
                        Ok(()) => other += 1,
                    }
                }
            }
        });
    }
    for reason in [
        "text cover: empty cover",
        "store control: length of a stored cover",
        "text revert: target outside past",
    ] {
        assert!(reasons.contains_key(reason), "{reason}: {reasons:?}");
    }
    // A "no" about the newest undo costs questions, not the result.
    assert!(same > 0 && other > 0, "{same} {other}");
}
