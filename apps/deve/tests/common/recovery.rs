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
use deve_model::{
    SignerKey,
    json::{self, Incoming},
    session::proof_message,
    wire::*,
};
use deve_protocol::{
    client::{Client, Content, Event},
    limits::HostLimits,
};
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use tokio::time::timeout;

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
        match json::incoming(&text).unwrap() {
            Incoming::Result(_) => {}
            Incoming::Error(_, error) => return Err(Stopped::BindRefused(format!("{error:?}"))),
            _ => panic!("{text}"),
        }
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
    /// What the status said, before any resend.
    pub status: StatusOutcome,
    /// The answer to the resend, when the status called for one.
    pub answer: Option<WriteAnswer>,
    /// The terminal receipt with all of its ops, once there is one.
    pub settled: Option<(Receipt, Vec<OpEntry>)>,
}

impl Recovered {
    /// The write's terminal receipt, however it was come by.
    pub fn receipt(&self) -> &Receipt {
        &self.settled.as_ref().expect("a terminal receipt").0
    }
}

/// Steps 1 to 3 for one write: reconnect as above, ask the status, resend what
/// is `unknown` or `waiting`, then take a receipt's pages. The caller has a
/// host running. Step 4, the streams, is [resumed].
pub async fn recover(
    f: &Fixture,
    write: &Unresolved<'_>,
    signer: Option<Signer<'_>>,
) -> Result<Recovered, Stopped> {
    let mut raw = rebound(f, write.creating_key, signer).await?;
    let status = status(&mut raw, write).await;
    let answer = match status {
        StatusOutcome::Unknown | StatusOutcome::Waiting => Some(resend(&mut raw, write).await),
        StatusOutcome::Receipt(_) => None,
        StatusOutcome::RequestConflict => panic!("the ID is another request's"),
    };
    let receipt = match (&answer, &status) {
        (Some(answer), _) => match &answer.outcome {
            WriteOutcome::Receipt(receipt) => Some(receipt),
            _ => None,
        },
        (None, StatusOutcome::Receipt(receipt)) => Some(receipt),
        (None, _) => None,
    };
    let settled = match receipt {
        Some(receipt) => Some(pages(&mut raw, write, (**receipt).clone()).await),
        None => None,
    };
    Ok(Recovered {
        raw,
        status,
        answer,
        settled,
    })
}

/// All of a receipt's ops: the inline page, then the others under its
/// fingerprint. A receipt that changed loses its pages, and the status gives
/// the one to page instead.
pub async fn pages(
    raw: &mut Raw,
    write: &Unresolved<'_>,
    mut receipt: Receipt,
) -> (Receipt, Vec<OpEntry>) {
    for _ in 0..2 {
        let mut ops = receipt.ops.clone();
        let mut page = 1; // page 0 of section 1 is the inline one
        let changed = loop {
            if ops.len() as u64 >= receipt.op_count {
                break false;
            }
            let call = Call::RequestDetail(RequestDetail {
                request_id: write.id,
                digest: write.digest,
                fingerprint: receipt.fingerprint,
                section: 1,
                page,
            });
            raw.call("page", &call).await;
            let text = raw.text().await;
            match json::incoming(&text).unwrap() {
                Incoming::Error(_, Error::PageCursorInvalidReceiptChanged(_)) => break true,
                _ => {
                    let Reply::RequestDetail(found) = result(&text, "page", Method::RequestDetail)
                    else {
                        unreachable!()
                    };
                    let DetailPage::Ops(more) = found.content else {
                        panic!("section 1 holds ops")
                    };
                    assert!(!more.is_empty(), "an empty page {page} makes no progress");
                    ops.extend(more);
                    page += 1;
                }
            }
        };
        if !changed {
            assert_eq!(ops.len() as u64, receipt.op_count);
            return (receipt, ops);
        }
        let StatusOutcome::Receipt(current) = status(raw, write).await else {
            panic!("a receipt that changed is a receipt still")
        };
        receipt = *current;
    }
    panic!("the receipt changed again")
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
/// text held then.
pub async fn resumed(f: &Fixture, prepared: &Prepared, edits: usize) -> String {
    let scope = prepared.scope();
    let limits = HostLimits::default();
    let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let mut peer = Client::connect(io, &limits, f.repo, f.instance())
        .await
        .unwrap();
    peer.call(&super::host::hello()).await.unwrap();
    let call = resume(scope, prepared.cursor.clone(), prepared.fingerprint);
    subscribe(&mut peer, &call).await;
    let mut held = HeldText {
        scalars: prepared.held.scalars.clone(),
    };
    let mut seen = 0;
    for step in 0.. {
        assert!(step < 16, "the stream goes on");
        let commit = if seen < edits {
            installable(&mut peer).await
        } else {
            match timeout(QUIET, peer.next_event()).await {
                Err(_) => break,
                Ok(Ok(Event::Installable(commit))) => commit,
                Ok(other) => panic!("expected a commit or nothing, got {other:?}"),
            }
        };
        if changes_text(&commit.content) {
            seen += 1;
        }
        assert!(seen <= edits, "a further change of the text: {commit:?}");
        held.apply(&commit.content);
        install(&mut peer, &commit).await;
    }
    held.string()
}

/// Steps 1 to 4 for one write and the client's one stream: [recover], then
/// [resumed].
pub async fn recover_stream(
    f: &Fixture,
    write: &Unresolved<'_>,
    signer: Option<Signer<'_>>,
    prepared: &Prepared,
    edits: usize,
) -> Result<(Recovered, String), Stopped> {
    let found = recover(f, write, signer).await?;
    Ok((found, resumed(f, prepared, edits).await))
}

const UNCUT: usize = usize::MAX;

/// A relay of the test's own between one client and the host: the test
/// transport of the spec. Told to cut, it reads the host's next whole frame,
/// hands the client only the first bytes of it and holds the rest.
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
        while let Ok(n @ 1..) = from_host.read(&mut buffer) {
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
                while matches!(from_host.read(&mut buffer), Ok(1..)) {}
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
