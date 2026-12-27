use super::*;
use deve_ledger::store::{QueryKind, StoreError};
use deve_model::{Anchor, IntentId, NodeId, NodeKind, NodeRef, TreeMove};
use redb::{Database, TableDefinition, WriteTransaction};

pub(super) fn edit_file(dir: &Directory, edit: impl FnOnce(&WriteTransaction)) {
    // This edit models what a writer could commit through redb alone.
    let sums = dir.0.join("ledger.sums");
    if sums.try_exists().unwrap() {
        std::fs::remove_file(sums).unwrap();
    }
    let db = Database::open(dir.0.join("ledger.redb")).unwrap();
    let txn = db.begin_write().unwrap();
    edit(&txn);
    txn.commit().unwrap();
    db.close().unwrap();
}

#[test]
fn group_c_revocations_first_position_and_range_counts() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    setup(&mut db, &w);
    let rev1 = w.get("rv1");
    let query = edit(&w, 8800, &[], &[rev1.id]);
    db.set_a3_counting(true);
    assert!(
        !db.test_read()
            .unwrap()
            .test_revoked(w.id("c0"), &w.get("c0").op, w.id("g1"))
            .unwrap()
    );
    let zero = db.take_a3_counters();
    assert_eq!(zero.queries[0].work.probes, 0);
    assert_eq!(zero.queries[0].work.revocation_rows, 0);
    admit(&mut db, rev1);

    let make = |intent, parent| {
        let mut op = rev1.op.clone();
        op.intent = IntentId::from_u64(intent);
        op.parents = [parent].into();
        signed(op, "R")
    };
    let rev2 = make(8801, rev1.id);
    admit(&mut db, &rev2);
    assert_eq!(db.table_rows("reach_L_revoke").unwrap().len(), 1);
    assert_eq!(
        u64_at(&db.table_rows("reach_L_revoke").unwrap()[0].1, 1),
        rows(&db, 0)[&rev1.id].pos
    );
    db.take_a3_counters();
    assert!(
        db.test_read()
            .unwrap()
            .test_revoked(query.id, &query.op, w.id("g1"))
            .unwrap()
    );
    assert_eq!(db.take_a3_counters().queries[0].work.probes, 1);

    let fork = make(8802, w.id("g1"));
    admit(&mut db, &fork);
    assert_eq!(db.table_rows("reach_L_revoke").unwrap().len(), 2);
    let q = edit(&w, 8803, &[], &[fork.id]);
    db.take_a3_counters();
    assert!(
        db.test_read()
            .unwrap()
            .test_revoked(q.id, &q.op, w.id("g1"))
            .unwrap()
    );
    let c = db.take_a3_counters();
    let work = c.queries[0].work;
    assert_eq!(work.revocation_rows, 2);
    assert_eq!(work.probes, 2);
    assert!(work.node_rows > 0);
    println!("C revocation r=2 {work:?}");
}

#[test]
fn group_c_anchor_shortcut_and_entry_scan_win() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    for name in ["g1", "g2"] {
        admit(&mut db, w.get(name));
    }
    db.set_a3_counting(true);
    let frontier: Frontier = [w.id("g1"), w.id("g2")].into();
    let mut op = w.get("AN1").op.clone();
    op.auth_deps = [w.id("g2")].into();
    op.parents = [w.id("g1")].into();
    op.payload = Payload::Anchor(Anchor {
        name: "two roots".into(),
        message: String::new(),
        frontier: frontier.clone(),
    });
    let anchor = signed(op, "D1");
    admit(&mut db, &anchor);
    let counted = db.take_a3_counters();
    for query in counted
        .queries
        .iter()
        .filter(|q| q.kind == QueryKind::AnchorPast)
    {
        assert_eq!(
            (query.work.probes, query.work.node_rows, query.work.op_rows),
            (0, 0, 1)
        );
    }
    let chosen = counted
        .queries
        .iter()
        .find(|q| q.kind == QueryKind::Antichain)
        .unwrap()
        .work;
    assert_eq!(chosen.scan, Some(true));
    assert_eq!(
        (
            chosen.literal_lookups,
            chosen.scan_entries,
            chosen.node_rows
        ),
        (0, 0, 0)
    );
    let view = db.test_read().unwrap();
    assert!(view.test_antichain_work(&frontier, false).unwrap().0);
    println!("C anchor shortcut & scan {:?}", counted.queries);
}

#[test]
fn group_c_two_tree_move_probes_and_a_revert_target() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    setup(&mut db, &w);
    let tree = |intent, parents, child, new_parent| {
        let mut op = w.get("c0").op.clone();
        op.intent = IntentId::from_u64(intent);
        op.parents = parents;
        op.auth_deps = Frontier::root();
        op.payload = Payload::Move(TreeMove {
            child,
            new_parent,
            name: "child".into(),
        });
        signed(op, "D1")
    };
    let dir = tree(
        8850,
        [w.id("c0")].into(),
        NodeRef::New(NodeKind::Dir),
        NodeId::ROOT,
    );
    let fork = tree(
        8855,
        [w.id("c0")].into(),
        NodeRef::New(NodeKind::Doc),
        NodeId::ROOT,
    );
    let bridge = tree(
        8851,
        [dir.id, fork.id].into(),
        NodeRef::New(NodeKind::Doc),
        NodeId::ROOT,
    );
    let moving = tree(
        8852,
        [bridge.id].into(),
        NodeRef::Existing(NodeId(w.id("c0").0)),
        NodeId(dir.id.0),
    );
    for f in [&dir, &fork, &bridge] {
        admit(&mut db, f);
    }
    db.set_a3_counting(true);
    admit(&mut db, &moving);
    let c = db.take_a3_counters();
    let moves: Vec<_> = c
        .queries
        .iter()
        .filter(|q| q.kind == QueryKind::TreeMove)
        .collect();
    assert_eq!(moves.len(), 2);
    assert!(
        moves
            .iter()
            .all(|q| q.work.probes == 1 && q.work.node_rows > 0)
    );
    println!("C two tree move R probes {moves:?}");
    for name in ["t0", "uP"] {
        admit(&mut db, w.get(name));
    }
    let mid = edit(&w, 8853, &[w.id("uP")], &[]);
    admit(&mut db, &mid);
    let fork = edit(&w, 8856, &[w.id("uP")], &[]);
    admit(&mut db, &fork);
    let revert = text_op(
        &w,
        "c0",
        Payload::Revert {
            targets: vec![w.id("uP")],
        },
        &[fork.id],
        &[],
        8854,
    );
    db.take_a3_counters();
    admit(&mut db, &revert);
    let c = db.take_a3_counters();
    let q = c
        .queries
        .iter()
        .find(|q| q.kind == QueryKind::ReplayPast)
        .unwrap();
    assert_eq!(q.target, Some(w.id("uP")));
    assert_eq!(q.work.probes, 1);
    assert!(q.work.node_rows > 0);
    println!("C Revert R probe {q:?}");
}

#[test]
fn group_c_unknown_and_damaged_rows_follow_probe_order() {
    let w = World::build();
    let dir = Directory::new();
    let options = Options::default();
    let mut db = store(&dir, options);
    let t1 = w.get("tX");
    db.set_shadow_oracle(false);
    db.set_a3_counting(true);
    assert!(
        !db.test_read()
            .unwrap()
            .test_membership(t1.id, &t1.op, w.id("t0"), false)
            .unwrap()
    );
    let empty = db.take_a3_counters().queries[0].work;
    assert_eq!(empty.op_rows + empty.node_rows, 0);
    db.set_a3_counting(false);
    setup(&mut db, &w);
    admit(&mut db, w.get("t0"));
    let absent = OpId([0x93; 32]);
    let t0 = w.get("t0");
    let t1 = w.get("tX");
    let bad_node = rows(&db, 0)[&w.id("c0")].root.unwrap();
    db.close().unwrap();

    edit_file(&dir, |txn| {
        let mut reach = txn
            .open_table(TableDefinition::<&[u8], &[u8]>::new("reach_L_op"))
            .unwrap();
        reach.remove(t0.id.0.as_slice()).unwrap();
        let mut nodes = txn
            .open_table(TableDefinition::<&[u8], &[u8]>::new("reach_L_node"))
            .unwrap();
        nodes.remove(bad_node.to_be_bytes().as_slice()).unwrap();
    });
    let mut db = open(&dir, options);
    db.set_shadow_oracle(false);
    db.set_a3_counting(true);
    let cut = db.test_read().unwrap();
    assert!(!cut.test_membership(t1.id, &t1.op, absent, false).unwrap());
    let c = db.take_a3_counters();
    assert_eq!(c.queries[0].work.primary_states, 1);
    assert_eq!(
        (c.queries[0].work.op_rows, c.queries[0].work.node_rows),
        (0, 0)
    );
    assert!(
        cut.test_membership(t0.id, &t0.op, w.id("c0"), false)
            .unwrap(),
        "shortcut leaves the target root unread"
    );
    assert!(matches!(
        cut.test_membership(t1.id, &t1.op, t0.id, false),
        Err(StoreError::StoreCorrupt("reach_L_op"))
    ));
    assert!(matches!(
        cut.test_membership(t0.id, &t0.op, w.id("g1"), false),
        Err(StoreError::StoreStopped)
    ));
    drop(cut);
    db.close().unwrap();
    let mut db = open(&dir, options);
    db.set_shadow_oracle(false);
    let cut = db.test_read().unwrap();
    assert!(matches!(
        cut.test_membership(t0.id, &t0.op, w.id("g1"), false),
        Err(StoreError::StoreCorrupt("reach_L_node"))
    ));
}

#[test]
fn group_c_heads_branch_overlay_and_rejected_child() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    setup(&mut db, &w);
    admit(&mut db, w.get("g2"));
    admit(&mut db, w.get("t0"));
    let t0 = w.get("t0");
    let target = t0.op.target;
    let branch = w.get("k1").op.branch;
    let q = text_op(&w, "c0", insert(999, "q"), &[t0.id], &[], 8871);
    assert_eq!(
        db.deliver(&frame(&q), NO_TIME).unwrap(),
        Response::New(State::Rejected(deve_ledger::Rejection::OutOfRange))
    );
    assert_eq!(db.heads(target, BranchId::MAIN).unwrap(), [t0.id]);
    admit(&mut db, w.get("k1"));
    assert_eq!(db.heads(target, branch).unwrap(), [w.id("k1")]);
    let m = edit(&w, 8872, &[t0.id], &[w.id("k1")]);
    admit(&mut db, &m);
    assert_eq!(db.heads(target, BranchId::MAIN).unwrap(), [m.id]);
    for (t, b) in [
        (target, branch),
        (target, BranchId::MAIN),
        (Target::Tree, branch),
    ] {
        let cut = db.test_read().unwrap();
        assert_eq!(cut.heads(t, b).unwrap(), expected_heads(&cut, t, b));
    }
}

#[test]
fn signed_order_across_frontier_budgets() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    setup(&mut db, &w);
    admit(&mut db, w.get("t0"));
    admit(&mut db, w.get("tX"));
    let f: Frontier = [w.id("c0"), w.id("t0"), w.id("tX")].into();
    let first = *f.iter().next().unwrap();
    let last = *f.iter().nth(2).unwrap();
    let root = rows(&db, 0)[&first].root.unwrap();
    db.test_edit_raw_row("reach_L_op", &last.0, None).unwrap();
    db.test_edit_raw_row("reach_L_node", &root.to_be_bytes(), None)
        .unwrap();
    db.reader()
        .at_cut(|cut| {
            for bytes in [0, 256, usize::MAX] {
                cut.test_set_frontier_budget(bytes);
                let mut query = cut.frontier_l(&f);
                assert!(!query.contains(OpId([0x93; 32]))?.unwrap_or(false));
                let work = query.work();
                assert_eq!(
                    (work.primary_states, work.op_rows, work.node_rows),
                    (1, 0, 0)
                );
                assert_eq!(query.contains(first)?, Some(true));
                assert_eq!(query.work().node_rows, 0);
                assert!(matches!(
                    query.contains(last),
                    Err(StoreError::StoreCorrupt("reach_L_op"))
                ));
                // Three members allow two rows and the lookup's first fetch
                // before even the size pass can start.
                assert!(matches!(
                    query.contains(w.id("g1")),
                    Err(StoreError::StoreCorrupt("reach_L_node"))
                ));
                let work = query.work();
                assert_eq!(
                    (
                        work.probes,
                        work.node_rows,
                        work.size_rows,
                        work.map_node_rows
                    ),
                    (1, 1, 0, 0)
                );
            }
            Ok(())
        })
        .unwrap();
}
