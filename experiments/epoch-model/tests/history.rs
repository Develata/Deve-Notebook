use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    epoch::Rule,
    scenario::Trace,
    *,
};

const RULES: [Rule; 2] = [Rule::Dual, Rule::Ledger];

#[test]
fn e16_e17_and_version_guard() {
    for rule in RULES {
        let mut t = Trace::new(rule);
        t.push(Op::new(Ins(0, "x"), 0));
        let m1 = t.seal();
        let y = t.push(Op::new(Ins(1, "y"), 1).with(bit(m1)).v2());
        let u = t.push(Op::new(Undo(1, 1), bit(y)).v2());
        let m2 = t.seal();
        t.reclaim();
        let r = t.push(Op::new(Revert(bit(u)), bit(u)).with(bit(m2)).v2());
        let view = t.replica.read().unwrap().main;
        assert_eq!(view.string(), "y");
        assert_eq!(view.controls[&u], (1, 1));
        assert_eq!(view.controls[&r], (1, bit(y)));
        let v = t.seal();
        t.seal();
        t.reclaim();
        assert_eq!(t.replica.read().unwrap().main, view);
        let frozen = Op::new(Revert(bit(u)), bit(r)).with(bit(v)).v2();
        assert_eq!(t.offer(frozen), New(Rejected(Error::InvalidRevert)));
        t.compare();
        let mut q = Trace::new(rule);
        q.push(Op::new(Ins(0, "x"), 0));
        q.push(Op::new(Undo(1, 1), 1));
        q.seal();
        let m = q.seal();
        q.seal();
        q.reclaim();
        let g = q.push(Op::new(Grant(1, true), bit(q.replica.epoch.last.unwrap())).v2());
        let old = Op::new(Revert(2), 2);
        assert_eq!(q.offer(old), New(Late));
        assert_eq!(q.offer(old.with(bit(g))), New(Rejected(Error::Version)));
        assert_eq!(
            q.offer(old.with(bit(m)).v2()),
            New(Rejected(Error::InvalidRevert))
        );
        q.compare();
    }
}
#[test]
fn mixed_batch_checks_even_frozen_rights() {
    for rule in RULES {
        let mut t = Trace::new(rule);
        t.push(Op::new(Grant(1, false), 0));
        t.push(Op::new(Ins(0, "x"), 0));
        t.push(Op::new(Undo(1, 1), 2).by(2, 1));
        let m = t.seal();
        let y = t.push(Op::new(Ins(0, "y"), 4).by(1, 2).with(bit(m)).v2());
        let u = t.push(Op::new(Undo(1, 2), bit(y)).v2());
        let m = t.seal();
        t.reclaim();
        let both = Op::new(Revert(4 | bit(u)), bit(u)).with(bit(m)).v2();
        assert_eq!(t.offer(both.under(0)), New(Rejected(Error::Unauthorized)));
        let r = t.push(both);
        assert!(t.h().rows[&r].any);
        assert_eq!(
            t.offer(Op::new(Revert(bit(r)), bit(r)).under(0).v2()),
            New(Rejected(Error::Unauthorized))
        );
        assert_eq!(t.replica.read().unwrap().main.string(), "y");
        t.compare();
    }
}
#[test]
fn original_coverage() {
    for rule in RULES {
        let mut t = Trace::new(rule);
        t.push(Op::new(Ins(0, "a"), 0));
        t.push(Op::new(Undo(1, 1), 1));
        t.push(Op::new(Ins(0, "b"), 0));
        t.push(Op::new(Revert(2), 6));
        let m = t.seal();
        t.reclaim();
        t.push(Op::new(Revert(8), 8).with(bit(m)).v2());
        assert_eq!(t.replica.read().unwrap().main.string(), "b");
        t.compare();
    }
}
#[test]
fn frozen_delete_and_active_delete() {
    for rule in RULES {
        let mut q = Trace::new(rule);
        q.push(Op::new(Ins(0, "x"), 0));
        q.push(Op::new(Del(0, 1), 1).by(1, 2));
        q.push(Op::new(Del(0, 1), 1).by(2, 2));
        let evidence = q.components(7);
        q.push(Op::new(Seal { cut: 7, horizon: 3 }, evidence).by(0, 0));
        let m = q.seal();
        q.reclaim();
        // M2 would also freeze the live delete. Use only the first seal
        // to exercise the mixed horizon, then the same control before M2.
        let floor = q.replica.epoch.stable;
        assert_eq!(floor, 3);
        let a = ids(q.log[m].deps()).next().unwrap();
        q.push(Op::new(Undo(2, 2), 6).with(bit(a)).v2());
        assert_eq!(q.replica.read().unwrap().main.string(), "");
        q.compare();
    }
}
#[test]
fn proposal_reuse() {
    for rule in RULES {
        let mut t = Trace::new(rule);
        t.push(Op::new(Ins(0, "p"), 0).proposal().by(2, 1));
        // A proposal head cannot itself be a MAIN anchor head (B5).
        assert_eq!(
            t.offer(Op::new(Anchor(1, None), 1)),
            New(Rejected(Error::Anchor))
        );
        t.push(Op::new(Anchor(1, None), 1).proposal());
        let m = t.seal();
        t.reclaim();
        assert_eq!(t.replica.read().unwrap().main.string(), "");
        t.push(Op::new(Ins(0, "m"), 0).with(bit(m)).v2());
        t.push(Op::new(Adopt(0), bit(m)).by(1, 1));
        let v = t.replica.read().unwrap().main;
        assert_eq!(v.string(), "pm");
        assert_eq!(v.text[0], ((0, 0), 'p', 2));
        t.compare();
    }
}
