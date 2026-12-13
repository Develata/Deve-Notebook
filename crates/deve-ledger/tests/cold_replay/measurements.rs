use super::history::ingest;
use super::{admit, create, open};
use crate::harness::{insert, signed};
use crate::persistent::Directory;
use crate::support::{Signed, World};
use deve_crdt::text::{TextReplica, to_string};
use deve_ledger::store::{DeliveryBudget, Options, Store};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Frontier, IntentId, IntentKey, NodeId, Op, OpId, Payload,
    Target,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(super) fn profile(
    store: &Store,
    target: Target,
    rows: usize,
    history: &str,
    expected: [u64; 2],
) {
    for (sample, order) in [[true, false], [false, true], [true, false]]
        .into_iter()
        .enumerate()
    {
        for trusted in order {
            let p = store.test_profile_load(target, trusted).unwrap();
            assert_eq!(
                [p.questions, p.index_reads],
                if trusted { expected } else { [0, 0] },
            );
            println!(
                "P2c-load history={history} target={target:?} rows={rows} sample={} trusted={trusted} total_ns={} decode_ns={} materialization_ns={} index_ns={} questions={} index_reads={}",
                sample + 1,
                p.elapsed.as_nanos(),
                p.decode.as_nanos(),
                p.materialization.as_nanos(),
                p.index.as_nanos(),
                p.questions,
                p.index_reads,
            );
            for undo in &p.undos {
                println!(
                    "P2c-undo history={history} target={target:?} rows={rows} sample={} trusted={trusted} id={:?} materialization_with_index_ns={} questions={} index_reads={}",
                    sample + 1,
                    undo.id,
                    undo.elapsed.as_nanos(),
                    undo.questions,
                    undo.index_reads,
                );
            }
        }
    }
}

const TRACE_SHA256: &str = "130f86013d72b558571d0a41edd9d56024a04b47311210dabeca99217b608154";
const DELETER: ActorId = ActorId([0xd1; 32]);
const TYPIST: ActorId = ActorId([0xd2; 32]);

fn trace_author(agent: u64) -> ActorId {
    ActorId::from_u64(agent + 3000)
}

fn trace_setup(world: &World) -> (Signed, Signed, Op) {
    let mut grant = world.get("g1").op.clone();
    let Payload::Grant(g) = &mut grant.payload else {
        unreachable!()
    };
    g.authors = (0..3)
        .map(trace_author)
        .chain([DELETER, TYPIST])
        .map(|actor| AuthorEntry {
            actor,
            kind: ActorKind::Person,
            label: "C2 fixture".into(),
        })
        .collect();
    g.authors.sort_unstable_by_key(|entry| entry.actor);
    let grant = signed(grant, "R");
    let mut create = world.get("c0").op.clone();
    create.author = trace_author(0);
    create.grant = Some(grant.id);
    create.auth_deps = [grant.id].into();
    let create = signed(create, "D1");
    let mut template = world.get("t0").op.clone();
    template.target = Target::Doc(NodeId(create.id.0));
    template.grant = Some(grant.id);
    (grant, create, template)
}

fn trace_frame(
    template: &Op,
    parents: Frontier,
    author: ActorId,
    intent: u64,
    payload: Payload,
) -> Signed {
    let mut op = template.clone();
    let Target::Doc(doc) = op.target else {
        unreachable!()
    };
    op.auth_deps = if parents.is_empty() {
        [OpId(doc.0)].into()
    } else {
        Frontier::root()
    };
    op.parents = parents;
    op.author = author;
    op.intent = IntentId::from_u64(intent);
    op.payload = payload;
    signed(op, "D1")
}

// C2 has no empty transactions. Preserve every parent, author, transaction
// intent and scalar patch; the signed frames carry their actual body hashes.
fn c2_frames(trace: &Value, template: &Op) -> Vec<Signed> {
    let txns = trace["txns"].as_array().unwrap();
    let mut tips: Vec<OpId> = Vec::with_capacity(txns.len());
    let mut history = Vec::with_capacity(160_700);
    for (i, txn) in txns.iter().enumerate() {
        let author = trace_author(txn["agent"].as_u64().unwrap());
        let mut parents = txn["parents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|parent| tips[parent.as_u64().unwrap() as usize])
            .collect();
        let first = history.len();
        for patch in txn["patches"].as_array().unwrap() {
            let pos = u32::try_from(patch[0].as_u64().unwrap()).unwrap();
            let len = u32::try_from(patch[1].as_u64().unwrap()).unwrap();
            let text = patch[2].as_str().unwrap();
            let delete = (len != 0).then_some(Payload::Delete { pos, len });
            let insert = (!text.is_empty()).then(|| insert(pos, text));
            for payload in delete.into_iter().chain(insert) {
                let frame = trace_frame(template, parents, author, i as u64, payload);
                parents = [frame.id].into();
                history.push(frame);
            }
        }
        assert!(history.len() > first);
        tips.push(history.last().unwrap().id);
    }
    assert_eq!(history.len(), 160_700);
    history
}

fn position_zero(world: &World, trace: &Value, k: u32) {
    let dir = Directory::new();
    let options = Options {
        delivery: DeliveryBudget {
            total_bytes: 0,
            ..DeliveryBudget::default()
        },
        ..Options::default()
    };
    let (grant, create_doc, template) = trace_setup(world);
    let doc = NodeId(create_doc.id.0);
    let mut store = create(&dir, options);
    admit(&mut store, &grant);
    admit(&mut store, &create_doc);
    let frames = c2_frames(trace, &template);
    let positions: HashMap<_, _> = frames.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    ingest(&mut store, &frames);
    drop(frames);
    let base = store.test_load_text(doc).unwrap();
    let stats = base.stats();
    let visible = base.visible();
    assert_eq!(to_string(&visible), trace["endContent"].as_str().unwrap());
    let (pos, oldest) = visible
        .iter()
        .enumerate()
        .min_by_key(|(_, c)| positions[&c.id.op])
        .unwrap();
    let oldest_id = oldest.id;
    let oldest_index = positions[&oldest_id.op];
    assert_eq!(oldest_index, 22);
    let visible_len = visible.len();
    let delete_intent = 1_000_000;
    let delete = trace_frame(
        &template,
        base.applied_frontier(),
        DELETER,
        delete_intent,
        Payload::Delete {
            pos: u32::try_from(pos).unwrap(),
            len: 1,
        },
    );
    drop(base);
    let mut suffix = vec![delete];
    for edit in 0..k {
        suffix.push(trace_frame(
            &template,
            [suffix.last().unwrap().id].into(),
            TYPIST,
            delete_intent + 1 + u64::from(edit),
            insert(0, "z"),
        ));
    }
    suffix.push(trace_frame(
        &template,
        [suffix.last().unwrap().id].into(),
        DELETER,
        delete_intent + 1 + u64::from(k),
        Payload::Undo {
            target: IntentKey {
                author: DELETER,
                intent: IntentId::from_u64(delete_intent),
            },
        },
    ));
    ingest(&mut store, &suffix);
    store.close().unwrap();

    let store = open(&dir, options);
    store.take_a3_counters();
    let loaded = store.test_load_text(doc).unwrap();
    let visible = loaded.visible();
    assert_eq!(visible.len(), visible_len + k as usize);
    assert!(visible.iter().any(|c| c.id == oldest_id));
    assert_eq!(loaded.stats().fast_path - stats.fast_path, 1 + u64::from(k));
    assert_eq!(loaded.stats().rebuilds - stats.rebuilds, 1);
    assert_eq!(
        loaded.stats().replayed - stats.replayed,
        (160_700 - oldest_index + suffix.len() - 1) as u64
    );
    assert_eq!(loaded.stats().chars_shown - stats.chars_shown, 1);
    let counters = store.take_a3_counters();
    let rows = 160_700 + suffix.len();
    super::assert_replay(&counters, rows as u64);
    println!(
        "P0 C2 sha256={TRACE_SHA256} k={k} pos={pos} oldest_index={oldest_index} rebuild_replayed={} counters={counters:?}",
        loaded.stats().replayed - stats.replayed,
    );
    profile(&store, template.target, rows, &format!("C2-k{k}"), [0, 0]);
}

#[allow(dead_code)] // Only the standalone reference target registers this measurement.
pub(super) fn measure_p0_position_zero() {
    let path = std::env::var_os("P2C_C2_TRACE").expect("set P2C_C2_TRACE to the pinned C2.json");
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), TRACE_SHA256);
    let trace: Value = serde_json::from_slice(&bytes).unwrap();
    let world = World::build();
    for k in [0, 10_000] {
        position_zero(&world, &trace, k);
    }
}
