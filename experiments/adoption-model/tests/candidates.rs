//! The candidates in the scenarios of DESIGN.md §6.

mod deliveries;
mod kernels;

use adoption_model::cases::CASES;
use adoption_model::commands::{P, Q, adopt};
use adoption_model::op::{Kind, MAIN};
use adoption_model::results;
use adoption_model::review::Design;
use adoption_model::scenarios::{B, DOC, Setting, Splice, insert, propose, proposed, write};
use adoption_model::trace::{Deps, Ids, Role};
use deliveries::every_delivery_agrees;

/// `results/scenarios.md` is what the model says today. After a change on
/// purpose: `cargo run --bin report`, into that file.
#[test]
fn the_scenarios_end_as_recorded() {
    let recorded = include_str!("../results/scenarios.md");
    let now = results::scenarios();
    for (now, then) in now.lines().zip(recorded.lines()) {
        assert_eq!(now, then);
    }
    assert_eq!(now, recorded);
}

/// P1(b), wherever v1 can say what the history says.
#[test]
fn the_v1_kernels_agree_in_every_delivery_order() {
    for design in Design::CANDIDATES {
        let (mut checked, mut delivered) = (0, 0);
        for case in CASES {
            for setting in Setting::all(design) {
                let scene = (case.run)(setting);
                if let Some(ops) = every_delivery_agrees(&scene.t.h) {
                    checked += 1;
                    delivered += ops;
                }
            }
        }
        let all = CASES.len() * 4;
        println!("{design:?}: {checked} of {all} histories, {delivered} deliveries");
        let expected = match design {
            Design::C1 | Design::C2 | Design::C4 => checked == all,
            // A decline of a range, an undo that covers copies: no v1 equal.
            _ => checked > 0,
        };
        assert!(expected, "{design:?}: {checked} of {all}");
    }
}

/// C3: the copy of a one-character replacement goes to the left of the
/// replaced character, as S2 §2.2 writes it, unless something else stands
/// there by now. The text is the same, but not what a concurrent insert
/// lands beside.
#[test]
fn a_copied_replacement_avoids_a_gap_that_is_taken() {
    for (typed, expected) in [
        (None, 1),
        (Some(insert(1, "m")), 3),
        (Some(insert(0, "m")), 2),
    ] {
        let setting = Setting::new(Design::C3, Deps::Full, Ids::Rising);
        let (mut t, _) = proposed(setting, "ab", vec![]);
        let mut known = t.h.all();
        let replace = vec![vec![Splice::Replace(1, 1, "1")]];
        let ops = propose(&mut t, Design::C3, known, (B, DOC), replace).expect("a proposal");
        if let Some(kind) = typed {
            write(&mut t, P, known, MAIN, DOC, Role::Person, vec![kind]).expect("an edit");
        }
        known = t.h.all();
        let adoption = adopt(&mut t, Design::C3, Q, known, B, &[]).expect("copies");
        let mut copies = adoption.iter().map(|i| t.h.op(i));
        let copy = copies.find(|op| op.link.is_some_and(|l| l.source == ops[1]));
        let Some(Kind::Insert { pos, .. }) = copy.map(|op| &op.kind) else {
            panic!("no copy of the insert");
        };
        assert_eq!(*pos, expected);
    }
}
