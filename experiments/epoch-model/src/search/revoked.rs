//! The Main products share a judge, but not a history queue.
use super::*;
use crate::replay::Hot;

fn grants(n: usize) -> Trace {
    let mut t = Trace::new(Rule::Main);
    for i in 1..=n {
        t.push(Op::new(Grant(i as u8, true), 0));
    }
    t
}

fn write(g: Id, kind: Kind, base: Set) -> Op {
    let mut o = Op::new(kind, base).by(g as u8 + 1, 1).under(g);
    o.auth |= bit(g);
    o
}

// A1–A4, A6–A7 at each admitted set. Check the existential in the
// direction from x to witnesses, including the authorization-only case.
fn check(t: &mut Trace) {
    assert!(t.log.len() <= 128);
    t.compare();
    let s = t.replica.valid();
    let m = t.main();
    let late = s & !m;
    let mut witnesses = 0;
    for i in ids(s) {
        match t.log[i].kind {
            Grant(..) | Revoke(_) => {
                assert_eq!(judge::ancestors(&t.log, bit(i), false) & late, 0);
                witnesses |= bit(i);
            }
            _ => {
                let g = t.log[i].grant.unwrap();
                if !ids(s).any(|j| t.log[j].kind == Revoke(g)) {
                    assert_ne!(m & bit(i), 0);
                    witnesses |= bit(i);
                }
            }
        }
    }
    for x in ids(s & !witnesses) {
        let supported = ids(witnesses).any(|w| t.h().rows[&w].ledger & bit(x) != 0);
        assert_eq!(m & bit(x) != 0, supported);
    }
    assert_eq!(judge::ancestors(&t.log, m, false), m);
    for i in ids(m) {
        assert_eq!(t.log[i].deps() & late, 0);
    }
}

// A7: exercise an actual incremental delivery to the old selected DAG.
// A revocation can shrink it instead, in which case compare() checks a
// fresh rebuild. A parked cascade may cause both changes in one step.
fn transition(t: &Trace, before: Set, old_late: Set) {
    let after = t.main();
    if before & !after != 0 || old_late & after == 0 {
        return;
    }
    let mut replay = Hot::default();
    for i in ids(before).chain(ids(after & !before)) {
        replay.add(i, t.log[i]).unwrap();
        assert_eq!(replay.rows[&i], t.h().rows[&i]);
    }
    assert_eq!(
        replay.observe(after, 0),
        judge::observe(&t.log, after, after, 0)
    );
}

fn orders(source: &Trace, base: usize, c: &mut Counts) {
    let n = source.log.len() - base;
    assert!(n <= 6 && base <= 4);
    // One state per subset. All omitted suffixes start from an equal
    // replica, including parked inventory and the insertion order index.
    let mut states = vec![None; 1 << n];
    let mut t = grants(base);
    t.log.clone_from(&source.log);
    states[0] = Some(t.replica.clone());
    for mask in 0..1usize << n {
        c.visit();
        t.replica = states[mask].take().unwrap();
        check(&mut t);
        if mask + 1 == 1 << n {
            assert_eq!(t.replica.valid(), bit(t.log.len()) - 1);
            c.leaves += 1;
        }
        let old = t.main();
        let late = t.replica.valid() & !old;
        for j in 0..n {
            if mask & (1 << j) != 0 {
                continue;
            }
            c.edge();
            let i = base + j;
            let mut a = t.clone();
            let reply = a.replica.receive(i, t.log[i].into());
            assert!(matches!(
                reply,
                Reply::New(State::Applied | State::Parked | State::Late)
            ));
            transition(&a, old, late);
            let next = &mut states[mask | (1 << j)];
            if let Some(b) = next {
                assert_eq!(a.replica.states, b.states);
                assert_eq!(a.replica.hot, b.hot);
                assert_eq!(a.replica.local, b.local);
            } else {
                *next = Some(a.replica);
            }
        }
    }
}

// Fix the ID order X [Y] A B R [Q]. All subsets of earlier writes as
// direct parents, or auth dependencies for an empty anchor. Each R/Q
// can see one additional earlier event. No restriction on delivery order.
pub fn graphs(stolen: usize) -> Counts {
    assert!((1..=2).contains(&stolen));
    let n = stolen + 2;
    let mut c = Counts::default();
    for edges in 0..bit(n * (n - 1) / 2) {
        for anchor in [false, true] {
            let mut t = grants(n);
            let mut bits = edges;
            for g in 0..n {
                let deps = (bits & (bit(g) - 1)) << n;
                bits >>= g;
                let k = if anchor && g + 1 == n {
                    Anchor(0, None)
                } else {
                    Ins(0, "x")
                };
                t.push(write(g, k, deps));
            }
            let extra = |j| if j == 0 { 0 } else { bit(n + j - 1) };
            for r in 0..=n {
                let mut a = t.clone();
                a.push(Op::new(Revoke(0), bit(0) | extra(r)));
                if stolen == 1 {
                    orders(&a, n, &mut c);
                    continue;
                }
                for q in 0..=n + 1 {
                    let mut b = a.clone();
                    b.push(Op::new(Revoke(1), bit(1) | extra(q)));
                    orders(&b, n, &mut c);
                }
            }
        }
    }
    c
}

// A5. The continuing writers may have different local cuts. Include an
// old witness to x0 in the pre-T budget even when a peer lacks it. Try
// every closed local subset of the optional deliveries and every subset
// of the resulting eligible text as base.
fn subsets(s: Set) -> impl Iterator<Item = Set> {
    assert!(s.count_ones() <= 6);
    (0..bit(s.count_ones() as usize)).map(move |mask| {
        ids(s)
            .enumerate()
            .filter(|(j, _)| mask & bit(*j) != 0)
            .fold(0, |a, (_, i)| a | bit(i))
    })
}

fn choices(t: &Trace, known: Set, optional: Set, mut visit: impl FnMut(Set, Set)) {
    for extra in subsets(optional) {
        let local = known | extra;
        if judge::ancestors(&t.log, local, false) != local {
            continue;
        }
        let main = judge::eligible(&t.log, local, 0, Rule::Main);
        for parents in subsets(t.h().in_dag(main, Dag::Text)) {
            visit(local, parents);
        }
    }
}

pub fn knowledge(stolen: usize) -> (Counts, usize) {
    assert!((1..=2).contains(&stolen));
    let mut c = Counts::default();
    let mut escapes = 0;
    let mut informed = 0;
    let mut t = grants(stolen + 2);
    let grants = t.main();
    let x0 = t.push(write(0, Ins(0, "0"), 0));
    let old = t.push(write(stolen, Ins(0, "a"), bit(x0)));
    let r = t.push(Op::new(Revoke(0), bit(0)));
    let q = if stolen == 2 {
        bit(t.push(Op::new(Revoke(1), bit(1))))
    } else {
        0
    };
    let budget = t.main();
    let x = t.log.len();
    assert_eq!(t.offer(write(0, Ins(0, "x"), 0)), Reply::New(State::Late));
    if stolen == 2 {
        assert_eq!(
            t.offer(write(1, Ins(0, "y"), bit(x))),
            Reply::New(State::Late)
        );
    }
    let new = t.replica.valid() & !budget;
    let common = grants | bit(r);
    // A remembers its own pre-T write. B may or may not know it.
    choices(&t, common | bit(x0) | bit(old), new | q, |sa, pa| {
        c.edge();
        let mut a = t.clone();
        let i = a.push(write(stolen, Ins(0, "A"), pa));
        c.visit();
        check(&mut a);
        if q & !sa == 0 {
            assert_eq!(a.main() & new, 0);
        }
        choices(
            &a,
            common,
            new | q | bit(x0) | bit(old) | bit(i),
            |sb, pb| {
                c.edge();
                let mut b = a.clone();
                b.push(write(stolen + 1, Anchor(0, None), pb));
                c.visit();
                c.leaves += 1;
                check(&mut b);
                if q & !sa == 0 && q & !sb == 0 {
                    informed += 1;
                    assert_eq!(b.main() & new, 0);
                } else if b.main() & bit(x) != 0 {
                    escapes += 1;
                }
            },
        );
    });
    assert!(informed > 0);
    println!("Both writers hold all revocations in {informed} pairs");
    (c, escapes)
}

// Prefix: two revocations, with late imports allowed until step 40.
// Suffix: both continuing authors sign over Main alone. The compromised
// pair can still add old-base operations, including on each other's work.
fn next(t: &Trace, k: usize, rng: &mut Rng) -> Op {
    if k == 12 || k == 28 {
        let g = usize::from(k == 28);
        return Op::new(Revoke(g), bit(g));
    }
    let g = rng.draw(4);
    let s = t.replica.valid();
    if g < 2 && rng.draw(2) == 0 {
        let text = t.h().in_dag(s, Dag::Text);
        let i = ids(text).nth(rng.draw(text.count_ones() as usize)).unwrap();
        return write(g, Ins(0, "x"), bit(i));
    }
    let late = s & !t.main();
    if g >= 2 && k < 40 && late != 0 && rng.draw(3) == 0 {
        let i = ids(late).nth(rng.draw(late.count_ones() as usize)).unwrap();
        return write(g, Anchor(bit(i), None), bit(i));
    }
    let (mut op, _) = action(&t.replica, rng);
    op = op.by(g as u8 + 1, op.intent).under(g);
    op.auth |= bit(g);
    op
}

pub fn shuffled(seeds: usize) -> Counts {
    assert!((1..=256).contains(&seeds));
    let mut c = Counts::default();
    for seed in 1..=seeds {
        let mut rng = Rng(seed as u64);
        let mut t = grants(4);
        t.push(write(0, Ins(0, "ab"), 0));
        t.push(write(3, Move(None, ROOT, "n"), 0)); // slot 5 for action()
        let mut budget = 0;
        for k in 0..80 {
            let before = t.main();
            let s = t.replica.valid();
            if k == 40 {
                let good = select(s, |i| !matches!(t.log[i].grant, Some(0 | 1)));
                budget = judge::ancestors(&t.log, good, false);
                assert_eq!(budget, before);
            }
            let op = next(&t, k, &mut rng);
            if k >= 40 && !matches!(op.grant, Some(0 | 1)) {
                assert_eq!(op.deps() & !before, 0);
            }
            c.edge();
            t.offer(op);
            c.visit();
            check(&mut t);
            transition(&t, before, s & !before);
            if k >= 40 {
                let uses = select(t.main(), |i| matches!(t.log[i].grant, Some(0 | 1)));
                assert_eq!(uses & !budget, 0, "seed {seed}, step {k}");
            }
        }
        let mut a = Trace::new(Rule::Main);
        a.log.clone_from(&t.log);
        let mut order: Vec<_> = (0..a.log.len()).collect();
        for n in (1..=order.len()).rev() {
            let i = order.swap_remove(rng.draw(n));
            let before = a.main();
            let late = a.replica.valid() & !before;
            c.edge();
            a.replica.receive(i, a.log[i].into());
            c.visit();
            check(&mut a);
            transition(&a, before, late);
        }
        assert_eq!(a.replica.states, t.replica.states, "seed {seed}");
        assert_eq!(a.h(), t.h(), "seed {seed}");
        c.leaves += 1;
    }
    c
}
