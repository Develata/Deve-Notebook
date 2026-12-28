//! Small countermodels for the superseded drafts. Old answers are kept
//! alongside the assertions so a comparison of two faulty peers won't pass.
use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*, *},
    epoch::*,
    scenario::Trace,
    writer::*,
    *,
};

#[test]
fn quiet_and_retry() {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Grant(1, true), 0));
    t.push(Op::new(Grant(2, true), 0));
    t.push(Op::new(Ins(0, "x"), 0).with(1));
    let f = t.main();
    let evidence = t.components(f);
    let w = Writer {
        shown: f,
        ..Writer::default()
    };
    // r2 asks for an anchor inside the cut it names.
    assert_ne!((w.shown | evidence) & !f, 0);
    assert!(w.can_vote(t.h(), evidence, f, t.replica.rule));
    assert!(!w.can_vote(t.h(), evidence | 4, f, t.replica.rule));
    let m = t.push(Op::new(Seal { cut: f, horizon: 0 }, evidence).by(0, 0));
    let next = t.main();
    assert_eq!(t.h().heads(next), bit(m));
    assert_ne!(t.h().heads(f) & !t.h().heads(next), 0);
    assert_eq!(f & !t.h().close(bit(m)), 0);
    // An old vote is carried even by a different signer.
    let prior = ids(evidence).find(|&i| t.log[i].kind == Barrier).unwrap();
    let by_other = t.push(Op::new(Ins(1, "y"), 4).by(2, 2).with(bit(prior)).v2());
    assert_ne!(t.h().rows[&by_other].ledger & bit(prior), 0);
    t.seal();
    t.reclaim();
    assert!(t.replica.epoch.cut & bit(prior) != 0);
}

#[test]
fn missing_at_seal() {
    for rule in [Rule::Dual, Rule::Ledger] {
        for want in [Applied, Late, Rejected(Error::Range), Parked] {
            let mut t = Trace::new(rule);
            for w in 1..=3 {
                t.push(Op::new(Grant(w, true), 0));
            }
            t.push(Op::new(Ins(0, "a"), 0).with(1));
            let cut = t.main();
            let evidence = t.components(cut);
            let mut m = Op::new(Seal { cut, horizon: 0 }, evidence).by(0, 0);
            if rule == Rule::Ledger {
                m.votes = t.h().members(cut)
            }
            let mut r = t.replica;
            let i = t.log.len();
            let p = if want == Late {
                Op::new(Ins(0, "x"), 0).with(2)
            } else {
                Op::new(Ins(1, "x"), 8).with(evidence).v2()
            };
            let q = Op::new(
                Del(if matches!(want, Rejected(_)) { 9 } else { 0 }, 1),
                bit(i),
            )
            .v2();
            assert_eq!(r.receive(i + 1, q.into()), New(Parked));
            let mut side = r.inventory();
            assert_eq!(side.side[&(i + 1)], Parked);
            assert_eq!(r.receive(i + 2, m.into()), New(Applied));
            r.archive = r.inventory();
            assert!(r.compact(0));
            r.online = false;
            let now = Op::new(Ins(1, "b"), 8).with(bit(i + 2)).v2();
            assert_eq!(r.receive(i + 3, now.into()), New(Applied));
            assert_eq!(r.read().unwrap().main.string(), "ab");
            if want != Parked {
                r.receive(i, p.into());
            }
            assert_eq!(r.receive(i + 1, q.into()), Duplicate(want));
            assert_eq!(r.fetch(i + 1).unwrap().op, q);
            if want == Late {
                let all = r.inventory();
                side.frames = all.frames.clone();
                assert!(!side.covers(&all));
                // Cut-only transfer would even drop the parked side below.
                let mut only = all.clone();
                only.frames.retain(|x, _| bit(*x) & cut != 0);
                only.side.clear();
                assert!(!only.covers(&all));
            }
        }
    }
}

#[test]
fn visible_bits_are_insufficient() {
    let mut t = Trace::new(Rule::Ledger);
    t.push(Op::new(Ins(0, "a"), 0));
    t.push(Op::new(Undo(1, 1), 1));
    let once = t.replica.read().unwrap().main;
    t.push(Op::new(Undo(1, 1), 1).by(2, 1));
    let twice = t.replica.read().unwrap().main;
    assert_eq!(once.text, twice.text);
    assert_ne!(once.undone, twice.undone);
    t.seal();
    t.reclaim();
    assert_eq!(t.replica.read().unwrap().main.undone[&0], 6);
}
#[test]
fn cold_adoption_and_approval() {
    // The only MAIN anchor sees no proposal. A receipt can make the
    // proposal necessary after a reload. Keep its author beside the reviewer's.
    for rule in [Rule::Dual, Rule::Ledger] {
        let mut t = Trace::new(rule);
        t.push(Op::new(Ins(0, "p"), 0).proposal().by(2, 1));
        t.push(Op::new(Grant(1, true), 1));
        for _ in 0..3 {
            t.seal();
            t.reclaim()
        }
        let obs = t.replica.read().unwrap();
        assert!(obs.anchors.values().all(|v| v.text.is_empty()));
        assert_eq!(t.h().order[0].value, Some('p'));
        let m = t.replica.epoch.last.unwrap();
        let approval = t.push(Op::new(Adopt(0), bit(m)).by(1, 2));
        assert_eq!(t.h().rows[&approval].op.author, 1);
        assert_eq!(t.replica.read().unwrap().main.text, [((0, 0), 'p', 2)]);
        t.push(Op::new(Ins(1, "q"), 1).with(bit(approval)).by(1, 2).v2());
        assert_eq!(t.replica.read().unwrap().main.string(), "pq");
        t.compare();
    }
}
#[test]
fn receipts_are_not_op_ids() {
    let mut w = Writer {
        outbox: 3,
        ..Writer::default()
    };
    let e = Request {
        key: 2,
        id: 3,
        digest: 4,
        ops: 3,
    };
    for other in [
        Request { key: 1, ..e },
        Request { ops: 1, ..e },
        Request { id: 1, ..e },
    ] {
        assert!(!w.settle(e, other, Ack::Committed, true));
    }
    assert!(w.settle(e, e, Ack::Rejected, true));
    assert_eq!(w.outbox, 0);
}
#[test]
fn late_text_and_old_control() {
    let mut r = Replica {
        rule: Rule::Dual,
        ..Replica::default()
    };
    let mut t = Trace::new(r.rule);
    t.push(Op::new(Ins(0, "x"), 0));
    t.push(Op::new(Undo(1, 1), 1));
    t.seal();
    t.seal();
    t.seal();
    t.reclaim();
    let early = Op::new(Revert(2), 2);
    let id = t.log.len();
    assert_eq!(t.offer(early), New(Late));
    // Repeat on a fresh replica from exact archived originals in isolation.
    assert_eq!(t.replica.fetch(0), None);
    t.replica.online = true;
    for i in [0, 1, id] {
        r.receive(i, t.replica.fetch(i).unwrap());
    }
    assert_eq!(r.read().unwrap().main.string(), "x");
    assert_eq!(t.replica.read().unwrap().main.string(), "");
    t.seal();
    assert_eq!(t.replica.states[&id], Late);
}
