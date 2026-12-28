//! Finite products. No queue grows with the number of schedules.
use crate::{Kind::*, delivery::*, epoch::*, scenario::Trace, *};

pub mod manual;
pub mod promise;
pub mod revoked;

#[derive(Default, Debug)]
pub struct Counts {
    pub prefixes: usize,
    pub deliveries: usize,
    pub leaves: usize,
}
impl Counts {
    fn visit(&mut self) {
        self.prefixes += 1;
        assert!(self.prefixes <= 2_000_000)
    }
    fn edge(&mut self) {
        self.deliveries += 1;
        assert!(self.deliveries <= 20_000_000)
    }
}
fn start(rule: Rule, w: usize) -> Trace {
    assert!((2..=3).contains(&w));
    let mut t = Trace::new(rule);
    for i in 1..=w {
        t.push(Op::new(Grant(i as u8, true), 0));
    }
    t.push(Op::new(Ins(0, "ab"), 0).with(1).under(0));
    t.push(Op::new(Del(1, 1), bit(w)).by(2, 2).with(2).under(1));
    t.push(Op::new(Move(None, ROOT, "old"), 0).with(1).under(0));
    t
}

// Deliver *all* evidence for two seals in arbitrary order, including
// children of absent manifests. Check each join before pruning the suffix.
pub fn seals(rule: Rule, w: usize) -> Counts {
    assert!(matches!(rule, Rule::Dual | Rule::Ledger));
    let mut t = start(rule, w);
    let base = t.log.len();
    let initial = t.replica.clone();
    t.seal();
    t.seal();
    let n = t.log.len() - base;
    assert!(n <= 12);
    let mut states = vec![None; 1 << n];
    states[0] = Some(initial);
    let mut count = Counts::default();
    for mask in 0..1usize << n {
        count.visit();
        let r: Replica = states[mask].take().unwrap();
        let mut source = t.clone();
        source.replica = r.clone();
        source.compare();
        if mask + 1 == 1 << n {
            assert_eq!(r.epoch, t.replica.epoch);
            assert_eq!(r.valid(), t.main());
            count.leaves += 1
        }
        for j in 0..n {
            if mask & (1 << j) != 0 {
                continue;
            }
            count.edge();
            let mut next = r.clone();
            let i = base + j;
            let o = t.log[i];
            let expected = if o.deps() & !r.valid() == 0 {
                State::Applied
            } else {
                State::Parked
            };
            assert_eq!(next.receive(i, o.into()), Reply::New(expected));
            if next.epoch != r.epoch {
                next.archive = next.inventory();
                // Side status is never garbage. Its transfer is a separate gate.
                assert!(next.compact(0));
            }
            let slot = &mut states[mask | (1 << j)];
            if let Some(canon) = slot {
                assert_eq!(canon.epoch, next.epoch);
                assert_eq!(canon.states, next.states);
                assert_eq!(canon.hot, next.hot);
                assert_eq!(canon.local, next.local);
                // Previously transferred side inventories may differ.
                // Normalize to a full receipt before any later eviction.
                assert_eq!(canon.inventory().frames, next.inventory().frames);
            } else {
                *slot = Some(next)
            }
        }
    }
    count
}

fn checkpoint(t: &mut Trace, full: &mut Replica) {
    if t.replica.rule == Rule::Main {
        // Main has neither a cut nor a transfer of originals.
        assert!(!t.replica.compact(0));
    } else if t.replica.rule == Rule::Unsealed {
        let r = &mut t.replica;
        r.archive = r.inventory();
        let s = select(r.valid(), |i| r.local.contains_key(&i));
        if s != 0 {
            assert!(r.evict_c0(s));
            assert!(r.restore())
        }
    } else {
        let len = t.log.len();
        t.replica.online = true;
        t.seal();
        for (i, o) in t.log.iter().enumerate().skip(len) {
            assert_eq!(full.receive(i, (*o).into()), Reply::New(State::Applied));
        }
        t.reclaim();
    }
    assert_eq!(t.replica.read(), full.read());
    t.compare();
}

// Six distinct messages. One current edit, a dependent delete, an
// old undo, an invalid delete and its child, and one absent parent.
pub fn deliveries(rule: Rule, w: usize) -> Counts {
    let mut t = start(rule, w);
    let mut full = t.replica.clone();
    for _ in 0..3 {
        checkpoint(&mut t, &mut full)
    }
    let n = t.log.len();
    let extension = |o: Op| match t.replica.epoch.last {
        Some(m) => o.v2().with(bit(m)),
        None => o,
    };
    let old = if matches!(rule, Rule::Unsealed | Rule::Main) {
        State::Applied
    } else {
        State::Late
    };
    let events = [
        extension(Op::new(Ins(1, "c"), bit(w + 1))),
        extension(Op::new(Del(1, 1), bit(n))),
        Op::new(Undo(2, 2), bit(w + 1)).by(2, 3),
        Op::new(Del(2, 1), bit(w)),
        Op::new(Ins(0, "!"), bit(n + 3)),
        Op::new(Ins(0, "?"), bit(n + 5)),
    ];
    // Reserve an ID for the never-delivered parent.
    t.log.extend_from_slice(&events[..5]);
    t.log.push(Op::new(Ins(0, "?"), 0));
    t.log.push(events[5]);
    let mut count = Counts::default();
    walk(&mut count, &mut t, &mut full, 0b1011111, n, old);
    count
}
fn walk(c: &mut Counts, t: &mut Trace, full: &mut Replica, remaining: Set, n: Id, old: State) {
    use State::*;
    c.visit();
    t.compare();
    assert_eq!(t.replica.read(), full.read());
    if remaining == 0 {
        assert_eq!(t.replica.states[&(n + 1)], Applied);
        assert_eq!(t.replica.states[&(n + 4)], Rejected(Error::Dependency));
        assert_eq!(t.replica.states[&(n + 6)], Parked);
        c.leaves += 1;
    }
    for j in ids(remaining) {
        c.edge();
        let i = n + j;
        let expected = match j {
            0 => Applied,
            1 if remaining & 1 == 0 => Applied,
            2 => old,
            3 => Rejected(Error::Range),
            4 if remaining & 8 == 0 => Rejected(Error::Dependency),
            _ => Parked,
        };
        let mut a = t.clone();
        let mut b = full.clone();
        let f = t.log[i].into();
        for r in [&mut a.replica, &mut b] {
            assert_eq!(r.receive(i, f), Reply::New(expected));
            assert_eq!(r.receive(i, f), Reply::Duplicate(expected));
        }
        walk(c, &mut a, &mut b, remaining ^ bit(j), n, old);
    }
}

// Deterministic across Rust releases. The seed and the step identify a
// complete input, including which side constructs the next action.
struct Rng(u64);
impl Rng {
    fn draw(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 32) as usize) % n
    }
}
fn action(r: &Replica, random: &mut Rng) -> (Op, Option<Char>) {
    let h = r.hot.as_ref().unwrap();
    let s = r.with(|s| s == State::Applied);
    let text = h.in_dag(s, Dag::Text);
    let tree = h.in_dag(s, Dag::Tree);
    let base = |v| ids(v).fold(v, |a, i| a & !h.rows[&i].replay);
    let v = h.visible_ids(text);
    let author = 1 + random.draw(3) as u8;
    let key = 1 + random.draw(4) as u8;
    let choose = random.draw(12);
    let controls: Vec<_> = ids(select(text, |i| h.rows[&i].op.kind.control())).collect();
    let mut hit = None;
    let mut o = match choose {
        0..=2 if !v.is_empty() => {
            let p = random.draw(v.len());
            hit = Some(v[p]);
            Op::new(Del(p, 1), base(text))
        }
        3 => Op::new(Undo(1 + random.draw(3) as u8, key), base(text)),
        4 if !controls.is_empty() => Op::new(
            Revert(bit(controls[random.draw(controls.len())])),
            base(text),
        ),
        5 => Op::new(Move(None, ROOT, "n"), base(tree)),
        6 => Op::new(Move(Some(5), ROOT, "m"), base(tree)),
        7 => Op::new(Undo(author, key), base(tree)).tree(),
        8 => Op::new(Anchor(h.heads(s), None), h.heads(s)),
        9 if r.epoch.last.is_some() => return (Op::new(Ins(0, "z"), 0).by(author, key), None),
        _ => Op::new(
            Ins(random.draw(v.len() + 1), ["a", "β", "cd"][random.draw(3)]),
            base(text),
        ),
    }
    .by(author, key);
    if let Some(m) = r.epoch.last {
        o = o.v2();
        if o.dag != Dag::Repo {
            o = o.with(bit(m))
        }
    }
    (o, hit)
}
pub fn seeded(rule: Rule, seeds: usize, steps: usize) -> Counts {
    assert!((1..=256).contains(&seeds) && (1..=80).contains(&steps));
    let mut count = Counts::default();
    for seed in 1..=seeds {
        let mut t = start(rule, 3);
        let mut full = t.replica.clone();
        let mut rng = Rng(seed as u64);
        for k in 0..steps {
            if k % 20 == 0 {
                checkpoint(&mut t, &mut full)
            }
            let mut other = Rng(rng.0);
            let a = action(&full, &mut rng);
            let b = action(&t.replica, &mut other);
            assert_eq!(a, b, "seed {seed}, step {k}");
            let op = if k % 2 == 0 { a.0 } else { b.0 };
            count.edge();
            let expected = full.receive(t.log.len(), op.into());
            assert_eq!(t.offer(op), expected, "seed {seed}, step {k}");
            assert_eq!(full.read(), t.replica.read());
            count.visit();
            t.compare();
        }
        count.leaves += 1;
    }
    count
}
