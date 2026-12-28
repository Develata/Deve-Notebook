//! Explicit bad alternatives to the shared guards.
use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    epoch::*,
    scenario::Trace,
    writer::*,
    *,
};

#[test]
fn old_undo_and_revert() {
    for rule in [Rule::Dual, Rule::Ledger] {
        let mut t = Trace::new(rule);
        t.push(Op::new(Ins(0, "x"), 0));
        t.push(Op::new(Undo(1, 1), 1));
        t.seal();
        let m = t.seal();
        let r = Op::new(Revert(2), 2).with(bit(m)).v2();
        assert_eq!(t.clone().offer(r), New(Rejected(Error::InvalidRevert)));
        // Ignore H only when judging this revert, as in r2.
        let mut old = t.h().clone();
        old.rows.get_mut(&m).unwrap().op.kind = Seal {
            cut: t.replica.epoch.cut,
            horizon: 0,
        };
        old.push(r).unwrap();
        assert_eq!(old.view(old.all).string(), "x");
        assert_eq!(t.replica.read().unwrap().main.string(), "");
        let mut rebound = t.h().clone();
        rebound.rows.get_mut(&1).unwrap().reach = 0;
        assert_eq!(rebound.view(rebound.all).string(), "x");
    }
}
#[test]
fn old_alias_and_version() {
    let mut t = Trace::new(Rule::Ledger);
    t.push(Op::new(Ins(0, "x"), 0));
    t.push(Op::new(Del(0, 1), 1));
    let m = t.seal();
    // A names the old view without M. B has seen M, but not A.
    let a = t.push(Op::new(Anchor(1, None), 2));
    let b = Op::new(Anchor(1, Some(a)), bit(m)).v2();
    let local_lookup = |s: Set| ids(s).any(|i| matches!(t.log[i].kind, Anchor(1, None)));
    assert!(local_lookup(t.main()) && !local_lookup(t.main() & !bit(a)));
    assert_eq!(t.offer(b), New(Rejected(Error::Anchor)));
    t.push(b.with(bit(m) | bit(a)));
    t.compare();
}
#[test]
fn lost_promises() {
    let mut t = Trace::new(Rule::Ledger);
    t.push(Op::new(Ins(0, "p"), 0));
    t.push(Op::new(Ins(0, "x"), 0));
    let mut w = Writer::default();
    let owner = Owner::default();
    assert!(w.prepare(&owner, 1, 1));
    let mut lost = Writer::default();
    // Without the durable floor a stale callback signs and a read-only
    // server can expose x. Installing F={p} then removes x.
    assert!(lost.enqueue(t.h(), Rule::Ledger, 1));
    assert!(lost.display(t.h(), Rule::Ledger, None, 3));
    assert!(!w.enqueue(t.h(), Rule::Ledger, 1));
    assert!(!w.display(t.h(), Rule::Ledger, Some(1), 3));
    assert_ne!(
        lost.shown & !eligible(t.h(), 1, Rule::Ledger, Fault::None),
        0
    );
    let mut acked = Writer {
        committed: 2,
        ..Writer::default()
    };
    assert!(!acked.prepare(&owner, 1, 1));
    acked.committed = 0;
    assert!(acked.prepare(&owner, 1, 1));
}
#[test]
fn stale_state_and_mixed_grants() {
    let mut t = Trace::new(Rule::Ledger);
    t.push(Op::new(Grant(1, false), 0));
    t.push(Op::new(Grant(1, true), 0));
    t.push(Op::new(Revoke(0), 1));
    let live = t.h().members(7);
    assert_eq!(live, bit(1));
    // Mutant: one revocation removes its signer entirely.
    let collapsed = live & !bit(1);
    let a = t.components(7);
    let mut m = Op::new(Seal { cut: 7, horizon: 0 }, a).by(0, 0);
    m.votes = collapsed;
    assert_eq!(t.offer(m), New(Rejected(Error::Structure)));
    m.votes = live;
    let j = t.push(m);
    // Empty outbox does not imply a current backup.
    let mut restored = Writer {
        uncertain: true,
        ..Writer::default()
    };
    assert!(!restored.prepare(&Owner::default(), 2, t.main()));
    let draft = t.log.len();
    assert_eq!(t.offer(Op::new(Ins(0, "d"), 0).with(2).under(1)), New(Late));
    let mut forgotten = Writer::default();
    assert!(forgotten.enqueue(t.h(), Rule::Ledger, draft));
    let mut current = Writer {
        floor: t.h().rows[&j].ledger,
        ..Writer::default()
    };
    assert!(!current.enqueue(t.h(), Rule::Ledger, draft));
}
