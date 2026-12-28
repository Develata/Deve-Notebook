//! The remote has an unacknowledged x. The first prepare omits it.
//! Race reads, ACK, first votes, replacement, issue and installation.
//! No new inputs during the race. Every transition is a durable record.
use epoch_model::{Kind::*, epoch::Rule, scenario::Trace, writer::*, *};
use std::collections::HashSet;

#[derive(Clone, Default, Hash, Eq, PartialEq)]
struct Record {
    owner: Owner,
    writers: [Writer; 3],
}

fn explore(mut initial: Record, t: &mut Trace, n: usize) -> Record {
    let rule = t.replica.rule;
    let prev = t.replica.epoch.last;
    let text = t.h().in_dag(t.main(), Dag::Text);
    let edit = |g, s| {
        Op::new(Ins(0, s), text)
            .with(bit(g) | prev.map_or(0, bit))
            .by((g + 1) as u8, 1)
            .under(g)
            .v2()
    };
    t.push(edit(0, "p"));
    let small = t.main();
    let x = t.push(edit(n - 1, "x"));
    let wide = t.main();
    let remote = n - 1;
    assert!(initial.writers[remote].enqueue(t.h(), rule, x));
    let ack = Request {
        key: n as u8,
        id: x as u8,
        digest: 1,
        ops: bit(x),
    };
    // Precompute evidence on the full history. Nothing displays the seal
    // until issue and local installation. A round ID binds the entire cut.
    let m = t.seal();
    let evidence = t.log[m].deps();
    let old = 2 * m;
    let new = old + 1;
    let installed = judge::eligible(&t.log, t.main(), wide, rule);
    let narrow = judge::eligible(&t.log, wide, small, rule);
    assert_eq!(installed, t.main());
    assert_eq!(narrow, small);
    // Count each settled request, retirement, vote stage, issued seal
    // and displayed ID. No fair-cycle assumption is needed for this graph.
    let rank = |r: &Record| {
        let mut total = r.owner.retired.count_ones() + r.owner.issued.len() as u32;
        for w in &r.writers[..n] {
            total += w.shown.count_ones() + u32::from(w.outbox == 0);
            total += match w.round {
                Some(id) if id == old => 1,
                Some(id) if id == new => 2,
                None if r.owner.issued.contains_key(&prev) => 3,
                None => 0,
                _ => unreachable!(),
            };
        }
        total
    };
    let mut todo = vec![initial.clone()];
    let mut seen = HashSet::from([initial]);
    let mut finished = None;
    let mut edges = 0;
    let mut replaced = false;
    while let Some(s) = todo.pop() {
        let start = edges;
        let mut follow = |next: Record| {
            assert!(rank(&next) > rank(&s));
            for (before, after) in s.writers.iter().zip(&next.writers) {
                assert_eq!(before.shown & !after.shown, 0);
            }
            edges += 1;
            assert!(edges <= 100_000);
            if seen.insert(next.clone()) {
                assert!(seen.len() <= 4096);
                todo.push(next)
            }
        };
        let retired = s.owner.retired & bit(old) != 0;
        let issued = s.owner.issued.contains_key(&prev);
        let voters = &s.writers[..n];
        let mut next = s.clone();
        if voters[remote].outbox != 0 {
            assert!(next.writers[remote].settle(ack, ack, Ack::Committed, false));
            follow(next)
        } else if !retired {
            assert!(next.owner.retire(old));
            follow(next)
        } else if !issued && voters.iter().all(|w| w.round == Some(new)) {
            // Counting these signatures for the first candidate would
            // erase an already committed operation despite a full quorum.
            assert_ne!(voters[remote].committed & !narrow, 0);
            assert_eq!(next.owner.issue(prev, old), None);
            assert_eq!(next.owner.issue(prev, new), Some(new));
            follow(next)
        }
        assert_ne!(voters[remote].round, Some(old));
        for (i, w) in voters.iter().enumerate() {
            if issued {
                assert_eq!((w.shown | w.committed) & !installed, 0);
                assert_eq!(w.floor, wide);
            }
            let mut read = s.clone();
            let v = if issued && w.round.is_none() {
                installed
            } else {
                wide
            };
            let allowed = read.writers[i].display(t.h(), rule, w.round, v);
            assert_eq!(allowed, w.round != Some(old));
            if allowed && w.shown != v {
                follow(read)
            }
            let mut next = s.clone();
            if issued {
                if next.writers[i].install(new) {
                    follow(next)
                }
            } else {
                let (id, f, private) = if retired {
                    (new, wide, evidence)
                } else {
                    (old, small, 0)
                };
                if w.round != Some(id)
                    && w.can_vote(t.h(), private, f, rule)
                    && next.writers[i].prepare(&s.owner, id, f)
                {
                    replaced |= w.round == Some(old);
                    follow(next)
                }
            }
        }
        if start == edges {
            assert!(
                issued
                    && voters
                        .iter()
                        .all(|w| w.shown == installed && w.round.is_none())
            );
            assert!(finished.replace(s).is_none());
        }
    }
    assert!(replaced);
    println!(
        "{rule:?} {n} previous {prev:?} records {} steps {edges}",
        seen.len()
    );
    t.reclaim();
    finished.unwrap()
}

#[test]
fn lost_ack_and_replacement() {
    for rule in [Rule::Dual, Rule::Ledger] {
        for n in 2..=3 {
            let mut t = Trace::new(rule);
            for w in 1..=n {
                t.push(Op::new(Grant(w as u8, true), 0));
            }
            let one = explore(Record::default(), &mut t, n);
            explore(one, &mut t, n);
        }
    }
}
