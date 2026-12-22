mod corruption;
mod history;
#[cfg(not(debug_assertions))]
mod measurements;
mod signers;

#[cfg(not(debug_assertions))]
#[allow(dead_code)] // The hot target only runs the generated histories.
pub(super) fn measure_p0_position_zero() {
    measurements::measure_p0_position_zero();
}

use crate::harness::{descriptor, frame, insert, node, signed, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{Signed, World, key, repo};
use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{Counters, Options, ReceiptState, Settlement, Store};
use deve_ledger::{Response, State};
use deve_model::{NodeId, NodeKind, NodeRef, OpId, Payload, TreeMove};

fn create(dir: &Directory, options: Options<'_>) -> Store {
    let mut store = Store::create(&dir.0, &descriptor(), repo("R1"), options, NO_TIME).unwrap();
    store.set_shadow_oracle(false);
    store
}

fn setup(store: &mut Store, world: &World) {
    admit(store, world.get("g1"));
    admit(store, world.get("c0"));
}

fn admit(store: &mut Store, op: &Signed) {
    assert_eq!(
        store.deliver(&frame(op), NO_TIME).unwrap(),
        Response::New(State::Admitted),
        "{:?}",
        op.op
    );
}

fn open(dir: &Directory, options: Options<'_>) -> Store {
    Store::open(
        &dir.0,
        repo("R1"),
        Options {
            a3_counting: true,
            ..options
        },
        NO_TIME,
    )
    .unwrap()
}

fn tree_op(world: &World, parents: &[OpId], payload: Payload, intent: u64) -> Signed {
    let mut op = world.get("c0").op.clone();
    op.parents = parents.iter().copied().collect();
    op.intent = deve_model::IntentId::from_u64(intent);
    op.payload = payload;
    signed(op, "D1")
}

fn new_dir(name: String) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Dir),
        new_parent: NodeId::ROOT,
        name,
    })
}

fn assert_replay(c: &Counters, rows: u64) {
    assert_eq!(c.kernel_replay, 0, "ordinary kernel replay");
    assert_eq!(c.stored_row_predicates, 0, "stage 3 predicates in load");
    assert_eq!(c.kernel_judgments, 0, "kernel judgments in load");
    assert_eq!(c.kernel_past_walk_steps, 0, "kernel past walks in load");
    assert_eq!(c.stage_reruns, 0);
    assert_eq!(c.walk_visits, 0);
    assert_eq!(c.replica_load_frames, rows);
    assert_eq!(c.trusted_replay, rows);
}

fn assert_site(site: &str, c: Counters, rows: u64) {
    assert_replay(&c, rows);
    assert_eq!(c.replay_past_questions, 0);
    assert_eq!(c.replay_past_index_reads, 0);
    println!("trusted site={site} expected_rows={rows} counters={c:?}");
}

#[test]
fn trusted_site_open() {
    let dir = Directory::new();
    let world = World::build();
    let options = Options {
        simulated: &[2],
        ..Options::default()
    };
    let mut store = create(&dir, options);
    setup(&mut store, &world);
    let mut op = tree_op(&world, &[world.id("c0")], new_dir("rules-2".into()), 1000).op;
    op.rules = 2;
    let simulated = signed(op, "D1");
    admit(&mut store, &simulated);
    store.close().unwrap();

    // Stored V1 is readable even when V1 is disabled for incoming frames.
    let store = open(
        &dir,
        Options {
            supported: &[],
            ..options
        },
    );
    assert_site("open", store.take_a3_counters(), 2);
    assert_eq!(
        store.node_kind(&NodeId(simulated.id.0)).unwrap(),
        Some(NodeKind::Dir)
    );
}

#[test]
fn trusted_site_failed_trial() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    let trial = tree_op(&world, &[world.id("c0")], new_dir("trial".into()), 1000);
    let before = store.test_tree().clone();
    store.set_a3_counting(true);
    let answer = store
        .settle_signed_entry(
            RequestKey {
                creating_key: key("D1"),
                request_id: [1; 16],
            },
            repo("R1"),
            [2; 32],
            &[&frame(&trial), b"truncated"],
            NO_TIME,
        )
        .unwrap();
    assert!(matches!(
        answer,
        Settlement::Receipt(receipt) if matches!(receipt.state, ReceiptState::Rejected { .. })
    ));
    assert_site("failed_trial", store.take_a3_counters(), 1);
    assert_eq!(store.test_tree(), &before);
    assert_eq!(store.state(&trial.id).unwrap(), None);
}

#[test]
fn trusted_site_read() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    admit(&mut store, world.get("t0"));
    store.set_a3_counting(true);
    assert_eq!(
        store.text(&node(&world, "c0")).unwrap().as_deref(),
        Some("ab")
    );
    assert_site("read", store.take_a3_counters(), 1);
}

#[test]
fn trusted_site_judge() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    admit(&mut store, world.get("t0"));
    store.set_a3_counting(true);
    let next = text_op(&world, "c0", insert(2, "!"), &[world.id("t0")], &[], 1000);
    admit(&mut store, &next);
    let c = store.take_a3_counters();
    assert_eq!(c.judgments.len(), 1);
    assert_eq!(c.judgments[0].dependency_frames, [world.id("g1")]);
    assert_site("judge", c, 1);
    assert_eq!(
        store.text(&node(&world, "c0")).unwrap().as_deref(),
        Some("ab!")
    );
}
