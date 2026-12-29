//! A client's recovery of a write whose reply it never had, in the order of
//! the spec (`docs/work/2-p6.md`, Failures, "The client's recovery"), and the
//! relay that loses the reply. In P7 the CLI's journal follows the same order
//! and is checked against this one.

use super::{
    Fixture, WAIT,
    faults::{Prepared, request},
    host::{Raw, over, result},
    streams::{HeldText, QUIET, install, installable, resume, subscribe},
    upload::Wire,
};
use deve_app::device::{DeviceKey, Domain, KeyStore};
use deve_ledger::store::codec::{
    self, Detail, Form, Outcome, Position, RequestKey, RequestRecord, TreePositions,
};
use deve_model::{
    NodeId, SignerKey,
    json::{self, Incoming},
    session::proof_message,
    wire::*,
};
use deve_protocol::{
    client::{Client, Content, Event},
    limits::HostLimits,
};
use std::{
    io::{ErrorKind, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

/// A signature over the session proof, as the holder of a key makes it.
pub type Signer<'a> = &'a dyn Fn(&[u8]) -> Signature;

pub fn signing(device: &DeviceKey) -> impl Fn(&[u8]) -> Signature + '_ {
    |message| Signature(device.sign(Domain::LocalSession, message).unwrap())
}

/// The second key of a fixture, under which a client may also write.
pub fn other_key(f: &Fixture) -> (DeviceKey, SignerKey) {
    let device = DeviceKey::open_or_create(&f.base.path().join("other")).unwrap();
    let key = device.public_key();
    (device, key)
}

/// A rejected command's record with a detail too long to be inline, written
/// through the ledger's record writer: signed-entry rejections have none.
pub fn large_rejection(f: &Fixture, creating_key: SignerKey) -> (RequestKey, Digest, Vec<u8>) {
    let key = RequestKey {
        creating_key,
        request_id: [3; 16],
    };
    let detail = Detail::TreePositions(
        (1..=300)
            .map(|i| TreePositions {
                node: NodeId::from_u64(i),
                base: None,
                current: Some(Position {
                    parent: NodeId::ROOT,
                    name: "a".repeat(250),
                }),
            })
            .collect(),
    );
    let (_, bytes) = codec::encode_detail(&detail).unwrap();
    assert!(bytes.len() > 65_536);
    let record = RequestRecord {
        form: Form::Command,
        digest: [3; 32],
        outcome: Outcome::Rejected {
            code: "NameExists".into(),
            failing: None,
            detail,
        },
        received: None,
    };
    let mut store = f.open();
    store.write_test_record(key, &record).unwrap();
    store.close().unwrap();
    (key, record.digest, bytes)
}

/// The original bytes of a write.
#[derive(Clone, Copy)]
pub enum Resend<'a> {
    Call(&'a Call<'a>),
    /// A multipart request and the width of its parts.
    Upload(&'a Wire, usize),
}

/// A write a client has no reply for, as its journal holds it.
#[derive(Clone, Copy)]
pub struct Unresolved<'a> {
    pub creating_key: SignerKey,
    pub id: RequestId,
    pub digest: Digest,
    pub bytes: Resend<'a>,
}

impl<'a> Unresolved<'a> {
    pub fn call(creating_key: SignerKey, call: &'a Call<'a>) -> Self {
        let (id, digest) = request(call);
        Self {
            creating_key,
            id,
            digest,
            bytes: Resend::Call(call),
        }
    }

    pub fn upload(wire: &'a Wire, width: usize) -> Self {
        Self {
            creating_key: wire.key,
            id: wire.id,
            digest: wire.digest,
            bytes: Resend::Upload(wire, width),
        }
    }
}

/// Why a recovery stopped without asking about its write.
#[derive(Debug, Eq, PartialEq)]
pub enum Stopped {
    /// The client has no proof for the creating key.
    NoKey,
    /// The host refused the proof.
    BindRefused(String),
}

/// Steps 1 and 2: a new connection to the same repository and instance, bound
/// to the operation's creating key before anything is asked. Never the host's
/// key in its place.
pub async fn rebound(
    f: &Fixture,
    creating_key: SignerKey,
    signer: Option<Signer<'_>>,
) -> Result<Raw, Stopped> {
    let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let mut raw = over(io, f, &HostLimits::default()).await;
    let hello = raw.hello().await;
    assert_eq!(hello.repo, f.repo);
    assert_eq!(hello.instance, f.instance());
    if creating_key != hello.host_key {
        let sign = signer.ok_or(Stopped::NoKey)?;
        let message = proof_message(hello.repo, &hello.challenge.0, creating_key);
        let bind = Call::SessionBind(SessionBind {
            key: creating_key,
            signature: sign(&message),
        });
        raw.call("bind", &bind).await;
        let text = raw.text().await;
        if let Incoming::Error(_, error) = json::incoming(&text).unwrap() {
            return Err(Stopped::BindRefused(format!("{error:?}")));
        }
        let Reply::SessionBind(bound) = result(&text, "bind", Method::SessionBind) else {
            unreachable!()
        };
        assert_eq!(bound.key, creating_key);
    }
    Ok(raw)
}

/// What `request.status` says of a write on this connection.
pub async fn status(raw: &mut Raw, write: &Unresolved<'_>) -> StatusOutcome {
    let call = Call::RequestStatus(RequestStatus {
        request_id: write.id,
        digest: write.digest,
    });
    raw.call("status", &call).await;
    let text = raw.text().await;
    let Reply::RequestStatus(found) = result(&text, "status", Method::RequestStatus) else {
        unreachable!()
    };
    found.outcome
}

/// The original bytes once more.
pub async fn resend(raw: &mut Raw, write: &Unresolved<'_>) -> WriteAnswer {
    match write.bytes {
        Resend::Upload(wire, width) => raw.upload(wire, width).await,
        Resend::Call(call) => {
            raw.call("resend", call).await;
            let text = raw.text().await;
            let method = call.method();
            match result(&text, "resend", method) {
                Reply::Command(answer) | Reply::EntrySubmit(answer) => answer,
                other => panic!("not the answer to a write: {other:?}"),
            }
        }
    }
}

pub struct Recovered {
    pub raw: Raw,
    pub step: Step,
}

/// What step 3 came to.
#[derive(Default)]
pub struct Step {
    /// What the status first said, before any resend.
    pub status: Option<StatusOutcome>,
    /// The answer to a resend, when a status called for one.
    pub answer: Option<WriteAnswer>,
    /// The terminal receipt with all of its pages, once there is one.
    pub settled: Option<Settled>,
}

/// A receipt and what its pages hold.
pub struct Settled {
    pub receipt: Receipt,
    pub ops: Vec<OpEntry>,
    pub detail: Vec<u8>,
}

impl Recovered {
    /// The write's terminal receipt, however it was come by.
    pub fn receipt(&self) -> &Receipt {
        &self
            .step
            .settled
            .as_ref()
            .expect("a terminal receipt")
            .receipt
    }
}

/// Step 3 on a connection that has done steps 1 and 2: ask the status, resend
/// what is `unknown` or `waiting`, then take the receipt's pages. `held` is a
/// receipt whose pages are still wanted. A receipt that changed under its pages
/// is discarded, and the status is asked again.
pub async fn settle(raw: &mut Raw, write: &Unresolved<'_>, held: Option<Receipt>) -> Step {
    let mut step = Step::default();
    let mut held = held;
    for _ in 0..3 {
        let receipt = match held.take() {
            Some(receipt) => receipt,
            None => {
                let found = status(raw, write).await;
                step.status.get_or_insert_with(|| found.clone());
                match found {
                    StatusOutcome::Receipt(receipt) => *receipt,
                    StatusOutcome::Unknown | StatusOutcome::Waiting => {
                        let answer = resend(raw, write).await;
                        step.answer = Some(answer.clone());
                        match answer.outcome {
                            WriteOutcome::Receipt(receipt) => *receipt,
                            WriteOutcome::Waiting(_) => return step,
                        }
                    }
                    StatusOutcome::RequestConflict => panic!("the ID is another request's"),
                }
            }
        };
        step.settled = pages(raw, write, receipt).await;
        if step.settled.is_some() {
            return step;
        }
    }
    panic!("the receipt changed again")
}

/// Steps 1 to 3 for one write: [rebound], then [settle]. The caller has a host
/// running. Step 4, the streams, is [resumed].
pub async fn recover(
    f: &Fixture,
    write: &Unresolved<'_>,
    signer: Option<Signer<'_>>,
) -> Result<Recovered, Stopped> {
    let mut raw = rebound(f, write.creating_key, signer).await?;
    let step = settle(&mut raw, write, None).await;
    Ok(Recovered { raw, step })
}

/// One page of a receipt under its fingerprint, or `None` when the receipt is
/// no longer the one with that fingerprint.
async fn page(
    raw: &mut Raw,
    write: &Unresolved<'_>,
    receipt: &Receipt,
    section: u8,
    page: u64,
) -> Option<DetailPage> {
    let call = Call::RequestDetail(RequestDetail {
        request_id: write.id,
        digest: write.digest,
        fingerprint: receipt.fingerprint,
        section,
        page,
    });
    raw.call("page", &call).await;
    let text = raw.text().await;
    if let Incoming::Error(_, Error::PageCursorInvalidReceiptChanged(_)) =
        json::incoming(&text).unwrap()
    {
        return None;
    }
    let Reply::RequestDetail(found) = result(&text, "page", Method::RequestDetail) else {
        unreachable!()
    };
    Some(found.content)
}

/// All of a receipt: the inline page of its ops and the others, and its detail
/// where that is not inline. `None` when it changed, and nothing is kept.
pub async fn pages(raw: &mut Raw, write: &Unresolved<'_>, receipt: Receipt) -> Option<Settled> {
    let mut ops = receipt.ops.clone();
    let mut next = 1; // page 0 of section 1 is the inline one
    while (ops.len() as u64) < receipt.op_count {
        let DetailPage::Ops(more) = page(raw, write, &receipt, 1, next).await? else {
            panic!("section 1 holds ops")
        };
        assert!(!more.is_empty(), "an empty page {next} makes no progress");
        ops.extend(more);
        next += 1;
    }
    let mut detail = receipt.detail.clone().map_or_else(Vec::new, |b| b.0);
    let mut next = 0; // a detail that is not inline starts at page 0
    while (detail.len() as u64) < receipt.detail_bytes {
        let DetailPage::Detail(Bytes(more)) = page(raw, write, &receipt, 2, next).await? else {
            panic!("section 2 holds the detail")
        };
        assert!(!more.is_empty(), "an empty page {next} makes no progress");
        detail.extend(more);
        next += 1;
    }
    assert_eq!(ops.len() as u64, receipt.op_count);
    assert_eq!(detail.len() as u64, receipt.detail_bytes);
    Some(Settled {
        receipt,
        ops,
        detail,
    })
}

/// Whether a commit changes the text of its document.
fn changes_text(content: &Content) -> bool {
    let Content::Commit(parts) = content else {
        panic!("a resume from a cursor gives commits, not {content:?}")
    };
    parts
        .iter()
        .any(|part| matches!(part, ChangeContent::Text(changes) if !changes.is_empty()))
}

/// Step 4: resume a stream from the last installed cursor and install what it
/// brings, of which `edits` commits change the text and no more do. Gives the
/// text held then and the number of commits, whatever they changed.
pub async fn resumed(f: &Fixture, prepared: &Prepared, edits: usize) -> (String, usize) {
    let scope = prepared.scope();
    let limits = HostLimits::default();
    let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let mut peer = Client::connect(io, &limits, f.repo, f.instance())
        .await
        .unwrap();
    peer.call(&super::host::hello(f.repo, f.instance()))
        .await
        .unwrap();
    let call = resume(scope, prepared.cursor.clone(), prepared.fingerprint);
    subscribe(&mut peer, &call).await;
    let mut held = HeldText {
        scalars: prepared.held.scalars.clone(),
    };
    let mut seen = 0;
    let mut commits = 0;
    for step in 0.. {
        assert!(step < 16, "the stream goes on");
        let commit = if seen < edits {
            installable(&mut peer).await
        } else {
            match peer.event_or(tokio::time::sleep(QUIET)).await {
                Ok(None) => break,
                Ok(Some(Event::Installable(commit))) => commit,
                other => panic!("expected a commit or nothing, got {other:?}"),
            }
        };
        if changes_text(&commit.content) {
            seen += 1;
        }
        assert!(seen <= edits, "a further change of the text: {commit:?}");
        held.apply(&commit.content);
        install(&mut peer, &commit).await;
        commits += 1;
    }
    (held.string(), commits)
}

/// Steps 1 to 4 for one write and the client's one stream: [recover], then
/// [resumed].
pub async fn recover_stream(
    f: &Fixture,
    write: &Unresolved<'_>,
    signer: Option<Signer<'_>>,
    prepared: &Prepared,
    edits: usize,
) -> Result<(Recovered, (String, usize)), Stopped> {
    let found = recover(f, write, signer).await?;
    Ok((found, resumed(f, prepared, edits).await))
}

const UNCUT: usize = usize::MAX;

/// A relay of the test's own between one client and the host, standing where
/// the spec has a test transport inside the host. Told to cut, it reads the
/// host's next whole frame, hands the client only the first bytes of it and
/// holds the rest.
pub struct Relay {
    keep: Arc<AtomicUsize>,
    taken: mpsc::Receiver<Vec<u8>>,
}

impl Relay {
    /// Of the host's next frame, let `keep` bytes through.
    pub fn cut(&self, keep: usize) {
        self.keep.store(keep, Ordering::SeqCst);
    }

    /// The text of the frame that was cut, once the host has written all of
    /// it. So a write it answers is durable.
    pub fn taken(&self) -> String {
        let payload = self.taken.recv_timeout(WAIT).expect("the host's reply");
        String::from_utf8(payload).unwrap()
    }
}

/// `read`, but not ended by an interrupted call.
fn read_some(from: &mut UnixStream, buffer: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match from.read(buffer) {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

/// The header and whole length of an unmasked text frame, once it shows.
fn text_frame(bytes: &[u8]) -> Option<(usize, usize)> {
    let [first, second, rest @ ..] = bytes else {
        return None;
    };
    assert_eq!(*first, 0x81, "the reply is one text frame");
    let (head, len) = match *second {
        n @ 0..=125 => (2, usize::from(n)),
        126 => (4, usize::from(u16::from_be_bytes(*rest.first_chunk()?))),
        _ => (
            10,
            u64::from_be_bytes(*rest.first_chunk()?).try_into().unwrap(),
        ),
    };
    Some((head, head + len))
}

/// A connection past `hello` that runs through a [Relay].
pub async fn relayed(f: &Fixture) -> (Raw, Relay, HelloResult) {
    let (client, inner) = UnixStream::pair().unwrap();
    let host = UnixStream::connect(f.socket()).unwrap();
    let (mut from_client, mut to_client) = (inner.try_clone().unwrap(), inner);
    let (mut to_host, mut from_host) = (host.try_clone().unwrap(), host);
    thread::spawn(move || {
        let _ = std::io::copy(&mut from_client, &mut to_host);
        let _ = to_host.shutdown(Shutdown::Write);
    });
    let keep = Arc::new(AtomicUsize::new(UNCUT));
    let (took, taken) = mpsc::channel();
    let cut = Arc::clone(&keep);
    thread::spawn(move || {
        let mut buffer = [0; 4096];
        let mut held = Vec::new();
        while let Ok(n @ 1..) = read_some(&mut from_host, &mut buffer) {
            let keep = cut.load(Ordering::SeqCst);
            if keep == UNCUT {
                if to_client.write_all(&buffer[..n]).is_err() {
                    break;
                }
                continue;
            }
            held.extend_from_slice(&buffer[..n]);
            if let Some((head, end)) = text_frame(&held)
                && held.len() >= end
            {
                assert!(keep < end, "a cut frame is not a whole one");
                let _ = to_client.write_all(&held[..keep]);
                let _ = took.send(held[head..end].to_vec());
                // No more reaches the client. Its end closes with the host's.
                while matches!(read_some(&mut from_host, &mut buffer), Ok(1..)) {}
                break;
            }
        }
        let _ = to_client.shutdown(Shutdown::Write);
    });
    client.set_nonblocking(true).unwrap();
    let io = tokio::net::UnixStream::from_std(client).unwrap();
    let mut raw = over(io, f, &HostLimits::default()).await;
    let hello = raw.hello().await;
    (raw, Relay { keep, taken }, hello)
}
