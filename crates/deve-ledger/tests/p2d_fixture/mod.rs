#![allow(dead_code)]

use crate::harness::{descriptor, frame, node, signed, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{Signed, World, key, repo};
use deve_ledger::store::{Options, Store, codec::RequestKey};
use deve_ledger::{Response, State};
use deve_model::{DocId, IntentKey, NodeId, NodeKind, NodeRef, OpId, Payload, Target, TreeMove};

pub fn start(dir: &Directory, options: Options<'_>) -> Store {
    let mut store = Store::create(&dir.0, &descriptor(), repo("R1"), options, NO_TIME).unwrap();
    store.set_shadow_oracle(false);
    store
}

pub fn open(dir: &Directory, options: Options<'_>) -> Store {
    let mut store = Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap();
    store.set_shadow_oracle(false);
    store
}

pub fn admit(store: &mut Store, signed: &Signed) {
    assert_eq!(
        store.deliver(&frame(signed), NO_TIME).unwrap(),
        Response::New(State::Admitted),
        "{:?}",
        signed.op
    );
}

pub fn seed(store: &mut Store, world: &World, names: &[&str]) {
    for name in names {
        admit(store, world.get(name));
    }
}

pub fn ingest(store: &mut Store, frames: &[Signed]) {
    let frames: Vec<_> = frames.iter().map(frame).collect();
    let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
    assert_eq!(
        store.test_ingest_history(&frames).unwrap(),
        vec![Response::New(State::Admitted); frames.len()]
    );
}

pub fn tree(world: &World, parents: &[OpId], payload: Payload, intent: u64) -> Signed {
    let mut op = world.get("c0").op.clone();
    op.parents = parents.iter().copied().collect();
    op.intent = deve_model::IntentId::from_u64(intent);
    op.payload = payload;
    signed(op, "D1")
}

pub fn make_doc(name: &str) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Doc),
        new_parent: NodeId::ROOT,
        name: name.to_owned(),
    })
}

pub fn move_node(doc: DocId, name: &str) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::Existing(doc),
        new_parent: NodeId::ROOT,
        name: name.to_owned(),
    })
}

pub fn doc_edit(
    world: &World,
    doc: DocId,
    payload: Payload,
    parents: &[OpId],
    auth: &[OpId],
    intent: u64,
) -> Signed {
    let mut op = text_op(world, "c0", payload, parents, auth, intent).op;
    op.target = Target::Doc(doc);
    signed(op, "D1")
}

pub fn undo_for(op: &Signed) -> Payload {
    Payload::Undo {
        target: IntentKey {
            author: op.op.author,
            intent: op.op.intent,
        },
    }
}

pub fn request(n: u8) -> RequestKey {
    RequestKey {
        creating_key: key("D1"),
        request_id: [n; 16],
    }
}

pub fn hot_options(budget: u64) -> Options<'static> {
    Options {
        replica_budget: budget,
        ..Options::default()
    }
}

pub fn first_doc(world: &World) -> DocId {
    node(world, "c0")
}
