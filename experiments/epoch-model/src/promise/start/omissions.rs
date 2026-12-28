//! Mutate the payload *behind* the authentication check. Show the
//! semantic cost separately from rejection by that check.
use super::*;
use crate::{delivery::Reply::*, scenario::Trace};

fn example() -> (Decision, Replica) {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Grant(1, false), 0));
    t.push(Op::new(Ins(0, "xy"), 0).with(1).by(2, 2).v2());
    t.push(Op::new(Undo(2, 2), 2).v2());
    t.push(Op::new(Revert(4), 4).v2());
    t.push(Op::new(Del(0, 1), 8).by(1, 4).v2());
    t.push(Op::new(Anchor(2, None), 2).v2());
    t.push(Op::new(Ins(1, "z"), 16).v2());
    let d = Decision::issue(&t.replica, 7, 30).unwrap();
    let r = d.join(7, &t.replica.local).unwrap();
    assert_eq!(r.hot.as_ref().unwrap().view(94).string(), "yz");
    (d, r)
}

fn height(h: &Hot, i: Id) -> usize {
    let mut rank = [0; 128];
    for j in ids(h.all) {
        rank[j] = ids(h.rows[&j].op.deps())
            .map(|d| rank[d] + 1)
            .max()
            .unwrap_or(0);
    }
    rank[i]
}

#[test]
fn interior_edges_and_versions() {
    let (d, r) = example();
    let w = d.epoch.cut;
    let mut h = d.image.load(w, &r.local).unwrap();
    let mut image = d.image.clone();
    image.facts.get_mut(&1).unwrap().auth = 0;
    let mut wrong = image.load(w, &r.local).unwrap();
    let use_grant = Op::new(Ins(0, "g"), 64).under(0).v2();
    assert_eq!((height(&h, 6), height(&wrong, 6)), (5, 4));
    assert_eq!(wrong.add(8, use_grant), Err(Error::Unauthorized));
    assert_eq!(h.add(8, use_grant), Ok(()));

    let mut image = d.image.clone();
    image.facts.get_mut(&4).unwrap().parents = 0;
    assert!(image.load(w, &r.local).is_none()); // z loses its old base
    let wrong = image.load(w & !64, &r.local).unwrap();
    assert_eq!((h.rows[&4].height, wrong.rows[&4].height), (4, 1));

    let mut image = d.image;
    image.facts.get_mut(&1).unwrap().version = 1;
    let mut wrong = image.load(w, &r.local).unwrap();
    let downgrade = Op::new(Grant(2, false), 2);
    assert_eq!(h.add(9, downgrade), Err(Error::Version));
    assert_eq!(wrong.add(9, downgrade), Ok(()));
}

#[test]
fn audit_rights_and_intent() {
    let (d, r) = example();
    let w = d.epoch.cut;
    let load = |i: Id, payload| {
        let mut image = d.image.clone();
        image.facts.get_mut(&i).unwrap().payload = payload;
        image.load(w, &r.local)
    };
    assert!(load(2, Payload::Primary(1)).is_none()); // Revert loses control
    assert!(load(2, Payload::Undo(1, 2)).is_none()); // EmptyUndo
    assert!(load(3, Payload::Revert(2)).is_none()); // targets a primary
    assert!(load(3, Payload::Primary(1)).is_none()); // hidden y breaks z's base
    let mut image = d.image.clone();
    image.facts.get_mut(&3).unwrap().payload = Payload::Primary(1);
    let no_revert = image.load(w & !64, &r.local).unwrap();
    assert_eq!(no_revert.view(w & !64).undone[&1], 4);
    let mut image = d.image.clone();
    image.facts.get_mut(&2).unwrap().author = 2;
    let narrow = image.load(w, &r.local).unwrap();
    let h = r.hot.as_ref().unwrap();
    assert!(h.rows[&2].any && !narrow.rows[&2].any);
    assert_ne!(narrow.view(w).controls, h.view(w).controls);
    let old = Op::new(Undo(1, 4), 64).v2();
    let wrong = load(4, Payload::Primary(0)).unwrap();
    assert!(unsafe_at(h, d.text_cut(), 0, old));
    assert!(!unsafe_at(&wrong, d.text_cut(), 0, old));
}

#[test]
fn identity_names_and_start() {
    let (d, mut r) = example();
    let w = d.epoch.cut;
    let mut image = d.image.clone();
    image.facts.remove(&4);
    assert!(image.load(w, &r.local).is_none());
    let old = Op::new(Del(0, 1), 8).by(1, 4).v2();
    assert_eq!(r.receive(4, old.into()), Duplicate(State::Applied));
    r.states.remove(&4); // lose membership in the exact lookup
    // Classification still finds the cached row, but this is now
    // reported as a first delivery and the forgotten frame returns.
    assert_eq!(r.receive(4, old.into()), New(State::Applied));
    assert_eq!(r.fetch(4).unwrap().op, old);

    let mut image = d.image.clone();
    image.names.clear();
    let wrong = image.load(w, &r.local).unwrap().observe(w, 0);
    assert_eq!(wrong.anchors[&5].string(), "y");
    assert_eq!(r.read().unwrap().anchors[&5].string(), "xy");
    let mut image = d.image.clone();
    image.cells[0].1 = 'q';
    assert_eq!(image.load(w, &r.local).unwrap().view(w).string(), "qz");
    let mut image = d.image.clone();
    image.facts.get_mut(&1).unwrap().author = 3;
    assert!(image.load(w, &r.local).is_none()); // no longer covered by u
    let mut image = d.image;
    image.cells[0].0 = (1, 0);
    let mut wrong = image.load(w, &r.local).unwrap();
    let delete = Op::new(Del(0, 1), 64).v2();
    wrong.add(8, delete).unwrap();
    let h = r.hot.as_mut().unwrap();
    h.add(8, delete).unwrap();
    assert_eq!(wrong.rows[&8].targets, [(1, 0)]);
    assert_eq!(h.rows[&8].targets, [(1, 1)]);
}

// The five surviving mutations in the earlier selective-promise model.
fn first() -> (Decision, Replica) {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Ins(0, "xλ"), 0));
    let d = Decision::issue(&t.replica, 1, 1).unwrap();
    let r = d.join(1, &t.replica.local).unwrap();
    (d, r)
}

#[test]
fn aware_still_needs_replay_coverage() {
    let (_, mut r) = first();
    let stale = Op::new(Ins(0, "ab"), 0).with(bit(1)).v2();
    assert_eq!(r.receive(2, stale.into()), New(State::Pending));
    assert_eq!(r.read().unwrap().main.string(), "xλ");
}

#[test]
fn promised_reach_subtracts_the_known_floor() {
    let (_, mut r) = first();
    let y = Op::new(Ins(2, "yz"), 1).by(1, 2);
    assert_eq!(r.receive(2, y.into()), New(State::Applied));
    Promise::begin(&mut r, 5, 0).unwrap();
    let z = Op::new(Ins(4, "στ"), bit(2)).with(bit(1)).v2();
    assert_eq!(r.receive(3, z.into()), New(State::Applied));
    let u = Op::new(Undo(1, 1), bit(3)).v2();
    assert_eq!(r.receive(4, u.into()), New(State::Applied));
    assert_eq!(r.hot.unwrap().rows[&4].reach, bit(3));
}

fn batch() -> Trace {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Ins(0, "xλ"), 0));
    t.push(Op::new(Ins(2, "yz"), 1).by(1, 2));
    t.push(Op::new(Undo(1, 2), bit(1)));
    t.push(Op::new(Undo(1, 1), bit(2)));
    t
}

#[test]
fn only_the_last_target_crosses() {
    let mut t = batch();
    Promise::begin(&mut t.replica, 1, 0).unwrap();
    let r = Op::new(Revert(12), bit(3));
    assert_eq!(t.offer(r), New(State::Pending));
}

#[test]
fn reload_preserves_both_revert_edges() {
    let mut t = batch();
    t.push(Op::new(Revert(12), bit(3)));
    let d = Decision::issue(&t.replica, 5, 31).unwrap();
    let fresh = d.join(5, &t.replica.local).unwrap();
    let h = fresh.hot.unwrap();
    assert_eq!(h.rows[&4].reach, 3);
    assert_eq!(h.view(h.all).controls[&4].1, 3);
}

#[test]
fn compare_image_even_before_local_pruning() {
    let mut t = batch();
    let mut d = Decision::issue(&t.replica, 4, 15).unwrap();
    Promise::begin(&mut t.replica, 15, 0).unwrap();
    // Same pixels, wrong intent index. Catch it even on the full arm.
    d.image.facts.get_mut(&0).unwrap().payload = Payload::Primary(9);
    assert!(d.install(&mut t.replica, false).is_none());
    assert!(t.replica.promise.is_some());
}
