use crate::fixture::{
    admit, first_doc, hot_options, make_doc, move_node, open, seed, start, tree, undo_for,
};
use crate::harness::{frame, insert, text_op};
use crate::persistent::{Directory, NO_TIME, table_value};
use crate::support::World;
use deve_crdt::LogCorrupt;
use deve_ledger::store::{Store, StoreError};
use deve_model::{NodeId, OpId, Payload};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn change_coordinate(store: &mut Store, id: OpId, as_if: OpId) {
    let before = table_value(store, "reach_R_op", &id.0);
    let mut after = before.clone();
    let other = table_value(store, "reach_R_op", &as_if.0);
    after[1..17].copy_from_slice(&other[1..17]);
    assert_ne!(before, after);
    eprintln!(
        "R row key={} old={} new={}",
        hex(&id.0),
        hex(&before),
        hex(&after)
    );
    store
        .test_edit_raw_row("reach_R_op", &id.0, Some(&after))
        .unwrap();
}

#[test]
fn integrity_i1_tree_wrong_coordinate_reaches_same_call_guard() {
    let dir = Directory::new();
    let w = World::build();
    let options = hot_options(u64::MAX);
    let mut store = start(&dir, options);
    seed(&mut store, &w, &["g1", "c0"]);
    let low = tree(&w, &[w.id("c0")], make_doc("low.md"), 1000);
    let fork = tree(&w, &[w.id("c0")], make_doc("fork.md"), 1001);
    let higher = tree(&w, &[fork.id], make_doc("high.md"), 1002);
    let highest = tree(&w, &[higher.id], make_doc("highest.md"), 1003);
    for op in [&low, &fork, &higher, &highest] {
        admit(&mut store, op);
    }
    let judged = tree(
        &w,
        &[low.id],
        move_node(NodeId(highest.id.0), "moved.md"),
        1004,
    );
    change_coordinate(&mut store, highest.id, low.id);
    store.close().unwrap();
    let mut store = open(&dir, options);
    store.set_a3_counting(true);
    let result = store.deliver(&frame(&judged), NO_TIME);
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt("tree judgment"))),
        "{result:?}"
    );
    let c = store.take_a3_counters();
    assert_eq!(
        c.judgment_errors,
        [LogCorrupt {
            event: judged.id,
            reason: "tree move: creator Lamport order"
        }]
    );
    assert_eq!(c.judgment_kernel_questions, 1);
    assert_eq!(c.kernel_questions[0].candidate, highest.id);
    super::checks::stopped(store.state(&judged.id));
}

#[test]
fn integrity_i1_text_wrong_cover_reaches_later_hot_guard() {
    let dir = Directory::new();
    let w = World::build();
    let options = hot_options(u64::MAX);
    let mut store = start(&dir, options);
    seed(&mut store, &w, &["g1", "c0"]);
    let i = text_op(&w, "c0", insert(0, "x"), &[], &[w.id("c0")], 2000);
    let d1 = text_op(
        &w,
        "c0",
        Payload::Delete { pos: 0, len: 1 },
        &[i.id],
        &[],
        2001,
    );
    let d2 = text_op(
        &w,
        "c0",
        Payload::Delete { pos: 0, len: 1 },
        &[i.id],
        &[],
        2002,
    );
    // D2 shares an intent with L. L gives U a real, nonempty cover on
    // the unmodified store while leaving D2 outside U's replay past.
    let l = text_op(&w, "c0", insert(0, "y"), &[d1.id], &[], 2002);
    let u = text_op(&w, "c0", undo_for(&d2), &[l.id], &[], 2003);
    for op in [&i, &d1, &d2, &l, &u] {
        admit(&mut store, op);
    }
    let warm = text_op(&w, "c0", insert(0, "w"), &[u.id], &[], 2004);
    let r = text_op(
        &w,
        "c0",
        Payload::Revert {
            targets: vec![u.id],
        },
        &[warm.id, d2.id],
        &[],
        2005,
    );
    change_coordinate(&mut store, d2.id, d1.id);
    store.close().unwrap();
    let mut store = open(&dir, options);
    store.set_a3_counting(true);
    admit(&mut store, &warm);
    assert_eq!(store.take_a3_counters().trusted_replay, 5);
    assert_eq!(store.test_hot()[0].0, first_doc(&w));
    let result = store.deliver(&frame(&r), NO_TIME);
    let c = store.take_a3_counters();
    eprintln!(
        "text continuation={result:?} kernel={:?}",
        c.judgment_errors
    );
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt("text judgment"))),
        "{result:?}"
    );
    assert_eq!(c.hot_hits, 1);
    assert_eq!(c.trusted_replay, 0);
    assert_eq!(
        c.judgment_errors,
        [LogCorrupt {
            event: r.id,
            reason: "walker shift: moving primary is undone"
        }]
    );
    assert!(store.test_hot().is_empty());
    super::checks::stopped(store.text(&first_doc(&w)));
}
