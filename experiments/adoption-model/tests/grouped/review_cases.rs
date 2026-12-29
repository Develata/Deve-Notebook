//! Published decision windows, approvers and visibility.

use super::*;
use adoption_model::closing;
use adoption_model::op::CharId;
use std::collections::BTreeSet;

#[test]
fn first_show_depends_on_the_whole_selection_in_both_directions() {
    let mut cases = 0;
    let (mut missed, mut extra) = (0, 0);
    for n in 1..=7 {
        let (s, at, keys) = deleted(n);
        for bits in 1..1u32 << (n + 1) {
            let picked: Vec<_> = (0..=n)
                .filter(|j| bits & (1 << j) != 0)
                .map(|j| key(AGENT, j))
                .collect();
            let expected = picked == keys;
            let rows = s.undo(at, &picked);
            let mut t = s.clone();
            let result = t.write(at, key(AGENT, 10), OWN, rows.clone());
            if expected {
                assert_eq!(result, Err(Refusal::FirstShow));
                assert_eq!(t.tip(), at);
                assert_eq!(t.events.len(), s.events.len());
                t.write(at, key(AGENT, 10), OWN.and(ADOPT), rows).unwrap();
            } else {
                result.unwrap();
            }
            let e = *t.events.last().unwrap();
            let seen: BTreeSet<_> = expected
                .then_some(CharId { op: 0, k: 0 })
                .into_iter()
                .collect();
            assert_eq!(t.first_show(e), seen);
            assert_eq!(string(&t, t.tip()), if expected { "字" } else { "" });
            assert!(t.pending(e.after()).is_empty());
            Replica::verify(&t, t.tip().data);
            // Op-wise tests miss the joint release. Conversely at n=1
            // they would forbid hiding both the insert and its delete.
            let individually = e.parts.iter().any(|i| closing::uncovers(&t.h, i));
            assert_eq!(individually, n == 1 && bits & 2 != 0);
            missed += usize::from(expected && !individually);
            extra += usize::from(!expected && individually);
            cases += 1;
        }
    }
    assert_eq!((cases, missed, extra), (501, 6, 1));
}

#[test]
fn later_partial_redo_cannot_count_an_unpublished_prefix_as_already_seen() {
    let (mut s, at, mut keys) = deleted(1);
    keys.push(key(AGENT, 0));
    let batch = s.write(at, key(AGENT, 3), OWN, s.undo(at, &keys)).unwrap();
    let insert_slot = s.slots(batch.data - at.data, keys[1]);
    let rows = s.cancel(insert_slot);
    assert_eq!(
        s.write(batch, key(AGENT, 4), OWN, rows.clone()),
        Err(Refusal::FirstShow)
    );
    let restored = s.write(batch, key(AGENT, 4), OWN.and(ADOPT), rows).unwrap();
    assert_eq!(string(&s, restored), "字");
    let r = only(restored.data - batch.data);
    assert!(
        closing::uncovered(&s.h, r).is_empty(),
        "the flat history saw a fictitious prefix"
    );
    assert_eq!(s.first_show(*s.events.last().unwrap()).len(), 1);
    // D96.4 engine clearance is not itself D176 guard inheritance.
    assert_eq!(s.h.needs(r), OWN);
    assert!(!s.review().approving(restored.known).has(r));
    let hidden = s
        .write(restored, key(AGENT, 5), OWN, s.cancel(Set::one(r)))
        .unwrap();
    let show = s
        .write(
            hidden,
            key(AGENT, 6),
            OWN,
            s.cancel(hidden.data - restored.data),
        )
        .unwrap();
    assert_eq!(string(&s, show), "字");
    assert!(
        s.pending(show.known).is_empty(),
        "the actual clearance survives"
    );
}

#[test]
fn no_single_writer_can_see_a_concurrent_first_show() {
    let (mut s, base, keys) = deleted(1);
    let pin = s
        .write(base, key(AGENT, 3), OWN, s.undo(base, &[key(AGENT, 0)]))
        .unwrap();
    let a = s
        .write(pin, key(AGENT, 4), OWN, s.undo(pin, &keys))
        .unwrap();
    let b = s
        .write(pin, key(AGENT, 5), OWN, s.cancel(pin.data - base.data))
        .unwrap();
    assert_eq!(string(&s, a), "");
    assert_eq!(string(&s, b), "");
    let both = s.main(a.known | b.known);
    assert_eq!(string(&s, both), "字");
    let expected = BTreeSet::from([CharId { op: 0, k: 0 }]);
    assert_eq!(s.pending(both.known), expected);
    let other = one(&mut s, both, key(P, 1), insert(1, "!"));
    assert_eq!(
        s.pending(other.known),
        expected,
        "an unrelated grant cannot clear it"
    );
    let hide = s
        .write(other, key(P, 2), ANY, s.cancel(a.data - pin.data))
        .unwrap();
    let uncaught = s
        .write(hide, key(P, 10), ANY, s.cancel(hide.data - other.data))
        .unwrap();
    assert_eq!(
        s.pending(uncaught.known),
        expected,
        "seen before is not clearance"
    );
    assert!(s.first_show(*s.events.last().unwrap()).is_empty());
    let clear = s
        .write(
            hide,
            key(P, 3),
            ANY.and(ADOPT),
            s.cancel(hide.data - other.data),
        )
        .unwrap();
    assert_eq!(string(&s, clear), "字!");
    assert!(s.pending(clear.known).is_empty());
}

#[test]
fn two_refusals_need_one_real_review_point() {
    let mut s = Study::new();
    let main = s.tip();
    let x = one(&mut s, main.fork(B), key(AGENT, 0), insert(0, "x"));
    let p = Piece { op: 0, k: 0 };
    let decline = || Kind::Decline { pieces: vec![p] };
    let d = one(&mut s, x, key(Q, 1), decline());
    let dd = one(&mut s, d, key(Q, 2), decline());
    let base = s.join(main, dd, key(P, 1), ADOPT).unwrap();
    let targets = dd.data - x.data;
    let mut single = s.clone();
    let mut apart = s.clone();
    let reference = one(&mut single, base, key(P, 2), Kind::Revert { targets });
    let combined = s
        .write(base, key(P, 2), ANY.and(ADOPT), s.cancel(targets))
        .unwrap();
    assert_eq!(string(&s, combined), "x");
    assert!(
        s.review().disputed(p, combined.known),
        "neither singleton decision showed x"
    );
    assert!(!s.disputed(p, combined.known));
    assert!(!single.review().disputed(p, reference.known));
    // The exact same graph of slots is also consistent with two real
    // independent approvals. Then the dispute must be retained.
    let mut pins = vec![];
    for i in targets.iter() {
        pins.push(one(
            &mut apart,
            base,
            key(P, 2),
            Kind::Revert {
                targets: Set::one(i),
            },
        ));
    }
    let joined = apart.main(pins[0].known | pins[1].known);
    for i in s.h.all().iter() {
        assert_eq!(apart.h.op(i), s.h.op(i), "identical flattened controls");
    }
    assert_eq!(string(&apart, joined), "x");
    assert!(apart.disputed(p, joined.known));
}

#[test]
fn one_grant_for_the_batch_but_inherit_only_the_targeted_slot() {
    let mut s = Study::new();
    let first = s.tip();
    let proposal = one(&mut s, first.fork(B), key(AGENT, 0), insert(0, "x"));
    let correction = key(P, 1);
    let ordinary = key(P, 2);
    let proposal = one(&mut s, proposal, correction, delete(0, 1));
    let accepted = s.join(first, proposal, key(P, 0), ADOPT).unwrap();
    let base = one(&mut s, accepted, ordinary, insert(0, "y"));
    let mixed = s.undo(base, &[ordinary, correction]);
    let mut pass = 0;
    for grant in (0..32).map(Caps) {
        let mut t = s.clone();
        let out = t.write(base, key(P, 3), grant, mixed.clone());
        if !grant.covers(OWN.and(ADOPT)) {
            assert_eq!(out, Err(Refusal::Rights));
            assert_eq!(t.tip(), base);
            continue;
        }
        pass += 1;
        let after = out.unwrap();
        assert_eq!(string(&t, after), "x");
        assert_eq!(t.slots(after.data - base.data, ordinary).len(), 1);
        let plain = t
            .write(
                after,
                key(P, 4),
                OWN,
                t.cancel(t.slots(after.data - base.data, ordinary)),
            )
            .unwrap();
        // y was inserted before a hidden x, the full right origin.
        Replica::verify(&t, plain.data);
        assert_eq!(string(&t, plain), "yx");
        let mut slot = t.slots(after.data - base.data, correction);
        let mut pin = plain;
        for i in 0..6 {
            let rows = t.cancel(slot);
            assert_eq!(
                t.write(pin, key(P, 5 + i), ANY, rows.clone()),
                Err(Refusal::Rights)
            );
            let next = t.write(pin, key(P, 5 + i), OWN.and(ADOPT), rows).unwrap();
            slot = next.data - pin.data;
            pin = next;
            assert_eq!(t.h.needs(only(slot)), OWN.and(ADOPT));
        }
    }
    assert_eq!(pass, 12);
    for separate in [OWN, ADOPT] {
        assert_eq!(
            s.write(base, key(P, 3), separate, mixed.clone()),
            Err(Refusal::Rights)
        );
    }
}

#[test]
fn receipt_keeps_an_active_insert_even_while_a_delete_blocks_its_character() {
    let (mut s, base, keys) = deleted(1);
    let x = Piece { op: 0, k: 0 };
    let receipt = only(s.h.receipts(base.known));
    assert!(s.review().keeps(receipt, x));
    assert_eq!(string(&s, base), "");
    let after = s
        .write(base, key(AGENT, 2), OWN.and(ADOPT), s.undo(base, &keys))
        .unwrap();
    assert_eq!(string(&s, after), "字");
    assert!(!s.disputed(x, after.known));
    assert_eq!(s.review().approvers(x, after.known).who, [P]);
    assert!(s.pending(after.known).is_empty());
}

#[test]
fn first_show_is_per_character_not_per_later_deletion() {
    let mut s = Study::new();
    let main = s.tip();
    let a = one(&mut s, main.fork(B), key(AGENT, 1), insert(0, "x"));
    let visible = s.join(main, a, key(P, 1), ADOPT).unwrap();
    let d = key(AGENT, 2);
    let deleted = one(&mut s, a, d, delete(0, 1));
    let hidden = s.join(visible, deleted, key(P, 2), ADOPT).unwrap();
    let restored = s
        .write(hidden, key(AGENT, 3), OWN, s.undo(hidden, &[d]))
        .unwrap();
    assert_eq!(string(&s, visible), "x");
    assert_eq!(string(&s, hidden), "");
    assert_eq!(string(&s, restored), "x");
    assert!(s.pending(restored.known).is_empty());
    assert!(!s.disputed(Piece { op: 0, k: 0 }, restored.known));
    assert!(!s.disputed(Piece { op: 2, k: 0 }, restored.known));
    Replica::verify(&s, restored.data);
}
