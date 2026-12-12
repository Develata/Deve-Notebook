use super::{admit, create, new_dir, setup, tree_op};
use crate::harness::{frame, insert, node, signed, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{Signed, World, repo};
use deve_ledger::store::{Options, Store, StoreError};
use deve_ledger::{decode_body, encode_frame, op_id};
use deve_model::{Frontier, IntentKey, Payload, Target};

fn with_text(f: impl FnOnce(&mut Store, &World, Target)) {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    admit(&mut store, world.get("t0"));
    f(&mut store, &world, Target::Doc(node(&world, "c0")));
}

fn twice_corrupt(store: &Store, target: Target, reason: &'static str) {
    let Target::Doc(doc) = target else {
        panic!("expected a document target");
    };
    let answer = store.text(&doc);
    assert!(
        matches!(answer, Err(StoreError::StoreCorrupt(found)) if found == reason),
        "first read: expected StoreCorrupt({reason:?}), got {answer:?}",
    );
    assert!(matches!(store.text(&doc), Err(StoreError::StoreStopped)));
}

#[test]
fn trusted_corrupt_truncated_frame() {
    with_text(|store, world, target| {
        let mut wire = frame(world.get("t0"));
        wire.pop();
        store.test_write_log(target, 0, &wire).unwrap();
        twice_corrupt(store, target, "kept frame");
    });
}

#[test]
fn trusted_corrupt_body_grammar() {
    with_text(|store, world, target| {
        let original = world.get("t0");
        let mut body = original.body.clone();
        body.push(0); // A well-framed body with forbidden trailing bytes.
        store
            .test_write_log(target, 0, &encode_frame(&body, &original.signature))
            .unwrap();
        twice_corrupt(store, target, "stored op body");
    });
}

#[test]
fn trusted_corrupt_wrong_dag() {
    with_text(|store, world, target| {
        store
            .test_write_log(target, 0, &frame(world.get("c0")))
            .unwrap();
        twice_corrupt(store, target, "DAG replay sequence");
    });
}

#[test]
fn trusted_corrupt_seq_gap() {
    with_text(|store, world, target| {
        let next = text_op(world, "c0", insert(2, "!"), &[world.id("t0")], &[], 1000);
        admit(store, &next);
        store.test_remove_log(target, 0).unwrap();
        twice_corrupt(store, target, "DAG replay sequence");
    });
}

#[test]
fn trusted_corrupt_missing_parent() {
    with_text(|store, world, target| {
        let mut op = world.get("t0").op.clone();
        op.parents = [deve_model::OpId([0x80; 32])].into();
        let replacement = signed(op, "D1");
        decode_body(&replacement.body).unwrap();
        store
            .test_write_log(target, 0, &frame(&replacement))
            .unwrap();
        twice_corrupt(store, target, "text replay");
    });
}

#[test]
fn trusted_corrupt_delete_past_end() {
    with_text(|store, world, target| {
        let valid = text_op(
            world,
            "c0",
            Payload::Delete { pos: 1, len: 1 },
            &[world.id("t0")],
            &[],
            1000,
        );
        admit(store, &valid);
        let mut op = valid.op;
        op.payload = Payload::Delete { pos: 1, len: 2 };
        store
            .test_write_log(target, 1, &frame(&signed(op, "D1")))
            .unwrap();
        twice_corrupt(store, target, "text replay");
    });
}

fn undo_insert(world: &World) -> Signed {
    let initial = world.get("t0");
    text_op(
        world,
        "c0",
        Payload::Undo {
            target: IntentKey {
                author: initial.op.author,
                intent: initial.op.intent,
            },
        },
        &[initial.id],
        &[],
        1001,
    )
}

fn undo_and_revert(store: &mut Store, world: &World) -> Signed {
    let undo = undo_insert(world);
    admit(store, &undo);
    let revert = text_op(
        world,
        "c0",
        Payload::Revert {
            targets: vec![undo.id],
        },
        &[undo.id],
        &[],
        1002,
    );
    admit(store, &revert);
    revert
}

#[test]
fn trusted_corrupt_revert_primary() {
    with_text(|store, world, target| {
        let mut op = undo_and_revert(store, world).op;
        op.payload = Payload::Revert {
            targets: vec![world.id("t0")],
        };
        store
            .test_write_log(target, 2, &frame(&signed(op, "D1")))
            .unwrap();
        twice_corrupt(store, target, "text replay");
    });
}

#[test]
fn trusted_corrupt_revert_outside_past() {
    with_text(|store, world, target| {
        let mut op = undo_and_revert(store, world).op;
        op.parents = Frontier::root();
        let Payload::Revert { targets } = &op.payload else {
            unreachable!()
        };
        // The Undo is reachable along auth_deps, outside the replay past.
        op.auth_deps = [targets[0]].into();
        store
            .test_write_log(target, 2, &frame(&signed(op, "D1")))
            .unwrap();
        store.set_a3_counting(true);
        twice_corrupt(store, target, "text replay");
        let c = store.take_a3_counters();
        assert_eq!(c.replay_past_questions, 1);
        assert_eq!(c.replay_past_index_reads, 1);
    });
}

#[test]
fn trusted_corrupt_missing_r_row() {
    with_text(|store, world, target| {
        // A concurrent root leaves the original insert above the critical
        // prefix, so the Undo must query its cover candidate.
        let root = text_op(world, "c0", insert(0, "x"), &[], &[world.id("c0")], 1000);
        admit(store, &root);
        admit(store, &undo_insert(world));
        store.test_remove_replay_row(world.id("t0")).unwrap();
        store.set_a3_counting(true);
        twice_corrupt(store, target, "reach_R_op");
        let c = store.take_a3_counters();
        assert_eq!(c.replay_past_questions, 1);
        assert_eq!(c.replay_past_index_reads, 1);
    });
}

#[test]
fn trusted_corrupt_extra_row() {
    with_text(|store, world, target| {
        let extra = text_op(world, "c0", insert(2, "!"), &[world.id("t0")], &[], 1000);
        store.test_write_log(target, 1, &frame(&extra)).unwrap();
        twice_corrupt(store, target, "docs sequence");
    });
}

#[test]
fn trusted_corrupt_in_range_last_insert() {
    with_text(|store, world, target| {
        let last = text_op(world, "c0", insert(2, "界"), &[world.id("t0")], &[], 1000);
        admit(store, &last);
        let mut op = last.op;
        op.payload = insert(2, "!");
        let changed = signed(op, "D1");
        assert_ne!(op_id(&changed.body), last.id);
        store.test_write_log(target, 1, &frame(&changed)).unwrap();
        let doc = node(world, "c0");
        for _ in 0..2 {
            assert_eq!(store.text(&doc).unwrap().as_deref(), Some("ab!"));
        }
    });
}

/// The tree replica is loaded at open: a tree row with a parent no earlier
/// row has ends the open in `StoreCorrupt(\"tree replay\")`, each time.
#[test]
fn trusted_corrupt_tree_missing_parent() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    let valid = tree_op(&world, &[world.id("c0")], new_dir("d".into()), 1000);
    admit(&mut store, &valid);
    let mut op = valid.op;
    op.parents = [deve_model::OpId([0x80; 32])].into();
    store
        .test_write_log(Target::Tree, 1, &frame(&signed(op, "D1")))
        .unwrap();
    store.close().unwrap();
    for attempt in 1..=2 {
        let answer = Store::open(&dir.0, repo("R1"), Options::default(), NO_TIME);
        assert!(
            matches!(answer, Err(StoreError::StoreCorrupt("tree replay"))),
            "open {attempt}: expected StoreCorrupt(\"tree replay\"), got {:?}",
            answer.err(),
        );
    }
}

/// An append to a document loads its replica in `judge`: a delete past the
/// end in its log ends the append in `StoreCorrupt(\"text replay\")`. The
/// handle then stops (P2a): later appends and reads answer `StoreStopped`.
#[test]
fn trusted_corrupt_append_through_judge() {
    with_text(|store, world, target| {
        let valid = text_op(
            world,
            "c0",
            Payload::Delete { pos: 1, len: 1 },
            &[world.id("t0")],
            &[],
            1000,
        );
        admit(store, &valid);
        let mut op = valid.op.clone();
        op.payload = Payload::Delete { pos: 1, len: 2 };
        store
            .test_write_log(target, 1, &frame(&signed(op, "D1")))
            .unwrap();
        let next = text_op(world, "c0", insert(0, "x"), &[valid.id], &[], 1001);
        let answer = store.deliver(&frame(&next), NO_TIME);
        assert!(
            matches!(answer, Err(StoreError::StoreCorrupt("text replay"))),
            "append: expected StoreCorrupt(\"text replay\"), got {answer:?}",
        );
        let again = store.deliver(&frame(&next), NO_TIME);
        assert!(
            matches!(again, Err(StoreError::StoreStopped)),
            "second append: {again:?}"
        );
        let Target::Doc(doc) = target else {
            unreachable!()
        };
        assert!(matches!(store.text(&doc), Err(StoreError::StoreStopped)));
    });
}
