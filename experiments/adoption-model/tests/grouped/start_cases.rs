//! How much information about past exposure is required at a local
//! history start? A branch in B may be the only witness about A.

use super::*;
use adoption_model::op::{CharId, Node};
use std::collections::BTreeSet;

const C: CharId = CharId { op: 0, k: 0 };

struct Fixture {
    s: Study,
    other: Dag,
    u: Pin,
    v: Pin,
    sibling: Pin,
    blocker: Set,
}

fn setup() -> Fixture {
    let (mut s, base, keys) = deleted(1);
    let node = s.h.len();
    s.documents = Set::one(node);
    let other = Dag::Text(Some(node));
    let create = Kind::Move {
        child: None,
        parent: Node::Root,
        name: "other".into(),
    };
    let initial = s
        .write(base, key(P, 20), ALL, vec![(Dag::Tree, create)])
        .unwrap();
    let original = key(AGENT, 0);
    let w = s
        .write(initial, key(AGENT, 3), OWN, s.undo(initial, &[original]))
        .unwrap();
    let u = s.write(w, key(AGENT, 4), OWN, s.undo(w, &keys)).unwrap();
    let v = s
        .write(w, key(AGENT, 5), OWN, s.cancel(w.data - initial.data))
        .unwrap();
    let h = s
        .write(v, key(AGENT, 6), OWN, s.undo(v, &[original]))
        .unwrap();
    let sibling = s.main(u.known | h.known);
    Fixture {
        s,
        other,
        u,
        v,
        sibling,
        blocker: h.data - v.data,
    }
}

impl Fixture {
    /// j sees u, optionally v as well. k joins the same u,v,h in
    /// either case. No previously built B branch is in this pair.
    fn branch(&mut self, i: u32, witnessed: bool) -> (Set, Pin) {
        let s = &mut self.s;
        let basis = if witnessed {
            s.main(self.u.known | self.v.known)
        } else {
            self.u
        };
        let j = s
            .write(
                basis,
                key(Q, 2 * i + 1),
                Caps::TEXT,
                vec![(self.other, insert(0, "j"))],
            )
            .unwrap();
        let k = s
            .write(
                s.main(j.known | self.sibling.known),
                key(Q, 2 * i + 2),
                Caps::TEXT,
                vec![(self.other, insert(1, "k"))],
            )
            .unwrap();
        (j.known - basis.known, k)
    }
}

/// An intermediate decision in another document may be the *only*
/// witness of previous visibility. Compare both histories, in which the
/// target document's own operations and final projection agree.
#[test]
fn an_interior_window_survives_a_start_in_another_document() {
    for witnessed in [false, true] {
        let c = C;
        let mut case = setup();
        let (j, k) = case.branch(0, witnessed);
        let Fixture {
            mut s,
            other,
            sibling,
            blocker,
            ..
        } = case;
        let cut = s.h.in_dag(k.data, other);
        assert_eq!(cut.len(), 2);
        assert_eq!(string(&s, k), "");
        assert_eq!(s.h.string(&s.h.visible(k.data, other)), "jk");
        let seen = |e: &grouped::Event| {
            [e.before, e.after()].into_iter().any(|past| {
                let main = s.h.view(past, MAIN);
                s.h.visible(main, DOC).contains(&c)
            })
        };
        let records: Vec<_> = s
            .events
            .iter()
            .filter(|e| seen(e))
            .map(|e| e.parts)
            .collect();
        assert_eq!(records, if witnessed { vec![j] } else { vec![] });
        let summary = s.events.iter().any(|e| e.parts.within(cut) && seen(e));
        let rows = s.cancel(blocker);
        // Even when j is stored locally it cannot clear a *concurrent*
        // decision's first-show requirement. Both bases have identical A.

        assert_eq!(s.h.in_dag(sibling.data, DOC), s.h.in_dag(k.data, DOC));
        assert!(!sibling.known.meets(cut));
        assert_eq!(
            s.clone().write(sibling, key(AGENT, 7), OWN, rows.clone()),
            Err(Refusal::FirstShow)
        );
        let mut trial = s.clone();
        let attempt = trial.write(k, key(AGENT, 7), OWN, rows.clone());
        if witnessed {
            let shown = attempt.unwrap();
            assert_eq!(string(&trial, shown), "字");
            assert_eq!(trial.pending(shown.known), BTreeSet::from([c]));
        } else {
            assert_eq!(attempt, Err(Refusal::FirstShow));
            assert_eq!(trial.tip(), k);
        }
        let allowed = s.write(k, key(AGENT, 7), OWN.and(ADOPT), rows).unwrap();
        let restore = *s.events.last().unwrap();
        assert_eq!(string(&s, allowed), "字");
        assert!(s.pending(allowed.known).is_empty());
        let expected = s.first_show(restore);
        // Isolate the role of those windows only. Keep the full evaluator
        // for all approved cuts. This is not physical deletion of the DAG.
        let mut without = s.clone();
        without.events.retain(|e| !e.parts.within(cut));
        let mut needs = without.first_show(restore);
        assert_eq!(needs, BTreeSet::from([c]));
        if summary {
            needs.remove(&c);
        }
        assert_eq!(needs, expected);
        Replica::verify(&s, allowed.data);
    }
}

/// The same A and B text and the same membership at each k can encode
/// all 2^m answer vectors. Also query unions of incomparable witnesses.
#[test]
fn one_character_can_need_independent_answers_at_each_boundary() {
    const WIDTH: u32 = 5;
    let mut observed = BTreeSet::new();
    let mut probes = 0;
    let mut reference = None;
    for bits in 0..1_u32 << WIDTH {
        let mut case = setup();
        let branches: Vec<_> = (0..WIDTH)
            .map(|i| case.branch(i, bits & (1 << i) != 0).1)
            .collect();
        let Fixture {
            s,
            other,
            sibling,
            blocker,
            ..
        } = case;
        let state = (branches.clone(), s.h.visible(s.tip().data, other));
        assert_eq!(reference.get_or_insert_with(|| state.clone()), &state);
        assert_eq!(string(&s, s.tip()), "");
        assert_eq!(s.h.in_dag(s.tip().data, other).len(), 2 * WIDTH as usize);
        let mut answers = 0_u32;
        for mask in 0..1_u32 << WIDTH {
            let mut known = sibling.known;
            for (i, k) in branches.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    known |= k.known;
                }
            }
            let at = s.main(known);
            let mut trial = s.clone();
            let attempt = trial.write(at, key(AGENT, 7), OWN, s.cancel(blocker));
            if bits & mask == 0 {
                assert_eq!(attempt, Err(Refusal::FirstShow));
            } else {
                let accepted = attempt.unwrap();
                assert_eq!(string(&trial, accepted), "字");
                assert_eq!(trial.pending(accepted.known), BTreeSet::from([C]));
                if mask.is_power_of_two() {
                    answers |= mask;
                }
            }
            probes += 1;
        }
        assert_eq!(answers, bits);
        assert!(observed.insert(answers));
    }
    assert_eq!(observed.len(), 1 << WIDTH);
    assert_eq!(probes, 1 << (2 * WIDTH));
    println!(
        "D96: width={WIDTH}, vectors={}, probes={probes}",
        observed.len()
    );
}

/// Two branches have identical empty projections, including identities.
/// A receiver cannot import the old provider's positive answer into the
/// replacement provider's different history window.
#[test]
fn changing_source_must_preserve_the_exact_review_past() {
    let mut case = setup();
    let (_, left) = case.branch(0, true);
    let (_, right) = case.branch(1, false);
    let Fixture {
        mut s,
        other,
        blocker,
        ..
    } = case;
    let mut tips = vec![];
    for (i, base) in [left, right].into_iter().enumerate() {
        let end = s
            .write(
                base,
                key(Q, 50 + i as u32),
                Caps::TEXT,
                vec![(other, delete(0, 2))],
            )
            .unwrap();
        assert!(s.h.visible(end.data, other).is_empty());
        assert!(s.h.visible(end.data, DOC).is_empty());
        tips.push(end);
    }
    let [yes, no] = tips[..] else { unreachable!() };
    assert_eq!(s.h.in_dag(yes.data, DOC), s.h.in_dag(no.data, DOC));
    assert_ne!(s.h.in_dag(yes.data, other), s.h.in_dag(no.data, other));
    let both = s.main(yes.known | no.known);
    let rows = s.cancel(blocker);
    for (at, can_restore) in [(yes, true), (no, false), (both, true)] {
        let mut trial = s.clone();
        let result = trial.write(at, key(AGENT, 7), OWN, rows.clone());
        if can_restore {
            let accepted = result.unwrap();
            assert_eq!(string(&trial, accepted), "字");
            assert_eq!(trial.pending(accepted.known), BTreeSet::from([C]));
        } else {
            assert_eq!(result, Err(Refusal::FirstShow));
        }
        let mut authorized = s.clone();
        let cleared = authorized
            .write(at, key(AGENT, 7), OWN.and(ADOPT), rows.clone())
            .unwrap();
        assert!(authorized.pending(cleared.known).is_empty());
        Replica::verify(&authorized, cleared.data);
    }
}

/// The restore sees left only. A later summary from another document
/// covers both branches. Subtracting a *negative* on right is informative,
/// subtracting a positive on right would erase a possible witness on left.
#[test]
fn a_joined_summary_and_an_independent_negative_can_resolve_a_frozen_past() {
    let mut outcomes = BTreeSet::new();
    for bits in 0..4 {
        let mut case = setup();
        let (_, left) = case.branch(0, bits & 1 != 0);
        let (_, right) = case.branch(1, bits & 2 != 0);
        let Fixture {
            mut s,
            other,
            blocker,
            ..
        } = case;
        let join = s.main(left.known | right.known);
        let z = s
            .write(join, key(Q, 50), Caps::TEXT, vec![(other, insert(0, "Z"))])
            .unwrap();
        let last = *s.events.last().unwrap();
        assert_eq!(last.before, left.known | right.known);
        assert_eq!(last.after(), z.known);
        assert!(!left.known.meets(last.parts));
        assert!(!right.known.within(left.known));
        let exposed = |e: &grouped::Event| {
            [e.before, e.after()]
                .into_iter()
                .any(|past| s.h.visible(s.h.view(past, MAIN), DOC).contains(&C))
        };
        let summary = |at: Pin| {
            s.events
                .iter()
                .any(|e| e.parts.within(at.known) && exposed(e))
        };
        assert!(!exposed(&last));
        assert_eq!(summary(z), summary(left) || summary(right));
        assert!(string(&s, left).is_empty());
        let mut trial = s.clone();
        let allowed = match trial.write(left, key(AGENT, 7), OWN, s.cancel(blocker)) {
            Ok(shown) => {
                assert_eq!(trial.events.last().unwrap().before, left.known);
                assert_eq!(string(&trial, shown), "字");
                assert_eq!(trial.pending(shown.known), BTreeSet::from([C]));
                Replica::verify(&trial, shown.data);
                true
            }
            Err(Refusal::FirstShow) => {
                assert_eq!(trial.tip(), s.tip());
                assert_eq!(trial.events.len(), s.events.len());
                false
            }
            Err(e) => panic!("unexpected refusal {e:?}"),
        };
        assert_eq!(allowed, summary(left));
        outcomes.insert((summary(z), summary(right), allowed));
    }
    assert_eq!(
        outcomes,
        BTreeSet::from([
            (false, false, false),
            (true, false, true),
            (true, true, false),
            (true, true, true)
        ])
    );
}

#[path = "boundary.rs"]
mod boundary;
