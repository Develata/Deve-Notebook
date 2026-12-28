use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    epoch::Rule,
    promise::{Decision, Promise},
    scenario::Trace,
    *,
};

#[test]
fn one_report_keeps_the_writer_open_but_checks_all_origins() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Grant(1, true), 0));
    t.push(Op::new(Ins(0, "a"), 0).with(1));
    t.push(Op::new(Undo(1, 1), 2));
    t.push(Op::new(Revert(4), 4));
    let r = &mut t.replica;
    assert_eq!(Promise::begin(r, 12, 1), None); // missing replay ancestor
    assert_eq!(Promise::begin(r, 30, 1), None); // missing asked event
    assert_eq!(Promise::begin(r, 14, 1), Some(15));
    t.push(Op::new(Ins(1, "b"), 8).by(2, 2));
    t.push(Op::new(Undo(2, 2), 16).by(2, 3));
    t.push(Op::new(Revert(32), 32).by(2, 4));
    assert_eq!(t.h().view(t.main()).string(), "ab");
    // All requests below observe this same immutable report.
    assert_eq!(t.replica.promise.unwrap().report(), 15);
    assert_eq!(Promise::begin(&mut t.replica, 14, 1), None);
    for op in [
        Op::new(Undo(1, 1), 64),
        Op::new(Revert(8 | 32), 64),       // through a Revert
        Op::new(Ins(0, "x"), 0).with(64),  // only ledger coverage
        Op::new(Ins(0, "y"), 64).under(0), // excluded
        Op::new(Anchor(2, None), 64),      // would pin a partial view
    ] {
        assert_eq!(t.offer(op), New(Pending));
    }
    t.push(Op::new(Anchor(64, None), 64));
    assert_eq!(t.offer(Op::new(Grant(2, true), bit(7))), New(Parked));
    t.push(Op::new(Move(None, ROOT, "t"), 0));
    t.compare();
}

#[test]
fn a_parked_child_must_pass_the_promise_on_wakeup() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Ins(0, "a"), 0));
    t.log.push(Op::new(Ins(1, "b"), 1));
    assert_eq!(t.offer(Op::new(Undo(1, 1), 2)), New(Parked));
    assert_eq!(Promise::begin(&mut t.replica, 1, 0), Some(1));
    assert_eq!(t.replica.receive(1, t.log[1].into()), New(Applied));
    assert_eq!(t.replica.states[&2], Pending);
    assert_eq!(t.h().view(t.main()).string(), "ab");
    t.compare();
}

#[test]
fn shrink_once_install_with_live_tail_and_join_without_old_frames() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Ins(0, "a"), 0));
    t.push(Op::new(Ins(1, "b"), 1));
    let mut issuer = t.replica.clone();
    assert_eq!(Promise::begin(&mut t.replica, 3, 0), Some(3));
    t.push(Op::new(Ins(2, "x"), 2).by(2, 2));
    t.push(Op::new(Undo(2, 2), 4).by(2, 3));
    let z = Op::new(Ins(1, "z"), 1).by(2, 4);
    assert_eq!(t.offer(z), New(Pending));
    assert_eq!(issuer.receive(4, z.into()), New(Applied));
    let d = Decision::issue(&issuer, 5, 3).unwrap();
    assert_eq!(d.text_cut(), 1);
    assert!(d.install(&mut t.replica, true).is_none()); // z not released yet
    assert!(d.cover(&mut t.replica));
    assert_eq!(t.replica.states[&4], Applied);
    let before = t.replica.read();
    d.install(&mut t.replica, true).unwrap();
    assert_eq!(before, t.replica.read());
    assert!(!d.cover(&mut t.replica));
    assert_eq!(t.replica.fetch(0), None);
    let mut fresh = d.join(5, &t.replica.local).unwrap();
    assert_eq!(fresh.receive(3, t.log[3].into()), New(Parked));
    assert_eq!(fresh.receive(2, t.log[2].into()), New(Applied));
    assert_eq!(fresh.hot, t.replica.hot);
    assert!(d.join(6, &t.replica.local).is_none());
    let mut missing = t.replica.local.clone();
    missing.remove(&4);
    assert!(d.join(5, &missing).is_none());
    missing.insert(4, epoch_model::delivery::Frame { op: z, sig: 0 });
    assert!(d.join(5, &missing).is_none());
    assert_eq!(fresh.receive(0, t.log[0].into()), Duplicate(Applied));
    // No M edge. The next edit is portable, the crossing undo is not.
    assert_eq!(fresh.receive(6, Op::new(Revert(8), 8).into()), New(Applied));
    let crossing = Op::new(Undo(1, 1), 2);
    assert_eq!(fresh.receive(7, crossing.into()), New(Pending));
    assert_eq!(
        fresh.receive(8, crossing.with(32).v2().into()),
        New(Applied)
    );
    assert_eq!(fresh.hot.unwrap().rows[&8].reach, 2);
}

#[test]
fn old_grants_redundant_parents_and_permanent_names() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Grant(1, false), 0));
    t.push(Op::new(Ins(0, "ab"), 0).with(1).under(0));
    t.push(Op::new(Anchor(2, None), 2));
    t.push(Op::new(Del(0, 1), 2).by(2, 1));
    t.push(Op::new(Revoke(0), 1));
    t.push(Op::new(Grant(1, false), 16));
    let d = Decision::issue(&t.replica, 6, 10).unwrap();
    let mut r = d.join(6, &t.replica.local).unwrap();
    assert_eq!(r.read().unwrap().anchors[&2].string(), "ab");
    assert_eq!(r.read().unwrap().main.text, [((1, 1), 'b', 1)]);
    let edit = Op::new(Ins(1, "z"), 10);
    assert_eq!(r.receive(7, edit.under(0).into()), New(Pending));
    assert_eq!(r.receive(8, edit.with(32).under(5).into()), New(Applied));
    let child = Op::new(Grant(2, true), 128);
    assert_eq!(r.receive(9, child.into()), New(Parked));
    assert_eq!(
        r.receive(10, edit.with(64).into()),
        New(Rejected(Error::Version))
    );
    let old = Op::new(Anchor(2, None), 2);
    assert_eq!(r.receive(11, old.into()), New(Pending));
    assert_eq!(
        r.receive(12, old.with(64).v2().into()),
        New(Rejected(Error::Anchor))
    );
    let alias = Op::new(Anchor(2, Some(2)), 64);
    assert_eq!(r.receive(13, alias.into()), New(Applied));
    assert_eq!(r.read().unwrap().anchors[&13].string(), "ab");
}

#[test]
fn restore_cannot_publish_a_tail_that_bypassed_the_promise() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Ins(0, "a"), 0));
    let d = Decision::issue(&t.replica, 2, 1).unwrap();
    let r = &mut t.replica;
    Promise::begin(r, 1, 0).unwrap();
    // A stale writer has the originals, but missed the durable promise.
    let guard = r.promise.take();
    assert_eq!(r.receive(1, Op::new(Undo(1, 1), 1).into()), New(Applied));
    r.promise = guard;
    // Even a matching reloaded view (both empty) cannot authorize this.
    assert!(d.install(r, true).is_none());
    assert!(r.fetch(0).is_some() && r.fetch(1).is_some());
}

#[test]
fn an_incomplete_ask_is_not_a_shorter_valid_request() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Ins(0, "a"), 0));
    assert!(Decision::issue(&t.replica, 3, 3).is_none());
    t.push(Op::new(Ins(1, "b"), 1));
    t.push(Op::new(Ins(2, "c"), 2));
    assert!(Decision::issue(&t.replica, 3, 5).is_none());
}

#[test]
fn a_second_start_keeps_the_first_horizon_and_mixed_rights() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Grant(1, false), 0));
    t.push(Op::new(Ins(0, "x"), 0).by(2, 1));
    t.push(Op::new(Undo(2, 1), 2));
    t.push(Op::new(Anchor(2, None), 2));
    let first = Decision::issue(&t.replica, 4, 6).unwrap();
    let mut r = first.join(4, &t.replica.local).unwrap();
    let add = |r: &mut epoch_model::delivery::Replica, i, op: Op| {
        assert_eq!(r.receive(i, op.into()), New(Applied));
    };
    add(&mut r, 5, Op::new(Ins(0, "y"), 4).with(16).by(2, 1).v2());
    add(&mut r, 6, Op::new(Undo(2, 1), 32).v2());
    assert_eq!(r.hot.as_ref().unwrap().rows[&6].reach, 32);
    let second = Decision::issue(&r, 7, 102).unwrap();
    Promise::begin(&mut r, 102, 0).unwrap();
    second.install(&mut r, true).unwrap();
    assert!(first.join(7, &r.local).is_none());
    let mut r = second.join(7, &r.local).unwrap();
    assert_eq!(r.read().unwrap().anchors[&3].string(), "x");
    assert_eq!(r.hot.as_ref().unwrap().rows[&6].reach, 32);
    // A newly granted writer comes through M2. The first control has
    // the same author as the final request but required undo-any.
    add(&mut r, 8, Op::new(Grant(1, true), 128).v2());
    add(&mut r, 9, Op::new(Ins(0, "z"), 64).with(256).v2());
    add(&mut r, 10, Op::new(Undo(1, 1), 512).v2());
    let mix = Op::new(Revert(4 | 1024), 1024).v2();
    assert_eq!(
        r.receive(11, mix.under(0).into()),
        New(Rejected(Error::Unauthorized))
    );
    add(&mut r, 12, mix.under(8));
    assert_eq!(r.read().unwrap().main.string(), "z");
    assert_eq!(r.hot.as_ref().unwrap().rows[&12].reach, 512);
    assert_eq!(r.receive(13, Op::new(Del(7, 1), 2).into()), New(Pending));
    assert_eq!(
        r.receive(14, Op::new(Del(7, 1), 64).v2().into()),
        New(Rejected(Error::Range))
    );
}

#[test]
fn refuse_installation_on_unreported_revocation_or_uncovered_work() {
    let mut t = Trace::new(Rule::Promise);
    t.push(Op::new(Grant(1, false), 0));
    t.push(Op::new(Ins(0, "a"), 0).with(1).under(0));
    let old = Decision::issue(&t.replica, 4, 2).unwrap();
    let mut continuing = t.replica.clone();
    Promise::begin(&mut continuing, 2, 0).unwrap();
    t.push(Op::new(Revoke(0), 1));
    let changed = Decision::issue(&t.replica, 5, 2).unwrap();
    assert!(!changed.cover(&mut continuing));
    assert!(changed.install(&mut continuing, true).is_none());
    Promise::begin(&mut t.replica, 2, 1).unwrap();
    assert!(!old.cover(&mut t.replica));
    assert!(old.install(&mut t.replica, true).is_none());
    assert!(t.replica.fetch(1).is_some());
}
