//! Real v1 instances for two independent ways for a choice to affect several conditions.
use super::*;
use deve_model::{Frontier, IntentId, IntentKey, Op, Payload};

struct Past {
    seed: Op,
    tip: OpId,
    n: u64,
    frames: Vec<Vec<u8>>,
}

impl Past {
    fn push(&mut self, parent: OpId, payload: Payload) -> OpId {
        self.n += 1;
        let wire = original(&Op {
            intent: IntentId::from_u64(self.n),
            parents: [parent].into(),
            payload,
            ..self.seed.clone()
        });
        let name = id(&wire);
        self.frames.push(wire);
        name
    }

    fn old(&mut self, payload: Payload) -> OpId {
        self.tip = self.push(self.tip, payload);
        self.tip
    }

    fn revert(&mut self, mut targets: Vec<OpId>) -> OpId {
        targets.sort_unstable();
        self.old(Payload::Revert { targets })
    }

    fn clause(&mut self, signs: &[bool]) -> Vec<OpId> {
        let key = IntentKey {
            author: self.seed.author,
            intent: self.seed.intent,
        };
        let d = self.old(Payload::Undo { target: key });
        signs
            .iter()
            .map(|&positive| {
                let t = if positive { self.revert(vec![d]) } else { d };
                self.revert(vec![t])
            })
            .collect()
    }

    fn choice(&mut self, parent: OpId, target: OpId) -> OpId {
        self.push(
            parent,
            Payload::Revert {
                targets: vec![target],
            },
        )
    }

    // An old two-target item and one more negation. The optional item has one target.
    fn split(&mut self, a: OpId, b: OpId) -> OpId {
        let shared = self.revert(vec![a, b]);
        self.revert(vec![shared])
    }

    fn chain(&mut self, targets: [OpId; 3]) -> [OpId; 3] {
        let mut last = self.tip;
        targets.map(|t| {
            last = self.choice(last, t);
            last
        })
    }
}

pub(super) fn check() {
    for chained in [false, true] {
        let name = if chained { "chains" } else { "shared" };
        let mut e = open(name, true);
        let (d, i) = create(&mut e, 101);
        let mut b = Past {
            seed: read(&e, i),
            tip: i,
            n: 101,
            frames: vec![],
        };
        let z = b.clause(&[true])[0];
        let mut cases = Vec::new();
        if chained {
            // z AND (x1 OR !x2) AND (!a1 OR c2) AND (!a2 OR c1).
            let t = b.clause(&[true, false]);
            let f = b.clause(&[false, true]);
            let g = b.clause(&[false, true]);
            let first = b.chain([f[0], t[0], g[1]]);
            let second = b.chain([g[0], t[1], f[1]]);
            let z = b.choice(b.tip, z);
            for k in 0..=3 {
                for l in 0..=3 {
                    for enabled in [false, true] {
                        let heads = [first[..k].last(), second[..l].last(), enabled.then_some(&z)];
                        let ok = enabled && ((k == 3 && l == 3) || (k == 0 && l == 0));
                        cases.push((heads.into_iter().flatten().copied().collect(), ok));
                    }
                }
            }
        } else {
            // z AND (x OR !y) AND (!x OR y).
            let f = b.clause(&[true, false]);
            let g = b.clause(&[false, true]);
            let x = b.split(f[0], g[0]);
            let y = b.split(f[1], g[1]);
            let names = [z, x, y].map(|t| b.choice(b.tip, t));
            for mask in 0..8 {
                let heads = (0..3)
                    .filter(|j| mask & (1 << j) != 0)
                    .map(|j| names[j])
                    .collect();
                cases.push((heads, mask == 1 || mask == 7));
            }
        }
        receive(&mut e, &b.frames, b.frames.len(), false);
        let mut e = reopen(e, name);
        let mut successes = 0;
        for (heads, ok) in cases {
            let mut heads: Frontier = heads;
            if heads.is_root() {
                heads = [b.tip].into();
            }
            page(
                &mut e,
                d,
                At::Frontier(heads),
                if ok { "仍" } else { "" },
                i,
            );
            successes += usize::from(ok);
        }
        assert_eq!(successes, 2);
        e.close().unwrap();
    }
}
