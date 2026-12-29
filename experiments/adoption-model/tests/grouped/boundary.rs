//! The receiver only holds the intact prefix on A, D, Tree and Repo.
//! All data on two unrelated documents B and C has been cut away.
//! The only proposal character in these fixtures is the parent's C.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fact {
    other: Set,
    seen: bool,
}

struct Receiver {
    kept: Study,
    old: Set,
    facts: BTreeMap<usize, Fact>,
    keys: BTreeMap<Dag, BTreeSet<Key>>,
}

impl Receiver {
    // In this fixture all kept rows precede the hidden region. Their
    // direct dependencies are retained. No query reaches the full judge.
    fn read(&self, heads: Set) -> Result<(Pin, bool), Set> {
        let live = self.kept.h.all();
        let mut required = heads - live;
        let mut sources = heads & live;
        let mut seen = false;
        for y in required.iter() {
            if self.old.has(y)
                && let Some(fact) = self.facts.get(&y)
            {
                assert!(fact.other.within(live | self.old));
                sources |= fact.other & live;
                seen |= fact.seen;
                required = required - Set::one(y);
            }
        }
        if !required.is_empty() {
            return Err(required);
        }
        Ok((self.kept.main(self.kept.h.closure(sources)), seen))
    }

    // Only on a version known to include all starts. Never silently
    // truncate a whole-key operation to the surviving documents.
    fn current_key(&self, k: Key) -> Result<grouped::Rows, BTreeSet<Dag>> {
        let missing: BTreeSet<_> = self
            .keys
            .iter()
            .filter(|(_, ks)| ks.contains(&k))
            .map(|(d, _)| *d)
            .collect();
        if missing.is_empty() {
            Ok(self.kept.undo(self.kept.tip(), &[k]))
        } else {
            Err(missing)
        }
    }

    // Preview on an isolated clone. ALL lets the judge compute the complete
    // after-state, then we test the proposed OWN grant and its actual effects.
    fn preview(
        &self,
        pin: Pin,
        seen: bool,
        rows: grouped::Rows,
        d: Dag,
    ) -> Result<(bool, String), Refusal> {
        let mut trial = self.kept.clone();
        let after = trial.write(pin, key(AGENT, 90), ALL, rows)?;
        let event = *trial.events.last().unwrap();
        for i in event.parts.iter() {
            assert!(OWN.covers(trial.h.needs(i)));
        }
        let mut need = trial.first_show(event);
        if seen {
            need.remove(&C);
        }
        if !need.is_empty() {
            return Err(Refusal::FirstShow);
        }
        trial.events.last_mut().unwrap().grant = OWN;
        assert_eq!(string(&trial, after), "字");
        Replica::verify(&trial, after.data);
        Ok((
            trial.pending(after.known).contains(&C),
            trial.h.string(&trial.h.visible(after.data, d)),
        ))
    }
}

// Only the supplier and the test oracle see events below the start.
fn fact(s: &Study, y: usize) -> Fact {
    let here = s.h.op(y).dag;
    let group = s.events.iter().find(|e| e.parts.has(y)).unwrap();
    let past = group.before;
    assert_eq!(s.h.past(y), past);
    let tracks: BTreeSet<_> = past.iter().map(|i| s.h.op(i).dag).collect();
    let other = tracks
        .into_iter()
        .filter(|&d| d != here)
        .fold(Set::EMPTY, |set, d| set | s.h.heads(s.h.in_dag(past, d)));
    let visible = |v| s.h.visible(s.h.view(v, MAIN), DOC).contains(&C);
    let seen = s
        .events
        .iter()
        .any(|e| e.parts.within(group.after()) && (visible(e.before) || visible(e.after())));
    Fact { other, seen }
}

fn create(s: &mut Study, base: Pin, n: u32) -> (Pin, Dag) {
    let node = s.h.len();
    s.documents = s.documents.with(node);
    let row = Kind::Move {
        child: None,
        parent: Node::Root,
        name: format!("d{n}"),
    };
    let written = s
        .write(base, key(P, n), ALL, vec![(Dag::Tree, row)])
        .unwrap();
    (written, Dag::Text(Some(node)))
}

const WIDTH: u32 = 4;

fn run(bits: u32) -> usize {
    let Fixture {
        mut s,
        other: b,
        u,
        v,
        sibling,
        blocker,
    } = setup();
    let (p, c) = create(&mut s, u, 51);
    let (p, d) = create(&mut s, p, 52);
    let shared = key(Q, 60);
    let one_key = key(AGENT, 70);
    let p = s
        .write(p, shared, Caps::TEXT, vec![(d, insert(0, "d"))])
        .unwrap();
    let p = s
        .write(p, one_key, Caps::TEXT, vec![(d, insert(1, "!"))])
        .unwrap();
    let base = s.main(p.known | sibling.known);
    // A different retained version with a positive witness. Using today's tip
    // instead of the requested cut must not affect the decisions below.
    let alt = s.main(p.known | v.known);
    assert_eq!(string(&s, alt), "字");
    s.write(alt, key(Q, 61), Caps::TEXT, vec![(d, insert(0, "?"))])
        .unwrap();
    // Snapshot before the hidden inputs even exist. They can never be
    // read via the receiver's stored judge or a previously derived index.
    let stored = s.clone();
    let live = s.h.all();
    let b0 = s
        .write(p, shared, Caps::TEXT, vec![(b, insert(0, "b"))])
        .unwrap();
    let c0 = s
        .write(b0, shared, Caps::TEXT, vec![(c, insert(0, "c"))])
        .unwrap();
    let pair = key(Q, 83);
    let b1 = s
        .write(c0, pair, Caps::TEXT, vec![(b, insert(1, "1"))])
        .unwrap();
    let c0 = s
        .write(b1, pair, Caps::TEXT, vec![(c, insert(1, "2"))])
        .unwrap();
    let mut late = vec![];
    for j in 0..WIDTH {
        let witnessed = bits & (1 << j) != 0;
        let at = if witnessed {
            s.main(c0.known | v.known)
        } else {
            c0
        };
        // Publish two controls as a unit. Only this boundary can see the
        // character on A. The following operation knows h, so A is empty.
        let rows = s.undo(at, &[pair]);
        assert_eq!(rows.len(), 2);
        let g = s.write(at, key(Q, 62 + j), OWN, rows).unwrap();
        assert_eq!(string(&s, g) == "字", witnessed);
        for part in (g.known - at.known).iter() {
            assert_eq!(fact(&s, part).seen, witnessed);
        }
        let joined = s.main(g.known | sibling.known);
        let k = s
            .write(
                joined,
                key(Q, 72 + j),
                Caps::TEXT,
                vec![(b, insert(0, "k"))],
            )
            .unwrap();
        assert_eq!(string(&s, k), "");
        let y = only(k.known - joined.known);
        assert_eq!(fact(&s, y).seen, witnessed);
        late.push(y);
    }
    // The tail makes each k an internal, hitherto unreferenced boundary.
    let all = s.main(
        late.iter()
            .fold(Set::EMPTY, |all, &i| all | s.h.past_plus(i)),
    );
    s.write(all, key(Q, 82), Caps::TEXT, vec![(b, insert(0, "t"))])
        .unwrap();
    let old = s.h.all() - live;
    assert!(s.whole(old));
    let mut keys = BTreeMap::new();
    let mut sent = Set::EMPTY;
    for doc in [b, c] {
        let cut = s.h.in_dag(s.h.all(), doc);
        assert!(cut.within(old) && cut.iter().all(|i| s.h.op(i).branch == MAIN));
        keys.insert(
            doc,
            cut.iter()
                .filter(|&i| s.h.op(i).is_primary())
                .map(|i| s.h.op(i).key())
                .collect(),
        );
        sent |= s.h.replay_heads(cut);
        for i in (s.h.all() - cut).iter() {
            sent |= cut & (s.h.op(i).parents | s.h.op(i).auth);
        }
    }
    assert!(late.iter().all(|&i| !sent.has(i)));
    let initial: BTreeMap<_, _> = sent.iter().map(|i| (i, fact(&s, i))).collect();
    let mut receiver = Receiver {
        kept: stored,
        old,
        facts: initial.clone(),
        keys,
    };
    // Taking only the retained primary would lose two documents. On the full
    // current cut, a matching deleted key requires fetching an earlier start.
    assert_eq!(receiver.kept.undo(receiver.kept.tip(), &[shared]).len(), 1);
    assert_eq!(s.undo(s.tip(), &[shared]).len(), 3);
    assert_eq!(receiver.current_key(shared), Err(BTreeSet::from([b, c])));
    assert_eq!(
        receiver.current_key(one_key).unwrap(),
        s.undo(s.tip(), &[one_key])
    );

    let mut accepted = 0;
    for mask in 0..1_u32 << WIDTH {
        let roots: Set = late
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, i)| *i)
            .collect();
        let selected = if mask == 0 {
            base
        } else {
            s.main(s.h.closure(roots))
        };
        let heads = s.h.heads(selected.known);
        let mut rows = s.cancel(blocker);
        rows.extend(s.undo(selected, &[one_key]));
        assert_eq!(rows.len(), 2);
        receiver.facts.clone_from(&initial);
        if mask != 0 {
            assert_eq!(heads, roots);
            assert_eq!(receiver.read(heads), Err(roots));
            for i in roots.iter().rev() {
                let row = fact(&s, i);
                receiver.facts.insert(i, row);
                assert_eq!(receiver.facts.insert(i, row), Some(row));
                let remaining = roots.filter(|x| !receiver.facts.contains_key(&x));
                if !remaining.is_empty() {
                    assert_eq!(receiver.read(heads), Err(remaining));
                }
            }
        }
        let (pin, seen) = receiver.read(heads).unwrap();
        assert_eq!(pin.known, selected.known & live);
        assert_eq!(pin.data, selected.data & live);
        assert_eq!(seen, bits & mask != 0);
        let mut planned = receiver.kept.cancel(blocker);
        planned.extend(receiver.kept.undo(pin, &[one_key]));
        assert_eq!(planned, rows);
        let got = receiver.preview(pin, seen, planned.clone(), d);
        let mut reference = s.clone();
        let result = reference.write(selected, key(AGENT, 90), OWN, rows);
        let want = result.map(|after| {
            assert_eq!(string(&reference, after), "字");
            let actual = reference.h.string(&reference.h.visible(after.data, d));
            assert_eq!(actual, "d");
            Replica::verify(&reference, after.data);
            (reference.pending(after.known).contains(&C), actual)
        });
        assert_eq!(got, want);
        if seen {
            assert_eq!(got, Ok((true, "d".to_owned())));
            assert_eq!(
                receiver.preview(pin, false, planned, d),
                Err(Refusal::FirstShow)
            );
            accepted += 1;
        } else {
            assert_eq!(got, Err(Refusal::FirstShow));
            assert_eq!(reference.tip(), s.tip());
        }
    }
    accepted
}

#[test]
fn only_boundary_records_reach_the_receiver() {
    let accepted: usize = (0..1 << WIDTH).map(run).sum();
    assert_eq!(accepted, 4_usize.pow(WIDTH) - 3_usize.pow(WIDTH));
    println!(
        "boundary approvals: {} decisions, {accepted} allowed, {} refused",
        4_usize.pow(WIDTH),
        3_usize.pow(WIDTH)
    );
}

/// Compare the complete *modelled* observation, not just the rendered strings.
/// First k is the start head. Then a later positive masks k's own witness.
#[test]
fn a_seen_bit_is_not_encoded_by_the_other_boundary_columns() {
    let observe = |witnessed, later| {
        let mut f = setup();
        let (j, pin) = f.branch(0, witnessed);
        let k = only(f.s.h.in_dag(pin.data, f.other) - j);
        let current = if later {
            let (_, extra) = f.branch(1, true);
            let both = f.s.main(pin.known | extra.known);
            f.s.write(
                both,
                key(Q, 87),
                Caps::TEXT,
                vec![(f.other, insert(0, "t"))],
            )
            .unwrap()
        } else {
            pin
        };
        let s = f.s;
        let old = s.h.in_dag(current.data, f.other);
        let heads = s.h.replay_heads(old);
        let end = only(heads);
        assert_eq!(end != k, later);
        let mut heights = vec![];
        for i in s.h.all().iter() {
            let o = s.h.op(i);
            let height = (o.parents | o.auth)
                .iter()
                .map(|p| heights[p] + 1_u32)
                .max()
                .unwrap_or(0);
            heights.push(height);
        }
        let mut retained = vec![];
        let mut keys = BTreeSet::new();
        for e in &s.events {
            let i = only(e.parts);
            let o = s.h.op(i);
            if old.has(i) {
                keys.insert(o.key());
            } else {
                assert!(!e.before.meets(old));
                retained.push((o.clone(), e.grant, e.before, e.data_before));
            }
        }
        let letters: Vec<_> =
            s.h.visible(current.data, f.other)
                .into_iter()
                .map(|c| {
                    (
                        c,
                        s.h.value(c),
                        s.h.author(c),
                        s.events.iter().find(|e| e.parts.has(c.op)).unwrap().grant,
                    )
                })
                .collect();
        let row = fact(&s, end);
        let columns = (
            old,
            heads,
            letters,
            keys,
            heights[end],
            s.h.lamport(end),
            s.h.is_rules_2(end),
            row.other,
            later.then_some(row.seen),
            retained,
        );
        if later {
            assert!(row.seen);
        }
        let mut trial = s.clone();
        let result = trial
            .write(pin, key(AGENT, 90), OWN, s.cancel(f.blocker))
            .map(|shown| {
                assert_eq!(string(&trial, shown), "字");
                trial.pending(shown.known)
            });
        (columns, fact(&s, k).seen, result)
    };
    for later in [false, true] {
        let (a, no, denied) = observe(false, later);
        let (b, yes, allowed) = observe(true, later);
        assert_eq!(a, b);
        assert!(!no && yes);
        assert_eq!(denied, Err(Refusal::FirstShow));
        assert_eq!(allowed, Ok(BTreeSet::from([C])));
    }
}
