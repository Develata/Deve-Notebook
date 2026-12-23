//! Calls and writes that the read suites share.
use super::{Fixture, host::command};
use deve_app::device::{DeviceKey, Domain, KeyStore};
use deve_model::{
    BranchId, IntentId, NodeId, NodeKind, NodeRef, OpId, Payload, TreeMove,
    request::{Command, CommandBase, EditInput, Splice},
    wire::*,
};
use deve_protocol::client::{Client, Response};
use sha2::{Digest as _, Sha256};
use tokio::net::UnixStream;

pub type Peer = Client<UnixStream>;

pub async fn refused(peer: &mut Peer, call: &Call<'_>, expected: Error<'_>) {
    match peer.call(call).await.unwrap() {
        Response::Error(e) => assert_eq!(e, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

pub fn invalid(field: &'static str, rule: ParamRule) -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: field.into(),
        rule,
    })
}

/// The id of the one op a committed write made.
pub fn committed(response: Response<'_>) -> OpId {
    match response {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        }))
        | Response::Result(Reply::EntrySubmit(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        }))
        | Response::Result(Reply::WriteFinish(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        })) => {
            assert_eq!(r.state, ReceiptState::Committed);
            r.ops[0].op
        }
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// A directory or a document made by a command; request `n` is its own.
/// Its node is the creating op's ID.
pub async fn make(
    f: &Fixture,
    peer: &mut Peer,
    n: u16,
    kind: NodeKind,
    parent: NodeId,
    name: &'static str,
    base: &[OpId],
) -> OpId {
    // Request and intent are the same 16 bytes, from the number.
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    let base = CommandBase {
        branch: BranchId::MAIN,
        base: base.iter().copied().collect(),
        intent: IntentId(id),
    };
    let cmd = match kind {
        NodeKind::Dir => Command::DirCreate { parent, base, name },
        NodeKind::Doc => Command::DocCreate { parent, base, name },
    };
    let mut call = command(f, 0, cmd);
    call.request_id = id;
    committed(peer.call(&Call::Command(call)).await.unwrap())
}

pub fn node(op: OpId) -> NodeId {
    NodeId(op.0)
}

/// Replace `len` scalars at `pos` of `doc`, based on the op `base`.
pub async fn splice(
    f: &Fixture,
    peer: &mut Peer,
    n: u16,
    doc: NodeId,
    base: OpId,
    (pos, len): (u32, u32),
    text: &'static str,
) -> OpId {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    let base = CommandBase {
        branch: BranchId::MAIN,
        base: [base].into(),
        intent: IntentId(id),
    };
    let edit = Command::DocEdit {
        doc,
        base,
        merge: false,
        input: EditInput::Splices(vec![Splice { pos, len, text }]),
    };
    let mut call = command(f, 0, edit);
    call.request_id = id;
    committed(peer.call(&Call::Command(call)).await.unwrap())
}

/// A token that passes its checksum with a position nobody could have been
/// given: the checksum has no key, so any bytes can be sealed. `real` supplies
/// the query; `version` is the fingerprint of the heads the token names.
pub fn forged(real: &Token, version: Digest, position: &[u8]) -> Token {
    let mut body = real.0[..2 + 32].to_vec();
    body.extend_from_slice(&version);
    body.push(1);
    body.extend_from_slice(position);
    resealed(body)
}

/// Seal `body`, a token without its checksum.
pub fn resealed(mut body: Vec<u8>) -> Token {
    let mut sealed = Sha256::new();
    sealed.update(b"deve-notebook.token\0");
    sealed.update(&body);
    body.extend_from_slice(&sealed.finalize()[..16]);
    Bytes(body)
}

/// `count` more nodes of the name and kind of the node `template` made, each
/// concurrent with it: the same parents and grant, signed by the host's own
/// key. A command refuses a second node of a name, and an entry does not.
/// Request and intent numbers start at `first`.
pub fn namesakes(f: &Fixture, template: OpId, kinds: &[NodeKind], first: u8) -> Vec<EntrySubmit> {
    let store = f.open();
    let read = store.test_read().unwrap();
    let op = read.op(&template).unwrap().unwrap();
    drop(read);
    store.close().unwrap();
    let Payload::Move(base) = op.payload.clone() else {
        panic!("the template is a creation");
    };
    let key = DeviceKey::open(&f.device).unwrap();
    kinds
        .iter()
        .zip(first..)
        .map(|(kind, n)| {
            let op = deve_model::Op {
                intent: IntentId([n; 16]),
                payload: Payload::Move(TreeMove {
                    child: NodeRef::New(*kind),
                    ..base.clone()
                }),
                ..op.clone()
            };
            let body = deve_ledger::encode(&op);
            let signature = key.sign(Domain::OpSig, &body).unwrap();
            f.entry(n, &deve_ledger::encode_frame(&body, &signature))
        })
        .collect()
}
