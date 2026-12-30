//! Frozen forks, data closure and reviewed imports.

use super::*;
use std::collections::BTreeSet;

#[test]
fn fork_does_not_reselect_a_late_key_and_receipts_keep_old_crossings() {
    let mut s = Study::new();
    let empty = s.tip();
    let agent = key(AGENT, 0);
    let human = key(P, 0);
    let x = one(&mut s, empty, agent, insert(0, "x"));
    let start = one(&mut s, x, human, insert(1, "h"));
    let late = one(&mut s, start, agent, insert(2, "L"));
    let branch = Pin {
        known: late.known,
        ..start.fork(B)
    };
    assert_eq!(string(&s, branch), "xh");
    assert_eq!(
        s.h.string(&s.h.visible(s.h.view(branch.known, B), DOC)),
        "xhL"
    );
    let fork = s
        .write(branch, key(P, 1), ANY, s.undo(branch, &[agent, human]))
        .unwrap();
    assert_eq!(string(&s, fork), "");
    assert_eq!(
        s.h.covers(only(s.slots(fork.data - branch.data, agent))),
        x.data
    );
    let main = s
        .write(late, key(P, 2), ANY, s.undo(late, &[human]))
        .unwrap();
    assert_eq!(string(&s, main), "xL");
    let frozen = s.tip();
    assert_eq!(
        s.join(main, fork, key(P, 3), ADOPT.and(OWN)),
        Err(Refusal::Rights)
    );
    assert_eq!(s.tip(), frozen);
    let joined = s.join(main, fork, key(P, 3), ADOPT.and(ANY)).unwrap();
    assert_eq!(string(&s, joined), "L");
    let release = s
        .write(joined, key(P, 4), OWN, s.cancel(main.data - late.data))
        .unwrap();
    assert_eq!(string(&s, release), "L", "fork still hides h");
    let cancel = s.cancel(fork.data - branch.data);
    let back = s.write(fork, key(P, 5), ANY, cancel).unwrap();
    assert_eq!(string(&s, back), "xh");
    assert_eq!(string(&s, release), "L", "no implicit import");
    let full = s.join(release, back, key(P, 6), ADOPT.and(ANY)).unwrap();
    assert_eq!(string(&s, full), "xhL");
    let more = one(&mut s, back, key(P, 7), insert(2, "F"));
    // Only a plain insert is new. Previously imported and now inactive
    // crossings still enter the receipt check.
    assert_eq!(s.join(full, more, key(P, 8), ADOPT), Err(Refusal::Rights));
    let reviewed = s.join(full, more, key(P, 8), ADOPT.and(ANY)).unwrap();
    assert_eq!(s.h.visible(reviewed.data, DOC).len(), 4);
    assert_eq!(string(&s, start), "xh");
    for path in [
        vec![start, late, main, joined, release, full, reviewed],
        vec![start, branch, fork, back, more],
    ] {
        let mut warm = Replica::default();
        for pin in path {
            assert!(warm.publish(&s, pin.data, true));
            Replica::verify(&s, pin.data);
        }
    }
}

#[test]
fn same_source_evidence_cannot_expand_the_reviewed_fork() {
    let mut s = Study::new();
    let main = s.tip();
    let a = one(&mut s, main.fork(B), key(P, 1), insert(0, "a"));
    let side = one(&mut s, a, key(P, 2), insert(1, "b"));
    let base = Pin {
        known: side.known,
        ..a
    };
    let fork = one(&mut s, base, key(P, 3), insert(1, "c"));
    assert_eq!(string(&s, fork), "ac");
    let frontier = s.h.heads(fork.data);
    assert_eq!(s.h.closure(frontier) - fork.data, side.data - a.data);
    let exact = s.join(main, fork, key(P, 4), ADOPT).unwrap();
    assert_eq!(exact.data, fork.data);
    assert_eq!(string(&s, exact), "ac");
    Replica::verify(&s, exact.data);
    // With both siblings deliberately included the same frontier is safe.
    let all = Pin {
        data: fork.data | side.data,
        ..fork
    };
    assert_eq!(s.h.heads(all.data), frontier);
    assert_ne!(s.data_heads(fork), s.data_heads(all));
    let accepted = s.join(exact, all, key(P, 5), ADOPT).unwrap();
    assert_eq!(string(&s, accepted), "abc");
    Replica::verify(&s, accepted.data);
}

#[test]
fn receipt_cannot_split_a_cross_document_control() {
    let mut s = Study::new();
    let main = s.tip();
    let k = key(P, 0);
    let tree = Kind::Move {
        child: None,
        parent: adoption_model::op::Node::Root,
        name: "n".into(),
    };
    let base = s.write(main, k, ALL, vec![(Dag::Tree, tree)]).unwrap();
    let base = one(&mut s, base, k, insert(0, "n"));
    let fork = base.fork(B);
    let group = s.write(fork, key(P, 1), OWN, s.undo(fork, &[k])).unwrap();
    let both = group.data - base.data;
    assert_eq!(both.len(), 2);
    assert_eq!(s.data_heads(group).len(), 1);
    assert_eq!(s.expand(B, s.data_heads(group)), both);
    for slot in both.iter() {
        let half = Pin {
            data: base.data.with(slot),
            ..group
        };
        assert_eq!(s.join(base, half, key(P, 2), ALL), Err(Refusal::BrokenCut));
    }
    let result = s.join(base, group, key(P, 3), ADOPT.and(OWN)).unwrap();
    assert!(s.h.tree(result.data).is_empty());
    assert_eq!(string(&s, result), "");
    Replica::verify(&s, result.data);
}

#[test]
fn data_heads_identify_every_small_cut_even_when_evidence_is_totally_ordered() {
    // Each new edit can depend on any closed old data set. Giving it
    // evidence of *all* earlier edits makes the two orders very different.
    fn extend(s: &Study, totals: &mut [usize; 3]) {
        totals[0] += 1;
        let mut distinct = BTreeSet::new();
        for bits in 0..1u32 << s.h.len() {
            let known = s.h.all();
            let data = known.filter(|i| bits & (1 << i) != 0);
            if !s.closed_data(data) {
                continue;
            }
            let pin = Pin {
                line: B,
                data,
                known,
            };
            let heads = s.data_heads(pin);
            assert!(distinct.insert(heads));
            assert_eq!(s.expand(B, heads), data);
            totals[1] += 1;
            if !data.is_empty() {
                let mut t = s.clone();
                let dest = t.main(Set::EMPTY);
                let reviewed = t.join(dest, pin, key(P, 8), ADOPT).unwrap();
                assert_eq!(reviewed.data, data);
                totals[2] += usize::from(s.h.closure(s.h.heads(data)) != data);
            }
            if s.h.len() < 5 {
                let mut t = s.clone();
                one(&mut t, pin, key(AGENT, s.h.len() as u32), insert(0, "a"));
                extend(&t, totals);
            }
        }
    }
    let mut totals = [0; 3];
    extend(&Study::new(), &mut totals);
    println!("graphs, closed cuts, evidence over-selection: {totals:?}");
    assert_eq!(totals, [408, 5231, 2852]);
}
