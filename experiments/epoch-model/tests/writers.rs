use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    epoch::*,
    scenario::Trace,
    writer::*,
    *,
};

#[test]
fn replace() {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Ins(0, "p"), 0));
    t.push(Op::new(Ins(0, "x"), 0));
    let mut owner = Owner::default();
    let mut a = Writer {
        shown: 1,
        ..Writer::default()
    };
    let mut b = Writer {
        shown: 2,
        ..Writer::default()
    };
    assert!(a.prepare(&owner, 1, 1));
    assert!(!b.prepare(&owner, 1, 1));
    let vote = t.push(Op::new(Barrier, 3));
    assert_eq!(eligible(t.h(), 1, Rule::Dual, Fault::None) & bit(vote), 0);
    assert!(!a.prepare(&owner, 2, 3));
    assert!(owner.retire(1));
    assert!(a.prepare(&owner, 2, 3) && b.prepare(&owner, 2, 3));
    assert_eq!(owner.issue(None, 1), None);
    assert_eq!(owner.issue(None, 2), Some(2));
    assert!(!a.install(1));
    assert!(a.install(2) && b.install(2));
    assert_eq!(owner.issue(None, 3), Some(2));
    assert!(!owner.retire(2));
    let mut separate = Owner::default();
    assert_eq!(separate.issue(None, 3), Some(3));
    owner.learn(Some(2), 4);
    owner.learn(None, 3);
    assert_eq!(owner.forks, bit(2) | bit(3));
    assert_eq!(owner.issue(Some(4), 5), None);
    let mut restored = Owner {
        uncertain: true,
        ..Owner::default()
    };
    assert_eq!(restored.issue(None, 3), None);
}
#[test]
fn remote() {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Ins(0, "p"), 0));
    t.push(Op::new(Ins(0, "x"), 0));
    let a = Owner::default();
    let mut w = Writer {
        composing: true,
        ..Writer::default()
    };
    assert!(!w.prepare(&a, 1, 1));
    w.composing = false;
    assert!(w.prepare(&a, 1, 1));
    // The unfenced server can deliver p+x even though it includes p.
    assert_eq!(t.h().view(3).string(), "px");
    assert!(!w.display(t.h(), t.replica.rule, Some(1), 3));
    assert!(!w.display(t.h(), t.replica.rule, None, 1));
    assert!(w.display(t.h(), t.replica.rule, Some(1), 1));
    assert!(!w.enqueue(t.h(), t.replica.rule, 1));
    let edit = t.push(Op::new(Ins(1, "q"), 1));
    assert!(w.enqueue(t.h(), t.replica.rule, edit));
    let mut restored = Writer {
        uncertain: true,
        ..w
    };
    assert!(!restored.enqueue(t.h(), t.replica.rule, edit));
    assert!(!restored.prepare(&a, 1, 1));
    assert!(w.install(1));
    // An op in the cut with a lost ACK still blocks the remote vote.
    let entry = Request {
        key: 1,
        id: 4,
        digest: 1,
        ops: bit(edit),
    };
    assert!(!w.prepare(&a, 2, 5));
    assert!(!w.settle(entry, Request { digest: 2, ..entry }, Ack::Committed, true));
    for ack in [Ack::Waiting, Ack::Rejected, Ack::Forgotten] {
        assert!(!w.settle(entry, entry, ack, false))
    }
    assert!(w.settle(entry, entry, Ack::Committed, true));
    assert_eq!(w.outbox, 0);
    assert!(!w.prepare(&a, 2, 1));
    assert!(w.prepare(&a, 2, 5));
    assert_eq!(rejoin(edit, false, None), Rejoin::Waiting(edit));
    assert_eq!(
        rejoin(edit, false, Some(("ab", "a"))),
        Rejoin::Review {
            source: edit,
            base: "ab",
            end: "a"
        }
    );
    assert_eq!(rejoin(edit, true, None), Rejoin::Exact(edit));
}
#[test]
fn generations_and_lease() {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Grant(1, false), 0));
    t.push(Op::new(Grant(1, true), 0));
    t.push(Op::new(Revoke(0), 1));
    t.push(Op::new(Ins(0, "in"), 0).with(1).under(0));
    assert_eq!(t.h().members(t.main()), bit(1));
    let m = t.seal();
    t.reclaim();
    let past = bit(m);
    for (dep, g, want) in [
        (1, 0, Late),
        (past, 0, Rejected(Error::Unauthorized)),
        (past, 1, Applied),
    ] {
        assert_eq!(
            t.offer(Op::new(Ins(0, "x"), 8).under(g).with(dep).v2()),
            New(want)
        );
    }
    let old = t.log.len();
    assert_eq!(t.offer(Op::new(Grant(2, true), 0)), New(Late));
    assert_eq!(
        t.offer(
            Op::new(Ins(0, "y"), 8)
                .by(2, 1)
                .with(past | bit(old))
                .under(old)
                .v2()
        ),
        New(Late)
    );
    let renewed = t.push(Op::new(Grant(2, true), past).v2());
    t.push(
        Op::new(Ins(0, "y"), 8)
            .by(2, 1)
            .with(bit(renewed))
            .under(renewed)
            .v2(),
    );
    t.seal();
    t.reclaim();
    assert_eq!(t.replica.read().unwrap().main.string(), "xyin");
}
#[test]
fn ancestor_fork_after_reclamation() {
    for rule in [Rule::Dual, Rule::Ledger] {
        let mut t = Trace::new(rule);
        t.push(Op::new(Ins(0, "a"), 0));
        let m = t.seal();
        let mut sibling = t.log[m];
        sibling.intent = 9;
        t.seal();
        t.reclaim();
        assert_eq!(t.offer(sibling), New(Parked));
        let mut restarted = t.replica.clone();
        assert_eq!(restarted.fork, bit(m) | bit(t.log.len() - 1));
        assert_eq!(restarted.fetch(m).unwrap().op, t.log[m]);
        assert_eq!(restarted.read(), None);
        assert!(!restarted.compact(0));
        assert_eq!(restarted.fetch(t.log.len() - 1).unwrap().op, sibling);
        assert_eq!(
            restarted.receive(t.log.len(), Op::new(Ins(0, "q"), 0).into()),
            New(Parked)
        );
    }
}
#[test]
fn incomplete_remote_base() {
    let mut w = Writer::default();
    let t = Trace::new(Rule::Ledger);
    assert!(!w.display(t.h(), t.replica.rule, None, 1));
    w.floor = 1;
    assert!(!w.enqueue(t.h(), t.replica.rule, 0));
}
#[test]
fn same_signer_distinct_authors() {
    let mut t = Trace::new(Rule::Ledger);
    let mut g = Op::new(Grant(1, false), 0);
    t.push(g);
    g.grant_author = Some(2);
    assert_eq!(t.offer(g.signed(1)), New(Rejected(Error::Unauthorized)));
    t.push(g);
    t.push(Op::new(Revoke(0), 1));
    let m = t.seal();
    assert_eq!(t.log[m].votes, bit(1));
    let agent = Op::new(Ins(0, "a"), 0).with(bit(m)).by(2, 1).under(2).v2();
    assert_eq!(t.offer(agent), New(Rejected(Error::Unauthorized)));
    t.push(agent.signed(1));
    assert_eq!(t.replica.read().unwrap().main.text[0].2, 2);
}
