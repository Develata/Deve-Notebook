//! Run against the unchanged adoption study. Actors only, no signer model.
use adoption_model::commands::{D, P, Q, adopt};
use adoption_model::judge::Reject;
use adoption_model::op::{Actor, Branch, Ix, Kind, MAIN};
use adoption_model::review::Design;
use adoption_model::rights::Caps;
use adoption_model::scenarios::{B, DOC, insert};
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace};

const OWN: Caps = Caps::ADOPT.and(Caps::UNDO_OWN);
const ANY: Caps = Caps::ADOPT.and(Caps::UNDO_ANY);

fn rights(actor: Actor, branch: Branch) -> Caps {
    match (actor, branch) {
        (P, MAIN) => OWN.and(Caps::TEXT),
        (P, B) => Caps::TEXT.and(Caps::UNDO_OWN),
        (Q, MAIN) => OWN,
        (D, MAIN) => ANY,
        _ => Caps::NONE,
    }
}

fn append(t: &mut Trace, branch: Branch, kind: Kind) -> Ix {
    let mut writer = t.begin(P, t.h.all(), Purpose::Other);
    let role = if matches!(kind, Kind::Insert { .. }) {
        Role::Person
    } else {
        Role::Control
    };
    t.write(&mut writer, Draft::new(branch, DOC, role, kind))
        .unwrap()
}

fn take(t: &mut Trace, actor: Actor) -> Result<Ix, Reject> {
    let added = adopt(t, Design::C1Ranges, actor, t.h.all(), B, &[])?;
    assert_eq!(added.len(), 1);
    let i = added.iter().next().unwrap();
    assert!(t.h.op(i).is_receipt());
    Ok(i)
}

fn weak_fails(t: &mut Trace) {
    let before = t.h.all();
    assert_eq!(take(t, Q), Err(Reject::Unauthorized));
    assert_eq!(t.h.all(), before);
}

#[test]
fn the_same_reviewer_can_adopt_a_source_without_crossings() {
    let mut t = Trace::new(rights, Deps::Full, Ids::Rising);
    append(&mut t, B, insert(0, "y"));
    let receipt = take(&mut t, Q).unwrap();
    assert_eq!(t.h.needs(receipt), Caps::ADOPT);
}

#[test]
fn a_receipt_evaluates_its_own_author_against_each_crossing() {
    let mut t = Trace::new(rights, Deps::Full, Ids::Rising);
    let i = append(&mut t, MAIN, insert(0, "x"));
    let key = t.h.op(i).key();
    let u = append(&mut t, B, Kind::Undo { key });
    assert_eq!(t.h.level(u), Caps::UNDO_OWN);
    weak_fails(&mut t);
    let same = take(&mut t, P).unwrap();
    assert_eq!(t.h.needs(same), OWN);
    assert!(t.h.adopted(same).has(u));

    // The only new proposal item is a plain insert. The old Undo still counts.
    append(&mut t, B, insert(0, "y"));
    weak_fails(&mut t);
    let other = take(&mut t, D).unwrap();
    assert_eq!(t.h.needs(other), ANY);
    assert!(t.h.adopted(other).has(u));
}
