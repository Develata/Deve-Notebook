use epoch_model::{Kind::*, manual::*, replay::Hot, *};

fn history(ops: &[Op]) -> Hot {
    let mut h = Hot::default();
    for &op in ops {
        h.push(op).unwrap();
    }
    h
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
