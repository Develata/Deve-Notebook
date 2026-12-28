//! Full transcripts belong only to the driver and raw judge. Compare
//! early publication with the same input delivered after the switch.
use super::{Counts, Rng, manual::Pair};
use crate::{
    Kind::*,
    delivery::{Replica, Reply::*, State::*},
    epoch::Rule,
    promise::{Decision, Promise},
    scenario::Trace,
    *,
};

fn pair(trace: Trace) -> Pair {
    Pair {
        full: trace.replica.clone(),
        trace,
    }
}

fn text(p: &Pair) -> Set {
    p.trace.h().in_dag(p.trace.main(), Dag::Text)
}

pub(super) fn check(p: &Pair) {
    let h = p.trace.h();
    let full = p.full.hot.as_ref().unwrap();
    let log = &p.trace.log;
    let c = p.full.epoch.horizon;
    let mut ledger_height = [0; 128];
    let mut replay_height = [0; 128];
    for i in ids(h.all) {
        let o = log[i];
        let row = &h.rows[&i];
        let reference = &full.rows[&i];
        assert_eq!(row.reach, reference.reach);
        assert_eq!(row.any, reference.any);
        assert_eq!(row.op.version, o.version);
        assert_eq!(row.op.author, o.author);
        assert_eq!(row.op.deps(), o.deps());
        assert_eq!(row.op.parents, o.parents);
        assert_eq!(row.ledger, reference.ledger);
        assert_eq!(row.replay, reference.replay);
        if bit(i) & c == 0 {
            assert_eq!(row.targets, reference.targets);
            if o.dag == Dag::Text {
                assert_eq!(row.reach & c, 0);
            }
        }
        // Longest strict chain in the indexed past vs the heights on
        // the raw direct edges. The ledger convention starts at zero.
        ledger_height[i] = ids(o.deps())
            .map(|j| ledger_height[j] + 1)
            .max()
            .unwrap_or(0);
        let from_index = ids(row.ledger)
            .map(|j| ledger_height[j] + 1)
            .max()
            .unwrap_or(0);
        assert_eq!(ledger_height[i], from_index);
        replay_height[i] = 1 + ids(o.parents).map(|j| replay_height[j]).max().unwrap_or(0);
        assert_eq!(row.height, replay_height[i]);
    }
}

fn begin(p: &mut Pair) -> Replica {
    let ask = text(p);
    let issuer = p.full.clone();
    let h = issuer.hot.as_ref().unwrap();
    for r in [&mut p.full, &mut p.trace.replica] {
        assert_eq!(Promise::begin(r, ask, h.revoked(h.all)), Some(h.all));
    }
    issuer
}

fn decide(p: &mut Pair, issuer: &Replica, ask: Set, expected: Set) {
    let id = p.trace.log.len();
    let d = Decision::issue(issuer, id, ask).unwrap();
    assert_eq!(d.text_cut(), expected);
    p.trace.log.push(d.record);
    for (r, prune) in [(&mut p.full, false), (&mut p.trace.replica, true)] {
        assert!(d.cover(r));
        let shown = r.valid();
        let old = r.hot.as_ref().unwrap().observe(shown, 0);
        d.install(r, prune).unwrap();
        assert_eq!(shown & !r.valid(), 0);
        let now = r.hot.as_ref().unwrap().observe(shown, 0);
        assert_eq!(old.main, now.main);
        assert_eq!(old.anchors, now.anchors);
    }
    let r = &p.trace.replica;
    let mut fresh = d.join(id, &r.local).unwrap();
    for i in ids(r.valid() & !fresh.valid()) {
        assert_eq!(fresh.receive(i, r.local[&i]), New(Applied));
    }
    assert_eq!(fresh.hot, r.hot);
    p.compare();
}

fn recut(p: &mut Pair) {
    let ask = text(p);
    let issuer = begin(p);
    decide(p, &issuer, ask, ask);
}

fn extensions(p: &Pair) -> Vec<Op> {
    let h = p.trace.h();
    let domain = text(p);
    assert!(domain.count_ones() <= 3);
    let mut parents = domain;
    let mut ops = vec![];
    for _ in 0..8 {
        let base = judge::ancestors(&p.trace.log, parents, true);
        let mut offer = |kind| ops.push(Op::new(kind, parents).by(1, 3));
        let len = h.visible_ids(base).len();
        for pos in 0..=len {
            offer(Ins(pos, "c"));
            if pos < len {
                offer(Del(pos, 1));
            }
        }
        offer(Undo(1, 1));
        offer(Undo(1, 2));
        offer(Undo(1, 3));
        for i in ids(base).filter(|&i| h.rows[&i].op.kind.control()) {
            offer(Revert(bit(i)));
        }
        if parents == 0 {
            break;
        }
        parents = (parents - 1) & domain;
    }
    assert!(parents == 0 && ops.len() <= 128);
    ops
}

#[derive(Debug, Default)]
pub struct Small {
    pub count: Counts,
    pub views: usize,
    pub smaller: usize,
    pub recuts: usize,
}

pub fn small() -> Small {
    let mut out = Small::default();
    let mut reverts = 0;
    for (second, key) in [(Ins(1, "b"), 1), (Ins(1, "b"), 2), (Undo(1, 1), 1)] {
        for extra in [None, Some(Ins(1, "z")), Some(Undo(1, key))] {
            let mut start = pair(Trace::new(Rule::Promise));
            start.push(Op::new(Ins(0, "a"), 0));
            start.push(Op::new(second, 1).by(1, key));
            let mut issuer = begin(&mut start);
            if let Some(kind) = extra {
                let parents = if kind.control() { 2 } else { 1 };
                let late = Op::new(kind, parents).by(2, 3);
                assert_eq!(start.offer(late), New(Pending));
                assert_eq!(issuer.receive(2, late.into()), New(Applied));
                if (key == 1 && kind.control()) || second.control() {
                    // An exterior Undo reaches a even after retreat.
                    assert!(Decision::issue(&issuer, 3, 3).is_none());
                    continue;
                }
            }
            let c = if extra.is_none() { 3 } else { 1 };
            let k = start.trace.log.len();
            for a in extensions(&start) {
                let mut mid = start.clone();
                out.count.edge();
                out.count.visit();
                let reply = mid.offer(a);
                if matches!(a.kind, Revert(_)) && a.parents & 2 != 0 {
                    assert_eq!(reply, New(Pending));
                    reverts += 1;
                }
                if reply != New(Applied) {
                    continue;
                }
                for b in extensions(&mid) {
                    let mut early = mid.clone();
                    out.count.visit();
                    out.count.edge();
                    early.offer(b);
                    decide(&mut early, &issuer, 3, c);
                    let mut delayed = start.clone();
                    delayed.trace.log.extend([a, b]);
                    decide(&mut delayed, &issuer, 3, c);
                    delayed.deliver(k + 1);
                    delayed.deliver(k);
                    out.count.edge();
                    out.count.edge();
                    assert_eq!(early.full.states, delayed.full.states);
                    assert_eq!(early.trace.replica.hot, delayed.trace.replica.hot);
                    out.views += judge::retained_versions(&early.trace.log, early.trace.h(), c);
                    assert!(out.views <= 200_000);
                    out.smaller += usize::from(c == 1);
                    recut(&mut early);
                    out.recuts += 1;
                    out.count.leaves += 1;
                }
            }
        }
    }
    assert_eq!(reverts, 2);
    out
}

/// Two real cuts and a six-message suffix. Grant zero is excluded at
/// the second cut. Another signer issues a crossing undo without M2.
pub fn deliveries(n: usize) -> Counts {
    assert!((2..=3).contains(&n));
    let mut p = pair(Trace::new(Rule::Promise));
    for i in 1..=n {
        p.push(Op::new(Grant(i as u8, true), 0));
    }
    p.push(Op::new(Ins(0, "a"), 0).with(1).under(0));
    recut(&mut p);
    let b = p.push(Op::new(Ins(1, "b"), bit(n)).with(2).under(1).by(2, 2));
    p.push(Op::new(Revoke(0), 1));
    recut(&mut p);
    let k = p.trace.log.len();
    let m = bit(k - 1);
    p.trace.log.extend([
        Op::new(Ins(2, "x"), bit(b)).by(2, 3).under(1),
        Op::new(Del(0, 1), bit(k)).by(2, 4).under(1),
        Op::new(Undo(2, 2), bit(b)).by(2, 5).under(1),
        Op::new(Ins(0, "z"), bit(b)).under(0),
        Op::new(Grant(3, true), bit(k + 2)),
        Op::new(Undo(2, 3), bit(k)).by(2, 6).with(m).v2().under(1),
    ]);
    let mut count = Counts::default();
    permute(&p, k, 63, &mut count);
    count
}

fn permute(p: &Pair, k: Id, left: Set, count: &mut Counts) {
    count.visit();
    if left == 0 {
        assert_eq!(p.trace.h().view(p.trace.main()).string(), "b");
        count.leaves += 1;
    }
    for i in ids(left) {
        let expected = match i {
            0 => Applied,
            1 | 5 if left & 1 == 0 => Applied,
            2 | 3 => Pending,
            _ => Parked,
        };
        let mut next = p.clone();
        assert_eq!(next.deliver(k + i), New(expected));
        assert_eq!(next.deliver(k + i), Duplicate(expected));
        count.edge();
        permute(&next, k, left ^ bit(i), count);
    }
}

pub fn seeded(seeds: usize) -> Counts {
    assert!((1..=128).contains(&seeds));
    let mut count = Counts::default();
    for seed in 1..=seeds {
        let mut p = pair(super::start(Rule::Promise, 3));
        let mut rng = Rng(seed as u64);
        for _ in 0..4 {
            let ask = text(&p);
            let issuer = begin(&mut p);
            let mut delayed = p.clone();
            let k = p.trace.log.len();
            for offset in 0..20 {
                if offset == 10 {
                    decide(&mut p, &issuer, ask, ask);
                }
                let mut other = Rng(rng.0);
                let a = super::action(&p.full, &mut rng);
                let b = super::action(&p.trace.replica, &mut other);
                assert_eq!(a, b, "seed {seed} offset {offset}");
                let mut op = if offset % 2 == 0 { a.0 } else { b.0 };
                if offset == 0 || rng.draw(5) == 0 {
                    // Always publish at least one edit between report and
                    // decision. Its parents cover C but omit M.
                    op = Op::new(Ins(0, "f"), ask).by(2, 2).v2();
                }
                let reply = p.offer(op);
                if offset == 0 {
                    assert_eq!(reply, New(Applied));
                }
                count.visit();
                count.edge();
            }
            let log = &p.trace.log;
            assert!(log.len() <= 90);
            delayed.trace.log.extend_from_slice(&log[k..k + 10]);
            decide(&mut delayed, &issuer, ask, ask);
            delayed.trace.log.extend_from_slice(&log[k + 11..]);
            let mut order: Vec<_> = (k..k + 21).filter(|i| *i != k + 10).collect();
            for j in (1..20).rev() {
                order.swap(j, rng.draw(j + 1));
            }
            for i in order {
                delayed.deliver(i);
                count.visit();
                count.edge();
            }
            assert_eq!(p.full.states, delayed.full.states, "seed {seed}");
            assert_eq!(
                p.trace.replica.hot, delayed.trace.replica.hot,
                "seed {seed}"
            );
        }
        count.leaves += 1;
    }
    count
}
