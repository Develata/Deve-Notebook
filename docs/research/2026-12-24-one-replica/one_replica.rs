//! Scratch, second form (codex review r1, V1). Every view that shows an op
//! judges it through the checked entry with the run sink; the runs are
//! compared with the trusted entry's, with a cold replay's, and with a
//! character by character oracle made from `ReferenceText` alone.
//!
//! SEEDS: number of histories. NO_COALESCE, NO_JOIN, WRONG_VIEW, BY_OPID:
//! controls, each must fail in a comparison.

mod common;

use common::replay_past::RefPast;
use deve_crdt::ReplayError;
use deve_crdt::testkit::Rng;
use deve_crdt::text::egwalker::reporting::{COALESCED, CUT};
use deve_crdt::text::{ChangeSink, EgWalkerText, ReferenceText, TextReplica};
use deve_model::{ActorId, CharId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Insert(u32, OpId, u32, u32),
    Delete(u32, u32),
}

#[derive(Default)]
struct Runs(Vec<Run>);

impl ChangeSink for Runs {
    fn insert(&mut self, pos: u32, op: OpId, offset: u32, len: u32) {
        self.0.push(Run::Insert(pos, op, offset, len));
    }
    fn delete(&mut self, pos: u32, len: u32) {
        self.0.push(Run::Delete(pos, len));
    }
}

/// `stream.rs`'s `join`: inserts only.
fn join(runs: &[Run]) -> Vec<Run> {
    if std::env::var_os("NO_JOIN").is_some() {
        return runs.to_vec();
    }
    let mut out: Vec<Run> = Vec::new();
    for &run in runs {
        push_insert(&mut out, run);
    }
    out
}

fn push_insert(out: &mut Vec<Run>, run: Run) {
    if let (Some(Run::Insert(p, o, f, l)), Run::Insert(p2, o2, f2, l2)) = (out.last_mut(), run)
        && *o == o2
        && *f + *l == f2
        && *p + *l == p2
    {
        *l += l2;
        return;
    }
    out.push(run);
}

/// The oracle: the net change of each character, one character at a time, in
/// the order of the claim, then the merge rule on single characters.
fn oracle(
    before: &[CharId],
    after: &ReferenceText,
    event: &TextEvent,
    number: &BTreeMap<OpId, usize>,
) -> Vec<Run> {
    let order = after.scratch_order();
    let was: BTreeSet<CharId> = before.iter().copied().collect();
    let is: BTreeSet<CharId> = after.visible().iter().map(|c| c.id).collect();
    let mut now: Vec<bool> = order.iter().map(|c| was.contains(c)).collect();
    let mut changed: Vec<usize> = (0..order.len())
        .filter(|&i| was.contains(&order[i]) != is.contains(&order[i]))
        .collect();
    if matches!(event.op, TextOp::Undo { .. } | TextOp::Revert { .. }) {
        if std::env::var_os("BY_OPID").is_some() {
            changed.sort_by_key(|&i| (order[i].op, order[i].offset));
        } else {
            changed.sort_by_key(|&i| (number[&order[i].op], order[i].offset));
        }
    }
    let mut out: Vec<Run> = Vec::new();
    for i in changed {
        let pos = now[..i].iter().filter(|&&v| v).count() as u32;
        now[i] = !now[i];
        if now[i] {
            push_insert(&mut out, Run::Insert(pos, order[i].op, order[i].offset, 1));
            continue;
        }
        let (mut pos, mut len) = (pos, 1);
        while let Some(&Run::Delete(p, l)) = out.last() {
            if p != pos && pos + len != p {
                break;
            }
            pos = p.min(pos);
            len += l;
            out.pop();
        }
        out.push(Run::Delete(pos, len));
    }
    out
}

fn sees(view: usize, branch: usize) -> bool {
    branch == 0 || branch == view
}

fn cold<'a>(events: impl Iterator<Item = &'a TextEvent>, past: &mut RefPast) -> EgWalkerText {
    let mut r = EgWalkerText::new();
    for e in events {
        r.apply_admitted(e, past).unwrap();
    }
    r
}

fn same(a: &EgWalkerText, b: &EgWalkerText) {
    assert_eq!(a.visible(), b.visible());
    assert_eq!(a.undone(), b.undone());
    assert_eq!(a.control(), b.control());
    assert_eq!(a.applied_frontier(), b.applied_frontier());
}

#[derive(Default, Debug)]
struct Counts {
    /// Ops judged; each in the union, in every view that shows it, in its past.
    judged: u64,
    admitted: u64,
    out_of_range: u64,
    empty_undo: u64,
    invalid_revert: u64,
    controls_admitted: u64,
    /// (op, view) pairs of admitted ops: judge = update = cold = oracle.
    lists: u64,
    /// Of these, the view is not the op's own branch.
    lists_other_view: u64,
    /// Of these, a control op's list with two or more runs.
    lists_control_many: u64,
    /// Before `join`, the cut judge list and the update list differ.
    raw_differ: u64,
    /// The update's own list was cut before `join`.
    raw_cut: u64,
    /// The union's list differs from the view's.
    union_differs: u64,
    /// Neighbours in the log whose OpIds run against the application order.
    ids_descend: u64,
    /// Control lists that sorting by OpId would change.
    order_matters: u64,
}

fn history(seed: u64, branches: usize, steps: usize, n: &mut Counts) {
    let mut rng = Rng::new(seed);
    let mut past = RefPast::default();
    let mut log: Vec<(usize, TextEvent)> = Vec::new();
    let mut number: BTreeMap<OpId, usize> = BTreeMap::new();
    let mut union = EgWalkerText::new();
    let new = || {
        (0..branches)
            .map(|_| EgWalkerText::new())
            .collect::<Vec<_>>()
    };
    let (mut judge, mut update) = (new(), new());
    // As in the product: judges its own branch's ops, is fed the others.
    let mut mixed = new();
    let mut truth: Vec<ReferenceText> = (0..branches).map(|_| ReferenceText::default()).collect();
    let mut last_heads: Vec<BTreeSet<OpId>> = vec![BTreeSet::new(); branches];
    let wrong = std::env::var_os("WRONG_VIEW").is_some();
    for step in 0..steps {
        let b = if rng.below(2) == 0 {
            0
        } else {
            rng.below(branches as u64) as usize
        };
        // A third of the histories each: descending, random, ascending.
        let id = OpId::from_u64(match seed % 3 {
            0 => (1 << 40) - step as u64,
            1 => (rng.below(1 << 30) << 10) + step as u64,
            _ => 1 + step as u64,
        });
        let seen: Vec<OpId> = log
            .iter()
            .filter(|(c, _)| sees(b, *c))
            .map(|(_, e)| e.id)
            .collect();
        let parents: Frontier = if rng.below(5) < 2 || seen.is_empty() {
            last_heads[b].iter().copied().collect()
        } else {
            (0..=rng.below(3))
                .map(|_| seen[seen.len() - 1 - rng.below(seen.len().min(9) as u64) as usize])
                .collect()
        };
        let len = judge[b].visible().len() as u64;
        let op = match rng.below(10) {
            0..=4 => TextOp::Insert {
                pos: rng.below(len.min(30) + 2) as u32,
                text: "abcdefgh"[..1 + rng.below(6) as usize].into(),
            },
            5 | 6 => TextOp::Delete {
                pos: rng.below(len + 2) as u32,
                len: 1 + rng.below(5) as u32,
            },
            7 | 8 => TextOp::Undo {
                target: IntentKey {
                    author: ActorId::from_u64(1 + rng.below(3)),
                    intent: IntentId::from_u64(1 + rng.below(6)),
                },
            },
            _ => {
                let controls: Vec<OpId> = log
                    .iter()
                    .filter(|(_, e)| matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. }))
                    .map(|(_, e)| e.id)
                    .collect();
                if controls.is_empty() {
                    continue;
                }
                let targets: BTreeSet<OpId> = (0..=rng.below(2))
                    .map(|_| controls[rng.below(controls.len() as u64) as usize])
                    .collect();
                TextOp::Revert {
                    targets: targets.into_iter().collect(),
                }
            }
        };
        let control = matches!(op, TextOp::Undo { .. } | TextOp::Revert { .. });
        let event = TextEvent {
            id,
            author: ActorId::from_u64(1 + rng.below(3)),
            intent: IntentId::from_u64(1 + rng.below(6)),
            text_parents: parents.clone(),
            auth_deps: Frontier::root(),
            op,
        };
        past.add_text(&event);
        let mut alone = {
            let own: Vec<_> = log
                .iter()
                .filter(|(_, e)| past.in_past(id, e.id))
                .map(|(_, e)| e.clone())
                .collect();
            cold(own.iter(), &mut past)
        };
        let at = format!("seed {seed} step {step}");
        let own = alone.apply_checked(&event, &mut past).unwrap();
        // The definition's own verdict, refusals included.
        assert_eq!(
            truth[b].clone().apply(&event),
            own,
            "{at}: reference against past"
        );
        if wrong && b != 0 {
            let v = update[0].clone().apply_checked(&event, &mut past);
            assert_eq!(v, Ok(own.clone()), "{at}: op on {b} judged in MAIN's text");
        }
        let mut in_union = Runs::default();
        let u = union
            .apply_checked_reporting(&event, &mut past, &mut in_union)
            .unwrap();
        assert_eq!(u, own, "{at}: union against past");
        n.judged += 1;
        if own.is_err() {
            assert!(in_union.0.is_empty(), "{at}: refusal reported");
        }
        // Every view that shows the op is a judge of it (J1).
        let views: Vec<usize> = (0..branches).filter(|&v| sees(v, b)).collect();
        let mut judged = BTreeMap::new();
        for &view in &views {
            let judge = &mut judge[view];
            let mut runs = Runs::default();
            CUT.store(true, std::sync::atomic::Ordering::Relaxed);
            let v = judge
                .apply_checked_reporting(&event, &mut past, &mut runs)
                .unwrap_or_else(|e| panic!("{at}: view {view}: {e:?}"));
            CUT.store(false, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(v, own, "{at}: view {view} against past");
            if v.is_err() && view == b {
                let mut sink = Runs::default();
                let refused = mixed[view]
                    .apply_checked_reporting(&event, &mut past, &mut sink)
                    .unwrap();
                assert_eq!(refused, own, "{at}: mixed view {view}");
                assert!(sink.0.is_empty(), "{at}: mixed refusal reported");
                same(&mixed[view], &update[view]);
            }
            if v.is_err() {
                assert!(runs.0.is_empty(), "{at}: refusal reported");
                same(judge, &update[view]);
            }
            judged.insert(view, runs.0);
        }
        match own {
            Ok(()) => n.admitted += 1,
            Err(ReplayError::OutOfRange { .. }) => n.out_of_range += 1,
            Err(ReplayError::EmptyUndo(_)) => n.empty_undo += 1,
            Err(ReplayError::InvalidRevert(_)) => n.invalid_revert += 1,
            Err(e) => panic!("{at}: {e:?}"),
        }
        if own.is_err() {
            past.remove(id);
            continue;
        }
        n.controls_admitted += u64::from(control);
        n.ids_descend += u64::from(log.last().is_some_and(|(_, e)| e.id > id));
        number.insert(id, log.len());
        for &view in &views {
            let mut fresh = cold(
                log.iter().filter(|(c, _)| sees(view, *c)).map(|(_, e)| e),
                &mut past,
            );
            let (mut fed, mut replayed) = (Runs::default(), Runs::default());
            update[view]
                .apply_admitted_reporting(&event, &mut past, &mut fed)
                .unwrap();
            fresh
                .apply_admitted_reporting(&event, &mut past, &mut replayed)
                .unwrap();
            let mut mix = Runs::default();
            if view == b {
                mixed[view]
                    .apply_checked_reporting(&event, &mut past, &mut mix)
                    .unwrap()
                    .unwrap();
            } else {
                mixed[view]
                    .apply_admitted_reporting(&event, &mut past, &mut mix)
                    .unwrap();
            }
            let before: Vec<CharId> = truth[view].visible().iter().map(|c| c.id).collect();
            truth[view].apply(&event).unwrap();
            let want = oracle(&before, &truth[view], &event, &number);
            if control {
                let by_id: BTreeMap<OpId, usize> =
                    number.keys().enumerate().map(|(i, &o)| (o, i)).collect();
                n.order_matters +=
                    u64::from(oracle(&before, &truth[view], &event, &by_id) != want);
            }
            let got = join(&judged[&view]);
            assert_eq!(got, want, "{at} view {view}: judge against oracle");
            assert_eq!(
                join(&fed.0),
                want,
                "{at} view {view}: update against oracle"
            );
            assert_eq!(
                join(&replayed.0),
                want,
                "{at} view {view}: cold against oracle"
            );
            assert_eq!(judge[view].visible(), truth[view].visible());
            same(&judge[view], &update[view]);
            same(&judge[view], &fresh);
            assert_eq!(join(&mix.0), want, "{at} view {view}: mixed against oracle");
            same(&judge[view], &mixed[view]);
            n.lists += 1;
            n.lists_other_view += u64::from(view != b);
            n.lists_control_many += u64::from(control && want.len() > 1);
            n.raw_cut += u64::from(fed.0 != want);
            n.raw_differ += u64::from(judged[&view] != fed.0);
            n.union_differs += u64::from(join(&in_union.0) != want);
            for p in parents.iter() {
                last_heads[view].remove(p);
            }
            last_heads[view].insert(id);
        }
        log.push((b, event));
    }
}

#[test]
fn every_view_judges_and_reports() {
    let mut n = Counts::default();
    let seeds: u64 = std::env::var("SEEDS").map_or(300, |s| s.parse().unwrap());
    for seed in 1..=seeds {
        history(
            seed,
            1 + (seed % 4) as usize,
            40 + (seed % 5) as usize * 15,
            &mut n,
        );
    }
    let merged = COALESCED.load(std::sync::atomic::Ordering::Relaxed);
    println!("{seeds} histories, {n:#?}, reports with merged deletes: {merged}");
    assert!(n.out_of_range > 0 && n.empty_undo > 0 && n.invalid_revert > 0);
    assert!(n.ids_descend > 0 && n.order_matters > 0);
    assert!(n.lists_other_view > 0 && n.lists_control_many > 0 && merged > 0);
}

/// Codex review r2, V2: `a` has the larger OpId and comes first. Undoing both
/// takes `a` first; by OpId it would take `b` first.
#[test]
fn a_control_op_goes_by_application_order() {
    let author = ActorId::from_u64(1);
    let make = |id: u64, intent: u64, parents: &[u64], op: TextOp| TextEvent {
        id: OpId::from_u64(id),
        author,
        intent: IntentId::from_u64(intent),
        text_parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        auth_deps: Frontier::root(),
        op,
    };
    let insert = |pos, text: &str| TextOp::Insert {
        pos,
        text: text.into(),
    };
    let target = IntentKey {
        author,
        intent: IntentId::from_u64(1),
    };
    let events = [
        make(900, 1, &[], insert(0, "a")),
        make(100, 1, &[900], insert(1, "b")),
        make(500, 2, &[100], insert(1, "z")),
        make(700, 3, &[500], TextOp::Undo { target }),
    ];
    let mut past = RefPast::default();
    let (mut judge, mut update) = (EgWalkerText::new(), EgWalkerText::new());
    let mut truth = ReferenceText::default();
    let mut number = BTreeMap::new();
    for (i, e) in events.iter().enumerate() {
        past.add_text(e);
        let (mut a, mut b) = (Runs::default(), Runs::default());
        judge
            .apply_checked_reporting(e, &mut past, &mut a)
            .unwrap()
            .unwrap();
        update.apply_admitted_reporting(e, &mut past, &mut b).unwrap();
        let before: Vec<CharId> = truth.visible().iter().map(|c| c.id).collect();
        truth.apply(e).unwrap();
        number.insert(e.id, i);
        let want = oracle(&before, &truth, e, &number);
        assert_eq!(join(&a.0), want, "op {i}: judge against oracle");
        assert_eq!(join(&b.0), want, "op {i}: update against oracle");
        if i == 3 {
            assert_eq!(want, [Run::Delete(0, 1), Run::Delete(1, 1)]);
        }
    }
}
