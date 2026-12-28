//! Challenges to the two proposed reductions, on the old semantics.
use epoch_model::{Kind::*, manual::*, replay::Hot, *};

#[test]
fn replay_coverage_alone_does_not_protect_displayed_work() {
    let mut h = Hot::default();
    h.push(Op::new(Ins(0, "λ"), 0)).unwrap();
    h.push(Op::new(Del(0, 1), 1).by(1, 2)).unwrap();
    let w = h.all;
    assert_eq!(latest(&h, 0, w), Some(w));
    // An excluded key (or a promise breaker) passes the proposed (b).
    h.push(Op::new(Undo(1, 2), 2).by(2, 3)).unwrap();
    assert_eq!(h.rows[&2].replay, w);
    assert_eq!(h.view(h.all).string(), "λ");
    assert_eq!(crossing(&h, w), 4);
    assert_eq!(h.view(w).string(), "");
    // A child would even point at a character absent from the start.
    h.push(Op::new(Del(0, 1), 4)).unwrap();
    assert_eq!(h.rows[&3].targets, [(0, 0)]);
}

#[test]
fn a_temporary_floor_changes_the_meaning_when_the_cut_shrinks() {
    let mut h = Hot::default();
    h.push(Op::new(Ins(0, "a"), 0)).unwrap();
    h.push(Op::new(Ins(1, "b"), 1)).unwrap();
    let ask = h.all;
    let mut local = h.clone();
    // Model applying a provisional filter to an undo of one intent.
    local.push(Op::new(Ins(2, "c"), 2)).unwrap();
    local.push(Op::new(Undo(1, 1), 4)).unwrap();
    let raw = local.rows[&3].reach;
    local.rows.get_mut(&3).unwrap().reach = raw & !ask;
    assert_eq!(local.view(local.all).string(), "ab");

    // In another report z forks after a. The new floor is just a.
    h.add(4, Op::new(Ins(1, "z"), 1).by(2, 2)).unwrap();
    let c = latest(&h, 0, ask).unwrap();
    assert_eq!(c, 1);
    local.rows.get_mut(&3).unwrap().reach = raw & !c;
    assert_eq!(local.view(local.all).string(), "a"); // b vanishes
    assert_eq!(raw & ask, 3);
}

#[test]
fn ids_and_heads_cannot_authorize_a_mixed_revert() {
    let prefix = |author| {
        let mut h = Hot::default();
        h.push(Op::new(Grant(1, false), 0)).unwrap();
        h.push(Op::new(Ins(0, "x"), 0).by(author, 1)).unwrap();
        h.push(Op::new(Undo(author, 1), 2)).unwrap();
        h.push(Op::new(Ins(0, "a"), 4)).unwrap();
        let c = 14;
        h.push(Op::new(Seal { cut: c, horizon: c }, 9)).unwrap();
        h.push(Op::new(Ins(1, "b"), 8).with(16).v2()).unwrap();
        h.push(Op::new(Undo(1, 1), 32).v2()).unwrap();
        h
    };
    let mix = Op::new(Revert(4 | 64), 64).under(0).v2();
    let mut wide = prefix(2);
    let mut own = prefix(1);
    assert_eq!(wide.view(14).text, own.view(14).text);
    assert_eq!(wide.push(mix), Err(Error::Unauthorized));
    wide.rows.get_mut(&2).unwrap().any = false;
    assert!(wide.push(mix).is_ok()); // guessing OWN admits it
    assert!(own.push(mix).is_ok()); // blanket refusal loses a valid undo
}
