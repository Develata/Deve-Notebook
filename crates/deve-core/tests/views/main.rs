//! Product view tests.

mod commits;
#[path = "../../../deve-ledger/tests/common/mod.rs"]
mod common;
mod pages;
mod reads;
mod replay;
mod streams;
#[path = "../../../deve-ledger/tests/support/mod.rs"]
mod support;
mod wide;
mod wire;

use deve_core::{At, DocumentPage, Engine, Scope, SnapshotPage};
use deve_ledger::store::codec::{Detail, RequestKey};
use deve_ledger::store::{
    CommandSettlement, DeliverySlice, DeliverySliceLimits, DeviceSignError, FramePlan, Options,
    Prepared, Receipt, ReceiptState, Settlement, Store,
};
use deve_ledger::{Descriptor, Response, State, encode, encode_frame, op_id, sign_op};
use deve_model::request::RequestV1;
use deve_model::{BranchId, DocId, Frontier, IntentId, NodeId, Op, OpId, Payload};
use std::{num::NonZeroUsize, time::Duration};
use support::{Signed, World, branch, key, repo, seed};

const MAIN: BranchId = BranchId::MAIN;
const CLOCK: deve_ledger::store::Clock<'static> = &|| Some(100);
const ALL: NonZeroUsize = NonZeroUsize::MAX;

/// No fixture lists more pages than this, so a loop past it is a runaway.
const MOST_PAGES: usize = 4096;

/// Stops a loop that reads pages until the listing ends. A continuation that
/// asks for a place it has asked for before, or for more places than the
/// fixture has, fails on the spot. Without it a cursor that does not advance
/// collects the same page for ever and fills the machine's memory.
struct Pages<P> {
    asked: Vec<P>,
    most: usize,
}

impl<P: Clone + std::fmt::Debug + PartialEq> Pages<P> {
    /// `most` is the number of places the fixture can have, with room to spare.
    fn new(most: usize) -> Self {
        Self {
            asked: Vec::new(),
            most,
        }
    }

    /// Record where the page just read says the next one starts.
    #[track_caller]
    fn follow(&mut self, next: Option<&P>) {
        let Some(next) = next else { return };
        assert!(
            !self.asked.contains(next),
            "the cursor does not advance: {next:?} was asked for before"
        );
        self.asked.push(next.clone());
        assert!(
            self.asked.len() <= self.most,
            "more than {} pages in a listing that cannot have them",
            self.most
        );
    }
}

#[test]
#[should_panic(expected = "does not advance")]
fn a_cursor_that_repeats_stops_the_loop() {
    let mut pages = Pages::new(10);
    for next in [1, 2, 1] {
        pages.follow(Some(&next));
    }
}

#[test]
#[should_panic(expected = "more than 2 pages")]
fn a_listing_with_too_many_pages_stops_the_loop() {
    let mut pages = Pages::new(2);
    for next in [1, 2, 3] {
        pages.follow(Some(&next));
    }
}

fn descriptor() -> Descriptor {
    Descriptor {
        root_key: key("R"),
        nonce: [0; 16],
    }
}

struct ViewSigner;

impl deve_core::DeviceSigner for ViewSigner {
    fn public_key(&self) -> deve_model::SignerKey {
        key("D1")
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&seed("D1"), body))
    }
}

fn view_engine(
    store: Store,
    path: &std::path::Path,
    budget: u64,
) -> deve_ledger::store::Result<Engine> {
    Engine::new(
        store,
        path,
        budget,
        Box::new(ViewSigner),
        Box::new(|| Some(100)),
    )
}

fn engine(budget: u64) -> (tempfile::TempDir, Engine) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::create(
        directory.path(),
        &descriptor(),
        repo("R1"),
        Options::default(),
        CLOCK,
    )
    .unwrap();
    let engine = view_engine(store, directory.path(), budget).unwrap();
    (directory, engine)
}

fn id(world: &World, name: &str) -> NodeId {
    NodeId(world.id(name).0)
}

fn f<const N: usize>(world: &World, names: [&str; N]) -> Frontier {
    names.map(|name| world.id(name)).into()
}

fn frame(signed: &Signed) -> Vec<u8> {
    encode_frame(&signed.body, &signed.signature)
}

fn signed(op: Op, signer: &str) -> Signed {
    let body = encode(&op);
    Signed {
        id: op_id(&body),
        signature: sign_op(&seed(signer), &body),
        op,
        body,
    }
}

fn deliver(engine: &mut Engine, ops: &[&Signed]) -> DeliverySlice {
    let frames: Vec<_> = ops.iter().map(|op| frame(op)).collect();
    let inputs: Vec<_> = frames.iter().map(Vec::as_slice).collect();
    let limits = DeliverySliceLimits {
        frames: usize::MAX,
        bytes: usize::MAX,
        time: Duration::MAX,
    };
    let slice = engine
        .deliver_product_slice(&inputs, limits, CLOCK)
        .unwrap();
    assert_eq!(slice.consumed, ops.len());
    slice
}

fn admit(engine: &mut Engine, ops: &[&Signed]) {
    assert_eq!(
        deliver(engine, ops).responses,
        vec![Response::New(State::Admitted); ops.len()]
    );
}

fn admit_names(engine: &mut Engine, world: &World, names: &[&str]) {
    admit(
        engine,
        &names.iter().map(|name| world.get(name)).collect::<Vec<_>>(),
    );
}

fn document(
    engine: &mut Engine,
    branch: BranchId,
    at: &At,
    doc: DocId,
) -> (Frontier, DocumentPage) {
    let page = engine
        .view_get(branch, at, Scope::Document(doc), None, ALL)
        .unwrap();
    let SnapshotPage::Document(items) = page.items else {
        panic!("document page")
    };
    (page.version, items)
}

fn char_ids(page: &DocumentPage) -> Vec<(OpId, u32)> {
    page.runs
        .iter()
        .flat_map(|run| (run.offset..run.offset + run.len).map(|offset| (run.op, offset)))
        .collect()
}

fn request(n: u8) -> RequestKey {
    RequestKey {
        creating_key: key("D1"),
        request_id: [n; 16],
    }
}

fn bootstrap(engine: &mut Engine, world: &World) -> Receipt {
    let frame = frame(world.get("g1"));
    let inputs = [frame.as_slice()];
    let digest = RequestV1::signed_entry(repo("R1"), &inputs)
        .unwrap()
        .digest();
    receipt(
        engine
            .settle_entry(request(0), repo("R1"), digest, &inputs, CLOCK)
            .unwrap(),
    )
}

fn receipt(settlement: Settlement) -> Receipt {
    let Settlement::Receipt(receipt) = settlement else {
        panic!("{settlement:?}")
    };
    assert_eq!(receipt.state, ReceiptState::Committed);
    receipt
}

fn command_receipt(settlement: CommandSettlement) -> Receipt {
    let CommandSettlement::Settled { settlement, .. } = settlement else {
        panic!("{settlement:?}")
    };
    receipt(settlement)
}

struct Plan<'a> {
    ops: &'a [&'a Signed],
    fail_at: Option<usize>,
}

impl FramePlan for Plan<'_> {
    fn frame_count(&self) -> usize {
        self.ops.len()
    }
    fn body(&self, index: usize) -> deve_ledger::store::Result<Op> {
        Ok(self.ops[index].op.clone())
    }
    fn sign(&mut self, index: usize, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        assert_eq!(body, self.ops[index].body);
        if self.fail_at == Some(index) {
            return Err(DeviceSignError::SignRefused);
        }
        Ok(self.ops[index].signature)
    }
}

fn plan<'a>(ops: &'a [&'a Signed], fail_at: Option<usize>) -> Prepared<'a, Plan<'a>> {
    Prepared::Plan {
        plan: Plan { ops, fail_at },
        detail: Detail::None.into(),
    }
}

fn anchor(
    world: &World,
    n: u64,
    branch: BranchId,
    frontier: Frontier,
    parents: Frontier,
) -> Signed {
    let mut op = world.get("AN3").op.clone();
    op.branch = branch;
    op.intent = IntentId::from_u64(n);
    op.parents = parents;
    op.auth_deps = if frontier.is_empty() {
        f(world, ["g1"])
    } else {
        frontier.clone()
    };
    if op.parents.contains(&world.id("AN3")) && frontier.is_empty() {
        op.auth_deps = Frontier::root();
    }
    let Payload::Anchor(payload) = &mut op.payload else {
        unreachable!()
    };
    payload.frontier = frontier;
    payload.name = format!("anchor-{n}");
    signed(op, "D1")
}

fn main_after_hidden(world: &World) -> Signed {
    let mut op = world.get("tX").op.clone();
    op.auth_deps = f(world, ["k1"]);
    op.intent = IntentId::from_u64(1000);
    op.payload = Payload::Insert {
        pos: 2,
        text: "M".into(),
    };
    signed(op, "D1")
}
