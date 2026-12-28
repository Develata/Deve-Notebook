use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    manual::{rounds::*, *},
    search::manual::Pair,
    writer::*,
    *,
};

#[test]
fn restart_every_record_and_break_each_guard() {
    use Omit::*;
    for n in 2..=3 {
        for route in [Route::Star, Route::Peers] {
            let c = explore(n, route, Nothing).unwrap();
            println!("{n} {route:?} {c:?}");
            assert_eq!(c.restarts, c.states);
            for bug in [
                Notice, Wait, ThirdParty, Transfer, Settlement, Verify, Switch, Tail,
            ] {
                assert!(explore(n, route, bug).is_none(), "{n} {route:?} {bug:?}");
            }
        }
    }
}

#[test]
fn stale_notice_and_local_shallow_copy() {
    // Even without a concurrent insert, one valid undo distinguishes
    // the two devices if only one of them knows the new floor.
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "x"), 0));
    let mut away = p.clone();
    p.cut(1);
    let old = Op::new(Undo(1, 1), 1);
    away.push(old);
    assert_eq!(away.trace.replica.read().unwrap().main.string(), "");
    assert_eq!(p.offer(old), New(Pending));
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "x");
    // Learning the record after showing the undo does not repair this.
    assert!(Decision::issue(&away.full, 2, 1).is_none());
    assert_eq!(latest(away.trace.h(), 0, 1), None);
    assert_eq!(p.offer(old.with(2).v2()), New(Rejected(Error::EmptyUndo)));

    // Omit only the horizon, keeping the announcement in the past.
    let mut raw = away.trace.h().clone();
    raw.add(2, Op::new(Seal { cut: 1, horizon: 0 }, 1).by(0, 0))
        .unwrap();
    raw.add(3, old.with(4).v2()).unwrap();
    assert_eq!(raw.view(13).string(), "");
}

#[test]
fn lost_ack_relay_and_failed_round() {
    // Histories 6 and 7. A silent outbox does not prove that its
    // accepted IDs are in W. A read service can widen the same view.
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "p"), 0));
    p.push(Op::new(Ins(0, "x"), 0).by(2, 1));
    let mut owner = Owner::default();
    let mut a = Writer::default();
    let mut b = Writer {
        outbox: 2,
        shown: 1,
        ..Writer::default()
    };
    let x = Request {
        key: 2,
        id: 3,
        digest: 4,
        ops: 2,
    };
    assert!(a.prepare(&owner, 2, 1));
    assert!(!b.prepare(&owner, 2, 1));
    assert!(!b.settle(x, Request { digest: 5, ..x }, Ack::Committed, true));
    assert!(b.settle(x, x, Ack::Committed, false));
    assert_eq!(b.outbox, 0);
    assert!(!b.prepare(&owner, 2, 1));
    assert!(!a.prepare(&owner, 3, 3));
    assert!(owner.retire(2));
    assert!(a.prepare(&owner, 3, 3));
    assert!(b.prepare(&owner, 3, 3));
    assert_eq!(owner.issue(None, 2), None);
    assert_eq!(latest(p.trace.h(), 0, 1), None);
    assert!(Decision::issue(&p.full, 2, 1).is_none());
    assert_eq!(latest(p.trace.h(), 0, 3), Some(3));
}

#[test]
fn racing_intentions_require_a_common_inventory() {
    // Both locally critical and incomparable. Neither survives union.
    let mut left = Pair::default();
    let mut right = Pair::default();
    left.push(Op::new(Ins(0, "a"), 0));
    right.trace.log.push(left.trace.log[0]);
    right.push(Op::new(Ins(0, "b"), 0));
    assert_eq!(latest(left.trace.h(), 0, 1), Some(1));
    assert_eq!(latest(right.trace.h(), 0, 2), Some(2));
    left.push(right.trace.log[1]);
    for requested in [1, 2] {
        assert_eq!(latest(left.trace.h(), 0, requested), None);
    }

    // Comparable requests. Signing the smaller leaves the other as
    // a new request on a new predecessor, even after an ACK loss.
    let mut owner = Owner::default();
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "a"), 0));
    p.push(Op::new(Ins(1, "b"), 1));
    let sibling = Decision::issue(&p.full, 3, 3).unwrap();
    assert_eq!(owner.issue(None, 2), Some(2));
    assert_eq!(owner.issue(None, 3), Some(2));
    p.cut(1);
    assert!(!sibling.install(&mut p.trace.replica, true));
    assert_eq!(owner.issue(Some(2), 3), Some(3));
    p.cut(3);
    assert!(Decision::issue(&p.full, 4, 1).is_none());
    let mut other = Owner::default();
    assert_eq!(other.issue(None, 4), Some(4));
    owner.learn(None, 4);
    assert_eq!(owner.issue(Some(3), 5), None);
    other.uncertain = true;
    assert_eq!(other.issue(Some(4), 5), None);
}

// One excluded source action per review, with a single durable authority.
// A replacement and its disposition commit together. This intentionally
// uses OpId, not the (possibly different) request IDs of two relays.
#[derive(Clone, Default)]
struct Review {
    pair: Pair,
    settled: std::collections::BTreeMap<Id, Option<Id>>,
}

impl Review {
    fn decide(&mut self, input: Rejoin<'_>, replacement: Option<Op>) -> Option<Id> {
        let Rejoin::Review { source, .. } = input else {
            return None;
        };
        if let Some(&answer) = self.settled.get(&source) {
            return answer;
        }
        // Even a lost ACK can be reconciled for a pruned ID. Missing,
        // parked and ambiguous requests cannot be promoted by this path.
        let result = match self.pair.trace.replica.states.get(&source)? {
            Applied => Some(source),
            Pending => replacement.map(|o| self.pair.push(o)),
            _ => return None,
        };
        self.settled.insert(source, result);
        result
    }
}

#[test]
fn excluded_work_is_not_a_second_edit() {
    let mut review = Review::default();
    review.pair.push(Op::new(Ins(0, "a"), 0));
    review.pair.cut(1);
    let old = Op::new(Ins(0, "x"), 0);
    assert_eq!(review.pair.offer(old), New(Pending));
    let propose = || rejoin(2, false, Some(("", "x")));
    let edit = Op::new(Ins(1, "x"), 1).with(2).v2();
    assert_eq!(review.decide(rejoin(2, false, None), Some(edit)), None);
    assert!(review.settled.is_empty());
    assert_eq!(
        review.decide(rejoin(0, false, Some(("", "a"))), Some(edit)),
        Some(0)
    );
    let mut dropped = review.clone();
    assert_eq!(dropped.decide(propose(), None), None);
    assert_eq!(dropped.decide(propose(), Some(edit)), None);
    assert_eq!(
        dropped.pair.trace.replica.read().unwrap().main.string(),
        "a"
    );
    assert_eq!(review.decide(propose(), Some(edit)), Some(3));
    let mut restart = review.clone();
    let again = Op::new(Ins(2, "x"), 8).v2();
    assert_eq!(restart.decide(propose(), Some(again)), Some(3));
    assert_eq!(restart.pair.deliver(2), Duplicate(Pending));
    assert_eq!(
        restart.pair.trace.replica.read().unwrap().main.string(),
        "ax"
    );
    // Independent authorizers or a rolled-back disposition apply it twice.
    restart.settled.remove(&2);
    assert_eq!(restart.decide(propose(), Some(again)), Some(4));
    assert_eq!(
        restart.pair.trace.replica.read().unwrap().main.string(),
        "axx"
    );
}
