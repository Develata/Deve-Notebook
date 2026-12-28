//! Compile a quiet round into real signed closures, then interleave
//! durable writes. One remote request and one delayed revoked fork.
use super::*;
pub use crate::manual::rounds::{Counts, Route};
use std::collections::HashSet;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Disk {
    // 0 outbox, 1 host committed, 2 retried after lost ACK, 3 settled.
    request: u8,
    // 0 open, 1 promised, 2 relayed, 3 at asker, 4 staged, 5 verified,
    // 6 atomic switch, 7 and 8 deletion slices.
    step: [u8; 3],
    arrived: u8,
}

struct Round {
    n: usize,
    route: Route,
    early: u8,
    initial: Set,
    remote: Set,
    fork: Set,
    votes: [Set; 3],
    decision: Set,
    start: Set,
}

impl Round {
    fn build(b: &mut Book, n: usize, route: Route, early: u8, prev: Set) -> Self {
        let parents = b.heads(b.text(prev));
        let x = bit(b
            .add(Op::new(Ins(0, "xλ"), parents).v2().under(0).with(1))
            .unwrap());
        let y = bit(b.add(Op::new(Ins(2, "yβ"), x).v2().under(0)).unwrap());
        let goal = b.text(prev) | x | y;
        let ask = b.ask(0, prev | x | y, goal).unwrap();
        let initial = prev | x | y | bit(ask);
        // Both edits can predate revocation. The delayed copy comes
        // through an authorized peer. No direct revoked session is used.
        let fork = bit(b
            .add(Op::new(Ins(0, "zz"), x).by(9, 1).under(n).with(bit(n)).v2())
            .unwrap());
        let remote = bit(b
            .add(Op::new(Ins(0, "qδ"), y).by(2, 1).under(1).with(2).v2())
            .unwrap());
        let mut votes = [0; 3];
        let mut w = initial;
        for (i, p) in votes.iter_mut().enumerate().take(n) {
            let mut v = initial;
            if early & (1 << i) != 0 {
                v |= fork;
            }
            if i == 1 {
                v |= remote;
            }
            *p = bit(b.sign(i, v, Record::Promise(ask)).unwrap());
            w |= v | *p;
        }
        let start = if early != 0 { goal ^ y } else { goal };
        let decision = bit(b.end(0, w, ask, start).unwrap());
        assert_eq!(b.hot.close(decision), w | decision);
        // Exercise a physical projection with no text originals under C.
        let tail: Vec<_> = ids(b.text(w) & !start).map(|i| (i, b.log[i])).collect();
        let restored = b.capture(start).replay(&tail).unwrap();
        assert_eq!(
            restored.view(restored.all).text,
            judge::observe(&b.log, w, w, 0).main.text
        );
        Self {
            n,
            route,
            early,
            initial,
            remote,
            fork,
            votes,
            decision,
            start,
        }
    }

    fn hub(&self) -> bool {
        self.n == 3 && self.route == Route::Star
    }

    fn successors(&self, s: Disk, mut push: impl FnMut(Disk)) {
        // The host asks and promises before taking the remote request.
        if s.step[0] > 0 {
            if s.request < 2 {
                push(Disk {
                    request: s.request + 1,
                    ..s
                });
            }
            if matches!(s.request, 1 | 2) {
                push(Disk { request: 3, ..s });
            }
        }
        for i in 0..self.n {
            let mask = 1 << i;
            let early = self.early & mask != 0;
            let step = s.step[i];
            if s.arrived & mask == 0 && (early || (i != 0 && step > 0) || step >= 6) {
                push(Disk {
                    arrived: s.arrived | mask,
                    ..s
                });
            }
            let mut t = s;
            t.step[i] = match step {
                0 if (!early || s.arrived & mask != 0) && (i != 1 || s.request == 3) => 1,
                1 if i == 0 => 3,
                1 if i == 1 && self.hub() && s.step[2] > 0 => 2,
                1 if !(i == 1 && self.hub()) && s.step[0] > 0 => 3,
                2 if s.step[0] > 0 => 3,
                3 if i == 0 && s.step[..self.n].iter().all(|&p| p == 3) => 4,
                3 if i != 0 && s.step[0] >= 6 && (!self.hub() || i != 1 || s.step[2] >= 4) => 4,
                4..=7 => step + 1,
                _ => continue,
            };
            push(t);
        }
    }

    fn boot(&self, b: &Book, s: Disk, i: usize, cache: &mut BTreeMap<(usize, Set), Set>) -> Set {
        let phase = s.step[i];
        let mut local = self.initial;
        if phase > 0 {
            local |= self.votes[i];
        }
        if s.arrived & (1 << i) != 0 {
            local |= self.fork;
        }
        if i == 1 || (i == 0 && s.request > 0) {
            local |= self.remote;
        }
        if i == 0 {
            for (j, &step) in s.step[..self.n].iter().enumerate() {
                if step >= 3 {
                    local |= self.votes[j];
                }
            }
            if phase >= 4 {
                assert_eq!(s.request, 3);
            }
        }
        if i == 1 && phase > 0 {
            assert_eq!(s.request, 3);
        }
        if i == 2 && self.hub() && s.step[1] >= 2 {
            local |= self.votes[1];
        }
        if phase >= 6 {
            local |= self.decision;
        }
        let v = b.hot.close(local);
        *cache.entry((i, v)).or_insert_with(|| {
            let d = b.display(v, (i + 1) as u8).unwrap();
            if v & self.decision != 0 {
                assert_eq!(b.floor(v), Ok(self.start));
                assert_eq!(d.waiting | d.missing, 0);
                assert_ne!(d.admitted & self.remote, 0);
                assert_eq!(d.late, if self.early == 0 { self.fork & v } else { 0 });
            }
            assert_eq!(b.hot.close(d.admitted), d.admitted);
            b.text(d.admitted)
        })
    }

    fn run(&self, b: &Book, counts: &mut Counts) {
        let mut seen = HashSet::from([Disk::default()]);
        let mut stack = vec![Disk::default()];
        let mut cache = BTreeMap::new();
        while let Some(s) = stack.pop() {
            counts.states += 1;
            counts.restarts += 1;
            let shown = |state, cache: &mut BTreeMap<_, _>| {
                let mut shown = [0; 3];
                for (i, t) in shown.iter_mut().enumerate().take(self.n) {
                    *t = self.boot(b, state, i, cache);
                }
                shown
            };
            let before = shown(s, &mut cache);
            let edges = counts.steps;
            self.successors(s, |t| {
                counts.steps += 1;
                assert!(counts.steps <= 20_000_000);
                let after = shown(t, &mut cache);
                for i in 0..self.n {
                    assert_eq!(before[i] & !after[i], 0);
                    match (s.step[i], t.step[i]) {
                        (p, q) if p == q => (),
                        (p, 6) => assert_eq!(p, 5),
                        (p, 7 | 8) => assert!(p >= 6),
                        _ => (),
                    }
                }
                if seen.insert(t) {
                    assert!(seen.len() <= 200_000 && counts.states <= 2_000_000);
                    stack.push(t);
                }
            });
            assert!(cache.len() <= 512);
            if counts.steps == edges {
                assert!(s.step[..self.n].iter().all(|&p| p == 8));
                assert_eq!(s.arrived, (1 << self.n) - 1);
                assert!(before[..self.n].iter().all(|&t| t == before[0]));
                counts.completed += 1;
            }
        }
    }
}

/// Each fully synchronized terminal state starts the next round. Factor
/// schedules at that barrier, keeping the actual first cut and suffix.
pub fn explore(n: usize, route: Route) -> Counts {
    assert!((2..=3).contains(&n));
    let mut counts = Counts::default();
    for first in 0..1 << n {
        let mut b = Book::ranked((0..128).map(|i| ((71 * i + 11) % 128) as u8).collect());
        for key in 1..=n {
            if key == 3 {
                b.server(key as u8);
            } else {
                b.grant(key as u8, key == 1, 0);
            }
        }
        let g = b.grant(9, false, 0);
        b.add(Op::new(Revoke(g), bit(g)).v2()).unwrap();
        let base = b.all();
        let one = Round::build(&mut b, n, route, first, base);
        one.run(&b, &mut counts);
        let prev = b.hot.close(one.decision);
        for next in 0..1 << n {
            let mut history = b.clone();
            Round::build(&mut history, n, route, next, prev).run(&history, &mut counts);
        }
    }
    assert_eq!(counts.completed, (1 << n) + (1 << (2 * n)));
    counts
}
