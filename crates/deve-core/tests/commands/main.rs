//! End-to-end command tests with the product writer, real signatures and reopen.

mod alias;
mod anchor;
mod bootstrap;
#[path = "../../../deve-ledger/tests/common/mod.rs"]
mod common;
mod control;
mod decode;
mod deletions;
mod edit;
mod session;
mod settle;
mod signing;
#[path = "../../../deve-ledger/tests/support/mod.rs"]
mod support;
mod temp_graph;
mod tree_change;
mod tree_create;
mod wide;

use deve_core::{
    At, CommandAnswer, CommandError, DeviceSignError, DeviceSigner, Engine, FieldError, Scope,
    Session,
};
use deve_ledger::store::{
    CommandSettlement, DeliverySliceLimits, Options, Receipt, ReceiptState, RequestStatus,
    Settlement, Store,
    codec::{self, Detail, RequestKey},
};
use deve_ledger::{Descriptor, Response, State, encode, encode_frame, op_id, sign_op};
use deve_model::{
    code::Code,
    request::{Command, CommandBase, RequestV1},
    *,
};
use std::sync::OnceLock;
use support::{World, actor, key, repo, seed, unhex, unhex_array};

const MAIN: BranchId = BranchId::MAIN;
const CLOCK: deve_ledger::store::Clock<'static> = &|| Some(1000);

struct Signer(&'static str);
impl DeviceSigner for Signer {
    fn public_key(&self) -> SignerKey {
        key(self.0)
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        SIGNATURES.with(|n| n.set(n.get() + 1));
        Ok(sign_op(&seed(self.0), body))
    }
}

thread_local! {
    static SIGNATURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Signatures made by any harness `Signer` on this test's thread.
fn signatures() -> usize {
    SIGNATURES.with(|n| n.get())
}

/// The ROOT children named `name`, read from the tip.
fn root_named(e: &mut Engine, name: &str) -> Vec<deve_core::Node> {
    e.tree_list(
        MAIN,
        &At::Tip,
        NodeId::ROOT,
        None,
        std::num::NonZeroUsize::MAX,
    )
    .unwrap()
    .items
    .into_iter()
    .filter(|n| n.name == name)
    .collect()
}

fn vectors() -> &'static serde_json::Value {
    static V: OnceLock<serde_json::Value> = OnceLock::new();
    V.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../../docs/research/2026-12-15-p5-vectors/vectors.json"
        ))
        .unwrap()
    })
}

fn world() -> &'static World {
    static W: OnceLock<World> = OnceLock::new();
    W.get_or_init(World::build)
}

fn signed(op: &Op, signer: &str) -> Vec<u8> {
    let body = encode(op);
    encode_frame(&body, &sign_op(&seed(signer), &body))
}

fn fixture(name: &str) -> Vec<u8> {
    if name == "gH" {
        let g = &vectors()["p5_fixture_ops"]["gH"];
        let body = unhex(g["body"].as_str().unwrap());
        assert_eq!(
            op_id(&body),
            OpId(unhex_array(g["op_id"].as_str().unwrap()))
        );
        return encode_frame(&body, &sign_op(&seed("R"), &body));
    }
    let op = world().get(name);
    encode_frame(&op.body, &op.signature)
}

fn id(frame: &[u8]) -> OpId {
    op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

fn grant(n: u64, term: u64, parents: Frontier) -> Op {
    let mut op = deve_ledger::decode_body(deve_ledger::parse_frame(&fixture("gH")).unwrap().body)
        .unwrap()
        .op;
    op.intent = IntentId::from_u64(n);
    op.parents = parents;
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.lease_term = term;
    op
}

fn revoke(grant_id: OpId) -> Op {
    let mut op = grant(800, 0, [grant_id].into());
    op.payload = Payload::Revocation(Revocation {
        grant: grant_id,
        reason: RevocationReason::Revoked,
    });
    op
}

struct Db(tempfile::TempDir);

impl Db {
    fn new(frames: &[Vec<u8>]) -> Self {
        let db = Self(tempfile::tempdir().unwrap());
        let mut s = Store::create(
            db.0.path(),
            &Descriptor {
                root_key: key("R"),
                nonce: [0; 16],
            },
            repo("R1"),
            Options::default(),
            CLOCK,
        )
        .unwrap();
        for frame in frames {
            assert_eq!(
                s.deliver(frame, CLOCK).unwrap(),
                Response::New(State::Admitted)
            );
        }
        s.close().unwrap();
        db
    }
    fn vector(name: &str) -> Self {
        Self::new(
            &vectors()["stores"][name]["admitted"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| fixture(n.as_str().unwrap()))
                .collect::<Vec<_>>(),
        )
    }
    fn host() -> Self {
        Self::vector("store_S")
    }
    fn open(&self) -> Store {
        Store::open(self.0.path(), repo("R1"), Options::default(), CLOCK).unwrap()
    }
    fn engine(&self) -> Engine {
        let mut e = Engine::new(
            self.open(),
            self.0.path(),
            0,
            Box::new(Signer("K")),
            Box::new(|| Some(1000)),
        )
        .unwrap();
        // Every stale edit also runs the old comparison (D93, step 2).
        e.test_comparison(false, true);
        e
    }
    fn reopen(&self, e: Engine) -> Engine {
        e.close().unwrap();
        self.engine()
    }
}

fn deliver(e: &mut Engine, frame: &[u8]) -> Response {
    e.deliver_product_slice(&[frame], DeliverySliceLimits::default(), CLOCK)
        .unwrap()
        .responses
        .remove(0)
}

fn base(n: u64) -> CommandBase {
    CommandBase {
        branch: MAIN,
        base: Frontier::root(),
        intent: IntentId::from_u64(n),
    }
}

fn request(command: Command<'_>) -> RequestV1<'_> {
    RequestV1::command(repo("R1"), actor("P"), command).unwrap()
}

fn create(name: &str) -> RequestV1<'_> {
    request(Command::DocCreate {
        parent: NodeId::ROOT,
        base: base(6),
        name,
    })
}

fn req(signer: &str, n: u8) -> RequestKey {
    RequestKey {
        creating_key: key(signer),
        request_id: [n; 16],
    }
}

/// One command in a session of its own, opened just before it.
fn run(e: &mut Engine, k: RequestKey, r: &RequestV1<'_>) -> CommandSettlement {
    let session = e.open_session(k.creating_key).unwrap();
    run_in(e, &session, k.request_id, r)
}

/// One command in an open session.
fn run_in(
    e: &mut Engine,
    session: &Session,
    request_id: [u8; 16],
    r: &RequestV1<'_>,
) -> CommandSettlement {
    let CommandAnswer::Settled(answer) = e.command(session, request_id, r).unwrap() else {
        panic!("unexpected field error")
    };
    answer
}

fn receipt(answer: CommandSettlement) -> Receipt {
    let CommandSettlement::Settled {
        settlement: Settlement::Receipt(r),
        ..
    } = answer
    else {
        panic!("{answer:?}")
    };
    r
}

fn committed(e: &mut Engine, n: u8, r: &RequestV1<'_>) -> Receipt {
    let receipt = receipt(run(e, req("K", n), r));
    assert_eq!(receipt.state, ReceiptState::Committed);
    assert_eq!(receipt.digest, r.digest());
    assert_eq!(receipt.key, req("K", n));
    assert_eq!(receipt.op_count, 1);
    receipt
}

fn check_detail(r: &Receipt, detail: Detail) {
    let (tag, bytes) = codec::encode_detail(&detail).unwrap();
    assert_eq!(r.detail_tag, tag);
    assert_eq!(r.inline_detail.as_ref(), Some(&bytes));
}

fn rejected(r: &Receipt, code: Code, detail: Detail) {
    assert_eq!(
        r.state,
        ReceiptState::Rejected {
            code: code.name().into(),
            failing: None
        }
    );
    assert_eq!(r.op_count, 0);
    check_detail(r, detail);
}

fn persisted(e: &Engine, r: &Receipt) {
    assert_eq!(
        e.request_status(r.key, r.digest).unwrap(),
        RequestStatus::Receipt(r.clone())
    );
}

fn absent(e: &Engine, k: RequestKey, r: &RequestV1<'_>) {
    assert_eq!(
        e.request_status(k, r.digest()).unwrap(),
        RequestStatus::Unknown
    );
}

fn entry(e: &mut Engine, k: RequestKey, frames: &[&[u8]]) -> Settlement {
    let r = RequestV1::signed_entry(repo("R1"), frames).unwrap();
    e.settle_entry(k, r.repo, r.digest(), frames, CLOCK)
        .unwrap()
}

fn op(e: &Engine, id: OpId) -> Op {
    e.test_reader().at_cut(|cut| cut.op(id)).unwrap().unwrap()
}
fn admit(e: &mut Engine, frame: &[u8]) -> OpId {
    assert_eq!(deliver(e, frame), Response::New(State::Admitted));
    id(frame)
}
fn method<'a>(r: &'a RequestV1<'a>) -> &'a Command<'a> {
    let request::RequestForm::Command(c) = &r.form else {
        unreachable!()
    };
    c.command()
}
fn next(e: &Engine, r: &RequestV1<'_>, receipt: &Receipt) -> Frontier {
    e.next_base(method(r), receipt.inline_ops.iter().map(|o| o.id))
        .unwrap()
        .unwrap()
}

/// D1's session as P, then `g1`. `g1` names two authors, so a grant of its own
/// (returned) binds P before it (D69).
fn device() -> (Db, Engine, Session, OpId) {
    let mut first = grant(980, 0, Frontier::root());
    let Payload::Grant(g) = &mut first.payload else {
        unreachable!()
    };
    g.grantee = key("D1");
    let frame = signed(&first, "R");
    let db = Db::new(std::slice::from_ref(&frame));
    let mut e = db.engine();
    e.test_set_signer(Box::new(Signer("D1")));
    let session = e.open_session(key("D1")).unwrap();
    assert_eq!(session.author(), Some(actor("P")));
    admit(&mut e, &fixture("g1"));
    (db, e, session, id(&frame))
}

fn vector_request(name: &str) -> Vec<u8> {
    let v = &vectors()["commands"][name];
    assert_eq!(v["store"], "store_S");
    let raw = unhex(v["request"].as_str().unwrap());
    let r = RequestV1::decode_command(&raw).unwrap();
    assert_eq!(r.encode(), raw);
    assert_eq!(r.digest(), unhex_array(v["digest"].as_str().unwrap()));
    raw
}
