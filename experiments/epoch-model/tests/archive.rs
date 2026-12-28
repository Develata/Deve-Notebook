use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*, *},
    *,
};
#[test]
fn outage() {
    let mut r = Replica::default();
    let first = Op::new(Ins(0, "a"), 0);
    r.receive(0, first.into());
    let mut a = r.inventory();
    a.frames.get_mut(&0).unwrap().sig = 2;
    r.archive = a;
    // ID-only mutant would allow the wrong kept signature.
    assert!(r.archive.frames.contains_key(&0));
    assert!(!r.evict_c0(1));
    r.archive = r.inventory();
    assert!(r.evict_c0(1));
    assert!(r.local.is_empty());
    // A final release differs from an outage. Even a reachable
    // archive no longer has the cold unit's only input.
    let mut last = r.clone();
    let mut policy = Forget {
        owner: true,
        same_repo: true,
        authorized: 1,
        ..Forget::default()
    };
    assert!(!policy.release(&mut last.archive, 1, 1));
    assert!(policy.release(&mut last.archive, 1, 0));
    assert!(last.online);
    assert_eq!(last.read(), None);
    let mut full = r.clone();
    r.online = false;
    let next = Op::new(Ins(1, "b"), 1);
    assert_eq!(r.read(), None);
    assert_eq!(r.receive(1, next.into()), New(Pending));
    assert_eq!(full.receive(1, next.into()), New(Applied));
    assert_eq!(r.receive(1, next.into()), Duplicate(Pending));
    assert_eq!(r.receive(0, Frame { op: first, sig: 0 }), BadCopy);
    assert_eq!(
        r.receive(0, Frame { op: first, sig: 3 }),
        Duplicate(Applied)
    );
    r.online = true;
    r.retry();
    assert_eq!(r.read(), full.read());
    assert_eq!(r.fetch(0), Some(first.into()));
    assert_eq!(r.read().unwrap().main.string(), "ab");
}
#[test]
fn no_bound() {
    let mut r = Replica::default();
    let log = [
        Op::new(Grant(1, true), 0),
        Op::new(Revoke(0), 1),
        Op::new(Ins(0, "x"), 0).with(1).under(0),
        Op::new(Undo(1, 1), 4),
    ];
    for (i, o) in log.into_iter().enumerate() {
        assert_eq!(r.receive(i, o.into()), New(Applied));
        if i == 1 {
            r.archive = r.inventory();
            assert!(r.evict_c0(3))
        }
        if i == 2 {
            assert_eq!(r.read().unwrap().main.string(), "x")
        }
    }
    assert_eq!(r.read().unwrap().main.string(), "");
}
#[test]
fn copies_parents_and_limits() {
    let mut r = Replica {
        limited: 1,
        version: 1,
        ..Replica::default()
    };
    assert_eq!(r.receive(0, Op::new(Barrier, 0).into()), UnknownRules);
    let mut fake = Op::new(Barrier, 0);
    fake.version = 1;
    assert_eq!(r.receive(0, fake.into()), Malformed);
    assert!(r.states.is_empty());
    let child = Op::new(Del(1, 1), 1);
    assert_eq!(r.receive(1, child.into()), New(Parked));
    assert_eq!(r.receive(1, child.into()), Duplicate(Parked));
    assert_eq!(r.receive(2, Op::new(Ins(0, "c"), 2).into()), New(Parked));
    assert_eq!(r.receive(0, Op::new(Ins(0, "a"), 0).into()), New(Held));
    assert_eq!(r.states[&2], Held);
    r.limited = 0;
    r.retry();
    assert_eq!(
        r.receive(1, child.into()),
        Duplicate(Rejected(Error::Range))
    );
    assert_eq!(r.states[&2], Rejected(Error::Dependency));
    let old = r.inventory();
    r.receive(4, Op::new(Ins(0, "z"), bit(3)).into());
    let current = r.inventory();
    assert!(old.covers(&old) && !old.covers(&current));
    let mut stale = current.clone();
    stale.side.insert(4, Late);
    assert!(!stale.covers(&current));
    assert_eq!(r.states[&4], Parked);
    assert_eq!(r.read().unwrap().main.string(), "a");
}
