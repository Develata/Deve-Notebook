use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    epoch::*,
    scenario::Trace,
    *,
};

#[test]
fn walk() {
    let mut t = Trace::new(Rule::Dual);
    for w in 1..=3 {
        t.push(Op::new(Grant(w, true), 0));
    }
    t.push(Op::new(Revoke(2), 4));
    t.push(Op::new(Ins(0, "ab"), 0).with(1).under(0));
    t.push(Op::new(Del(1, 1), 16).by(1, 2));
    let f1 = t.main();
    assert_eq!(t.h().heads(f1), 2 | 8 | 32);
    let m1 = t.seal();
    t.reclaim();
    let b = ids(t.log[m1].deps())
        .find(|&i| t.log[i].kind == Barrier)
        .unwrap();
    let c = t.push(Op::new(Ins(1, "c"), 32).v2().with(bit(b)));
    assert_eq!(
        t.h().order.iter().map(|x| x.id).collect::<Vec<_>>(),
        [(4, 0), (c, 0), (4, 1)]
    );
    let u = t.push(Op::new(Undo(1, 2), bit(c)).v2().with(bit(m1)));
    let f2 = t.main();
    assert_eq!(t.h().heads(f2), bit(u));
    assert_eq!((f2 & !f1).count_ones(), 7);
    let bad = bit(u) | bit(m1);
    assert_eq!(
        t.offer(Op::new(Anchor(bad, None), bad).v2()),
        New(Rejected(Error::Anchor))
    );
    assert_eq!(
        t.offer(Op::new(Ins(0, "x"), 16).by(3, 1).with(4).under(2)),
        New(Late)
    );
    let m2 = t.seal();
    t.reclaim();
    assert_eq!(t.replica.epoch.stable, 0);
    let v = t.replica.read().unwrap();
    assert_eq!(v.main.string(), "acb");
    assert_eq!(
        v.anchors.values().map(View::string).collect::<Vec<_>>(),
        ["a", "acb"]
    );
    for (kind, err) in [
        (Undo(1, 2), Error::EmptyUndo),
        (Revert(bit(u)), Error::InvalidRevert),
    ] {
        assert_eq!(
            t.offer(Op::new(kind, bit(u)).with(bit(m2)).v2()),
            New(Rejected(err))
        );
    }
    t.seal();
    t.reclaim();
    assert_eq!(t.replica.epoch.stable, f1);
    assert_eq!(t.replica.read().unwrap().main.undone[&5], bit(u));
}
fn erased(by_delete: bool) -> Trace {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Ins(0, "λ"), 0).by(2, 1));
    t.push(Op::new(if by_delete { Del(0, 1) } else { Undo(2, 1) }, 1).by(1, 2));
    t.push(Op::new(Grant(1, true), 0));
    t.seal();
    t
}
#[test]
fn r3_and_lag() {
    for del in [true, false] {
        let mut t = erased(del);
        t.replica.fault = Fault::DropRestorable;
        let mut lost = t.replica.snapshot(0);
        let m1 = t.replica.epoch.last.unwrap();
        let restore = Op::new(if del { Undo(1, 2) } else { Revert(2) }, 2)
            .with(bit(m1))
            .v2();
        t.replica.fault = Fault::None;
        t.reclaim();
        let mut good = t.clone();
        let j = good.push(restore);
        good.compare();
        assert_eq!(good.replica.read().unwrap().main.text, [((0, 0), 'λ', 2)]);
        lost.add(j, restore).unwrap();
        assert_eq!(lost.visible_ids(lost.all), [(0, 0)]);
        assert_eq!(lost.order[0].value, None);
        let m2 = t.seal();
        let barrier = ids(t.log[m2].deps())
            .find(|&i| t.log[i].kind == Barrier)
            .unwrap();
        t.replica.fault = Fault::NoLag;
        let mut mutant = t.replica.snapshot(0);
        assert_eq!(mutant.order[0].value, None);
        t.replica.fault = Fault::None;
        t.reclaim();
        let action = Op::new(if del { Undo(1, 2) } else { Revert(2) }, 2)
            .with(bit(barrier))
            .v2();
        let i = t.push(action);
        mutant.add(i, action).unwrap();
        assert!(mutant.visible_ids(mutant.all).contains(&(0, 0)));
        t.compare();
        assert_eq!(t.replica.read().unwrap().main.text, [((0, 0), 'λ', 2)]);
    }
}
#[test]
fn actual_reclaim_and_anchors() {
    let mut t = erased(true);
    t.seal();
    let m = t.seal();
    assert_eq!(t.replica.snapshot(1).order[0].value, Some('λ'));
    t.reclaim();
    assert_eq!(t.h().order[0].value, None);
    let first = Op::new(Anchor(1, None), 1);
    assert_eq!(t.offer(first), New(Late));
    assert_eq!(
        t.offer(Op::new(Anchor(1, None), bit(m)).v2()),
        New(Rejected(Error::Anchor))
    );
    // An invalid position still fails on the original, now cold, parent view.
    assert_eq!(t.offer(Op::new(Del(1, 1), 1)), New(Rejected(Error::Range)));
    assert_eq!(t.offer(Op::new(Del(0, 1), 1)), New(Late));
    t.push(Op::new(Ins(0, "y"), 2).with(bit(m)).v2());
    t.compare();
    let mut a = Trace::new(Rule::Dual);
    a.push(Op::new(Ins(0, "a"), 0));
    a.push(Op::new(Anchor(1, None), 1));
    a.push(Op::new(Del(0, 1), 1));
    a.push(Op::new(Anchor(4, None), 4));
    a.seal();
    a.seal();
    let m = a.seal();
    a.reclaim();
    let alias = a.push(Op::new(Anchor(1, Some(1)), bit(m)).v2());
    assert_eq!(a.replica.read().unwrap().anchors[&alias].string(), "a");
    assert_eq!(
        a.offer(Op::new(Anchor(1, Some(3)), bit(m)).v2()),
        New(Rejected(Error::Anchor))
    );
    a.compare();
}
#[test]
fn tree_floor_and_creation() {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Move(None, ROOT, "new"), 0));
    t.push(Op::new(Move(Some(0), ROOT, "two"), 1));
    t.push(Op::new(Move(Some(0), ROOT, "sealed"), 2));
    let m = t.seal();
    t.reclaim();
    let low = Op::new(Move(Some(0), ROOT, "low"), 1).with(bit(m)).v2();
    let mut bad = t.clone();
    bad.replica.fault = Fault::NoReplay;
    let i = bad.push(low);
    assert!(bad.h().rows[&i].height < bad.h().rows[&2].height);
    assert_eq!(t.offer(low), New(Late));
    let x = t.push(Op::new(Undo(1, 1), 5).tree().with(bit(m)).v2());
    assert!(t.replica.read().unwrap().main.tree.is_empty());
    for (n, want) in [(1, Rejected(Error::UnknownNode)), (0, Applied)] {
        assert_eq!(
            t.offer(Op::new(Move(Some(n), ROOT, "newer"), bit(x)).v2()),
            New(want)
        );
    }
    t.compare();
    let mut a = Trace::new(Rule::Dual);
    for _ in 0..2 {
        a.push(Op::new(Move(None, ROOT, "node"), 0));
    }
    let m = a.seal();
    assert_eq!(
        a.offer(Op::new(Move(Some(0), ROOT, "x"), 1).with(bit(m)).v2()),
        New(Late)
    );
}
#[test]
fn evidence_and_late() {
    let mut t = Trace::new(Rule::Dual);
    t.push(Op::new(Grant(1, true), 0));
    t.push(Op::new(Ins(0, "a"), 0).with(1));
    let a = t.push(Op::new(Anchor(2, None), 2).v2());
    let b = t.push(Op::new(Barrier, 3));
    let r = t.push(Op::new(Receipt, 2).by(ARCHIVIST, 0));
    let seal = |deps| Op::new(Seal { cut: 3, horizon: 0 }, deps).by(0, 0);
    let bad = seal(bit(a) | bit(b) | bit(r));
    let mut broken = t.clone();
    broken.replica.fault = Fault::WrongHeads;
    broken.push(bad);
    assert_eq!(t.offer(bad), New(Rejected(Error::Structure)));
    let good = t.push(Op::new(Barrier, 2));
    let dangling = t.push(Op::new(Receipt, 1).by(ARCHIVIST, 0));
    let valid = bit(a) | bit(good) | bit(r);
    for d in [valid | bit(dangling), bit(a) | bit(good) | bit(dangling)] {
        assert_eq!(t.clone().offer(seal(d)), New(Rejected(Error::Dependency)));
    }
    let mut extra = t.clone();
    extra.replica.fault = Fault::SkipEvidence;
    let m = extra.log.len();
    assert_eq!(extra.offer(seal(valid | bit(dangling))), New(Late));
    assert_eq!(extra.main() & bit(m), 0);
    assert_eq!(
        t.clone().offer(seal(valid).by(1, 0)),
        New(Rejected(Error::Unauthorized))
    );
    let m = t.push(seal(valid));
    let stale = Op::new(Ins(0, "x"), 0).by(2, 1);
    let mut applied = t.clone();
    applied.replica.fault = Fault::ApplyLate;
    applied.push(stale);
    assert_eq!(applied.replica.read().unwrap().main.string(), "ax");
    let x = t.log.len();
    assert_eq!(t.offer(stale), New(Late));
    assert_eq!(t.replica.fetch(x).unwrap().op, stale);
    assert_eq!(t.replica.read().unwrap().main.string(), "a");
    let child = Op::new(Ins(0, "y"), 2).with(bit(m) | bit(x)).v2();
    let mut direct = t.clone();
    direct.replica.fault = Fault::NoClosure;
    direct.push(child);
    assert_eq!(t.offer(child), New(Late));
    let f = t.h().all;
    let heads = t.h().heads(f);
    let mut e = 0;
    for o in [
        Op::new(Anchor(heads, None), heads).v2(),
        Op::new(Barrier, heads),
        Op::new(Receipt, heads).by(ARCHIVIST, 0),
    ] {
        e |= bit(t.log.len());
        assert_eq!(t.offer(o), New(Late));
    }
    let wash = Op::new(Seal { cut: f, horizon: 3 }, e).by(0, 0);
    assert_eq!(t.clone().offer(wash), New(Rejected(Error::Structure)));
    t.replica.fault = Fault::Reopen;
    t.push(wash);
    assert_ne!(t.main() & bit(x), 0);
}
