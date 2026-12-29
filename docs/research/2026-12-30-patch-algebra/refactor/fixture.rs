//! Public v1 fixtures and requests issued through the engine.
use deve_core::{At, CommandAnswer, DeviceSignError, DeviceSigner, Engine, Scope, SnapshotPage};
use deve_ledger::{
    Descriptor, Response, State, encode, encode_frame, op_id, parse_frame, public_key, repo_id,
    sign_op,
    store::{
        CommandSettlement, DeliverySliceLimits, PeerFrame, Pending, Receipt, ReceiptState,
        Settlement, Store,
    },
};
use deve_model::{
    ActorId, BranchId, DocId, Frontier, IntentId, NodeId, Op, OpId, Payload, RepoId, SignerKey,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
};
use std::{fs, num::NonZeroUsize, path::Path, time::Duration};

pub(super) const MAIN: BranchId = BranchId::MAIN;
pub(super) const PROPOSAL: BranchId = BranchId([b'B'; 16]);
const NEW: Option<Response> = Some(Response::New(State::Admitted));

// Public test fixtures. R, K and D2 use bytes 1, 3 and 5 respectively.
#[derive(Clone, Copy)]
pub(super) struct TestKey(u8);
const HOST: TestKey = TestKey(3);
pub(super) const AGENT: TestKey = TestKey(5);
impl DeviceSigner for TestKey {
    fn public_key(&self) -> SignerKey {
        public_key(&[self.0; 32])
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&[self.0; 32], body))
    }
}

fn repo() -> RepoId {
    repo_id(&public_key(&[1; 32]), &[0; 16])
}

fn actor() -> ActorId {
    let mut bytes = [0; 32];
    bytes[0] = b'P';
    ActorId(bytes)
}

pub(super) fn open(name: &str, create: bool) -> Engine {
    let path = Path::new(name);
    let clock = || Some(1_000);
    let store = if create {
        fs::create_dir(path).unwrap();
        let desc = Descriptor {
            root_key: public_key(&[1; 32]),
            nonce: [0; 16],
        };
        let mut s = Store::create(path, &desc, repo(), Default::default(), &clock).unwrap();
        for key in ["g1", "gH"] {
            let body = fs::read(format!("{key}.body")).unwrap();
            assert_eq!(
                op_id(&body).0.to_vec(),
                fs::read(format!("{key}.op_id")).unwrap()
            );
            let frame = encode_frame(&body, &sign_op(&[1; 32], &body));
            assert_eq!(Some(s.deliver(&frame, &clock).unwrap()), NEW);
        }
        s
    } else {
        Store::open(path, repo(), Default::default(), &clock).unwrap()
    };
    Engine::new(store, path, 1 << 22, Box::new(HOST), Box::new(clock)).unwrap()
}

pub(super) fn reopen(e: Engine, name: &str) -> Engine {
    e.close().unwrap();
    open(name, false)
}

pub(super) fn base(intent: u64, heads: impl Into<Frontier>) -> CommandBase {
    CommandBase {
        branch: MAIN,
        base: heads.into(),
        intent: IntentId::from_u64(intent),
    }
}

pub(super) fn submit(e: &mut Engine, n: u8, command: Command<'_>) -> Receipt {
    submit_as(e, n, HOST, actor(), command)
}

pub(super) fn submit_as(
    e: &mut Engine,
    n: u8,
    signer: TestKey,
    author: ActorId,
    command: Command<'_>,
) -> Receipt {
    let session = e.open_session(signer.public_key()).unwrap();
    assert_eq!(session.author(), Some(author));
    let request = RequestV1::command(repo(), author, command).unwrap();
    let answer = e.command(&session, [n; 16], &request).unwrap();
    let CommandAnswer::Settled(CommandSettlement::Settled {
        settlement: Settlement::Receipt(r),
        ..
    }) = answer
    else {
        panic!("{answer:?}")
    };
    assert_eq!(r.state, ReceiptState::Committed, "{r:?}");
    assert_eq!(r.op_count as usize, r.inline_ops.len());
    assert_eq!(r.digest, request.digest());
    r
}

pub(super) fn edit(e: &mut Engine, n: u8, doc: DocId, base: CommandBase, text: &str) -> OpId {
    let input = EditInput::Splices(vec![Splice {
        pos: 0,
        len: 0,
        text,
    }]);
    let r = submit(
        e,
        n,
        Command::DocEdit {
            base,
            doc,
            merge: false,
            input,
        },
    );
    assert_eq!(r.op_count, 1);
    r.inline_ops[0].id
}

pub(super) fn create(e: &mut Engine, key: u64) -> (DocId, OpId) {
    let d = new_document(e);
    (d, edit(e, 2, d, base(key, [OpId(d.0)]), "仍"))
}

pub(super) fn new_document(e: &mut Engine) -> DocId {
    let r = submit(
        e,
        1,
        Command::DocCreate {
            base: base(100, Frontier::root()),
            parent: NodeId::ROOT,
            name: "note",
        },
    );
    NodeId(r.inline_ops[0].id.0)
}

pub(super) fn undo(b: CommandBase, key: u64) -> Command<'static> {
    Command::UndoIntent {
        base: b,
        target_author: actor(),
        target_intent: IntentId::from_u64(key),
    }
}

pub(super) fn redo(b: CommandBase, controls: &[OpId]) -> Command<'static> {
    Command::RedoOps {
        base: b,
        targets: controls.iter().copied().collect(),
    }
}

pub(super) fn view(e: &mut Engine, d: DocId, line: BranchId, at: At) -> (bool, String) {
    // Single-threaded. No writer between the two reads.
    let mut get = |scope| {
        let page = e
            .view_get(line, &at, scope, None, NonZeroUsize::MAX)
            .unwrap();
        assert!(page.next.is_none());
        page.items
    };
    let SnapshotPage::Tree(nodes) = get(Scope::Tree) else {
        panic!()
    };
    let SnapshotPage::Document(page) = get(Scope::Document(d)) else {
        panic!()
    };
    (nodes.iter().any(|node| node.id == d), page.text)
}

pub(super) fn state(placed: bool, written: bool) -> (bool, String) {
    (placed, if written { "仍" } else { "" }.to_owned())
}

pub(super) fn id(raw: &[u8]) -> OpId {
    op_id(parse_frame(raw).unwrap().body)
}

pub(super) fn receive(e: &mut Engine, raw: &[Vec<u8>], limit: usize, duplicate: bool) {
    let frames: Vec<_> = raw
        .iter()
        .map(|wire| PeerFrame {
            wire,
            received: None,
        })
        .collect();
    let limits = DeliverySliceLimits {
        frames: limit,
        time: Duration::MAX,
        ..Default::default()
    };
    let slice = e
        .deliver_peer_slice(&frames, Pending::PEER_LIMITS, limits)
        .unwrap();
    assert_eq!(slice.consumed, limit);
    if duplicate {
        assert_eq!(slice.slots, [Some(Response::Duplicate(State::Admitted))]);
        assert!(slice.commit.is_none());
    } else {
        assert_eq!(slice.slots, vec![NEW; limit]);
        let got: Vec<_> = slice
            .commit
            .unwrap()
            .admissions
            .iter()
            .map(|a| a.id)
            .collect();
        let expected: Vec<_> = raw[..limit].iter().map(|f| id(f)).collect();
        assert_eq!(got, expected);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Absent,
    Evidence,
    Parent,
}

pub(super) fn insertion(
    seed: &Op,
    line: BranchId,
    intent: u64,
    c: char,
    parents: Frontier,
    auth_deps: Frontier,
) -> Vec<u8> {
    original(&Op {
        branch: line,
        intent: IntentId::from_u64(intent),
        payload: Payload::Insert {
            pos: 0,
            text: c.into(),
        },
        parents,
        auth_deps,
        ..seed.clone()
    })
}

pub(super) fn original(op: &Op) -> Vec<u8> {
    let body = encode(op);
    encode_frame(&body, &sign_op(&[3; 32], &body))
}
