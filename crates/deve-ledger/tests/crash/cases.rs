//! Fixtures for the child and the independent driver in the parent.

use crate::harness::{descriptor, frame, insert, node, signed, text_op};
use crate::persistent::NO_TIME;
use crate::protocol::exchange;
use crate::support::{World, key, repo};
use deve_ledger::store::codec::{
    Detail, Form, Outcome, Overlap, RangeReason, ReceiptOp, RequestKey, RequestRecord,
};
use deve_ledger::store::{DeliveryBudget, Limits, Options, Store};
use deve_model::{DocId, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, Payload, TreeMove};
use std::cell::Cell;
use std::path::Path;

pub const FINAL: &str = "ledger.redb";
pub type Frames = Vec<Vec<u8>>;

#[derive(Clone)]
pub enum Work {
    Open(Limits),
    CheckMissing,
    /// A creator that finds the store held by another.
    CreateHeld,
    Create,
    Batch(Frames),
    Peer(Frames, deve_ledger::store::Pending),
    Folder(Vec<crate::support::Signed>),
    Queued(Frames),
    Request(RequestKey, Frames),
    OtherRepository(RequestKey, Frames),
    Record(RequestKey, Box<RequestRecord>),
    Rebuild,
    RecoverDerived,
    Read(DocId),
}

pub struct Step {
    pub work: Work,
    pub time: Option<u64>,
}

pub struct Scenario {
    pub limits: Limits,
    pub setup: Vec<Step>,
    pub steps: Vec<Step>,
    pub dependencies: Frames,
}

fn first_entropy(bytes: &mut [u8]) -> std::io::Result<()> {
    bytes.fill(0x15);
    Ok(())
}

thread_local! {
    static GENERATION_SEED: Cell<u8> = const { Cell::new(0x27) };
}

pub fn reset_generations() {
    GENERATION_SEED.set(0x27);
}

fn next_entropy(bytes: &mut [u8]) -> std::io::Result<()> {
    bytes.fill(GENERATION_SEED.replace(GENERATION_SEED.get().checked_add(1).unwrap()));
    Ok(())
}

pub fn options(limits: Limits) -> Options<'static> {
    Options {
        limits,
        delivery: DeliveryBudget {
            total_bytes: u64::MAX,
            ..DeliveryBudget::default()
        },
        entropy: next_entropy,
        ..Options::default()
    }
}

pub fn open(path: &Path, limits: Limits) -> Store {
    Store::open(path, repo("R1"), options(limits), NO_TIME).unwrap()
}

pub fn create(path: &Path, limits: Limits) -> Store {
    Store::create(
        path,
        &descriptor(),
        repo("R1"),
        Options {
            entropy: first_entropy,
            ..options(limits)
        },
        NO_TIME,
    )
    .unwrap()
}

pub fn refs(frames: &[Vec<u8>]) -> Vec<&[u8]> {
    frames.iter().map(Vec::as_slice).collect()
}

impl Scenario {
    pub fn child(&self, path: &Path) {
        reset_generations();
        let mut store = None;
        for (i, step) in self.steps.iter().enumerate() {
            exchange(&format!("step {i}"));
            let clock = || step.time;
            match &step.work {
                Work::Open(limits) => {
                    if let Some(previous) = store.take() {
                        Store::close(previous).unwrap();
                    }
                    store = Some(Store::open(path, repo("R1"), options(*limits), &clock).unwrap());
                }
                Work::Create => store = Some(create(path, self.limits)),
                Work::CheckMissing => {
                    assert!(matches!(
                        Store::open(path, repo("R1"), options(self.limits), NO_TIME),
                        Err(deve_ledger::store::StoreError::StoreMissing)
                    ));
                }
                Work::CreateHeld => {
                    let options = options(self.limits);
                    let found = Store::create(path, &descriptor(), repo("R1"), options, NO_TIME);
                    assert!(matches!(
                        found,
                        Err(deve_ledger::store::StoreError::StoreLocked)
                    ));
                }
                Work::Folder(ops) => crate::folder::run(store.as_mut().unwrap(), ops, &clock),
                Work::Peer(frames, caps) => {
                    use deve_ledger::store::{DeliverySliceLimits, PeerFrame};
                    let inputs = frames
                        .iter()
                        .map(|wire| PeerFrame {
                            wire,
                            received: step.time,
                        })
                        .collect::<Vec<_>>();
                    let report = store
                        .as_mut()
                        .unwrap()
                        .deliver_peer_slice(
                            &inputs,
                            *caps,
                            DeliverySliceLimits {
                                time: std::time::Duration::MAX,
                                ..Default::default()
                            },
                            &clock,
                        )
                        .unwrap();
                    assert_eq!(report.consumed, frames.len());
                }
                Work::Batch(frames) => {
                    store
                        .as_mut()
                        .unwrap()
                        .deliver_batch(&refs(frames), &clock)
                        .unwrap();
                }
                Work::Queued(frames) => {
                    store
                        .as_mut()
                        .unwrap()
                        .deliver_queued(&refs(frames), &clock)
                        .unwrap();
                }
                Work::Request(key, frames) => {
                    let wires = refs(frames);
                    store
                        .as_mut()
                        .unwrap()
                        .settle_signed_entry(
                            *key,
                            repo("R1"),
                            crate::digest_entry(repo("R1"), &wires),
                            &wires,
                            &clock,
                        )
                        .unwrap();
                }
                Work::OtherRepository(key, frames) => {
                    let wires = refs(frames);
                    let other = repo("R2");
                    let answer = store
                        .as_mut()
                        .unwrap()
                        .settle_signed_entry(
                            *key,
                            other,
                            crate::digest_entry(other, &wires),
                            &wires,
                            &clock,
                        )
                        .unwrap();
                    assert_eq!(answer, deve_ledger::store::Settlement::RepositoryMismatch);
                }
                Work::Record(key, record) => {
                    store
                        .as_mut()
                        .unwrap()
                        .write_test_record(*key, record)
                        .unwrap();
                }
                Work::Rebuild => store.as_mut().unwrap().rebuild_derived().unwrap(),
                Work::RecoverDerived => {
                    assert!(store.is_none());
                    Store::recover_derived(path, repo("R1"), options(self.limits)).unwrap();
                }
                Work::Read(doc) => {
                    assert!(store.as_ref().unwrap().text(doc).unwrap().is_some());
                }
            }
        }
        if let Some(store) = store {
            store.close().unwrap();
        }
    }
}

pub fn request(number: u64) -> RequestKey {
    let mut id = [0; 16];
    id[8..].copy_from_slice(&number.to_be_bytes());
    RequestKey {
        creating_key: key("D1"),
        request_id: id,
    }
}

fn step(work: Work, time: Option<u64>) -> Step {
    Step { work, time }
}

fn wires(world: &World, names: &[&str]) -> Frames {
    names.iter().map(|name| frame(world.get(name))).collect()
}

fn numbered(n: u64) -> OpId {
    let mut id = [0x21; 32];
    id[24..].copy_from_slice(&n.to_be_bytes());
    OpId(id)
}

fn wide_record() -> RequestRecord {
    RequestRecord {
        digest: [0x31; 32],
        form: Form::Command,
        received: None,
        outcome: Outcome::Committed {
            ops: (0..2049)
                .map(|n| ReceiptOp {
                    id: numbered(n),
                    new: n % 2 == 0,
                })
                .collect(),
            detail: Detail::Overlaps(
                (0..12_000)
                    .map(|i| Overlap {
                        splice_index: i,
                        lo: i,
                        hi: i + 1,
                        reason: RangeReason::RunBroken,
                    })
                    .collect(),
            ),
        },
    }
}

fn tree_op(world: &World, parent: OpId, payload: Payload, intent: u64) -> crate::support::Signed {
    let mut op = world.get("c0").op.clone();
    op.parents = [parent].into_iter().collect();
    op.intent = IntentId::from_u64(intent);
    op.payload = payload;
    signed(op, "D1")
}

fn new_dir(name: &str) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Dir),
        new_parent: NodeId::ROOT,
        name: name.into(),
    })
}

fn controls(target: &crate::support::Signed) -> Payload {
    Payload::Undo {
        target: IntentKey {
            author: target.op.author,
            intent: target.op.intent,
        },
    }
}

pub fn scenario(name: &str, input: &str) -> Scenario {
    let world = World::build();
    let mut limits = Limits::default();
    let mut setup = Vec::new();
    let mut dependencies = wires(&world, &["g1", "c0", "m1", "t0", "tm"]);
    let mut steps = Vec::new();
    let timed = Some(100);
    let write = |names: &[&str]| step(Work::Batch(wires(&world, names)), timed);
    let settle = |frames| step(Work::Request(request(1), frames), None);

    match name {
        "create" => steps.push(step(Work::Create, None)),
        "open" => {}
        "open-missing" => steps.push(step(Work::CheckMissing, None)),
        "create-held" => steps.push(step(Work::CreateHeld, None)),
        "folder" => {
            setup.push(write(&["g1", "c0"]));
            let first = world.get("t0").clone();
            let second = text_op(&world, "c0", insert(0, "next"), &[first.id], &[], 9802);
            steps.push(step(Work::Folder(vec![first, second]), timed));
        }
        "peer" => {
            setup.push(write(&["c0", "m1", "t0", "tm"]));
            steps.push(step(
                Work::Peer(wires(&world, &["rv1", "g1"]), Default::default()),
                timed,
            ));
        }
        "delivery" => {
            setup.push(write(&["c0", "m1", "t0", "tm"]));
            steps.push(write(&["g1"]));
        }
        "queued" => {
            setup.push(write(&["g1"]));
            let mut frames = vec![frame(world.get("c0")); 257];
            frames.push(frame(world.get("t0")));
            steps.push(step(Work::Queued(frames), None));
        }
        "raise" => {
            limits = Limits::uniform(1);
            setup.push(write(&["g1", "c0", "m1", "tm", "t0"]));
            steps.push(step(Work::Open(Limits::uniform(3)), timed));
        }
        "committed" | "terminal" | "repair" | "split-control" => {
            setup.push(write(&["g1", "c0"]));
            let frames = wires(&world, &["t0"]);
            if name == "terminal" {
                setup.push(settle(frames.clone()));
            }
            if name == "split-control" {
                let record = RequestRecord {
                    digest: crate::digest_entry(repo("R1"), &refs(&frames)),
                    form: Form::SignedEntry,
                    received: timed,
                    outcome: Outcome::Committed {
                        ops: vec![ReceiptOp {
                            id: world.id("t0"),
                            new: true,
                        }],
                        detail: Detail::None,
                    },
                };
                steps.push(step(Work::Batch(frames), timed));
                steps.push(step(Work::Record(request(1), Box::new(record)), timed));
            } else {
                steps.push(step(Work::Request(request(1), frames), timed));
            }
        }
        "rejected" | "waiting" => {
            setup.push(write(&["g1", "c0", "m1"]));
            let mut frames = wires(&world, &["tm"]);
            if name == "rejected" {
                frames.push(vec![0]);
            } else {
                frames.push(frame(&text_op(
                    &world,
                    "c0",
                    insert(0, "p"),
                    &[world.id("t0")],
                    &[],
                    1100,
                )));
            }
            steps.push(settle(frames));
        }
        "duplicate" | "signed-pages" => {
            setup.push(write(&["g1", "c0", "t0"]));
            steps.push(settle(vec![
                frame(world.get("t0"));
                if name == "duplicate" { 2 } else { 2049 }
            ]));
        }
        "waiting-committed" | "waiting-rejected" | "claim-pages" => {
            // A claim includes all distinct entries, even ones already
            // admitted. Reuse kept signatures so retries exercise paging
            // without verifying 2,048 signatures at each physical cut.
            let g = world.get("g1");
            let grants: Frames = (0..2048)
                .map(|i| {
                    let mut op = g.op.clone();
                    op.intent = IntentId::from_u64(50_000 + i);
                    op.parents = [g.id].into_iter().collect();
                    frame(&signed(op, "R"))
                })
                .collect();
            setup.push(write(&["g1", "c0"]));
            for batch in grants.chunks(256) {
                setup.push(step(Work::Batch(batch.to_vec()), None));
            }
            let pos = if name == "waiting-rejected" { 100 } else { 0 };
            let mut frames = vec![frame(&text_op(
                &world,
                "c0",
                insert(pos, "x"),
                &[world.id("t0")],
                &[],
                49_991,
            ))];
            frames.extend(grants);
            if name != "claim-pages" {
                setup.push(settle(frames.clone()));
                setup.push(write(&["t0"]));
            }
            steps.push(settle(frames));
        }
        "record-pages" => steps.push(step(
            Work::Record(request(1), Box::new(wide_record())),
            None,
        )),
        "rebuild" | "recover-derived" => {
            setup.push(write(&["g1", "c0", "m1", "tm"]));
            let a = text_op(&world, "m1", insert(0, "x"), &[world.id("tm")], &[], 9501);
            let b = text_op(&world, "m1", insert(0, "y"), &[world.id("tm")], &[], 9502);
            // Arrival gives the larger sibling its parent's chain. Rebuild
            // projects siblings in OpId order and gives it to the smaller one.
            let [first, second] = if a.id > b.id { [a, b] } else { [b, a] };
            setup.push(step(
                Work::Batch(vec![frame(&first), frame(&second)]),
                timed,
            ));
            let child = text_op(&world, "c0", insert(0, "q"), &[world.id("t0")], &[], 1234);
            setup.push(settle(vec![frame(&child)]));
            setup.push(step(
                Work::Request(request(2), wires(&world, &["tm"])),
                timed,
            ));
            let work = if name == "rebuild" {
                Work::Rebuild
            } else {
                Work::RecoverDerived
            };
            steps.push(step(work, None));
        }
        "load-open" | "load-restore" | "load-judge" | "load-read" => {
            let t0 = world.get("t0");
            let tree = tree_op(&world, world.id("c0"), new_dir("undoable"), 6300);
            let undo_tree = tree_op(&world, tree.id, controls(&tree), 6301);
            let redo_tree = tree_op(
                &world,
                undo_tree.id,
                Payload::Revert {
                    targets: vec![undo_tree.id],
                },
                6302,
            );
            let left = text_op(&world, "c0", insert(0, "l"), &[t0.id], &[], 6307);
            let twin = text_op(&world, "c0", insert(0, "r"), &[t0.id], &[], 6307);
            let left_head = text_op(&world, "c0", insert(0, "h"), &[left.id], &[], 6308);
            let undo_text = text_op(&world, "c0", controls(&left), &[left_head.id], &[], 6303);
            let redo_text = text_op(
                &world,
                "c0",
                Payload::Revert {
                    targets: vec![undo_text.id],
                },
                &[undo_text.id, twin.id],
                &[],
                6304,
            );
            let mut history = wires(&world, &["g1", "c0", "t0"]);
            history.extend(
                [
                    &tree, &undo_tree, &redo_tree, &left, &twin, &left_head, &undo_text, &redo_text,
                ]
                .map(frame),
            );
            setup.push(step(Work::Batch(history), timed));
            match name {
                "load-restore" => {
                    let trial = tree_op(&world, redo_tree.id, new_dir("trial"), 6305);
                    steps.push(settle(vec![frame(&trial), vec![0]]));
                }
                "load-judge" => steps.push(step(
                    Work::Batch(vec![frame(&text_op(
                        &world,
                        "c0",
                        insert(0, "z"),
                        &[redo_text.id],
                        &[],
                        6306,
                    ))]),
                    timed,
                )),
                "load-read" => steps.push(step(Work::Read(node(&world, "c0")), None)),
                _ => {}
            }
        }
        "random-delivery" | "random-mixed" => {
            let (random_steps, random_deps) = super::random::steps(name, input, &world);
            steps = random_steps;
            dependencies = random_deps;
            if name == "random-mixed" {
                limits = Limits::uniform(6);
                setup.push(write(&["g1", "c0", "m1"]));
            }
        }
        _ => panic!("unknown crash case {name}"),
    }
    if !matches!(
        name,
        "create" | "create-held" | "raise" | "open-missing" | "recover-derived"
    ) {
        steps.insert(0, step(Work::Open(limits), None));
    }
    Scenario {
        limits,
        setup,
        steps,
        dependencies,
    }
}
