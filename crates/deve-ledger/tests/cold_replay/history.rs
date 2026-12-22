use super::{admit, assert_replay, create, new_dir, open, setup, tree_op};
use crate::harness::{frame, insert, node, signed, text_op};
use crate::persistent::Directory;
use crate::support::{Signed, World, actor};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use deve_ledger::store::{DeliveryBudget, Options, Store};
use deve_ledger::{Error, Response, State, decode_body};
use deve_model::{
    BranchId, IntentKey, NodeId, OpId, Payload, Target, TextEvent, TextOp, TreeEvent, TreeOp,
};

fn controls(
    left: &Signed,
    left_head: OpId,
    joins: &[OpId],
    mut make: impl FnMut(&[OpId], Payload, u64) -> Signed,
) -> [Signed; 3] {
    let undo = make(
        &[left_head],
        Payload::Undo {
            target: IntentKey {
                author: left.op.author,
                intent: left.op.intent,
            },
        },
        1004,
    );
    let redo = make(
        &[undo.id],
        Payload::Revert {
            targets: vec![undo.id],
        },
        1005,
    );
    let parents: Vec<OpId> = [redo.id].into_iter().chain(joins.iter().copied()).collect();
    let revert = make(
        &parents,
        Payload::Revert {
            targets: vec![redo.id],
        },
        1006,
    );
    [undo, redo, revert]
}

fn text_history(world: &World, n: usize) -> Vec<Signed> {
    let make =
        |parents: &[OpId], payload, intent| text_op(world, "c0", payload, parents, &[], intent);
    let initial = world.get("t0").clone();
    let left = make(&[initial.id], insert(2, "界"), 1001);
    let mut other = make(&[initial.id], insert(2, "β"), 1002).op;
    other.author = actor("E");
    let right = signed(other, "D1");
    // The same intent as `left`, on a concurrent branch: a cover candidate
    // of the Undo below that is not in its past (a correct `false`).
    let twin = make(&[initial.id], insert(2, "γ"), 1001);
    let left_head = make(&[left.id], insert(3, "z"), 1003);
    let control = controls(&left, left_head.id, &[right.id, twin.id], make);
    let mut history = vec![initial, left, twin, right, left_head];
    history.extend(control);
    while history.len() < n {
        history.push(make(
            &[history.last().unwrap().id],
            insert(0, "x"),
            1000 + history.len() as u64,
        ));
    }
    history
}

fn tree_history(world: &World, n: usize) -> Vec<Signed> {
    let make = |parents: &[OpId], payload, intent| tree_op(world, parents, payload, intent);
    let initial = world.get("c0").clone();
    let left = make(&[initial.id], new_dir("left".into()), 1001);
    let right = make(&[initial.id], new_dir("right".into()), 1002);
    // The same intent as `left`, on a concurrent branch (see `text_history`).
    let twin = make(&[initial.id], new_dir("left-twin".into()), 1001);
    let left_head = make(&[left.id], new_dir("left-head".into()), 1003);
    let control = controls(&left, left_head.id, &[right.id, twin.id], make);
    let mut history = vec![initial, left, twin, right, left_head];
    history.extend(control);
    while history.len() < n {
        history.push(make(
            &[history.last().unwrap().id],
            new_dir(format!("directory-{}", history.len())),
            1000 + history.len() as u64,
        ));
    }
    history
}

pub(super) fn ingest(store: &mut Store, history: &[Signed]) {
    let wires: Vec<_> = history.iter().map(frame).collect();
    let wires: Vec<_> = wires.iter().map(Vec::as_slice).collect();
    let answers = store.test_ingest_history(&wires).unwrap();
    assert_eq!(answers, vec![Response::New(State::Admitted); wires.len()]);
}

pub(super) fn text_event(frame: &Signed) -> TextEvent {
    let d = decode_body(&frame.body).unwrap();
    let op = match d.op.payload {
        Payload::Insert { pos, text } => TextOp::Insert { pos, text },
        Payload::Delete { pos, len } => TextOp::Delete { pos, len },
        Payload::Undo { target } => TextOp::Undo { target },
        Payload::Revert { targets } => TextOp::Revert { targets },
        other => panic!("unexpected text payload {other:?}"),
    };
    TextEvent {
        id: d.id,
        author: d.op.author,
        intent: d.op.intent,
        text_parents: d.op.parents,
        auth_deps: d.op.auth_deps,
        op,
    }
}

fn tree_event(frame: &Signed) -> TreeEvent {
    let d = decode_body(&frame.body).unwrap();
    let op = match d.op.payload {
        Payload::Move(m) => TreeOp::Move(m),
        Payload::Undo { target } => TreeOp::Undo { target },
        Payload::Revert { targets } => TreeOp::Revert { targets },
        other => panic!("unexpected tree payload {other:?}"),
    };
    TreeEvent {
        id: d.id,
        author: d.op.author,
        intent: d.op.intent,
        parents: d.op.parents,
        op,
    }
}

fn compare_text(actual: &EgWalkerText, expected: &EgWalkerText) {
    assert_eq!(actual.visible(), expected.visible());
    assert_eq!(actual.undone(), expected.undone());
    assert_eq!(actual.control(), expected.control());
    assert_eq!(actual.applied_frontier(), expected.applied_frontier());
    assert_eq!(actual.stats(), expected.stats());
}

fn cold_load(n: usize) {
    let dir = Directory::new();
    let world = World::build();
    let options = Options {
        replica_budget: super::super::REPLICA_BUDGET,
        delivery: DeliveryBudget {
            total_bytes: 0,
            ..DeliveryBudget::default()
        },
        ..Options::default()
    };
    let trees = tree_history(&world, n);
    let texts = text_history(&world, n);
    let mut store = create(&dir, options);
    admit(&mut store, world.get("g1"));
    ingest(&mut store, &trees);
    ingest(&mut store, &texts);
    store.test_check_hot().unwrap();
    store.close().unwrap();

    let mut tree = MoveTree::default();
    for frame in &trees {
        tree.apply(&tree_event(frame)).unwrap();
    }
    let mut text = EgWalkerText::new();
    for frame in &texts {
        text.apply(&text_event(frame)).unwrap();
    }

    let mut store = open(&dir, options);
    store.set_shadow_oracle(false);
    let c = store.take_a3_counters();
    assert_replay(&c, n as u64);
    assert_eq!(c.replay_past_questions, 4);
    assert_eq!(c.replay_past_index_reads, 6);
    println!("D {n} tree counters={c:?}");
    assert_eq!(store.test_tree(), &tree);
    // One placement per move: all but the Undo and the two Reverts.
    assert_eq!(store.test_tree().replayed_entries(), n as u64 - 3);

    let doc = node(&world, "c0");
    let loaded = store.test_load_text(doc).unwrap();
    let c = store.take_a3_counters();
    assert_replay(&c, n as u64);
    assert_eq!(c.replay_past_questions, 3);
    assert_eq!(c.replay_past_index_reads, 5);
    println!("D {n} document counters={c:?}");
    compare_text(&loaded, &text);
    drop(loaded);

    #[cfg(not(debug_assertions))]
    {
        super::measurements::profile(&store, Target::Tree, n, "D", [4, 6]);
        super::measurements::profile(&store, Target::Doc(doc), n, "D", [3, 5]);
    }

    let next_tree = tree_op(
        &world,
        &[trees[n - 1].id],
        new_dir("continuation".into()),
        1_000_000,
    );
    tree.apply(&tree_event(&next_tree)).unwrap();
    admit(&mut store, &next_tree);
    assert_eq!(store.test_tree(), &tree);
    let next_text = text_op(
        &world,
        "c0",
        insert(0, "Ω"),
        &[texts[n - 1].id],
        &[],
        1_000_000,
    );
    text.apply(&text_event(&next_text)).unwrap();
    admit(&mut store, &next_text);
    compare_text(&store.test_load_text(doc).unwrap(), &text);
    store.test_check_hot().unwrap();
}

/// Neither an open nor the load of a view redoes a move, on histories whose
/// live replay redoes many: each move is placed once, undone ones included.
#[test]
fn trusted_open_places_each_move_once() {
    const N: usize = 300;
    let world = World::build();
    let initial = world.get("c0").clone();
    let make = |parents: &[OpId], payload, intent| tree_op(&world, parents, payload, intent);
    let dir = |i: usize| new_dir(format!("directory-{i}"));

    let mut concurrent = vec![initial.clone()];
    concurrent.extend((1..N).map(|i| make(&[initial.id], dir(i), 1000 + i as u64)));

    let mut undone = vec![initial.clone()];
    for i in 1..N {
        let head = undone[i - 1].id;
        undone.push(make(&[head], dir(i), 1000 + i as u64));
    }
    for i in 1..=50 {
        let (author, intent) = (undone[i].op.author, undone[i].op.intent);
        let target = IntentKey { author, intent };
        let head = undone.last().unwrap().id;
        undone.push(make(&[head], Payload::Undo { target }, 5000 + i as u64));
    }
    let mut reverted = undone.clone();
    for i in 0..50 {
        let (head, targets) = (reverted.last().unwrap().id, vec![undone[N + i].id]);
        reverted.push(make(&[head], Payload::Revert { targets }, 6000 + i as u64));
    }

    for (name, history, bits) in [
        ("concurrent", concurrent, 0),
        ("undone", undone, 50),
        ("reverted", reverted, 0),
    ] {
        let dir = Directory::new();
        let mut store = create(&dir, Options::default());
        admit(&mut store, world.get("g1"));
        ingest(&mut store, &history);
        store.close().unwrap();
        let mut live = MoveTree::default();
        for frame in &history {
            live.apply(&tree_event(frame)).unwrap();
        }
        assert!(live.replayed_entries() > 10 * N as u64, "{name}");
        assert_eq!(live.undone().len(), bits, "{name}");

        let store = open(&dir, Options::default());
        assert_eq!(store.test_tree(), &live, "{name}");
        assert_eq!(store.test_tree().replayed_entries(), N as u64, "{name}");

        let heads = store.heads(Target::Tree, BranchId::MAIN).unwrap();
        let heads = heads.into_iter().collect();
        let view = store.reader().tree_view(&heads, BranchId::MAIN).unwrap();
        let view = view.unwrap().0;
        assert_eq!(view.nodes(), live.nodes(), "{name}");
        assert_eq!(view.test_replayed_entries(), N as u64, "{name}");
    }
}

#[test]
fn cold_load_1k() {
    cold_load(1_000);
}

#[test]
fn cold_load_10k() {
    cold_load(10_000);
}

#[test]
#[ignore = "100,000 admitted operations in each DAG"]
fn cold_load_100k() {
    cold_load(100_000);
}

#[test]
fn trusted_parse_skips_static_predicates() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    let mut op = world.get("c0").op.clone();
    let Payload::Move(m) = &mut op.payload else {
        unreachable!()
    };
    m.name = ".".into();
    let dot = signed(op, "D1");
    assert_eq!(decode_body(&dot.body), Err(Error::InvalidName));
    store.test_write_log(Target::Tree, 0, &frame(&dot)).unwrap();
    store.close().unwrap();

    let store = open(&dir, Options::default());
    assert_replay(&store.take_a3_counters(), 1);
    assert_eq!(store.test_tree().nodes()[&NodeId(dot.id.0)].name, ".");
}
