use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    epoch::Rule,
    promise::Promise,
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
