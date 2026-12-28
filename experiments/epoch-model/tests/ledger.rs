use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*, *},
    epoch::*,
    scenario::Trace,
    *,
};
#[test]
fn all_rules_have_a_cost() {
    let mut t = Trace::new(Rule::Ledger);
    t.push(Op::new(Grant(1, true), 0));
    t.push(Op::new(Revoke(0), 1));
    t.push(Op::new(Grant(2, true), 2));
    let anchor = t.components(7);
    let other = t.push(Op::new(Barrier, 4));
    let mut m = Op::new(Seal { cut: 7, horizon: 0 }, anchor).by(0, 0);
    m.votes = bit(2);
    let mut missing = m;
    missing.votes = 0;
    for (fault, mutant) in [
        (Fault::NoOwner, m.by(2, 0)),
        (Fault::NoVotes, missing),
        (Fault::NoAnchor, m.with(bit(other))),
    ] {
        assert!(matches!(t.clone().offer(mutant), New(Rejected(_))));
        let mut bad = t.clone();
        bad.replica.fault = fault;
        bad.push(mutant);
    }
    let index = t.push(m);
    assert!(!t.replica.compact(0));
    t.reclaim();
    let stolen = Op::new(Ins(0, "s"), 0).with(1).under(0);
    let mut bad = t.clone();
    bad.replica.fault = Fault::NoLedger;
    bad.push(stolen);
    let x = t.log.len();
    assert_eq!(t.offer(stolen), New(Late));
    let child = Op::new(Ins(1, "z"), bit(x)).with(bit(index)).v2();
    let mut bad = t.clone();
    bad.replica.fault = Fault::NoClosure;
    bad.push(child);
    assert_eq!(t.offer(child), New(Late));
    let recut = t.h().all;
    let heads = t.h().heads(recut);
    let a = t.log.len();
    assert_eq!(t.offer(Op::new(Anchor(heads, None), heads).v2()), New(Late));
    let mut reseal = Op::new(
        Seal {
            cut: recut,
            horizon: 7,
        },
        bit(a),
    )
    .by(0, 0);
    reseal.votes = bit(2);
    assert_eq!(t.clone().offer(reseal), New(Rejected(Error::Structure)));
    let mut bad = t.clone();
    bad.replica.fault = Fault::Reopen;
    bad.push(reseal);
    assert_eq!(bad.replica.read().unwrap().main.string(), "sz");
    t.seal();
    t.reclaim();
    assert_eq!(t.replica.read().unwrap().main.string(), "");
}
#[test]
fn stale_replay_is_possible_with_a_log() {
    for rule in [Rule::Dual, Rule::Ledger] {
        let mut t = Trace::new(rule);
        t.push(Op::new(Move(None, ROOT, "new"), 0));
        t.push(Op::new(Move(Some(0), ROOT, "two"), 1));
        t.push(Op::new(Move(Some(0), ROOT, "sealed"), 2));
        t.push(Op::new(Ins(0, "ab"), 0));
        t.push(Op::new(Ins(0, "X"), 8));
        let m = t.seal();
        t.reclaim();
        let want = if rule == Rule::Dual { Late } else { Applied };
        assert_eq!(
            t.offer(Op::new(Move(Some(0), ROOT, "low"), 1).with(bit(m)).v2()),
            New(want)
        );
        assert_eq!(t.offer(Op::new(Del(1, 1), 8).with(bit(m)).v2()), New(want));
        let v = t.replica.read().unwrap().main;
        assert_eq!(v.tree[&0].1, "sealed");
        assert_eq!(v.string(), if rule == Rule::Dual { "Xab" } else { "Xa" });
        assert_eq!(t.h().rows[&(m + 2)].targets, [(3, 1)]);
        t.compare();
    }
}
#[test]
fn local_forget() {
    let mut t = Trace::new(Rule::Ledger);
    t.push(Op::new(Ins(0, "x"), 0));
    t.seal();
    t.reclaim();
    let a = &mut t.replica.archive;
    let other = a.clone();
    let mut f = Forget {
        owner: true,
        same_repo: false,
        authorized: 1,
        ..Forget::default()
    };
    assert!(!f.release(a, 1, 0));
    f.same_repo = true;
    assert!(!f.release(a, 1, 1));
    assert!(!f.release(a, 2, 0));
    f.owner = false;
    assert!(!f.release(a, 1, 0));
    f.owner = true;
    assert!(f.release(a, 1, 0));
    assert_eq!(f.gone, 1);
    t.replica.online = true;
    assert!(t.replica.fetch(0).is_none() && other.frames.contains_key(&0));
    assert_eq!(t.replica.read().unwrap().main.string(), "x");
}
