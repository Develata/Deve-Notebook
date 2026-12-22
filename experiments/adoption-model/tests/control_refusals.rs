//! The two forms of refusing a control op on the proposal
//! (`adoption_model::refusals`): where they agree, and where they differ.

use adoption_model::candidates::{decline, restore, withdraw};
use adoption_model::commands::{A2, AGENT, P, Q, adopt, merge_in_full};
use adoption_model::judge::Fault;
use adoption_model::op::{Actor, Ix, Kind, MAIN, Piece, Set};
use adoption_model::refusals::{self, FORMS, compare};
use adoption_model::review::{Design, Status};
use adoption_model::rights::Caps;
use adoption_model::scenarios::{B, DOC, Setting, insert, proposed, reading, write};
use adoption_model::search::SEEDS;
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace};

#[test]
fn a_revert_does_what_a_decline_of_a_control_op_did() {
    for seed in &SEEDS[1..3] {
        let count = compare(Design::C1Guarded, seed, 3);
        assert!(count.refusing > 0 && count.merging > 0, "{count:?}");
    }
}

#[test]
#[ignore = "seconds; run in release"]
fn the_forms_agree_as_recorded() {
    let recorded = include_str!("../results/control-refusals.md");
    assert_eq!(refusals::text(), recorded);
}

fn start(design: Design, fault: Option<Fault>) -> (Trace, Set) {
    let setting = Setting::new(design, Deps::Full, Ids::Rising);
    let (mut t, _) = proposed(setting, "ab", vec![insert(2, "1")]);
    t.h.swap_fault(fault);
    let known = t.h.all();
    (t, known)
}

fn control(op: Ix) -> Piece {
    Piece { op, k: 0 }
}

/// Where the forms differ: someone undoes, on the proposal, an edit of their
/// own on `MAIN`, and a reviewer refuses that. Whoever wrote the `Undo` may
/// adopt both with `UNDO_OWN` in the old form. V3's `edge` asks for
/// `UNDO_ANY`, since the `Revert` is another's.
#[test]
fn a_revert_keeps_the_level_of_what_it_reaches() {
    let needs = FORMS.map(|fault| {
        let (mut t, known) = start(Design::C1Guarded, fault);
        let own = vec![insert(0, "x")];
        let own = write(&mut t, P, known, MAIN, DOC, Role::Person, own).unwrap()[0];
        let known = known.with(own);
        let mut w = t.begin(P, known, Purpose::Other);
        let key = t.h.op(own).key();
        let undo = Draft::new(B, DOC, Role::Control, Kind::Undo { key });
        let undo = t.write(&mut w, undo).unwrap();
        let known = known.with(undo);
        let refused = [control(undo)];
        let known = known | decline(&mut t, Design::C1Guarded, Q, known, B, &refused).unwrap();
        let new = adopt(&mut t, Design::C1Guarded, P, known, B, &[]).unwrap();
        assert_eq!(reading(&t, known | new), "xab1");
        t.h.needs(new.iter().last().unwrap())
    });
    assert_eq!(needs[0], Caps::ADOPT.and(Caps::UNDO_ANY));
    assert_eq!(needs[1], Caps::ADOPT.and(Caps::UNDO_OWN));
}

/// What is lost: the kind of an op no longer tells a refusal from a second
/// author's redo. A `Decline` of the agent's `Undo` could only be a refusal,
/// so *merge in full* cancelled it, and the withdrawal stood. It leaves a
/// `Revert` alone, so that nobody's text goes. Whoever wants the withdrawal
/// after all cancels the `Revert` by name.
#[test]
fn a_merge_in_full_leaves_reverts() {
    let merged = |who: Actor, fault: Option<Fault>| {
        let (mut t, known) = start(Design::C1Guarded, fault);
        let gone = withdraw(&mut t, AGENT, known, B).unwrap();
        let known = known | gone;
        let refused = [control(gone.iter().next().unwrap())];
        let known = known | decline(&mut t, Design::C1Guarded, who, known, B, &refused).unwrap();
        let known = known | merge_in_full(&mut t, Design::C1Guarded, P, known, B).unwrap();
        (t, known, refused)
    };
    for who in [Q, A2] {
        let (t, known, _) = merged(who, Some(Fault::DeclinesOfControlOps));
        assert_eq!(reading(&t, known), "ab");
        let (mut t, known, refused) = merged(who, None);
        assert_eq!(reading(&t, known), "ab1");
        let status = t.review(Design::C1Guarded).status(refused[0], known);
        assert_eq!(status, Status::Declined(vec![who]));
        let by_name = restore(&mut t, Design::C1Guarded, P, known, B, &refused, false).unwrap();
        assert_eq!(reading(&t, known | by_name), "ab");
    }
    // The author's own redo refuses nothing.
    let (t, known, redone) = merged(AGENT, None);
    assert_eq!(reading(&t, known), "ab1");
    let status = t.review(Design::C1Guarded).status(redone[0], known);
    assert_eq!(status, Status::Adopted);
}
