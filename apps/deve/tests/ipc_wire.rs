//! Every method, result form, push and error code of the wire, from a real host
//! (`docs/work/2-p6-wire.md` and S2's shared table of examples).
//!
//! Each message a connection here receives passes one recorder: it is decoded,
//! as the answer of the call that waits for it, encoded again and compared byte
//! for byte. At the end what was seen is held against the signed tables, so a
//! method, a result form, a push or a code that no scenario reaches fails.
//! Values differ from host to host, so the table's bytes are not replayed.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, WAIT,
    faults::unknown,
    host::{
        Host, Raw, command, command_as,
        grant::{AUTHOR, grant, grant_op, signed},
        hello, run_within,
    },
    recovery::{large_rejection, other_key, signing},
    streams::{WINDOW, Watch, ack, close, open, resume, splice_call},
    upload::{SMALL_PART, Wire, base64, small_parts},
};
use deve_app::{
    device::{DeviceKey, Domain, KeyStore},
    host::Point,
};
use deve_core::{DeviceSignError, DeviceSigner};
use deve_ledger::store::{
    DeliveryBudget, ViewUpdateFault, ViewUpdatePoint, with_view_update_fault,
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Frontier, IntentId, NodeId, NodeKind, NodeRef, OpId,
    Payload, ProposalScope, RepoId, Revocation, RevocationReason, SignerKey, TreeMove,
    json::{self, Encode, Incoming, Outgoing},
    request::{Command, CommandBase, CommandV1, EditInput, RequestForm, RequestV1},
    session::proof_message,
    wire::*,
};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

const WIRE: &str = include_str!("../../../docs/work/2-p6-wire.md");

/// The codes of the signed table that no path of the host or the protocol
/// server builds, each with the reason.
const NEVER: &[(&str, &str)] = &[];

/// The forms of the shared table that a real host cannot give.
const NOT_FROM_A_HOST: &[(&str, &str)] = &[];

const OTHER: BranchId = BranchId([0x42; 16]);
/// Far more than one scenario makes a connection read.
const MOST: usize = 4096;

// ---- The recorder ----

struct Seen {
    methods: BTreeSet<&'static str>,
    pushes: BTreeSet<&'static str>,
    /// Each code with how it came: `error`, `reset` or `close`.
    codes: BTreeSet<(&'static str, &'static str)>,
    forms: BTreeSet<String>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen {
    methods: BTreeSet::new(),
    pushes: BTreeSet::new(),
    codes: BTreeSet::new(),
    forms: BTreeSet::new(),
});

/// The object keys of `value` under `at`, and the tags among them.
fn forms(at: &str, value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let path = format!("{at}.{key}");
                if let ("kind" | "state" | "outcome" | "proposals" | "reason", Value::String(tag)) =
                    (key.as_str(), inner)
                {
                    into.insert(format!("{path}={tag}"));
                }
                forms(&path, inner, into);
                into.insert(path);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| forms(at, v, into)),
        _ => {}
    }
}

/// Decode `text` as a client must, encode it again, and keep what it holds.
fn record(text: &str, method: Option<Method>) {
    let message = json::incoming(text).unwrap_or_else(|e| panic!("{e:?}: {text}"));
    let value: Value = serde_json::from_str(text).unwrap();
    let mut seen = SEEN.lock().unwrap();
    let again = match &message {
        Incoming::Result(answer) => {
            let method = method.unwrap_or_else(|| panic!("no call waits: {text}"));
            let reply = answer
                .decode(method)
                .unwrap_or_else(|e| panic!("{e:?}: {text}"));
            seen.methods.insert(method.name());
            forms(method.name(), &value["result"], &mut seen.forms);
            Outgoing::Result(&answer.id, &reply).to_json()
        }
        Incoming::Error(id, error) => {
            seen.codes.insert((error.code().name(), "error"));
            Outgoing::Error(id.as_deref(), error).to_json()
        }
        Incoming::Push(push) => {
            seen.pushes.insert(push.name());
            forms(push.name(), &value["params"], &mut seen.forms);
            if let Push::StreamReset(reset) = push {
                seen.codes.insert((reset.code.name(), "reset"));
            }
            Outgoing::Push(push).to_json()
        }
    };
    assert_eq!(again, text);
}

/// A raw connection. Every message it receives passes [`record`].
struct Conn {
    raw: Raw,
    /// The calls not yet answered, by their IDs.
    pending: BTreeMap<String, Method>,
    next: u32,
    /// Pushes read while an answer was awaited.
    pushed: VecDeque<String>,
}

enum Got {
    Answer(Option<String>, String),
    Push(String),
}

impl Conn {
    fn new(raw: Raw) -> Self {
        Self {
            raw,
            pending: BTreeMap::new(),
            next: 0,
            pushed: VecDeque::new(),
        }
    }

    /// A connection past `hello`.
    async fn open(host: &Host<'_>) -> Self {
        let mut c = Self::new(host.raw().await);
        c.ok(&hello(host.fixture.repo, host.fixture.instance()))
            .await;
        c
    }

    async fn send(&mut self, call: &Call<'_>) -> String {
        self.next += 1;
        let id = format!("c{}", self.next);
        self.pending.insert(id.clone(), call.method());
        self.raw.call(&id, call).await;
        id
    }

    /// Read and record one message.
    async fn read(&mut self) -> Got {
        let text = self.raw.text().await;
        let (id, push) = match json::incoming(&text).unwrap() {
            Incoming::Result(r) => (Some(r.id.to_string()), false),
            Incoming::Error(id, _) => (id.map(|i| i.to_string()), false),
            Incoming::Push(_) => (None, true),
        };
        let method = id.as_ref().and_then(|id| self.pending.remove(id));
        record(&text, method);
        if push {
            Got::Push(text)
        } else {
            Got::Answer(id, text)
        }
    }

    async fn answer(&mut self, id: &str) -> String {
        loop {
            match self.read().await {
                Got::Push(text) => {
                    assert!(self.pushed.len() < MOST, "a runaway");
                    self.pushed.push_back(text);
                }
                Got::Answer(got, text) => {
                    assert_eq!(got.as_deref(), Some(id), "{text}");
                    return text;
                }
            }
        }
    }

    /// The call's answer, which is a result.
    async fn ok(&mut self, call: &Call<'_>) -> String {
        let id = self.send(call).await;
        let text = self.answer(&id).await;
        assert!(
            matches!(json::incoming(&text), Ok(Incoming::Result(_))),
            "{call:?}: {text}"
        );
        text
    }

    async fn refused(&mut self, call: &Call<'_>, code: &str) {
        let id = self.send(call).await;
        let text = self.answer(&id).await;
        assert_eq!(code_of(&text), code, "{call:?}: {text}");
    }

    /// Send `text` as it stands: the error that answers it has `code`.
    async fn bad(&mut self, text: &str, code: &str) {
        self.raw.send(text).await;
        match self.read().await {
            Got::Answer(_, answer) => assert_eq!(code_of(&answer), code, "{text}: {answer}"),
            Got::Push(push) => panic!("{push}"),
        }
    }

    async fn closed(&mut self, close: u16, reason: &str) {
        self.raw.close(close, reason).await;
        if let Some(code) = ErrorCode::from_name(reason) {
            SEEN.lock().unwrap().codes.insert((code.name(), "close"));
        }
    }

    async fn push(&mut self) -> String {
        if let Some(text) = self.pushed.pop_front() {
            return text;
        }
        match self.read().await {
            Got::Push(text) => text,
            Got::Answer(_, text) => panic!("expected a push: {text}"),
        }
    }

    /// The pushes up to and with the first `name`, which is returned.
    async fn push_to(&mut self, name: &str) -> String {
        for _ in 0..MOST {
            let text = self.push().await;
            let Ok(Incoming::Push(push)) = json::incoming(&text) else {
                unreachable!("a push")
            };
            if push.name() == name {
                return text;
            }
        }
        panic!("no {name}")
    }

    async fn write(&mut self, call: &Call<'_>) -> WriteAnswer {
        let method = call.method();
        written(&self.ok(call).await, method)
    }

    /// A call that commits one op, which is returned.
    async fn commit(&mut self, call: &Call<'_>) -> OpId {
        let answer = self.write(call).await;
        match answer.outcome {
            WriteOutcome::Receipt(r) => {
                assert_eq!(r.state, ReceiptState::Committed, "{call:?}: {r:?}");
                r.ops[0].op
            }
            other => panic!("expected a receipt, got {other:?}"),
        }
    }
}

fn code_of(text: &str) -> &'static str {
    match json::incoming(text) {
        Ok(Incoming::Error(_, error)) => error.code().name(),
        _ => panic!("expected an error: {text}"),
    }
}

fn reset_code(text: &str) -> &'static str {
    match json::incoming(text) {
        Ok(Incoming::Push(Push::StreamReset(reset))) => reset.code.name(),
        _ => panic!("expected a reset: {text}"),
    }
}

/// The error that `text` answers with, detail and all.
fn assert_error(text: &str, expected: Error<'_>) {
    let Ok(Incoming::Error(_, error)) = json::incoming(text) else {
        panic!("expected {expected:?}: {text}")
    };
    assert_eq!(error, expected, "{text}");
}

fn reply(text: &str, method: Method) -> Reply<'_> {
    let Ok(Incoming::Result(answer)) = json::incoming(text) else {
        panic!("{text}")
    };
    answer.decode(method).unwrap()
}

fn written(text: &str, method: Method) -> WriteAnswer {
    match reply(text, method) {
        Reply::Command(w) | Reply::EntrySubmit(w) | Reply::WriteFinish(w) => w,
        other => panic!("{other:?}"),
    }
}

fn receipt(answer: WriteAnswer) -> Receipt {
    match answer.outcome {
        WriteOutcome::Receipt(r) => *r,
        other => panic!("expected a receipt, got {other:?}"),
    }
}

// ---- Calls ----

fn base(n: u8, heads: &[OpId]) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        base: heads.iter().copied().collect(),
        intent: IntentId([n; 16]),
    }
}

fn cmd(f: &Fixture, n: u8, command_: Command<'static>) -> Call<'static> {
    Call::Command(command(f, n, command_))
}

fn create(
    f: &Fixture,
    n: u8,
    kind: NodeKind,
    parent: NodeId,
    name: &'static str,
    heads: &[OpId],
) -> Call<'static> {
    let base = base(n, heads);
    cmd(
        f,
        n,
        match kind {
            NodeKind::Dir => Command::DirCreate { parent, base, name },
            NodeKind::Doc => Command::DocCreate { parent, base, name },
        },
    )
}

fn splices(
    f: &Fixture,
    n: u8,
    doc: NodeId,
    head: OpId,
    spans: &[(u32, u32, &'static str)],
) -> Call<'static> {
    splice_call(f, u16::from(n), doc, head, spans)
}

fn node(op: OpId) -> NodeId {
    NodeId(op.0)
}

fn submit(f: &Fixture, n: u8, frame: &[u8]) -> Call<'static> {
    Call::EntrySubmit(f.entry(n, frame))
}

fn repo_status() -> Call<'static> {
    Call::RepoStatus(Empty {})
}

fn status(id: RequestId, digest: Digest) -> Call<'static> {
    Call::RequestStatus(RequestStatus {
        request_id: id,
        digest,
    })
}

fn status_of(call: &Call<'_>) -> Call<'static> {
    match call {
        Call::Command(c) => status(c.request_id, c.digest),
        Call::EntrySubmit(c) => status(c.request_id, c.digest),
        other => panic!("not a write: {other:?}"),
    }
}

fn detail(r: &Receipt, section: u8, page: u64) -> Call<'static> {
    Call::RequestDetail(RequestDetail {
        request_id: r.request_id,
        digest: r.digest,
        fingerprint: r.fingerprint,
        section,
        page,
    })
}

fn view_get(scope: Scope, at: At, page: Option<Token>) -> Call<'static> {
    Call::ViewGet(ViewGet {
        branch: BranchId::MAIN,
        scope,
        at,
        page,
    })
}

fn checkout(scope: Scope, at: At, page: Option<Token>) -> Call<'static> {
    Call::ViewCheckout(ViewCheckout {
        branch: BranchId::MAIN,
        at,
        scope,
        page,
    })
}

fn tree_list(at: At, parent: NodeId, page: Option<Token>) -> Call<'static> {
    Call::TreeList(TreeList {
        branch: BranchId::MAIN,
        at,
        parent,
        page,
    })
}

fn resolve(components: &[&str]) -> Call<'static> {
    Call::TreeResolve(TreeResolve {
        branch: BranchId::MAIN,
        at: At::Tip,
        root: TreeRoot::Root,
        components: components.iter().copied().collect(),
        page: None,
    })
}

fn history(at: At, doc: NodeId, page: Option<Token>) -> Call<'static> {
    Call::HistoryList(HistoryList {
        branch: BranchId::MAIN,
        at,
        doc,
        filter: None,
        page,
    })
}

fn anchors(at: At, name: Option<&'static str>) -> Call<'static> {
    Call::AnchorList(AnchorList {
        branch: BranchId::MAIN,
        at,
        name: name.map(Into::into),
        page: None,
    })
}

fn grants() -> Call<'static> {
    Call::IdentityGrants(IdentityGrants {
        at: At::Tip,
        grantee: None,
        page: None,
    })
}

fn aliases(page: Option<Token>) -> Call<'static> {
    Call::BranchAliasList(BranchAliasList { page })
}

fn alias(name: &'static str) -> Call<'static> {
    Call::BranchAliasResolve(BranchAliasResolve { name: name.into() })
}

fn heads(frontier_ref: FrontierRef) -> Call<'static> {
    Call::FrontierHeads(FrontierHeads {
        frontier_ref,
        page: 0,
    })
}

fn inclusion(at: At, ops: &[OpId]) -> Call<'static> {
    Call::ViewInclusion(ViewInclusion {
        branch: BranchId::MAIN,
        at,
        ops: ops.to_vec(),
    })
}

fn frontier_body(ids: &[OpId]) -> Vec<u8> {
    let mut bytes = u32::try_from(ids.len()).unwrap().to_be_bytes().to_vec();
    ids.iter().for_each(|id| bytes.extend_from_slice(&id.0));
    bytes
}

fn frontier_begin(bytes: &[u8]) -> Call<'static> {
    Call::FrontierBegin(FrontierBegin {
        digest: Sha256::digest(bytes).into(),
        total_bytes: bytes.len() as u64,
        part_count: 1,
    })
}

fn begun(text: &str, method: Method) -> u32 {
    match reply(text, method) {
        Reply::FrontierBegin(u) | Reply::WriteBegin(u) => u.upload_id,
        other => panic!("{other:?}"),
    }
}

/// Register `ids` by upload, in one part.
async fn register(c: &mut Conn, ids: &[OpId]) -> Version {
    let bytes = frontier_body(ids);
    let upload_id = begun(&c.ok(&frontier_begin(&bytes)).await, Method::FrontierBegin);
    let data = base64(&bytes);
    c.ok(&Call::FrontierPart(FrontierPart {
        upload_id,
        index: 0,
        data: PartData::new(&data),
    }))
    .await;
    let text = c
        .ok(&Call::FrontierFinish(FrontierFinish { upload_id }))
        .await;
    match reply(&text, Method::FrontierFinish) {
        Reply::FrontierFinish(r) => r.version,
        other => panic!("{other:?}"),
    }
}

/// The version a listing of the tree names.
async fn tree_version(c: &mut Conn) -> Version {
    let text = c.ok(&tree_list(At::Tip, NodeId::ROOT, None)).await;
    match reply(&text, Method::TreeList) {
        Reply::TreeList(r) => r.version,
        other => panic!("{other:?}"),
    }
}

/// A grant of every kind of author, with each optional field.
fn kinds_grant(f: &Fixture, n: u8, parents: &[OpId]) -> deve_model::Op {
    let key = deve_ledger::public_key(&[33; 32]);
    let mut op = grant_op(f.repo, key, n, parents.iter().copied().collect());
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!("a grant")
    };
    grant.authors = [
        ActorKind::Person,
        ActorKind::Agent,
        ActorKind::ExternalEditor,
        ActorKind::Plugin,
        ActorKind::Peer,
    ]
    .into_iter()
    .zip(100..)
    .map(|(kind, id)| AuthorEntry {
        actor: ActorId([id; 32]),
        kind,
        label: "a".into(),
    })
    .collect();
    grant.proposals = ProposalScope::List(vec![OTHER]);
    grant.lease_term = 100;
    grant.enrolment = Some([7; 32]);
    op
}

fn op_of(frame: &[u8]) -> OpId {
    deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

// ---- Scenarios ----

/// What the writes of the main store leave for its reads.
struct Made {
    dir: NodeId,
    doc: NodeId,
    typed: OpId,
    deleted: OpId,
    anchor: OpId,
    elsewhere: OpId,
    rejected: Call<'static>,
    committed: Call<'static>,
}

/// Every command, committed, and each as the shared table rejects it.
async fn commands(f: &Fixture, c: &mut Conn) -> Made {
    let d = c
        .commit(&create(f, 10, NodeKind::Dir, NodeId::ROOT, "d", &[]))
        .await;
    let first = create(f, 11, NodeKind::Doc, node(d), "a", &[d]);
    let a = c.commit(&first).await;
    let b = c
        .commit(&create(f, 12, NodeKind::Doc, NodeId::ROOT, "b", &[a]))
        .await;
    let rejected = create(f, 13, NodeKind::Doc, node(d), "a", &[b]);
    assert_eq!(receipt(c.write(&rejected).await).op_count, 0);

    let typed = c
        .commit(&splices(f, 14, node(a), a, &[(0, 0, "hello world")]))
        .await;
    let deleted = c
        .commit(&splices(f, 15, node(a), typed, &[(0, 6, "")]))
        .await;
    let anchored = |n, heads: &[OpId], name| {
        let anchor = Command::AnchorCreate {
            base: base(n, heads),
            name,
            message: "m",
        };
        cmd(f, n, anchor)
    };
    let anchor = c.commit(&anchored(16, &[deleted], "v1")).await;
    c.commit(&anchored(17, &[], "empty")).await;
    let undo = Command::UndoIntent {
        base: base(18, &[deleted]),
        target_author: AUTHOR,
        // `splices` numbers a write's request and intent by its first bytes.
        target_intent: IntentId(std::array::from_fn(|i| if i == 1 { 15 } else { 0 })),
    };
    let undone = c.commit(&cmd(f, 18, undo)).await;
    let redo = |n, heads: &[OpId], target| {
        let redo = Command::RedoOps {
            base: base(n, heads),
            targets: [target].into(),
        };
        cmd(f, n, redo)
    };
    let redone = c.commit(&redo(19, &[undone], undone)).await;
    assert_eq!(
        receipt(c.write(&redo(20, &[redone], typed)).await).op_count,
        0
    );

    let rename = |n, heads: &[OpId]| {
        let rename = Command::TreeRename {
            node: node(d),
            base: base(n, heads),
            name: "e",
        };
        cmd(f, n, rename)
    };
    let renamed = c.commit(&rename(21, &[b])).await;
    // The name it already has: committed, with no op.
    c.write(&rename(22, &[renamed])).await;
    let moved = |n, what: OpId, dst: NodeId, heads: &[OpId]| {
        let moved = Command::TreeMove {
            node: node(what),
            base: base(n, heads),
            dst,
        };
        cmd(f, n, moved)
    };
    let under = c.commit(&moved(23, b, node(d), &[renamed])).await;
    let sub = c
        .commit(&create(f, 24, NodeKind::Dir, node(d), "f", &[under]))
        .await;
    // A directory into its own child.
    assert_eq!(
        receipt(c.write(&moved(25, d, node(sub), &[sub])).await).op_count,
        0
    );
    let delete = Command::TreeDelete {
        node: node(b),
        base: base(26, &[sub]),
    };
    let gone = c.commit(&cmd(f, 26, delete)).await;
    let restore = |n, what: OpId, heads: &[OpId]| {
        let restore = Command::TreeRestore {
            node: node(what),
            base: base(n, heads),
            dst: NodeId::ROOT,
        };
        cmd(f, n, restore)
    };
    let back = c.commit(&restore(27, b, &[gone])).await;
    assert_eq!(receipt(c.write(&restore(28, b, &[back])).await).op_count, 0);

    let put = |n, name, expected, to| {
        let intent = IntentId([n; 16]);
        let put = Command::BranchAliasPut {
            name,
            expected,
            to,
            intent,
        };
        cmd(f, n, put)
    };
    let remove = |n, name, expected| {
        let intent = IntentId([n; 16]);
        let remove = Command::BranchAliasRemove {
            name,
            expected,
            intent,
        };
        cmd(f, n, remove)
    };
    c.write(&put(29, "x", None, OTHER)).await;
    c.write(&put(30, "x", None, BranchId([0x43; 16]))).await;
    c.write(&remove(31, "x", BranchId([0x43; 16]))).await;
    c.write(&put(32, "甲", None, OTHER)).await;
    c.write(&remove(33, "甲", OTHER)).await;

    let other = Command::AnchorCreate {
        base: CommandBase {
            branch: OTHER,
            base: [redone].into(),
            intent: IntentId([34; 16]),
        },
        name: "there",
        message: "",
    };
    let elsewhere = c.commit(&cmd(f, 34, other)).await;
    Made {
        dir: node(d),
        doc: node(a),
        typed,
        deleted,
        anchor,
        elsewhere,
        rejected,
        committed: first,
    }
}

/// Entries: admitted, rejected each way, waiting, and one with many ops.
async fn entries(f: &Fixture, c: &mut Conn) {
    let genesis = f.genesis();
    let more = kinds_grant(f, 40, &[genesis]);
    let frame = signed(&more);
    c.write(&submit(f, 40, &frame)).await;
    let mut revoke = grant_op(f.repo, f.key(), 41, [op_of(&frame)].into());
    revoke.payload = Payload::Revocation(Revocation {
        grant: op_of(&frame),
        reason: RevocationReason::Revoked,
    });
    c.write(&submit(f, 41, &signed(&revoke))).await;

    let mut leased = kinds_grant(f, 46, &[genesis]);
    let Payload::Grant(grant_) = &mut leased.payload else {
        unreachable!("a grant")
    };
    grant_.proposals = ProposalScope::None;
    let frame = signed(&leased);
    c.write(&submit(f, 46, &frame)).await;
    let mut expired = grant_op(f.repo, f.key(), 47, [op_of(&frame)].into());
    expired.payload = Payload::Revocation(Revocation {
        grant: op_of(&frame),
        reason: RevocationReason::LeaseExpired,
    });
    c.write(&submit(f, 47, &signed(&expired))).await;

    let empty = submit(f, 42, &[]);
    c.write(&empty).await;
    c.ok(&status_of(&empty)).await;
    let mut forged = grant(f.repo, f.key(), 43, [genesis].into());
    let last = forged.len() - 1;
    forged[last] ^= 1;
    let forged = submit(f, 43, &forged);
    c.write(&forged).await;
    c.ok(&status_of(&forged)).await;

    let ghost = OpId([0xEE; 32]);
    let waiting = submit(f, 44, &grant(f.repo, f.key(), 44, [ghost].into()));
    let WriteOutcome::Waiting(wait) = c.write(&waiting).await.outcome else {
        panic!("the parents are unknown")
    };
    c.ok(&status_of(&waiting)).await;
    let Call::EntrySubmit(held) = &waiting else {
        unreachable!()
    };
    let missing = |judgment| {
        Call::RequestMissing(RequestMissing {
            request_id: held.request_id,
            digest: held.digest,
            judgment,
            page: 0,
        })
    };
    c.ok(&missing(wait.judgment)).await;
    c.refused(&missing([0xAA; 16]), "PageCursorInvalid:WaitingExpired")
        .await;

    // More ops than one page of a receipt holds.
    let again = grant(f.repo, f.key(), 45, [genesis].into());
    let frames = vec![again.as_slice(); 1100];
    let many = Call::EntrySubmit(EntrySubmit {
        repo: f.repo,
        creating_key: f.key(),
        request_id: [45; 16],
        digest: RequestV1::signed_entry(f.repo, &frames).unwrap().digest(),
        frames: Frames::new(frames.iter().copied()).unwrap(),
    });
    let r = receipt(c.write(&many).await);
    c.ok(&detail(&r, 1, 1)).await;
    let mut stale = r.clone();
    stale.fingerprint[0] ^= 1;
    c.refused(&detail(&stale, 1, 1), "PageCursorInvalid:ReceiptChanged")
        .await;
}

/// Every read of the main store, and what each refuses.
async fn reads(c: &mut Conn, made: &Made) {
    let doc = Scope::Doc(made.doc);
    c.ok(&status_of(&made.committed)).await;
    c.ok(&status_of(&made.rejected)).await;
    c.ok(&status([0x99; 16], [0; 32])).await;
    let Call::Command(written) = &made.committed else {
        unreachable!()
    };
    c.ok(&status(written.request_id, [0; 32])).await;

    for parent in [NodeId::ROOT, made.dir] {
        c.ok(&tree_list(At::Tip, parent, None)).await;
    }
    for components in [&["e"][..], &["e", "a"]] {
        c.ok(&resolve(components)).await;
    }
    for scope in [doc.clone(), Scope::Tree] {
        c.ok(&view_get(scope.clone(), At::Tip, None)).await;
        c.ok(&checkout(scope, At::Tip, None)).await;
    }
    c.ok(&checkout(doc.clone(), At::Anchor(made.anchor), None))
        .await;
    c.ok(&history(At::Tip, made.doc, None)).await;
    c.ok(&anchors(At::Tip, None)).await;
    c.ok(&aliases(None)).await;
    c.ok(&alias("x")).await;
    c.ok(&alias("nope")).await;
    c.ok(&grants()).await;
    let version = tree_version(c).await;
    c.ok(&heads(version.frontier_ref)).await;
    let old = At::Frontier([made.typed].into());
    let ghost = OpId([0xEE; 32]);
    c.ok(&inclusion(old, &[made.typed, made.deleted, ghost]))
        .await;

    c.refused(&heads([0xAA; 16]), "FrontierRefExpired").await;
    let unknown = At::Frontier([ghost].into());
    c.refused(&inclusion(unknown, &[]), "UnknownBase").await;
    c.refused(&inclusion(At::Anchor(ghost), &[]), "UnknownAnchor")
        .await;
    c.refused(
        &checkout(doc.clone(), At::Anchor(made.elsewhere), None),
        "AnchorBranchMismatch",
    )
    .await;
    c.refused(&resolve(&[""]), "InvalidPath").await;
    c.refused(&resolve(&["nope"]), "PathNotFound").await;
    c.refused(&resolve(&["e", "a", "x"]), "PathNotADirectory")
        .await;
    c.refused(
        &Call::FrontierBegin(FrontierBegin {
            digest: [9; 32],
            total_bytes: 4 + 32 * 524_288,
            part_count: 65,
        }),
        "FrontierTooWide",
    )
    .await;

    // A set of one head, and one too wide for an answer to list.
    register(c, &[made.typed]).await;
    let wide: Vec<OpId> = (0..65).map(|n| OpId([n; 32])).collect();
    assert_eq!(register(c, &wide).await.heads, None);
    let body = frontier_body(&[ghost]);
    let upload_id = begun(&c.ok(&frontier_begin(&body)).await, Method::FrontierBegin);
    let abort = Call::FrontierAbort(FrontierAbort { upload_id });
    c.ok(&abort).await;
    c.refused(&abort, "UnknownUpload").await;
}

/// The requests a command makes of a multipart write.
fn wire_of(f: &Fixture, n: u8, command_: Command<'_>) -> Wire {
    let command = CommandV1::new(AUTHOR, command_).unwrap();
    let request = RequestV1 {
        repo: f.repo,
        form: RequestForm::Command(command),
    };
    Wire::new(f.key(), [n; 16], &request)
}

/// Uploads: committed, aborted, and broken each way.
async fn uploads() {
    let f = Fixture::initialized();
    // Parts small enough that a command takes two.
    let width = SMALL_PART;
    let host = f.start_with(|config, _| small_parts(&mut config.limits.wire));
    let mut c = Conn::open(&host).await;
    let message = "m".repeat(width);
    let anchor = Command::AnchorCreate {
        base: base(50, &[]),
        name: "uploaded",
        message: &message,
    };
    let wire = wire_of(&f, 50, anchor);
    assert_eq!(wire.parts(width), 2);
    let data = [wire.chunk(width, 0), wire.chunk(width, 1)];
    let begin = wire.begin(2);
    let upload = begun(&c.ok(&begin).await, Method::WriteBegin);
    // A second request's upload does not fit beside this one.
    let mut second = wire.clone();
    second.id[0] ^= 1;
    c.refused(&second.begin(2), "AssemblyLimit").await;
    c.ok(&wire.abort(upload)).await;
    c.refused(&wire.finish(upload), "UnknownUpload").await;

    let mut changed = wire.bytes[..width].to_vec();
    changed[0] ^= 1;
    let changed = base64(&changed);
    let mut identity = wire.clone();
    identity.digest[0] ^= 1;
    let mut long = wire.bytes[width..].to_vec();
    long.resize(width + 1, 0);
    let long = base64(&long);
    for (held, broken, code) in [
        (0, wire.part(0, 1, &data[1]), "AssemblyBroken:Gap"),
        (1, wire.part(0, 0, &changed), "AssemblyBroken:PartChanged"),
        (0, identity.finish(0), "AssemblyBroken:IdentityChanged"),
        (1, wire.part(0, 1, &long), "AssemblyBroken:PartTooLarge"),
        (0, wire.part(0, 0, "AB=="), "AssemblyBroken:InvalidBase64"),
        (1, wire.finish(0), "AssemblyBroken:Incomplete"),
    ] {
        let upload = begun(&c.ok(&begin).await, Method::WriteBegin);
        if held == 1 {
            c.ok(&wire.part(upload, 0, &data[0])).await;
        }
        c.refused(&of_upload(broken, upload), code).await;
    }
    let Call::WriteBegin(mut huge) = wire.begin(65) else {
        unreachable!()
    };
    huge.total_bytes = u64::from(host.limits.wire.request_bytes) + 1;
    c.refused(&Call::WriteBegin(huge), "RequestTooLarge").await;

    let upload = begun(&c.ok(&begin).await, Method::WriteBegin);
    for (index, data) in data.iter().enumerate() {
        c.ok(&wire.part(upload, index as u32, data)).await;
    }
    receipt(c.write(&wire.finish(upload)).await);
}

fn of_upload(call: Call<'_>, upload_id: u32) -> Call<'_> {
    match call {
        Call::WritePart(mut p) => {
            p.upload_id = upload_id;
            Call::WritePart(p)
        }
        Call::WriteFinish(mut w) => {
            w.upload_id = upload_id;
            Call::WriteFinish(w)
        }
        other => panic!("{other:?}"),
    }
}

/// What a command or an entry is refused for, with nothing recorded.
async fn refusals(f: &Fixture, c: &mut Conn, made: &Made) {
    let fresh = |n: u8| grant(f.repo, f.key(), n, [f.genesis()].into());
    let mut wrong = f.entry(60, &fresh(60));
    wrong.digest[0] ^= 1;
    c.refused(&Call::EntrySubmit(wrong), "DigestMismatch").await;
    let frame = fresh(61);
    let mut elsewhere = f.entry(61, &frame);
    elsewhere.repo = RepoId([7; 32]);
    elsewhere.digest = RequestV1::signed_entry(elsewhere.repo, &[&frame])
        .unwrap()
        .digest();
    c.refused(&Call::EntrySubmit(elsewhere), "RepositoryMismatch")
        .await;
    let mut other = f.entry(62, &fresh(62));
    other.creating_key = deve_ledger::public_key(&[6; 32]);
    c.refused(&Call::EntrySubmit(other), "CreatingKeyMismatch")
        .await;
    c.write(&submit(f, 63, &fresh(63))).await;
    c.refused(&submit(f, 63, &fresh(64)), "RequestConflict")
        .await;
    let first = grant(f.repo, f.key(), 65, Frontier::root());
    c.refused(&submit(f, 65, &first), "InitLedgerNotEmpty")
        .await;
    let unordered = splices(f, 66, made.doc, made.deleted, &[(5, 0, "x"), (0, 0, "y")]);
    c.refused(&unordered, "SplicesOutOfOrder").await;
    let main = Command::BranchAliasPut {
        name: "main",
        expected: None,
        to: BranchId::MAIN,
        intent: IntentId([67; 16]),
    };
    c.refused(&cmd(f, 67, main), "AliasReserved").await;
    let root = Command::TreeRename {
        node: NodeId::ROOT,
        base: base(68, &[]),
        name: "z",
    };
    c.refused(&cmd(f, 68, root), "InvalidParams").await;
    let Call::Command(made_first) = &made.committed else {
        unreachable!()
    };
    let stranger = command_as(
        f,
        69,
        ActorId([9; 32]),
        made_first.command.clone().into_command(),
    );
    c.refused(&Call::Command(stranger), "AuthorNotBound").await;
}

async fn main_store() {
    let f = Fixture::initialized();
    let (key, digest, _) = large_rejection(&f, f.key());
    let host = f.start();
    let mut c = Conn::open(&host).await;
    c.ok(&repo_status()).await;
    let made = commands(&f, &mut c).await;
    entries(&f, &mut c).await;
    refusals(&f, &mut c, &made).await;
    reads(&mut c, &made).await;
    // A detail too long to be inline is read by page.
    let text = c.ok(&status(key.request_id, digest)).await;
    let Reply::RequestStatus(found) = reply(&text, Method::RequestStatus) else {
        unreachable!()
    };
    let StatusOutcome::Receipt(long) = found.outcome else {
        panic!("the record is there")
    };
    c.ok(&detail(&long, 2, 0)).await;
}

/// The envelope, the handshake and the bound session.
async fn sessions() {
    let f = Fixture::initialized();
    let host = f.start();
    let message = |id: &str, method: &str, params: &str| {
        format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#)
    };

    let mut wrong = Conn::new(host.raw().await);
    wrong
        .refused(&hello(RepoId([0xff; 32]), f.instance()), "OpenFailed")
        .await;
    wrong.closed(1011, "OpenFailed").await;

    let mut early = Conn::new(host.raw().await);
    early
        .bad(&message("\"x\"", "repo.status", "{}"), "HelloRequired")
        .await;
    let version =
        hello(f.repo, f.instance())
            .to_json()
            .replacen(r#""version":1"#, r#""version":2"#, 1);
    early
        .bad(&message("\"x\"", "hello", &version), "IncompatibleClient")
        .await;
    early.closed(1008, "IncompatibleClient").await;

    let mut c = Conn::open(&host).await;
    c.bad("{", "ParseError").await;
    c.bad("[]", "InvalidRequest").await;
    c.bad(&message("\"x\"", "nothing", "{}"), "MethodNotFound")
        .await;
    c.bad(
        &message("\"x\"", "repo.status", r#"{"extra":1}"#),
        "InvalidParams",
    )
    .await;
    c.raw
        .send(&message("\"bad/id\"", "repo.status", "{}"))
        .await;
    c.closed(1008, "InvalidCallId").await;

    let mut c = Conn::open(&host).await;
    let limit = host.limits.wire.message_bytes as usize;
    let empty: &[u8] = &[];
    c.raw.frame_prefix(0x81, limit + 1, empty).await;
    match c.read().await {
        Got::Answer(_, text) => assert_eq!(code_of(&text), "MessageTooLarge"),
        Got::Push(push) => panic!("{push}"),
    }
    c.closed(1009, "MessageTooLarge").await;

    // The root key is never bound, and a proof must be good.
    let mut c = Conn::open(&host).await;
    let root = SessionBind {
        key: common::descriptor().root_key,
        signature: Signature([0; 64]),
    };
    c.refused(&Call::SessionBind(root), "BindNotAllowed").await;
    let (device, key) = other_key(&f);
    for good in [false, true] {
        let mut c = Conn::new(host.raw().await);
        let text = c.ok(&hello(f.repo, f.instance())).await;
        let Reply::Hello(h) = reply(&text, Method::Hello) else {
            unreachable!()
        };
        let proof = proof_message(h.repo, &h.challenge.0, key);
        let mut signature = signing(&device)(&proof);
        if !good {
            signature.0[0] ^= 1;
        }
        let bind = Call::SessionBind(SessionBind { key, signature });
        if !good {
            c.refused(&bind, "BadSessionProof").await;
            c.closed(1008, "BadSessionProof").await;
            continue;
        }
        c.ok(&bind).await;
        let Call::Command(mut command) = create(&f, 2, NodeKind::Doc, NodeId::ROOT, "a", &[])
        else {
            unreachable!()
        };
        command.creating_key = key;
        c.refused(&Call::Command(command), "CommandNeedsHostSession")
            .await;
    }
    // The host's own key, bound, has its author.
    let mut c = Conn::new(host.raw().await);
    let text = c.ok(&hello(f.repo, f.instance())).await;
    let Reply::Hello(h) = reply(&text, Method::Hello) else {
        unreachable!()
    };
    let device = DeviceKey::open(&f.device).unwrap();
    let own = KeyStore::public_key(&device);
    let proof = proof_message(h.repo, &h.challenge.0, own);
    let signature = Signature(device.sign(Domain::LocalSession, &proof).unwrap());
    c.ok(&Call::SessionBind(SessionBind {
        key: own,
        signature,
    }))
    .await;
}

/// Two calls in flight under one ID: the writer is held at its clock.
async fn duplicate_id() {
    let f = Fixture::initialized();
    type Gate = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);
    let gate = Arc::new(Mutex::new(None::<Gate>));
    let clock = gate.clone();
    let host = f.start_with(|_, env| {
        env.clock = Box::new(move || {
            if let Some((entered, release)) = clock.lock().unwrap().take() {
                entered.send(()).unwrap();
                let _ = release.recv_timeout(WAIT);
            }
            Some(2)
        });
    });
    let mut c = Conn::open(&host).await;
    let (entered, running) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    *gate.lock().unwrap() = Some((entered, wait));
    let first = Call::EntrySubmit(common::host::entry(&f, 2));
    let second = Call::EntrySubmit(common::host::entry(&f, 3));
    c.raw.call("same", &first).await;
    running.recv_timeout(WAIT).expect("the writer is held");
    c.raw.call("same", &second).await;
    c.closed(1008, "DuplicateCallId").await;
    release.send(()).unwrap();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    Healthy,
    Clock,
    Refuse,
    Unavailable,
}

struct Signer(DeviceKey, Arc<Mutex<Fault>>);

impl DeviceSigner for Signer {
    fn public_key(&self) -> SignerKey {
        KeyStore::public_key(&self.0)
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        match *self.1.lock().unwrap() {
            Fault::Healthy => self.0.sign_op_body(body),
            Fault::Clock => panic!("leased grant selected without a clock"),
            Fault::Refuse => Err(DeviceSignError::SignRefused),
            Fault::Unavailable => Err(DeviceSignError::DeviceKeyUnavailable),
        }
    }
}

/// An uninitialized store, then a signer and a clock that fail.
async fn uninitialized_and_signing() {
    let f = Fixture::new();
    let fault = Arc::new(Mutex::new(Fault::Healthy));
    let host = f.start_with(|_, env| {
        let clock = fault.clone();
        env.clock = Box::new(move || (*clock.lock().unwrap() != Fault::Clock).then_some(2));
        let signer = fault.clone();
        env.wrap_signer = Some(Box::new(move |key| Box::new(Signer(key, signer))));
    });
    let mut c = Conn::open(&host).await;
    c.ok(&repo_status()).await;
    let command = create(&f, 2, NodeKind::Doc, NodeId::ROOT, "one", &[]);
    c.refused(&command, "NotInitialized").await;
    let mut genesis = grant_op(f.repo, f.key(), 1, Frontier::root());
    let Payload::Grant(g) = &mut genesis.payload else {
        unreachable!()
    };
    // A leased grant, so that a command needs the clock.
    g.lease_term = 100;
    c.write(&submit(&f, 1, &signed(&genesis))).await;
    for (mode, code) in [
        (Fault::Clock, "ClockUnavailable"),
        (Fault::Refuse, "SignRefused"),
        (Fault::Unavailable, "DeviceKeyUnavailable"),
    ] {
        let mut c = Conn::open(&host).await;
        *fault.lock().unwrap() = mode;
        c.refused(&command, code).await;
        *fault.lock().unwrap() = Fault::Healthy;
    }
}

async fn builder_defect() {
    let f = Fixture::initialized();
    let host = f.start_with(|_, env| {
        env.tune_engine = Some(Box::new(|engine| {
            engine.test_fail_next_diff_check();
        }));
    });
    let mut c = Conn::open(&host).await;
    let doc = c
        .commit(&create(&f, 2, NodeKind::Doc, NodeId::ROOT, "one", &[]))
        .await;
    let edit = Command::DocEdit {
        doc: node(doc),
        base: base(3, &[doc]),
        merge: false,
        input: EditInput::Whole("hello"),
    };
    c.refused(&cmd(&f, 3, edit), "BuilderDefect").await;
}

/// A next base wider than the host can hold.
async fn unavailable_base() {
    let f = Fixture::initialized();
    let host = f.start_with(|config, _| {
        // The slots and, over them, room for one head.
        config.reads.versions.bytes = config.reads.versions.bytes - (32 << 20) + 32;
    });
    let mut c = Conn::open(&host).await;
    let a = c
        .commit(&create(&f, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]))
        .await;
    let typed = c
        .commit(&splices(&f, 3, node(a), a, &[(0, 0, "abc")]))
        .await;
    let mut reader = Conn::open(&host).await;
    subscribe(&mut reader, &open(Scope::Doc(node(a)), WINDOW)).await;
    // The shared table's shape: an edit on one head that replaces a character
    // commits two ops, and both are heads of its next base.
    let answer = c
        .write(&splices(&f, 4, node(a), typed, &[(1, 1, "\u{1f642}")]))
        .await;
    let next = answer.next_base;
    assert_eq!(next, Some(NextBase::Unavailable(Unavailable { count: 2 })));
    assert!(matches!(&answer.outcome, WriteOutcome::Receipt(r) if r.op_count == 2));
    // A stream cannot name that version either, and ends.
    let reset = reader.push_to("stream.reset").await;
    assert_eq!(reset_code(&reset), "ResourceExhausted:Versions");
}

/// Two nodes of one name, which only an entry can make.
async fn ambiguous() {
    let f = Fixture::initialized();
    let made = {
        let host = f.start();
        let mut c = Conn::open(&host).await;
        c.commit(&create(&f, 2, NodeKind::Doc, NodeId::ROOT, "n", &[]))
            .await
    };
    let store = f.open();
    let op = store.test_read().unwrap().op(&made).unwrap().unwrap();
    store.close().unwrap();
    let Payload::Move(base) = op.payload.clone() else {
        panic!("a creation")
    };
    let namesake = deve_model::Op {
        intent: IntentId([3; 16]),
        payload: Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            ..base
        }),
        ..op
    };
    let body = deve_ledger::encode(&namesake);
    let device = DeviceKey::open(&f.device).unwrap();
    let signature = device.sign(Domain::OpSig, &body).unwrap();
    let host = f.start();
    let mut c = Conn::open(&host).await;
    c.write(&submit(
        &f,
        3,
        &deve_ledger::encode_frame(&body, &signature),
    ))
    .await;
    c.refused(&resolve(&["n"]), "AmbiguousPath").await;
}

/// Every listing a page at a time, and a cursor the store no longer holds.
async fn pages() {
    let f = Fixture::initialized();
    let small = |config: &mut deve_app::host::Config, _: &mut deve_app::host::Env| {
        let units = &mut config.reads.units;
        (units.grants, units.nodes, units.view) = (1, 1, 1);
        (units.history, units.anchors, units.aliases) = (1, 1, 1);
    };
    let (doc, typed) = {
        let host = f.start();
        let mut c = Conn::open(&host).await;
        let doc = c
            .commit(&create(&f, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]))
            .await;
        let typed = c
            .commit(&splices(&f, 3, node(doc), doc, &[(0, 0, "one")]))
            .await;
        (node(doc), typed)
    };
    let before = f.backup();
    let (token, listed) = {
        let host = f.start_with(small);
        let mut c = Conn::open(&host).await;
        let more = c
            .commit(&splices(&f, 4, doc, typed, &[(0, 0, "two ")]))
            .await;
        c.commit(&create(&f, 5, NodeKind::Doc, NodeId::ROOT, "b", &[more]))
            .await;
        for n in [6, 7] {
            let anchor = Command::AnchorCreate {
                base: base(n, &[more]),
                name: "v",
                message: "",
            };
            c.commit(&cmd(&f, n, anchor)).await;
        }
        for (n, name) in [(8, "p"), (9, "q")] {
            let put = Command::BranchAliasPut {
                name,
                expected: None,
                to: OTHER,
                intent: IntentId([n; 16]),
            };
            c.write(&cmd(&f, n, put)).await;
        }
        c.write(&submit(
            &f,
            10,
            &signed(&kinds_grant(&f, 10, &[f.genesis()])),
        ))
        .await;
        c.ok(&grants()).await;
        c.ok(&anchors(At::Tip, None)).await;
        c.ok(&tree_list(At::Tip, NodeId::ROOT, None)).await;
        c.ok(&view_get(Scope::Tree, At::Tip, None)).await;
        c.ok(&checkout(Scope::Tree, At::Tip, None)).await;
        let text = c.ok(&aliases(None)).await;
        let Reply::BranchAliasList(page) = reply(&text, Method::BranchAliasList) else {
            unreachable!()
        };
        let next = page.next.expect("more names");
        let put = Command::BranchAliasPut {
            name: "a",
            expected: None,
            to: OTHER,
            intent: IntentId([11; 16]),
        };
        c.write(&cmd(&f, 11, put)).await;
        c.refused(&aliases(Some(next)), "PageCursorInvalid:AliasesChanged")
            .await;
        let text = c.ok(&history(At::Tip, doc, None)).await;
        let Reply::HistoryList(page) = reply(&text, Method::HistoryList) else {
            unreachable!()
        };
        let heads = page.version.heads.clone().expect("a small set");
        (page.next.expect("two rows"), heads)
    };
    // The store put back to what it was before the listing's version.
    f.restore(&before);
    let host = f.start();
    let mut c = Conn::open(&host).await;
    let at = At::Frontier(listed.into_iter().collect());
    c.refused(
        &history(at, doc, Some(token)),
        "PageCursorInvalid:FrontierUnknown",
    )
    .await;
}

fn cursor(text: &str) -> (Token, Digest, u64) {
    let Ok(Incoming::Push(push)) = json::incoming(text) else {
        unreachable!("a push")
    };
    match push {
        Push::SnapshotEnd(p) => (p.cursor, p.fingerprint, p.message),
        Push::CommitEnd(p) => (p.cursor, p.version.fingerprint, p.message),
        other => panic!("{other:?}"),
    }
}

async fn subscribe(c: &mut Conn, call: &Call<'_>) -> u32 {
    let method = call.method();
    match reply(&c.ok(call).await, method) {
        Reply::StreamOpen(s) | Reply::StreamResume(s) => s.subscription,
        other => panic!("{other:?}"),
    }
}

/// Snapshots, commits of text and tree, and each way a cursor is refused.
async fn streams() {
    let f = Fixture::initialized();
    let host = f.start();
    let mut writer = Conn::open(&host).await;
    let doc = writer
        .commit(&create(&f, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]))
        .await;
    let typed = writer
        .commit(&splices(&f, 3, node(doc), doc, &[(0, 0, "text")]))
        .await;

    let mut text = Conn::open(&host).await;
    let sub = subscribe(&mut text, &open(Scope::Doc(node(doc)), WINDOW)).await;
    let end = text.push_to("snapshot.end").await;
    let (first, fingerprint, sent) = cursor(&end);
    text.ok(&ack(sub, sent, Some(first.clone()))).await;
    let mut tree = Conn::open(&host).await;
    let listing = subscribe(&mut tree, &open(Scope::Tree, WINDOW)).await;
    let (tree_cursor, _, sent) = cursor(&tree.push_to("snapshot.end").await);
    tree.ok(&ack(listing, sent, Some(tree_cursor))).await;

    // A change of text, then each kind of change of the tree.
    writer
        .commit(&splices(&f, 4, node(doc), typed, &[(0, 2, "new")]))
        .await;
    let (second, _, sent) = cursor(&text.push_to("commit.end").await);
    text.ok(&ack(sub, sent, Some(second.clone()))).await;
    let dir = writer
        .commit(&create(&f, 5, NodeKind::Dir, NodeId::ROOT, "d", &[doc]))
        .await;
    let moved = Command::TreeMove {
        node: node(doc),
        base: base(6, &[dir]),
        dst: node(dir),
    };
    let moved = writer.commit(&cmd(&f, 6, moved)).await;
    let delete = Command::TreeDelete {
        node: node(dir),
        base: base(7, &[moved]),
    };
    writer.commit(&cmd(&f, 7, delete)).await;
    for _ in 0..3 {
        let (at, _, sent) = cursor(&tree.push_to("commit.end").await);
        tree.ok(&ack(listing, sent, Some(at))).await;
    }
    tree.ok(&close(listing)).await;

    text.refused(&ack(sub, 1 << 40, None), "InvalidAck").await;
    let mut other = Conn::open(&host).await;
    let scope = || Scope::Doc(node(doc));
    other
        .refused(
            &resume(Scope::Tree, second.clone(), fingerprint),
            "CursorInvalid:ScopeMismatch",
        )
        .await;
    // Byte 34 of a cursor is the first of the delivery generation.
    let mut body = second.0[..second.0.len() - 16].to_vec();
    body[34] ^= 1;
    other
        .refused(
            &resume(scope(), common::reads::resealed(body), fingerprint),
            "CursorInvalid:NewGeneration",
        )
        .await;
    other
        .refused(
            &resume(scope(), second.clone(), fingerprint),
            "CursorInvalid:StateMismatch",
        )
        .await;
    let resumed = subscribe(&mut other, &resume(scope(), first, fingerprint)).await;
    other.push_to("commit.end").await;
    other.ok(&close(resumed)).await;
    drop((writer, text, tree, other));
    drop(host);

    // A store written over in place: its commit numbers are used again.
    let backup = f.backup();
    let (cursor_, fingerprint) = {
        let host = f.start();
        let mut c = Conn::open(&host).await;
        let mut writer = Conn::open(&host).await;
        subscribe(&mut c, &open(Scope::Tree, WINDOW)).await;
        c.push_to("snapshot.end").await;
        writer
            .commit(&create(&f, 8, NodeKind::Doc, NodeId::ROOT, "lost", &[]))
            .await;
        let (at, fingerprint, _) = cursor(&c.push_to("commit.end").await);
        (at, fingerprint)
    };
    f.restore(&backup);
    let host = f.start();
    let call = resume(Scope::Tree, cursor_, fingerprint);
    let mut c = Conn::open(&host).await;
    c.refused(&call, "CursorInvalid:AheadOfHead").await;
    let mut writer = Conn::open(&host).await;
    writer
        .commit(&create(&f, 9, NodeKind::Doc, NodeId::ROOT, "kept", &[]))
        .await;
    c.refused(&call, "CursorInvalid:PrefixMismatch").await;
}

/// Each limit of a stream: an evicted commit, a snapshot too large, one
/// stream too many, and no room for a version.
async fn stream_limits() {
    let f = Fixture::initialized();
    let host = f.start_with(|config, env| {
        env.options.delivery = DeliveryBudget {
            row_bytes: 512,
            ..DeliveryBudget::default()
        };
        config.limits.subscriptions = 1;
    });
    let mut writer = Conn::open(&host).await;
    let doc = writer
        .commit(&create(&f, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]))
        .await;
    let typed = writer
        .commit(&splices(
            &f,
            3,
            node(doc),
            doc,
            &[(0, 0, "0123456789012345678901234567890123456789")],
        ))
        .await;
    let mut c = Conn::open(&host).await;
    subscribe(&mut c, &open(Scope::Doc(node(doc)), WINDOW)).await;
    let (at, fingerprint, sent) = cursor(&c.push_to("snapshot.end").await);
    c.ok(&ack(1, sent, Some(at.clone()))).await;
    c.refused(
        &open(Scope::Tree, WINDOW),
        "ResourceExhausted:Subscriptions",
    )
    .await;
    let spans: Vec<(u32, u32, &str)> = (0..20).map(|i| (i * 2, 0, "b")).collect();
    writer
        .commit(&splice_call(&f, 4, node(doc), typed, &spans))
        .await;
    let reset = c.push_to("stream.reset").await;
    assert_eq!(reset_code(&reset), "CursorInvalid:Evicted");
    let mut other = Conn::open(&host).await;
    other
        .refused(
            &resume(Scope::Doc(node(doc)), at, fingerprint),
            "CursorInvalid:Evicted",
        )
        .await;
    drop((writer, c, other));
    drop(host);

    let host = f.start_with(|config, _| config.limits.wire.snapshot_bytes = 1200);
    let mut c = Conn::open(&host).await;
    subscribe(&mut c, &open(Scope::Doc(node(doc)), WINDOW)).await;
    let reset = c.push_to("stream.reset").await;
    assert_eq!(reset_code(&reset), "SnapshotTooLarge");
    drop(c);
    drop(host);

    let host = f.start_with(|config, _| config.reads.versions.entries = 1);
    let mut c = Conn::open(&host).await;
    let anchor = Command::AnchorCreate {
        base: base(5, &[typed]),
        name: "v",
        message: "",
    };
    c.commit(&cmd(&f, 5, anchor)).await;
    c.refused(&anchors(At::Tip, Some("v")), "ResourceExhausted:Versions")
        .await;
}

/// Break every row of a table the rebuild makes anew.
fn break_derived(f: &Fixture, table: &str) {
    let mut store = f.open();
    let rows = store.table_rows(table).unwrap();
    assert!(!rows.is_empty(), "{table}");
    for (key, _) in &rows {
        store.test_edit_raw_row(table, key, Some(&[0xff])).unwrap();
    }
    store.close().unwrap();
}

/// A store with one document, and its frontier.
async fn document(f: &Fixture) -> NodeId {
    let host = f.start();
    let mut c = Conn::open(&host).await;
    node(
        c.commit(&create(f, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]))
            .await,
    )
}

/// Two writes in the engine's queue: the first stops the host, and the second
/// is told that the store has stopped.
async fn overflow() {
    let f = Fixture::initialized();
    document(&f).await;
    let versioned = |n: u64| [&[1][..], &n.to_be_bytes()].concat();
    let mut store = f.open();
    let (_, tip) = store.table_rows("delivery").unwrap().pop().unwrap();
    store
        .test_edit_raw_row("delivery", &(u64::MAX - 1).to_be_bytes(), Some(&tip))
        .unwrap();
    store
        .test_edit_raw_row("counters", b"next_commit", Some(&versioned(u64::MAX)))
        .unwrap();
    store.close().unwrap();

    let watch = Watch::default();
    let host = f.start_with(|_, env| env.hooks = Arc::new(watch.clone()));
    let mut a = Conn::open(&host).await;
    let mut b = Conn::open(&host).await;
    let mut held = Conn::open(&host).await;
    let release = watch.hold(Point::Status);
    let queued = watch.count(Point::Queued) + 1;
    let asked = held.send(&repo_status()).await;
    watch.until(Point::Status, 1).await;
    // The writer can take a job before the other thread has counted it.
    watch.until(Point::Queued, queued).await;
    let first = a.send(&Call::EntrySubmit(common::host::entry(&f, 7))).await;
    watch.until(Point::Queued, queued + 1).await;
    let second = b.send(&Call::EntrySubmit(common::host::entry(&f, 8))).await;
    watch.until(Point::Queued, queued + 2).await;
    release.send(()).unwrap();
    held.answer(&asked).await;
    let text = a.answer(&first).await;
    assert_error(&text, Error::CounterOverflow(unknown()));
    a.closed(1011, "CounterOverflow").await;
    let text = b.answer(&second).await;
    let cause = ErrorCode::CounterOverflow;
    assert_error(&text, Error::StoreStopped(StopCause { cause }));
    b.closed(1011, "CounterOverflow").await;
    let _ = host.failed_instance();
}

async fn corrupt() {
    let f = Fixture::initialized();
    let doc = document(&f).await;
    break_derived(&f, "heights");
    let host = f.start();
    let mut c = Conn::open(&host).await;
    let id = c.send(&view_get(Scope::Doc(doc), At::Tip, None)).await;
    let fatal = Error::StoreCorrupt(FatalDetail { outcome: None });
    assert_error(&c.answer(&id).await, fatal);
    c.closed(1011, "StoreCorrupt").await;
    let _ = host.failed_instance();
}

async fn io_failure() {
    let f = Fixture::initialized();
    let doc = document(&f).await;
    let (at, fingerprint) = {
        let host = f.start();
        let mut c = Conn::open(&host).await;
        subscribe(&mut c, &open(Scope::Doc(doc), WINDOW)).await;
        let (at, fingerprint, _) = cursor(&c.push_to("snapshot.end").await);
        (at, fingerprint)
    };
    let host = f.start_with(|_, env| {
        // The stream's resume is the first read that takes a live cut.
        env.engine_scope = Some(Box::new(|run| {
            with_view_update_fault(ViewUpdatePoint::LiveCut, ViewUpdateFault::Io, run)
        }));
    });
    let mut c = Conn::open(&host).await;
    let id = c.send(&resume(Scope::Doc(doc), at, fingerprint)).await;
    let fatal = Error::StoreIo(FatalDetail { outcome: None });
    assert_error(&c.answer(&id).await, fatal);
    c.closed(1011, "StoreIo").await;
    let _ = host.failed_instance();
}

// ---- The signed tables ----

/// The names of the wire document's `### <kind> \`name\`` headings.
fn headings(kind: &str) -> BTreeSet<&'static str> {
    let prefix = format!("### {kind} `");
    WIRE.lines()
        .filter_map(|line| line.strip_prefix(&prefix)?.strip_suffix('`'))
        .collect()
}

/// Each code of the signed table with each way it is carried.
fn codes() -> BTreeSet<(&'static str, &'static str)> {
    WIRE.split_once("| Code | Carried as |")
        .unwrap()
        .1
        .lines()
        .skip(2)
        .take_while(|row| row.starts_with("| `"))
        .flat_map(|row| {
            let mut cells = row.split('|').skip(1).map(str::trim);
            let name = cells.next().unwrap().trim_matches('`');
            let carried = cells.next().unwrap().split(", ");
            carried.map(move |how| (name, how))
        })
        .collect()
}

/// The result forms of S2's shared table of examples.
fn shared_forms() -> BTreeSet<String> {
    let mut need = BTreeSet::new();
    for example in deve_model::testkit::examples().examples {
        if let Some(Ok(answer)) = example.reply.as_deref().map(serde_json::from_str::<Value>)
            && let Some(result) = answer.get("result")
        {
            let raw: Value = example.data["raw"]
                .as_str()
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or_default();
            let method = [&example.data["send"], &example.data, &raw]
                .into_iter()
                .find_map(|v| v["method"].as_str())
                .unwrap_or_else(|| panic!("{}: no method", example.id));
            forms(method, result, &mut need);
        }
        for push in &example.pushes {
            let push: Value = serde_json::from_str(push).unwrap();
            forms(push["method"].as_str().unwrap(), &push["params"], &mut need);
        }
    }
    need
}

fn absent<'a>(want: &BTreeSet<&'a str>, seen: &BTreeSet<&str>) -> Vec<&'a str> {
    want.iter()
        .filter(|w| !seen.contains(*w))
        .copied()
        .collect()
}

fn check() {
    let seen = SEEN.lock().unwrap();
    let methods = headings("Method");
    assert_eq!(methods.len(), 42);
    assert_eq!(absent(&methods, &seen.methods), [""; 0], "methods");
    let pushes = headings("Push");
    assert_eq!(pushes.len(), 6);
    assert_eq!(absent(&pushes, &seen.pushes), [""; 0], "pushes");

    let table = codes();
    let names: BTreeSet<_> = table.iter().map(|c| c.0).collect();
    assert_eq!(names.len(), 62);
    let strange: Vec<_> = seen.codes.difference(&table).collect();
    assert!(
        strange.is_empty(),
        "not carried so by the table: {strange:?}"
    );
    let never: BTreeSet<_> = NEVER.iter().map(|n| n.0).collect();
    assert_eq!(absent(&never, &names), [""; 0], "listed, and no code");
    let missing: Vec<_> = table
        .difference(&seen.codes)
        .filter(|c| !never.contains(c.0))
        .collect();
    assert!(missing.is_empty(), "codes no scenario reaches: {missing:?}");
    let produced: Vec<_> = seen.codes.iter().filter(|c| never.contains(c.0)).collect();
    assert!(
        produced.is_empty(),
        "listed as never produced, and produced: {produced:?}"
    );

    let need = shared_forms();
    let except: BTreeSet<_> = NOT_FROM_A_HOST.iter().map(|n| n.0.to_owned()).collect();
    assert!(except.is_subset(&need), "listed, and no form");
    let missing: Vec<_> = need
        .difference(&seen.forms)
        .filter(|form| !except.contains(*form))
        .collect();
    assert_eq!(missing, [&""; 0], "forms no scenario reaches");
    assert_eq!(
        except.intersection(&seen.forms).collect::<Vec<_>>(),
        [&""; 0],
        "listed as impossible, and given"
    );
}

#[test]
fn ipc_wire_examples() {
    run_within(Duration::from_secs(120), async {
        sessions().await;
        duplicate_id().await;
        uninitialized_and_signing().await;
        builder_defect().await;
        unavailable_base().await;
        ambiguous().await;
        main_store().await;
        uploads().await;
        pages().await;
        streams().await;
        stream_limits().await;
        overflow().await;
        corrupt().await;
        io_failure().await;
        check();
    });
}
