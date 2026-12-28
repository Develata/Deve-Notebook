use epoch_model::{
    Kind::*,
    delivery::{Reply::*, State::*},
    manual::*,
    replay::Hot,
    search::manual::Pair,
    *,
};

fn history(ops: &[Op]) -> Hot {
    let mut h = Hot::default();
    for &op in ops {
        h.push(op).unwrap();
    }
    h
}

#[test]
fn reload_without_originals_or_hidden_cells() {
    // Histories 1 and 9. The old name pins b. A newer name and the
    // suffix must work even though the start has no cell for b.
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "abλ"), 0).by(2, 1));
    p.push(Op::new(Anchor(1, None), 1));
    p.push(Op::new(Del(1, 1), 1));
    p.push(Op::new(Ins(1, "c"), 4).by(1, 2));
    p.push(Op::new(Grant(1, false), 1)); // auth can depend on C
    p.push(Op::new(Move(None, ROOT, "doc"), 0).with(16).under(4));
    let first = p.cut(5);
    assert_eq!(first.image().order.len(), 2);
    assert_eq!(first.image().order[1].id, (0, 2));
    assert!(first.image().rows[&2].targets.is_empty());
    assert_eq!(p.trace.h().view(13).string(), "acλ");
    let frames = &p.trace.replica.local;
    assert!(first.join(7, first.image(), frames).is_none());
    let mut corrupt = first.image().clone();
    corrupt.order[0].value = Some('z');
    assert_eq!(corrupt.view(5).string(), "zλ");
    assert!(first.join(6, &corrupt, frames).is_none());
    corrupt = first.image().clone();
    corrupt.rows.get_mut(&0).unwrap().op.author = 1;
    assert_eq!(corrupt.view(5).string(), "aλ");
    assert!(first.join(6, &corrupt, frames).is_none());
    let mut missing = frames.clone();
    missing.remove(&3);
    assert!(first.join(6, first.image(), &missing).is_none());
    let mut bad = frames.clone();
    bad.get_mut(&4).unwrap().sig = 0;
    assert!(first.join(6, first.image(), &bad).is_none());
    let alias = p.push(Op::new(Anchor(1, Some(1)), 64));
    assert_eq!(
        p.offer(Op::new(Anchor(1, None), 64).v2()),
        New(Rejected(Error::Anchor))
    );
    assert_eq!(p.offer(Op::new(Anchor(1, None), 1)), New(Pending));
    assert_eq!(
        p.offer(Op::new(Anchor(1, Some(alias)), 192)),
        New(Rejected(Error::Anchor))
    );
    assert_eq!(
        p.offer(Op::new(Undo(1, 1), 8).with(64).v2()),
        New(Rejected(Error::EmptyUndo))
    );
    let edit = p.push(Op::new(Ins(3, "!"), 9).with(64).under(4).v2());
    let second = p.cut(13 | bit(edit));
    let obs = p.trace.replica.read().unwrap();
    assert_eq!(obs.main.string(), "acλ!");
    assert_eq!(obs.anchors[&alias].string(), "abλ");
    assert_eq!(obs.main.tree[&5].1, "doc");
    assert!(!first.install(&mut p.trace.replica, true));
    assert_eq!(second.image().view(second.image().all).string(), "acλ!");
}

#[test]
fn late_work_is_quarantined_even_through_auth() {
    // History 2. Preserve the denied copy and all dependents, including
    // through another grant. A text cut does not seal the tree.
    let mut p = Pair::default();
    p.push(Op::new(Grant(1, false), 0));
    p.push(Op::new(Ins(0, "x"), 0).with(1).under(0));
    p.push(Op::new(Revoke(0), 1));
    p.push(Op::new(Grant(1, true), 4));
    p.cut(2);
    let old = Op::new(Ins(1, "s"), 2).under(0);
    assert_eq!(p.offer(old), New(Pending));
    assert_eq!(p.deliver(5), Duplicate(Pending));
    assert_eq!(p.offer(Op::new(Ins(0, "z"), 2).with(48).v2()), New(Parked));
    assert_eq!(p.offer(Op::new(Ins(0, "s"), 0).with(16).v2()), New(Pending));
    assert_eq!(
        p.offer(old.with(16).v2()),
        New(Rejected(Error::Unauthorized))
    );
    assert_eq!(p.offer(old.with(16)), New(Rejected(Error::Version)));
    p.push(Op::new(Ins(1, "y"), 2).with(16).under(3).v2());
    p.push(Op::new(Move(None, ROOT, "ok"), 0).with(1).under(0));
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "xy");
    p.cut(2 | bit(10));
    assert_eq!(p.deliver(6), Duplicate(Parked));
    assert_eq!(p.trace.replica.fetch(5).unwrap().op, old);
}

#[test]
fn mixed_rights_and_frozen_chain() {
    let mut p = Pair::default();
    p.push(Op::new(Grant(1, false), 0));
    p.push(Op::new(Ins(0, "x"), 0));
    p.push(Op::new(Undo(1, 1), 2).by(2, 1));
    p.cut(6);
    assert_eq!(
        p.offer(Op::new(Revert(4), 4).with(8).v2()),
        New(Rejected(Error::InvalidRevert))
    );
    p.push(Op::new(Ins(0, "y"), 4).with(8).v2());
    p.push(Op::new(Undo(1, 1), 32).v2());
    assert_eq!(p.trace.h().rows[&6].reach, 32);
    let both = Op::new(Revert(4 | 64), 64).v2();
    assert_eq!(p.offer(both.under(0)), New(Rejected(Error::Unauthorized)));
    p.push(both);
    assert!(p.trace.h().rows[&8].any);
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "y");
    let cancel = Op::new(Revert(256), 256).v2();
    assert_eq!(p.offer(cancel.under(0)), New(Rejected(Error::Unauthorized)));
    p.push(cancel);
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "");
    p.cut(p.trace.h().in_dag(p.trace.main(), Dag::Text));
}

#[test]
fn replay_order_and_critical_versions() {
    let h = history(&[
        Op::new(Ins(0, "a"), 0),
        Op::new(Ins(1, "x"), 1),
        Op::new(Ins(1, "y"), 1),
        Op::new(Ins(3, "m"), 6),
        Op::new(Ins(4, "n"), 8),
    ]);
    assert_eq!(latest(&h, 0, 3), Some(1));
    assert_eq!(latest(&h, 1, 3), None);
    assert_eq!(latest(&h, 1, 7), Some(7)); // both heads also qualify
    assert_eq!(latest(&h, 1, 15), Some(15));
    assert!(!critical(&h, 2));
    assert!(!critical(&h, 3));
    assert_eq!(latest(&h, 15, 7), None);

    // History 3. A ledger-only test admits a stale delete. A smaller
    // witness is just two concurrent inserts at zero, replayed serially.
    let mut h = history(&[
        Op::new(Ins(0, "ab"), 0),
        Op::new(Ins(0, "X"), 1),
        Op::new(Del(1, 1), 1).with(2),
    ]);
    assert_eq!(h.rows[&2].ledger, 3);
    assert_eq!(latest(&h, 0, 3), Some(1));
    assert_eq!(h.view(7).string(), "Xa");
    h.push(Op::new(Del(1, 1), 3)).unwrap();
    assert_eq!(h.view(11).string(), "Xb");
    let mut pair = history(&[Op::new(Ins(0, "a"), 0), Op::new(Ins(0, "b"), 0)]);
    assert_eq!(pair.view(3).string(), "ab");
    pair.push(Op::new(Ins(0, "b"), 1)).unwrap();
    assert_eq!(pair.view(5).string(), "ba");
}

#[test]
fn critical_alone_loses_an_existing_undo() {
    // Histories 4, 5 and 9. Even if a later Revert removes the
    // difference at the tip, the version at the undo is still readable.
    let h = history(&[
        Op::new(Ins(0, "ab"), 0),
        Op::new(Del(1, 1), 1).by(1, 2),
        Op::new(Ins(1, "c"), 2),
        Op::new(Undo(1, 2), 4),
        Op::new(Revert(8), 8),
    ]);
    assert!(critical(&h, 3));
    assert_eq!(crossing(&h, 3), 24);
    assert_eq!(latest(&h, 0, 3), Some(1));
    assert_eq!(h.view(15).string(), "acb");
    assert_eq!(h.view(31).string(), "ac");
    let mixed = history(&[
        Op::new(Ins(0, "x"), 0),
        Op::new(Ins(1, "y"), 1),
        Op::new(Undo(1, 1), 2),
    ]);
    assert!(critical(&mixed, 1));
    assert_eq!(mixed.rows[&2].reach, 3);
    assert_eq!(latest(&mixed, 0, 1), None);
    assert_eq!(latest(&mixed, 0, 7), Some(7));
}

#[test]
fn bytes_do_not_round_up() {
    let h = history(&[
        Op::new(Ins(0, "a"), 0),
        Op::new(Ins(1, "b"), 1),
        Op::new(Ins(2, "c"), 2),
        Op::new(Ins(3, "d"), 4),
    ]);
    assert_eq!(half(&h, 0, &[8, 1, 1, 1]), None);
    assert_eq!(half(&h, 1, &[8, 1, 1, 1]), Some(3));
    assert_eq!(half(&h, 0, &[1, 1, 1, 7]), Some(7));
    let mut fork = Hot::default();
    for _ in 0..128 {
        fork.push(Op::new(Ins(0, "a"), 0)).unwrap();
    }
    assert_eq!(half(&fork, 0, &[1; 128]), None);
    assert_eq!(latest(&fork, 0, fork.all), Some(fork.all));
    let proposal = history(&[
        Op::new(Ins(0, "p"), 0).proposal(),
        Op::new(Grant(1, true), 1),
    ]);
    assert_eq!(latest(&proposal, 0, 1), None);
}

#[test]
fn delayed_parent_and_decision_arrive_in_either_order() {
    // A peer can have an entire signed suffix parked when the current
    // decision is installed. Rebuilding the start must wake it exactly once.
    for early in [false, true] {
        let mut p = Pair::default();
        p.push(Op::new(Ins(0, "a"), 0));
        let child = Op::new(Ins(1, "b"), 1).with(2).v2();
        if early {
            p.cut_with(1, &[child]);
            assert_eq!(p.deliver(2), Duplicate(Applied));
        } else {
            p.cut(1);
            p.push(child);
        }
        assert_eq!(p.trace.replica.read().unwrap().main.string(), "ab");
    }
}

#[test]
fn missing_suffix_and_old_range_have_distinct_answers() {
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "λ"), 0).by(2, 1));
    p.push(Op::new(Del(0, 1), 1));
    let start = p.cut(3);
    let old = Op::new(Undo(1, 1), 2);
    // If W had included this control, a critical-only cut would lose λ.
    let mut broken = start.image().clone();
    broken.add(2, old).unwrap();
    let raw = history(&[p.trace.log[0], p.trace.log[1], old]);
    assert_eq!(broken.view(7).string(), "");
    assert_eq!(raw.view(7).text, [((0, 0), 'λ', 2)]);
    assert_ne!(broken.view(7), raw.view(7));
    assert_eq!(crossing(&raw, 3), 4);
    let invalid = Op::new(Del(1, 1), 1);
    let mut v1 = history(&p.trace.log[..2]);
    assert_eq!(v1.add(3, invalid), Err(Error::Range));
    assert_eq!(p.offer(invalid), New(Pending));
    assert_eq!(p.offer(old), New(Pending));
    assert_eq!(p.offer(old.with(4).v2()), New(Rejected(Error::EmptyUndo)));
    // A grant can reach the decision. Control filtering must follow it.
    p.push(Op::new(Grant(1, false), 4).v2());
    assert_eq!(
        p.offer(old.with(64).v2().under(6)),
        New(Rejected(Error::EmptyUndo))
    );
    assert_eq!(
        p.offer(old.with(64).under(6)),
        New(Rejected(Error::Version))
    );
    assert_eq!(p.offer(Op::new(Ins(0, "n"), 2).with(64).v2()), New(Applied));
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "n");
}

#[test]
fn old_tree_and_hidden_proposal_remain_owned() {
    // History 3. No floor on moves. Even an old parent reached across
    // a cut can win or lose only by the original move ordering.
    let mut p = Pair::default();
    p.push(Op::new(Move(None, ROOT, "new"), 0));
    p.push(Op::new(Move(Some(0), ROOT, "two"), 1));
    p.push(Op::new(Move(Some(0), ROOT, "sealed"), 2));
    p.push(Op::new(Ins(0, "ab"), 0));
    p.push(Op::new(Ins(0, "X"), 8));
    p.cut(24);
    p.push(Op::new(Move(Some(0), ROOT, "low"), 1).with(32).v2());
    assert_eq!(p.offer(Op::new(Del(1, 1), 8).with(32).v2()), New(Pending));
    assert_eq!(p.trace.replica.read().unwrap().main.tree[&0].1, "sealed");
    // History 8. The next cut cannot subsume a proposal, even behind
    // an authorization edge, while a reuse can still expose its source.
    p.push(Op::new(Ins(0, "p"), 16).by(2, 1).proposal().with(32).v2());
    p.push(Op::new(Grant(1, true), 256).v2());
    p.push(Op::new(Ins(0, "q"), 16).with(32).v2());
    assert!(Decision::issue(&p.full, 11, 24 | bit(10)).is_none());
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "qXab");
    p.push(Op::new(Adopt(8), 512));
    assert_eq!(
        p.trace.replica.read().unwrap().main.text[0],
        ((8, 0), 'p', 2)
    );
}

#[test]
fn ordinary_input_cannot_install_a_cut() {
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "x"), 0));
    let fake = Op::new(Seal { cut: 1, horizon: 1 }, 1);
    assert_eq!(p.offer(fake), New(Rejected(Error::Unauthorized)));
    assert_eq!(p.offer(fake.by(0, 0)), New(Rejected(Error::Unauthorized)));
    p.trace.replica.fork = 6;
    assert!(Decision::issue(&p.trace.replica, 3, 1).is_none());
    assert!(p.trace.replica.fetch(0).is_some());
}

#[test]
fn parallel_deletes_and_frozen_effects() {
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "a"), 0));
    p.push(Op::new(Del(0, 1), 1).by(1, 2));
    p.push(Op::new(Del(0, 1), 1).by(2, 2));
    assert_eq!(latest(p.trace.h(), 0, 3), Some(1));
    p.cut(1);
    p.push(Op::new(Undo(2, 2), 6).with(8).v2());
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "");
    p.push(Op::new(Undo(1, 2), 16).v2());
    assert_eq!(p.trace.replica.read().unwrap().main.string(), "a");
    p.cut(7 | 16 | 32);
    let obs = p.trace.replica.read().unwrap();
    assert_eq!(obs.main.undone[&1], 32);
    assert_eq!(obs.main.undone[&2], 16);
    let both = Op::new(Revert(48), 32).with(64).v2();
    assert_eq!(p.offer(both), New(Rejected(Error::InvalidRevert)));
}

#[test]
fn count_one_paper_layout() {
    // Group admitted MAIN rows by document. Signer, author, grant and
    // both exact edge lists remain. Charge scalar origins separately.
    let header = 32 + 2 + 1 + 3 * 32 + 16 + 2 * 4;
    let edges = 2 * 32;
    let old = 41 + 1 + 4 + 141 + 32 + 32 + edges + 8 + 64;
    let kept = header + edges;
    let one = 32 + 4 + 1;
    assert_eq!((old + 1, kept, kept + one), (388, 219, 256));
    // No saving guarantee even before anchors or requests.
    assert!(kept + 5 * one > old + 5);
}

#[test]
fn a_name_outside_its_past_never_depends_on_local_arrival() {
    let mut p = Pair::default();
    p.push(Op::new(Ins(0, "a"), 0));
    p.cut(1);
    p.trace.log.extend([
        Op::new(Ins(1, "b"), 1).with(2).v2(),
        Op::new(Anchor(4, None), 1),
    ]);
    let mut reverse = p.clone();
    assert_eq!(reverse.deliver(3), New(Rejected(Error::Anchor)));
    reverse.deliver(2);
    p.deliver(2);
    assert_eq!(p.deliver(3), New(Rejected(Error::Anchor)));
    assert_eq!(p.full.states, reverse.full.states);
}
