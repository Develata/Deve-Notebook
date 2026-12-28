//! Compare a full-history arm with a freshly rebuilt manual start.
//! Only the driver and the independent judge have access to the transcript.
use super::{Counts, Rng};
use crate::{Kind::*, delivery::*, epoch::Rule, manual::Decision, scenario::Trace, *};

#[derive(Clone)]
pub struct Pair {
    pub trace: Trace,
    pub full: Replica,
}

impl Default for Pair {
    fn default() -> Self {
        let trace = Trace::new(Rule::Manual);
        Self {
            full: trace.replica.clone(),
            trace,
        }
    }
}

impl Pair {
    pub fn compare(&mut self) {
        self.trace.compare();
        if let Some(m) = self.full.epoch.last {
            // A bad admission common to the two arms can agree with
            // itself. Inspect original edges as well as the resulting view.
            let log = &self.trace.log;
            let c = self.full.epoch.horizon;
            let w = judge::ancestors(log, log[m].deps(), false);
            assert_eq!(w, self.full.epoch.cut);
            for i in ids(self.full.valid() & !c) {
                if log[i].dag == Dag::Text {
                    assert_eq!(c & !judge::ancestors(log, log[i].parents, true), 0);
                    if self.full.rule == Rule::Manual && w & bit(i) == 0 {
                        assert_ne!(judge::ancestors(log, log[i].deps(), false) & bit(m), 0);
                    }
                }
            }
        }
        if self.full.rule == Rule::Promise {
            super::promise::check(self);
        }
        assert_eq!(self.full.states, self.trace.replica.states);
        assert_eq!(self.full.read(), self.trace.replica.read());
        let cut = self.full.epoch.horizon;
        for (&i, frame) in &self.full.local {
            let stored = self.trace.replica.fetch(i);
            if cut & bit(i) == 0 {
                assert_eq!(stored, Some(*frame));
            } else {
                assert_eq!(stored, None);
            }
        }
    }

    pub fn deliver(&mut self, i: Id) -> Reply {
        let frame = self.trace.log[i].into();
        let reply = self.full.receive(i, frame);
        assert_eq!(self.trace.replica.receive(i, frame), reply);
        self.compare();
        reply
    }

    pub fn offer(&mut self, o: Op) -> Reply {
        let i = self.trace.log.len();
        self.trace.log.push(o);
        self.deliver(i)
    }

    pub fn push(&mut self, o: Op) -> Id {
        let i = self.trace.log.len();
        assert_eq!(self.offer(o), Reply::New(State::Applied), "{i}: {o:?}");
        i
    }

    pub fn cut(&mut self, c: Set) -> Decision {
        self.cut_with(c, &[])
    }

    pub fn cut_with(&mut self, c: Set, early: &[Op]) -> Decision {
        let id = self.trace.log.len();
        let d = Decision::issue(&self.full, id, c).unwrap();
        self.trace.log.push(d.record);
        for op in early {
            assert_eq!(self.offer(*op), Reply::New(State::Parked));
        }
        let r = &mut self.trace.replica;
        assert!(d.install(r, true));
        assert!(d.install(&mut self.full, false));
        let mut fresh = d.join(id, d.image(), &r.local).unwrap();
        // Installing can release parked children of the decision. Give
        // the new member those same admissions before comparing.
        assert_eq!(fresh.read().unwrap().waiting, 0);
        for i in ids(r.valid() & !fresh.valid()) {
            assert_eq!(fresh.receive(i, r.local[&i]), Reply::New(State::Applied));
        }
        assert_eq!(fresh.hot, r.hot);
        self.compare();
        d
    }
}

fn text(p: &Pair) -> Set {
    p.trace.h().in_dag(p.trace.main(), Dag::Text)
}

// Every subset of the current text is tried as a direct parent list,
// including redundant parents. Forbid the vacuous no-progress second cut.
fn extensions(p: &Pair) -> Vec<Op> {
    let mut ops = vec![];
    let m = p.full.epoch.last.unwrap();
    let h = p.trace.h();
    let domain = text(p);
    assert!(domain.count_ones() <= 3);
    let mut parents = domain;
    for _ in 0..8 {
        let replay = ids(parents).fold(parents, |s, j| s | h.rows[&j].replay);
        if p.full.epoch.horizon & !replay == 0 {
            let mut offer = |kind| ops.push(Op::new(kind, parents).with(bit(m)).v2());
            let len = h.visible_ids(replay).len();
            for pos in 0..=len {
                offer(Ins(pos, "c"));
                if pos < len {
                    offer(Del(pos, 1));
                }
            }
            offer(Undo(1, 1));
            offer(Undo(2, 2));
            for i in ids(replay).filter(|i| h.rows[i].op.kind.control()) {
                offer(Revert(bit(i)));
            }
        }
        if parents == 0 {
            break;
        }
        parents = (parents - 1) & domain;
    }
    assert_eq!(parents, 0);
    assert!(ops.len() <= 128);
    ops
}

pub fn small() -> (Counts, usize) {
    let mut versions = 0;
    let mut count = Counts::default();
    for (kind, parent) in [
        (Ins(0, "x"), 0),
        (Ins(0, "x"), 1),
        (Ins(1, "x"), 1),
        (Ins(2, "x"), 1),
        (Del(0, 1), 1),
        (Del(1, 1), 1),
        (Undo(1, 1), 1),
    ] {
        let mut t = Pair::default();
        t.push(Op::new(Ins(0, "ab"), 0));
        t.push(Op::new(kind, parent).by(2, 2));
        for c in 1..=3 {
            let mut base = t.clone();
            // Independent expected boundaries for this alphabet.
            let ok = c == 3 || (c == 1 && parent == 1 && !kind.control());
            assert_eq!(Decision::issue(&base.full, 2, c).is_some(), ok);
            if !ok {
                continue;
            }
            base.cut(c);
            count.visit();
            for a in extensions(&base) {
                let mut child = base.clone();
                count.edge();
                if child.offer(a) != Reply::New(State::Applied) {
                    continue;
                }
                count.visit();
                for b in extensions(&child) {
                    let mut next = child.clone();
                    count.edge();
                    let result = next.offer(b);
                    count.visit();
                    let mut reverse = base.clone();
                    reverse.trace.log.extend([a, b]);
                    reverse.deliver(4);
                    reverse.deliver(3);
                    count.edge();
                    count.edge();
                    assert_eq!(next.trace.replica.states, reverse.trace.replica.states);
                    assert_eq!(next.trace.replica.hot, reverse.trace.replica.hot);
                    versions += judge::retained_versions(&next.trace.log, next.trace.h(), c);
                    assert!(versions <= 200_000);
                    if result == Reply::New(State::Applied) {
                        next.cut(text(&next));
                        count.leaves += 1;
                    }
                }
            }
        }
    }
    (count, versions)
}

pub fn deliveries(n: usize) -> Counts {
    assert!((2..=3).contains(&n));
    let mut p = Pair::default();
    for i in 1..=n {
        p.push(Op::new(Grant(i as u8, true), 0));
    }
    p.push(Op::new(Ins(0, "ab"), 0).under(0).with(1));
    p.cut(bit(n));
    p.push(
        Op::new(Del(1, 1), bit(n))
            .by(2, 2)
            .under(1)
            .with(bit(n + 1))
            .v2(),
    );
    p.cut(text(&p));
    let k = p.trace.log.len();
    let (parent, m) = (bit(k - 2), bit(k - 1));
    p.trace.log.extend([
        Op::new(Ins(1, "x"), parent).with(m).v2(),
        Op::new(Del(0, 1), bit(k)).v2(),
        Op::new(Undo(2, 2), parent).v2(),
        Op::new(Del(1, 1), parent).with(m).v2(),
        Op::new(Ins(0, "z"), bit(k + 3)).v2(),
        Op::new(Ins(0, "a"), parent).with(m).v2(), // never delivered
        Op::new(Del(0, 1), bit(k + 5)).v2(),
    ]);
    let mut c = Counts::default();
    permute(&mut c, &p, k, 0b1011111);
    c
}

fn permute(c: &mut Counts, p: &Pair, k: Id, left: Set) {
    use State::*;
    c.visit();
    if left == 0 {
        assert_eq!(p.full.states[&(k + 1)], Applied);
        assert_eq!(p.full.states[&(k + 4)], Rejected(Error::Dependency));
        assert_eq!(p.trace.h().view(p.trace.main()).string(), "x");
        c.leaves += 1;
    }
    for i in ids(left) {
        let want = match i {
            0 => Applied,
            1 if left & 1 == 0 => Applied,
            2 => Pending,
            3 => Rejected(Error::Range),
            4 if left & 8 == 0 => Rejected(Error::Dependency),
            _ => Parked,
        };
        c.edge();
        let mut next = p.clone();
        assert_eq!(next.deliver(k + i), Reply::New(want));
        assert_eq!(next.deliver(k + i), Reply::Duplicate(want));
        permute(c, &next, k, left ^ bit(i));
    }
}

/// Three writers. Generate from both copies, then deliver the same batch
/// in a second order before certifying the next inventory.
pub fn seeded(seeds: usize) -> Counts {
    assert!((1..=128).contains(&seeds));
    let mut c = Counts::default();
    for seed in 1..=seeds {
        let trace = super::start(Rule::Manual, 3);
        let mut p = Pair {
            full: trace.replica.clone(),
            trace,
        };
        let mut rng = Rng(seed as u64);
        for _ in 0..4 {
            let new = text(&p);
            if new != p.full.epoch.horizon {
                p.cut(new);
            }
            let mut shuffled = p.clone();
            let offset = p.trace.log.len();
            for step in 0..20 {
                let mut alternate = Rng(rng.0);
                let a = super::action(&p.full, &mut rng);
                let b = super::action(&p.trace.replica, &mut alternate);
                assert_eq!(a, b, "seed {seed} slot {}", offset + step);
                let mut op = if step % 2 == 0 { a.0 } else { b.0 };
                if rng.draw(5) == 0 {
                    let m = p.full.epoch.last.unwrap();
                    // A fork rooted exactly at the new start, independent
                    // of every action in this batch.
                    op = Op::new(Ins(0, "f"), p.full.epoch.horizon)
                        .by(2, 2)
                        .with(bit(m))
                        .v2();
                }
                p.offer(op);
                c.visit();
                c.edge();
            }
            assert!(p.trace.log.len() <= 90);
            shuffled.trace.log.clone_from(&p.trace.log);
            let mut order: Vec<_> = (offset..offset + 20).collect();
            for k in (1..20).rev() {
                order.swap(k, rng.draw(k + 1));
            }
            for id in order {
                shuffled.deliver(id);
                c.visit();
                c.edge();
            }
            assert_eq!(p.full.states, shuffled.full.states, "seed {seed}");
            assert_eq!(p.full.read(), shuffled.full.read(), "seed {seed}");
        }
        c.leaves += 1;
    }
    c
}
