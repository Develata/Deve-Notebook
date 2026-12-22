//! Does `Decline` need to name control ops? A reviewer can refuse the agent's
//! `Undo` or `Revert` by a v1 `Revert` on the proposal. These tests compare
//! the two forms: the format as it is now, and the one it had before
//! (`Fault::DeclinesOfControlOps`).

use adoption_model::candidates::{decline, restore, withdraw};
use adoption_model::commands::{A2, AGENT, P, Q, adopt, merge_in_full};
use adoption_model::judge::Fault;
use adoption_model::op::{Actor, Ix, Kind, MAIN, Piece, Set};
use adoption_model::properties::causes_new;
use adoption_model::review::{Design, Status};
use adoption_model::rights::Caps;
use adoption_model::scenarios::{B, DOC, Setting, insert, proposed, reading, write};
use adoption_model::search::{Budget, EVERYTHING, SEEDS, Search, Seed, Step};
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

const FORMS: [Option<Fault>; 2] = [None, Some(Fault::DeclinesOfControlOps)];

/// Everything that the two forms must agree on, at every version that the
/// last command made possible: what `MAIN` and the proposal show, the undo
/// state, the rights that each op needs, status, approvers and disputes of
/// every piece of the agent, and the failures with their causes.
fn digest(t: &mut Trace, design: Design, steps: &[Step]) -> u64 {
    let mut hash = DefaultHasher::new();
    let new = steps.last().expect("a step").new;
    format!("{steps:?}").hash(&mut hash);
    for v in t.versions().into_iter().filter(|v| v.meets(new)) {
        for branch in [MAIN, B] {
            let view = t.h.view(v, branch);
            format!("{:?}{:?}", t.h.shown(view), t.h.state(view)).hash(&mut hash);
        }
        let review = t.review(design);
        for i in v.filter(|i| t.h.op(i).author == AGENT).iter() {
            for p in review.pieces(i) {
                let facts = (review.status(p, v), review.approvers(p, v));
                format!("{facts:?}{}", review.disputed(p, v)).hash(&mut hash);
            }
        }
    }
    for i in new.iter() {
        t.h.needs(i).0.hash(&mut hash);
    }
    for (property, cause) in causes_new(t, design, new).into_keys() {
        (property.name(), cause).hash(&mut hash);
    }
    hash.finish()
}

/// How many histories refuse a control op, and in how many a *merge in full*
/// comes after that.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Count {
    refusing: usize,
    merging: usize,
}

/// The digests of the histories without a *merge in full* after a refusal, in
/// the order of the search.
fn histories(design: Design, seed: &Seed, n: usize, fault: Option<Fault>) -> (Vec<u64>, Count) {
    let mut t = seed.trace(design, Deps::Full, Ids::Scripted);
    t.h.swap_fault(fault);
    let held: [Set; 2] = [t.h.all(); 2];
    let (mut found, mut count) = (Vec::new(), Count::default());
    let mut visit = |t: &mut Trace, steps: &[Step]| {
        let mut names = steps.iter().map(|s| s.command.name());
        let is_refusing = names.any(|name| name == "decline a control op");
        let is_merging = is_refusing && names.any(|name| name == "merge");
        count.refusing += usize::from(is_refusing);
        count.merging += usize::from(is_merging);
        if !is_merging {
            found.push(digest(t, design, steps));
        }
    };
    let mut search = Search {
        design,
        dag: seed.dag,
        editor: P,
        cap: 1_000_000,
        histories: 0,
        refused: BTreeMap::new(),
        visit: &mut visit,
    };
    let budget = Budget {
        person: 0,
        decline_control: 2,
        ..EVERYTHING
    };
    search.reduced(&mut t, &mut Vec::new(), held, budget, n);
    (found, count)
}

/// Both forms agree, up to what `a_merge_in_full_leaves_reverts` shows.
fn forms_agree(design: Design, seed: &Seed, n: usize) {
    let [(now, count), (before, _)] = FORMS.map(|fault| histories(design, seed, n, fault));
    println!(
        "{design:?}, {}, n = {n}: {} histories agree; {count:?}",
        seed.name,
        now.len()
    );
    assert!(count.refusing > count.merging && count.merging > 0);
    assert!(now == before, "{}", seed.name);
}

#[test]
fn a_revert_does_what_a_decline_of_a_control_op_did() {
    for seed in &SEEDS[1..3] {
        forms_agree(Design::C1Guarded, seed, 3);
    }
}

#[test]
#[ignore = "a minute; run in release"]
fn the_forms_agree_on_every_seed() {
    for design in [Design::C1Ranges, Design::C1Guarded] {
        for seed in SEEDS {
            forms_agree(design, seed, 3);
        }
    }
    forms_agree(Design::C1Guarded, &SEEDS[1], 4);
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
