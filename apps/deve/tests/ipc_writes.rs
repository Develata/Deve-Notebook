//! Single writes, refusal order and independent reads through the Unix host.
#![cfg(unix)]

#[path = "ipc_writes/agents.rs"]
mod agents;
#[allow(dead_code)]
mod common;
use common::{
    Fixture, WAIT, async_test, check_status, descriptor,
    host::{
        Raw, command, command_as, create, entry,
        grant::{AUTHOR, grant, grant_op, signed},
        lookup, result, run, server_binary, signal, status, untouched,
    },
    ready,
};
use deve_app::{
    device::{DeviceKey, Domain, KeyStore},
    host::{Hooks, MissingLimits, Point},
};
use deve_core::{DeviceSignError, DeviceSigner};
use deve_ledger::{
    MAX_BODY_LEN, State,
    store::{
        self,
        codec::{self, Detail, Form, Outcome, Position, RequestKey, RequestRecord, TreePositions},
    },
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Frontier, IntentId, NodeId, NodeKind, NodeRef, OpId,
    Payload, RepoId, Revocation, RevocationReason, SignerKey,
    code::{Code, InvalidParamsReason},
    json::{Encode, Outgoing},
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
    wire::*,
};
use deve_protocol::{
    client::{Client, Response},
    limits::DECODE_PEAK_BYTES,
};
use std::{
    os::{fd::AsFd, unix::net::UnixStream as StdStream},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::mpsc,
};

type Peer = Client<UnixStream>;

async fn write(peer: &mut Peer, call: &Call<'_>) -> WriteOutcome {
    match peer.call(call).await.unwrap() {
        Response::Result(Reply::EntrySubmit(w) | Reply::Command(w)) => w.outcome,
        other => panic!("expected write answer, got {other:?}"),
    }
}

async fn committed(peer: &mut Peer, call: &Call<'_>) -> Box<Receipt> {
    let outcome = write(peer, call).await;
    let WriteOutcome::Receipt(r) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(r.op_count, 1);
    assert!(r.ops[0].new);
    r
}

async fn refused(peer: &mut Peer, call: &Call<'_>, expected: Error<'_>) {
    match peer.call(call).await.unwrap() {
        Response::Error(e) => assert_eq!(e, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

fn op_id(frame: &[u8]) -> OpId {
    deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

#[test]
fn ipc_largest_legal_op() {
    run(async {
        let f = Fixture::initialized();
        // Fill a real grant with ordered authors, without padding the signed body.
        let mut op = grant_op(f.repo, f.key(), 2, [f.genesis()].into());
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.authors.clear();
        let room = MAX_BODY_LEN - deve_ledger::encode(&op).len();
        // Each entry costs 32 bytes for the actor, one kind and a u32 length.
        let count = room.div_ceil(37 + deve_ledger::MAX_LABEL_LEN);
        let labels = room - count * 37;
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.authors = (0..count)
            .map(|i| AuthorEntry {
                actor: ActorId::from_u64(i as u64 + 1),
                kind: ActorKind::Person,
                label: "a".repeat(labels / count + usize::from(i < labels % count)),
            })
            .collect();
        let frame = signed(&op);
        assert_eq!(
            deve_ledger::parse_frame(&frame).unwrap().body.len(),
            MAX_BODY_LEN
        );
        let id = op_id(&frame);
        let host = f.start();
        let e = f.entry(2, &frame);
        let r = committed(&mut host.client().await.0, &Call::EntrySubmit(e)).await;
        assert_eq!(r.ops[0].op, id);
        assert_eq!(
            status(&host, r.request_id, r.digest).await,
            StatusOutcome::Receipt(r)
        );
        drop(host);
        let store = f.open();
        let read = store.test_read().unwrap();
        assert!(read.ops().unwrap().contains(&(id, State::Admitted)));
        assert_eq!(read.op(&id).unwrap(), Some(op));
        drop(read);
        store.close().unwrap();
    });
}

fn padded(call: &Call<'_>, len: usize) -> String {
    let mut text = Outgoing::Call("w", call).to_json();
    text.push_str(&" ".repeat(len - text.len()));
    text
}

async fn oversized(raw: &mut Raw) {
    raw.error(
        None,
        Error::MessageTooLarge(ByteLimit {
            limit: MESSAGE_BYTES as u32,
        }),
    )
    .await;
    raw.close(1009, "MessageTooLarge").await;
}

async fn fragments(raw: &mut Raw, text: &str) {
    // A complete legal call in the first fragment must not run before FIN.
    let (first, last) = text.as_bytes().split_at(MESSAGE_BYTES);
    assert_eq!(last.len(), 1);
    raw.frame_prefix(0x01, first.len(), first).await;
    raw.frame_prefix(0x80, last.len(), last).await;
    oversized(raw).await;
}

#[test]
fn ipc_message_limit() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let e = entry(&f, 2);
        let text = padded(&Call::EntrySubmit(e.clone()), MESSAGE_BYTES + 1);
        for header_only in [true, false] {
            let (mut raw, h) = host.connected().await;
            assert_eq!(h.limits.message_bytes as usize, MESSAGE_BYTES);
            if header_only {
                raw.frame_prefix(0x81, text.len(), &[]).await;
            } else {
                raw.send(&text).await;
            }
            oversized(&mut raw).await;
        }
        fragments(&mut host.connected().await.0, &text).await;

        // Uploads can span 16 MiB. Only the fragments of one write.part
        // message share the 2 MiB limit.
        let (mut raw, _) = host.connected().await;
        let bytes = RequestV1::encode_signed_entry(e.repo, e.frames.iter()).unwrap();
        let begin = Call::WriteBegin(WriteBegin {
            creating_key: e.creating_key,
            request_id: e.request_id,
            digest: e.digest,
            total_bytes: bytes.len() as u64,
            part_count: 1,
        });
        raw.call("b", &begin).await;
        let reply = raw.text().await;
        let Reply::WriteBegin(upload) = result(&reply, "b", Method::WriteBegin) else {
            unreachable!()
        };
        assert_eq!(upload.received, 0);
        let data = Bytes(bytes).to_json();
        let part = Call::WritePart(WritePart {
            creating_key: e.creating_key,
            request_id: e.request_id,
            digest: e.digest,
            upload_id: upload.upload_id,
            index: 0,
            data: PartData::new(data.trim_matches('"')),
        });
        fragments(&mut raw, &padded(&part, MESSAGE_BYTES + 1)).await;
        untouched(&f, host, e.request_id, e.digest).await;
    });
}

struct Reservations {
    slot: u64,
    used: Mutex<u64>,
    samples: mpsc::UnboundedSender<(Point, u64)>,
}

impl Hooks for Reservations {
    fn reached(&self, point: Point) {
        if matches!(point, Point::Reserved | Point::Rejected) {
            // No admitted socket is released until after the last sample.
            let mut total = self.used.lock().unwrap();
            if point == Point::Reserved {
                *total += self.slot;
            }
            self.samples.send((point, *total)).unwrap();
        }
    }
}

#[test]
fn ipc_read_admission_budget() {
    run(async {
        // As in host_rows, preserve the product UID check and retain a
        // duplicate of each server endpoint in this test's private process.
        type Credentials = fn(&UnixStream) -> std::io::Result<u32>;
        static TAPS: OnceLock<(Credentials, mpsc::UnboundedSender<StdStream>)> = OnceLock::new();
        let (tx, mut taps) = mpsc::unbounded_channel();
        let f = Fixture::initialized();
        let (samples, mut events) = mpsc::unbounded_channel();
        let host = f.start_with(|config, env| {
            TAPS.set((env.peer_uid, tx)).unwrap();
            env.peer_uid = |stream| {
                let (credentials, taps) = TAPS.get().unwrap();
                let uid = credentials(stream)?;
                taps.send(stream.as_fd().try_clone_to_owned()?.into())
                    .unwrap();
                Ok(uid)
            };
            let slot = config.limits.reservation_bytes();
            config.limits.connections = 4;
            config.limits.connection_bytes = DECODE_PEAK_BYTES + 2 * slot;
            env.hooks = Arc::new(Reservations {
                slot,
                used: Mutex::new(DECODE_PEAK_BYTES),
                samples,
            });
        });
        let mut reads = Vec::new();
        let text = padded(&Call::RepoStatus(Empty {}), MESSAGE_BYTES);
        for _ in 0..2 {
            let (mut raw, _) = host.connected().await;
            drop(taps.recv().await.unwrap());
            raw.frame_prefix(
                0x01,
                MESSAGE_BYTES - 1,
                &text.as_bytes()[..MESSAGE_BYTES - 1],
            )
            .await;
            reads.push(raw);
        }
        // One client offers input, the other stays silent. Neither may
        // need a completed upgrade to get the fixed 503.
        let mut early = host.stream().await;
        let prefix = b"GET / HTTP/1.1\r\n";
        early.write_all(prefix).await.unwrap();
        early.shutdown().await.unwrap();
        let silent = host.stream().await;
        for point in [
            Point::Reserved,
            Point::Reserved,
            Point::Rejected,
            Point::Rejected,
        ] {
            let (event, used) = events.recv().await.unwrap();
            assert!(
                used <= host.limits.connection_bytes,
                "{event:?}: reserved {used}"
            );
            assert_eq!(event, point);
        }
        // Both rejections have completed. Only the duplicate can still
        // read from this receive queue, up to the client's half-close.
        let mut tap = UnixStream::from_std(taps.recv().await.unwrap()).unwrap();
        let mut unread = Vec::new();
        tap.read_to_end(&mut unread).await.unwrap();
        assert_eq!(unread, prefix, "read before admission");
        drop(tap);
        drop(taps.recv().await.unwrap());
        for io in [early, silent] {
            assert_busy(io).await;
        }
        for mut raw in reads {
            raw.frame_prefix(0x80, 1, b" ").await;
            let text = raw.text().await;
            assert!(matches!(
                result(&text, "w", Method::RepoStatus),
                Reply::RepoStatus(_)
            ));
        }
    });
}

/// The host refuses before reading a handshake and then closes the socket.
async fn assert_busy(mut stream: UnixStream) {
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert_eq!(
        response,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

/// Pin the D137 baseline even when the product detects a larger machine.
#[test]
fn ipc_default_connections() {
    use deve_protocol::{client::Failure, limits::HostLimits, transport::Error as TransportError};

    run(async {
        let limits = HostLimits::default();
        assert_eq!(limits.connections, 12);
        let f = Fixture::initialized();
        let mut host =
            common::ready_command(&f, f.command(&["host", "--spawned", "--memory", "512MB"]));
        let stream = || async { UnixStream::connect(f.socket()).await.unwrap() };
        let connect = |io| Client::connect(io, &limits, f.repo, f.instance());
        let greet = async |peer: &mut Peer| {
            let Response::Result(Reply::Hello(h)) = peer
                .call(&common::host::hello(f.repo, f.instance()))
                .await
                .unwrap()
            else {
                panic!("expected hello")
            };
            assert_eq!(h.limits, limits.wire);
            assert_eq!((h.repo, h.instance), (f.repo, f.instance()));
        };

        let mut held = Vec::new();
        for _ in 0..limits.connections {
            let mut client = connect(stream().await).await.unwrap();
            greet(&mut client).await;
            held.push(client);
        }
        assert_busy(stream().await).await;
        drop(held.pop().unwrap());

        // The host may still be retiring the closed connection. Retry only the
        // admission refusal, never a failed greeting or a failed read.
        let mut fresh = tokio::time::timeout(WAIT, async {
            loop {
                match connect(stream().await).await {
                    Ok(client) => break client,
                    Err(Failure::Transport(TransportError::Busy)) => tokio::task::yield_now().await,
                    Err(e) => panic!("reconnecting: {e}"),
                }
            }
        })
        .await
        .expect("a reservation released");
        greet(&mut fresh).await;
        assert_busy(stream().await).await;
        for peer in [&mut fresh, &mut held[0]] {
            let Response::Result(Reply::RepoStatus(s)) =
                peer.call(&Call::RepoStatus(Empty {})).await.unwrap()
            else {
                panic!("expected repo.status")
            };
            assert_eq!((s.repo, s.instance), (f.repo, f.instance()));
            assert_eq!(s.state, RepoState::Initialized);
        }
        assert!(host.child().try_wait().unwrap().is_none(), "one host");
    });
}

/// What `ipc_default_connections` does not reach: the byte budget beside the
/// count, one byte short and with room to spare.
#[test]
fn ipc_candidate_connections() {
    use deve_protocol::{client::Failure, limits::HostLimits, transport::Error as TransportError};

    run(async {
        const N: u32 = 12;
        let limits = HostLimits::default();
        let slot = limits.reservation_bytes();
        let bytes = limits.host_bytes() + u64::from(N) * slot;
        // The part 9 calculation includes a platform-sized assembler.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(
            (limits.host_bytes(), slot, bytes),
            (9_437_184, 25_798_397, 319_017_948)
        );

        // At the exact budget, then one byte short, then with a spare
        // slot in bytes only. Raising the count alone buys only seven.
        for (budget, expected) in [
            (bytes, N),
            (bytes - 1, N - 1),
            (bytes + slot, N),
            (192 << 20, 7),
        ] {
            let f = Fixture::initialized();
            let host = f.start_with(|config, _| {
                assert_eq!(config.limits.connections, N);
                assert_eq!(config.limits.connection_bytes, bytes);
                assert_eq!(config.replica_budget, 96 << 20);
                assert_eq!(config.view_budget, 72 << 20);
                assert_eq!(config.reads.versions.entries, 178);
                assert_eq!(config.missing.entries, 16);
                assert_eq!(config.missing.bytes, 24 << 20);
                assert_eq!(config.limits.handshake_ms, 5_000);
                assert_eq!(config.limits.hello_ms, 10_000);
                assert_eq!(config.limits.wire.read_deadline_ms, 30_000);
                assert_eq!(config.limits.write_ms, 30_000);
                assert_eq!(config.drain, std::time::Duration::from_secs(5));
                if budget != bytes {
                    config.limits.connection_bytes = budget;
                }
            });
            let check = |h: HelloResult| {
                assert_eq!(h.limits, limits.wire);
                assert_eq!((h.repo, h.instance), (f.repo, f.instance()));
            };
            let mut held = Vec::new();
            for _ in 0..expected {
                let (client, greeting) = host.client().await;
                check(greeting);
                held.push(client);
            }
            assert_busy(host.stream().await).await;
            drop(held.pop().unwrap());

            // The host may still be retiring the closed connection. Retry only
            // the admission refusal, never a failed greeting or a failed read.
            let mut fresh = tokio::time::timeout(WAIT, async {
                loop {
                    match Client::connect(host.stream().await, &host.limits, f.repo, f.instance())
                        .await
                    {
                        Ok(client) => break client,
                        Err(Failure::Transport(TransportError::Busy)) => {
                            tokio::task::yield_now().await
                        }
                        Err(e) => panic!("reconnecting: {e}"),
                    }
                }
            })
            .await
            .expect("a reservation released");
            let Response::Result(Reply::Hello(h)) = fresh
                .call(&common::host::hello(f.repo, f.instance()))
                .await
                .unwrap()
            else {
                panic!("expected hello")
            };
            check(h);
            assert_busy(host.stream().await).await;
            for peer in [&mut fresh, &mut held[0]] {
                let Response::Result(Reply::RepoStatus(s)) =
                    peer.call(&Call::RepoStatus(Empty {})).await.unwrap()
                else {
                    panic!("expected repo.status")
                };
                assert_eq!((s.repo, s.instance), (f.repo, f.instance()));
                assert_eq!(s.state, RepoState::Initialized);
            }
        }
    });
}

async fn waiting(peer: &mut Peer, e: &EntrySubmit, count: u32) -> RequestMissing {
    let outcome = write(peer, &Call::EntrySubmit(e.clone())).await;
    let WriteOutcome::Waiting(w) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(w.count, count);
    RequestMissing {
        request_id: e.request_id,
        digest: e.digest,
        judgment: w.judgment,
        page: 0,
    }
}

async fn page(peer: &mut Peer, m: &RequestMissing, ids: &[OpId]) {
    match peer.call(&Call::RequestMissing(m.clone())).await.unwrap() {
        Response::Result(Reply::RequestMissing(p)) => assert_eq!(p.missing, ids),
        other => panic!("expected live missing page, got {other:?}"),
    }
}

async fn expired(peer: &mut Peer, m: RequestMissing) {
    refused(
        peer,
        &Call::RequestMissing(m),
        Error::PageCursorInvalidWaitingExpired(Empty {}),
    )
    .await;
}

#[test]
fn a_lost_or_unwritable_crash_hint_cannot_change_a_receipt() {
    run(async {
        let f = Fixture::initialized();
        let path = f.device.join(".deve-suspects.json");
        std::fs::write(&path, b"interrupted record").unwrap();
        let host = f.start_with(|cfg, _| cfg.initial = None);
        let call = Call::Command(create(&f));
        let saved = committed(&mut host.client().await.0, &call).await;
        drop(host);
        assert!(!path.exists());
        // Nor can a failed rename/unlink prevent a fresh confirmation.
        std::fs::create_dir(&path).unwrap();
        let host = f.start();
        let (mut client, _) = host.client().await;
        assert_eq!(committed(&mut client, &call).await, saved);
        let next = Call::EntrySubmit(entry(&f, 4));
        let receipt = committed(&mut client, &next).await;
        drop((client, host));
        let reopened = f.start();
        assert_eq!(
            committed(&mut reopened.client().await.0, &next).await,
            receipt
        );
        assert!(path.is_dir());
    });
}

#[test]
fn references_and_judgments_stay_with_their_opening() {
    run(async {
        // The same pin, author, request bytes and grant history in both
        // stores. Neither kind of handle is a capability for the other.
        let a = Fixture::initialized();
        let mut b = Fixture::new();
        b.device = a.device.clone();
        b.grant_in(b.open());
        let parent = grant(a.repo, a.key(), 2, [a.genesis()].into());
        let ids = [op_id(&parent)];
        let entry = a.entry(3, &grant(a.repo, a.key(), 3, ids.into()));
        let host = a.start();
        let (mut left, _) = host.client().await;
        let (mut right, _) = host.client_for(&b).await;
        let plan = deve_protocol::parts::UploadPlan::frontier(&[a.genesis()].into()).unwrap();
        let Response::Result(Reply::FrontierFinish(r)) = left.upload(&plan).await.unwrap() else {
            panic!("no frontier")
        };
        let heads = Call::FrontierHeads(FrontierHeads {
            frontier_ref: r.version.frontier_ref,
            page: 0,
        });
        let first = waiting(&mut left, &entry, 1).await;
        let second = waiting(&mut right, &entry, 1).await;
        expired(&mut right, first.clone()).await;
        expired(&mut left, second.clone()).await;
        refused(&mut right, &heads, Error::FrontierRefExpired(Empty {})).await;
        assert!(
            matches!(left.call(&heads).await.unwrap(), Response::Result(Reply::FrontierHeads(p)) if p.heads == [a.genesis()])
        );
        page(&mut left, &first, &ids).await;
        page(&mut right, &second, &ids).await;
    });
}

#[test]
fn ipc_request_missing_expiry() {
    run(async {
        // Leave room for two lists, by count alone then by storage alone.
        for limits in [
            MissingLimits {
                entries: 2,
                bytes: 1 << 20,
            },
            MissingLimits {
                entries: 10,
                bytes: 600,
            },
        ] {
            let f = Fixture::initialized();
            let parents = [2, 3, 4].map(|i| grant(f.repo, f.key(), i, [f.genesis()].into()));
            let mut ids = parents.each_ref().map(|p| op_id(p));
            ids.sort();
            let child = |i| f.entry(i, &grant(f.repo, f.key(), i, ids.into()));
            let host = f.start_with(|config, _| config.missing = limits);
            let (mut peer, _) = host.client().await;
            let first = waiting(&mut peer, &child(5), 3).await;
            let second = waiting(&mut peer, &child(6), 3).await;
            page(&mut peer, &first, &ids).await;
            refused(
                &mut peer,
                &Call::RequestMissing(RequestMissing {
                    page: 1,
                    ..first.clone()
                }),
                Error::InvalidParams(InvalidParamsDetail {
                    field: "page".into(),
                    rule: ParamRule::NoSuchPage,
                }),
            )
            .await;
            let e = child(7);
            let third = waiting(&mut peer, &e, 3).await;
            // Reading the oldest list did not make it the newest.
            expired(&mut peer, first).await;
            page(&mut peer, &second, &ids).await;
            page(&mut peer, &third, &ids).await;
            drop(peer);
            drop(host);

            let host = f.start();
            let (mut peer, _) = host.client().await;
            expired(&mut peer, third.clone()).await;
            assert_eq!(
                lookup(&mut peer, e.request_id, e.digest).await,
                StatusOutcome::Waiting
            );
            let live = waiting(&mut peer, &e, 3).await;
            assert_ne!(live.judgment, third.judgment);
            for (i, p) in (2..).zip(parents) {
                committed(&mut peer, &Call::EntrySubmit(f.entry(i, &p))).await;
            }
            // Parents alone don't settle a waiting claim. Its own resend does.
            page(&mut peer, &live, &ids).await;
            let r = committed(&mut peer, &Call::EntrySubmit(e)).await;
            expired(&mut peer, live).await;
            assert_eq!(
                status(&host, r.request_id, r.digest).await,
                StatusOutcome::Receipt(r)
            );
        }
    });
}

// First try a free ID, then the occupied one. The latter distinguishes an
// arrival refusal from a lookup returning a receipt or RequestConflict.
async fn mismatch(f: &Fixture, bad: EntrySubmit, expected: Error<'_>) {
    let good = entry(f, 2);
    let host = f.start();
    let call = Call::EntrySubmit(bad);
    refused(&mut host.client().await.0, &call, expected.clone()).await;
    untouched(f, host, good.request_id, good.digest).await;
    let host = f.start();
    let (mut peer, _) = host.client().await;
    let r = committed(&mut peer, &Call::EntrySubmit(good)).await;
    refused(&mut peer, &call, expected).await;
    assert_eq!(
        status(&host, r.request_id, r.digest).await,
        StatusOutcome::Receipt(r)
    );
}

#[test]
fn ipc_digest_mismatch() {
    run(async {
        let f = Fixture::initialized();
        let mut e = entry(&f, 2);
        let computed = e.digest;
        e.digest[0] ^= 1;
        mismatch(&f, e, Error::DigestMismatch(ComputedDigest { computed })).await;
    });
}

#[test]
fn ipc_repository_mismatch_single() {
    run(async {
        let f = Fixture::initialized();
        let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
        let mut e = f.entry(2, &frame);
        e.repo = RepoId([7; 32]);
        e.digest = RequestV1::signed_entry(e.repo, &[&frame]).unwrap().digest();
        mismatch(&f, e, Error::RepositoryMismatch(HostRepo { repo: f.repo })).await;
    });
}

#[test]
fn ipc_creating_key_mismatch() {
    run(async {
        let f = Fixture::initialized();
        let mut e = entry(&f, 2);
        e.creating_key = deve_ledger::public_key(&[6; 32]);
        mismatch(
            &f,
            e,
            Error::CreatingKeyMismatch(SessionKey {
                session_key: f.key(),
            }),
        )
        .await;
    });
}

#[test]
fn ipc_call_id_receipt_size() {
    run(async {
        let f = Fixture::initialized();
        let key = RequestKey {
            creating_key: f.key(),
            request_id: [2; 16],
        };
        // A real command cannot combine a rejection's tree positions with
        // committed ops. Use the record writer to stress both wire bounds.
        // 8 count bytes + 256 entries of 70 fixed bytes and 185/186 name bytes.
        let detail = Detail::TreePositions(
            (1..=256)
                .map(|i| TreePositions {
                    node: NodeId::from_u64(i),
                    base: None,
                    current: Some(Position {
                        parent: NodeId::ROOT,
                        name: "a".repeat(if i <= 8 { 185 } else { 186 }),
                    }),
                })
                .collect(),
        );
        let (_, bytes) = codec::encode_detail(&detail).unwrap();
        assert_eq!(bytes.len(), 65536);
        let record = RequestRecord {
            form: Form::Command,
            digest: [7; 32],
            received: None,
            outcome: Outcome::Committed {
                ops: (1..=1024)
                    .map(|i| codec::ReceiptOp {
                        id: OpId::from_u64(i),
                        new: false,
                    })
                    .collect(),
                detail,
            },
        };
        let mut store = f.open();
        store.write_test_record(key, &record).unwrap();
        store.close().unwrap();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let id = "a".repeat(128);
        raw.call(
            &id,
            &Call::RequestStatus(RequestStatus {
                request_id: key.request_id,
                digest: record.digest,
            }),
        )
        .await;
        let text = raw.text().await;
        let Reply::RequestStatus(RequestStatusResult {
            outcome: StatusOutcome::Receipt(r),
        }) = result(&text, &id, Method::RequestStatus)
        else {
            panic!("expected receipt")
        };
        assert_eq!(r.state, ReceiptState::Committed);
        assert_eq!(
            (r.op_count, r.ops.len(), r.detail_bytes),
            (1024, 1024, 65536)
        );
        assert!(r.ops.iter().all(|op| !op.new));
        assert_eq!(r.detail, Some(Bytes(bytes)));
        assert!(
            text.len() < 256 * 1024,
            "maximum encoded response: {} bytes",
            text.len()
        );
        eprintln!("maximum encoded response: {} bytes", text.len());
    });
}

async fn bind(peer: &mut Peer, device: &DeviceKey, author: Option<ActorId>) {
    let key = KeyStore::public_key(device);
    let response = peer
        .bind(key, |msg| {
            Some(Signature(device.sign(Domain::LocalSession, msg).unwrap()))
        })
        .await
        .unwrap();
    let Response::Result(Reply::SessionBind(bound)) = response else {
        panic!("{response:?}")
    };
    assert_eq!(bound, SessionBindResult { key, author });
}

#[test]
fn host_budgets_reach_the_engine() {
    run(async {
        let f = Fixture::initialized();
        let (tx, budgets) = std::sync::mpsc::channel();
        let _host = f.start_with(|config, env| {
            config.view_budget = 11;
            config.replica_budget = 13;
            env.tune_engine = Some(Box::new(move |engine| {
                let views = engine.test_cache_charges().budget;
                let replicas = engine.test_store().test_replica_budget();
                tx.send((views, replicas)).unwrap();
            }));
        });
        assert_eq!(budgets.try_recv(), Ok((11, 13)));
    });
}

#[test]
fn ipc_session_author_fixed() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut original, h) = host.client().await;
        assert_eq!(h.author, Some(AUTHOR));
        let (mut writer, _) = host.client().await;
        let mut editor = grant_op(f.repo, f.key(), 20, [f.genesis()].into());
        let Payload::Grant(g) = &mut editor.payload else {
            unreachable!()
        };
        g.authors[0].actor = ActorId([5; 32]);
        g.authors[0].kind = ActorKind::ExternalEditor;
        let added = committed(
            &mut writer,
            &Call::EntrySubmit(f.entry(20, &signed(&editor))),
        )
        .await;
        // D121: a session opened beside the editor commits as Alice.
        let (mut beside, h) = host.client().await;
        assert_eq!(h.author, Some(AUTHOR));
        let mut other = create(&f).command.into_command();
        let Command::DocCreate { name, base, .. } = &mut other else {
            unreachable!()
        };
        (*name, base.intent) = ("beside", IntentId([6; 16]));
        committed(&mut beside, &Call::Command(command(&f, 6, other))).await;

        let bob = ActorId([4; 32]);
        let mut add = grant_op(f.repo, f.key(), 3, [added.ops[0].op].into());
        let Payload::Grant(g) = &mut add.payload else {
            unreachable!()
        };
        g.authors[0].actor = bob;
        g.authors[0].label = "Bob".into();
        let added = committed(&mut writer, &Call::EntrySubmit(f.entry(3, &signed(&add)))).await;
        let (mut ambiguous, h) = host.client().await;
        assert_eq!(h.author, None);
        bind(
            &mut original,
            &DeviceKey::open(&f.device).unwrap(),
            Some(AUTHOR),
        )
        .await;
        // Alice still works even though a fresh session has no unique author.
        committed(&mut original, &Call::Command(create(&f))).await;
        let mut revoke = grant_op(f.repo, f.key(), 4, [added.ops[0].op].into());
        revoke.payload = Payload::Revocation(Revocation {
            grant: f.genesis(),
            reason: RevocationReason::Revoked,
        });
        committed(
            &mut writer,
            &Call::EntrySubmit(f.entry(4, &signed(&revoke))),
        )
        .await;
        bind(&mut ambiguous, &DeviceKey::open(&f.device).unwrap(), None).await;
        let cmd = command_as(&f, 5, bob, create(&f).command.into_command());
        for peer in [&mut original, &mut ambiguous] {
            refused(
                peer,
                &Call::Command(cmd.clone()),
                Error::AuthorNotBound(Empty {}),
            )
            .await;
        }
        let (mut fresh, h) = host.client().await;
        assert_eq!(h.author, Some(bob));
        assert_eq!(
            lookup(&mut fresh, cmd.request_id, cmd.digest).await,
            StatusOutcome::Unknown
        );
    });
}

#[test]
fn ipc_command_field_order() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let base = CommandBase {
            branch: BranchId::MAIN,
            base: Frontier::root(),
            intent: IntentId([2; 16]),
        };
        let rename = command(
            &f,
            2,
            Command::TreeRename {
                node: NodeId::ROOT,
                base: base.clone(),
                name: "bad/name",
            },
        );
        let alias = command(
            &f,
            2,
            Command::BranchAliasPut {
                name: "main",
                expected: None,
                to: BranchId::MAIN,
                intent: base.intent,
            },
        );
        let edit = command(
            &f,
            2,
            Command::DocEdit {
                doc: NodeId([4; 32]),
                base,
                merge: false,
                input: EditInput::Splices(
                    [3, 2, 1]
                        .map(|pos| Splice {
                            pos,
                            len: 1,
                            text: "x",
                        })
                        .into(),
                ),
            },
        );
        let text = |c| Outgoing::Call("bad", &Call::Command(c)).to_json();
        // Put the later error first on the wire. Parameter order still wins.
        let alias = text(alias).replace(
            &format!(r#""name":"main","to":{}"#, BranchId::MAIN.to_json()),
            r#""to":null,"name":"main""#,
        );
        assert!(alias.contains(r#""to":null"#));
        for (bad, error) in [
            (
                text(rename),
                Error::InvalidParams(InvalidParamsDetail {
                    field: "node".into(),
                    rule: ParamRule::Field(InvalidParamsReason::ReservedNode),
                }),
            ),
            (alias, Error::AliasReserved(Empty {})),
            (
                text(edit),
                Error::SplicesOutOfOrder(SpliceIndex { index: 1 }),
            ),
        ] {
            raw.send(&bad).await;
            raw.error(Some("bad"), error).await;
        }
        drop(raw);
        let good = create(&f);
        untouched(&f, host, good.request_id, good.digest).await;
        let host = f.start();
        committed(&mut host.client().await.0, &Call::Command(good)).await;
    });
}

#[test]
fn ipc_request_conflict() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let terminal = committed(&mut peer, &Call::EntrySubmit(entry(&f, 2))).await;
        let parent = OpId::from_u64(90);
        let child = f.entry(3, &grant(f.repo, f.key(), 3, [parent].into()));
        let live = waiting(&mut peer, &child, 1).await;
        for (id, digest, original) in [
            (2, terminal.digest, StatusOutcome::Receipt(terminal)),
            (3, child.digest, StatusOutcome::Waiting),
        ] {
            let other = f.entry(id, &grant(f.repo, f.key(), id + 10, [f.genesis()].into()));
            assert_ne!(digest, other.digest);
            let detail = RequestDetail {
                request_id: other.request_id,
                digest: other.digest,
                fingerprint: [0; 32],
                section: 1,
                page: 0,
            };
            refused(
                &mut peer,
                &Call::EntrySubmit(other),
                Error::RequestConflict(Empty {}),
            )
            .await;
            refused(
                &mut peer,
                &Call::RequestDetail(detail.clone()),
                Error::RequestConflict(Empty {}),
            )
            .await;
            assert_eq!(
                lookup(&mut peer, detail.request_id, detail.digest).await,
                StatusOutcome::RequestConflict
            );
            assert_eq!(status(&host, detail.request_id, digest).await, original);
        }
        page(&mut host.client().await.0, &live, &[parent]).await;
    });
}

#[test]
fn ipc_bound_session_command() {
    run(async {
        let f = Fixture::initialized();
        let device = DeviceKey::open_or_create(&f.base.path().join("other")).unwrap();
        let mut cmd = create(&f);
        cmd.creating_key = KeyStore::public_key(&device);
        let host = f.start();
        let (mut peer, _) = host.client().await;
        bind(&mut peer, &device, None).await;
        refused(
            &mut peer,
            &Call::Command(cmd.clone()),
            Error::CommandNeedsHostSession(Empty {}),
        )
        .await;
        drop(peer);
        let (mut fresh, _) = host.client().await;
        bind(&mut fresh, &device, None).await;
        assert_eq!(
            lookup(&mut fresh, cmd.request_id, cmd.digest).await,
            StatusOutcome::Unknown
        );
        drop(fresh);
        untouched(&f, host, cmd.request_id, cmd.digest).await;
    });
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

#[test]
fn ipc_command_signing_retry() {
    run(async {
        // Exercise both a continuous writer and a store independently
        // reopened after each failure (the host owns its exclusive lock).
        for reopen in [false, true] {
            let f = Fixture::new();
            let mut genesis = grant_op(f.repo, f.key(), 1, Frontier::root());
            let Payload::Grant(g) = &mut genesis.payload else {
                unreachable!()
            };
            g.lease_term = 100;
            let frame = signed(&genesis);
            let fault = Arc::new(Mutex::new(Fault::Healthy));
            let start = || {
                f.start_with(|_, env| {
                    let clock = fault.clone();
                    env.clock =
                        Box::new(move || (*clock.lock().unwrap() != Fault::Clock).then_some(2));
                    let signer = fault.clone();
                    env.wrap_signer = Some(Box::new(move |key| Box::new(Signer(key, signer))));
                })
            };
            let mut host = start();
            committed(
                &mut host.client().await.0,
                &Call::EntrySubmit(f.entry(1, &frame)),
            )
            .await;
            let cmd = create(&f);
            let key = RequestKey {
                creating_key: cmd.creating_key,
                request_id: cmd.request_id,
            };
            let digest = cmd.digest;
            let call = Call::Command(cmd);
            for (mode, error) in [
                (Fault::Clock, Error::ClockUnavailable(Empty {})),
                (Fault::Refuse, Error::SignRefused(Empty {})),
                (Fault::Unavailable, Error::DeviceKeyUnavailable(Empty {})),
            ] {
                let (mut peer, h) = host.client().await;
                assert_eq!(h.author, Some(AUTHOR));
                // Boot and the leased grant's own settlement need a clock too.
                *fault.lock().unwrap() = mode;
                refused(&mut peer, &call, error).await;
                *fault.lock().unwrap() = Fault::Healthy;
                drop(peer);
                assert_eq!(
                    status(&host, key.request_id, digest).await,
                    StatusOutcome::Unknown
                );
                if reopen {
                    drop(host);
                    let store = f.open();
                    assert_eq!(
                        store.request_status(key, digest).unwrap(),
                        store::RequestStatus::Unknown
                    );
                    assert_eq!(store.table_rows("requests").unwrap().len(), 1);
                    assert_eq!(
                        store.test_read().unwrap().ops().unwrap(),
                        [(op_id(&frame), State::Admitted)]
                    );
                    store.close().unwrap();
                    host = start();
                }
            }
            let r = committed(&mut host.client().await.0, &call).await;
            let id = r.ops[0].op;
            assert_eq!(
                status(&host, key.request_id, digest).await,
                StatusOutcome::Receipt(r)
            );
            drop(host);
            let store = f.open();
            assert_eq!(store.table_rows("requests").unwrap().len(), 2);
            let read = store.test_read().unwrap();
            assert_eq!(read.ops().unwrap().len(), 2);
            let op = read.op(&id).unwrap().unwrap();
            assert_eq!(op.grant, Some(op_id(&frame)));
            let Payload::Move(m) = op.payload else {
                panic!("expected creation")
            };
            assert_eq!(m.child, NodeRef::New(NodeKind::Doc));
            assert_eq!(m.new_parent, NodeId::ROOT);
            assert_eq!(m.name, "one");
            drop(read);
            store.close().unwrap();
        }
    });
}

#[test]
fn ipc_first_rejection() {
    run(async {
        let f = Fixture::new();
        let host = f.start();
        let (mut peer, tap) = check_status(&f, RepoState::Uninitialized).await;
        // A valid root signature with the root itself as grantee gets
        // through the genesis gate and fails the ledger's grantee rule.
        let bad = grant(f.repo, descriptor().root_key, 1, Frontier::root());
        let outcome = write(&mut peer, &Call::EntrySubmit(f.entry(1, &bad))).await;
        let WriteOutcome::Receipt(r) = outcome else {
            panic!("{outcome:?}")
        };
        assert!(matches!(
            r.state,
            ReceiptState::Rejected(Rejection {
                code: Code::MalformedGrantee,
                ..
            })
        ));
        assert_eq!(r.op_count, 0);
        drop((peer, tap));
        drop(check_status(&f, RepoState::Uninitialized).await);
        drop(host);
        let host = f.start();
        let (mut peer, tap) = check_status(&f, RepoState::Uninitialized).await;
        assert_eq!(
            lookup(&mut peer, r.request_id, r.digest).await,
            StatusOutcome::Receipt(r)
        );
        refused(
            &mut peer,
            &Call::Command(create(&f)),
            Error::NotInitialized(Empty {}),
        )
        .await;
        let good = grant(f.repo, f.key(), 3, Frontier::root());
        committed(&mut peer, &Call::EntrySubmit(f.entry(3, &good))).await;
        drop((peer, tap));
        drop(check_status(&f, RepoState::Initialized).await);
        drop(host);
    });
}

#[test]
fn ipc_server_build_host() {
    let target = tempfile::tempdir().unwrap();
    let binary = server_binary(target.path());
    let f = Fixture::initialized();
    let mut host = ready(&f, &binary);
    async_test(async {
        let (mut peer, tap) = check_status(&f, RepoState::Initialized).await;
        let doc = committed(&mut peer, &Call::Command(create(&f))).await;
        let signed = committed(&mut peer, &Call::EntrySubmit(entry(&f, 3))).await;
        drop((peer, tap));
        let (mut fresh, _) = check_status(&f, RepoState::Initialized).await;
        for r in [doc, signed] {
            assert_eq!(
                lookup(&mut fresh, r.request_id, r.digest).await,
                StatusOutcome::Receipt(r)
            );
        }
    });
    signal(host.child().id() as i32, libc::SIGTERM);
    let out = host.output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    f.closed();
}

#[test]
fn ipc_edit_builder_defect() {
    run(async {
        let f = Fixture::initialized();
        // Exercise a host without whole-text support, then reopen with
        // the product defaults and the same request ID.
        let host = f.start_with(|_, env| {
            env.tune_engine = Some(Box::new(|engine| engine.test_disable_whole_text()));
        });
        let (mut peer, _) = host.client().await;
        let created = committed(&mut peer, &Call::Command(create(&f))).await;
        let op = created.ops[0].op;
        let doc = NodeId(op.0);
        let edit = command(
            &f,
            3,
            Command::DocEdit {
                doc,
                base: CommandBase {
                    branch: BranchId::MAIN,
                    base: [op].into(),
                    intent: IntentId([3; 16]),
                },
                merge: false,
                input: EditInput::Whole("hello"),
            },
        );
        let key = RequestKey {
            creating_key: edit.creating_key,
            request_id: edit.request_id,
        };
        let digest = edit.digest;
        // The engine also returns Unsupported. A wrong digest distinguishes
        // refusal during decoding from refusal after dispatch.
        let mut wrong_digest = edit.clone();
        wrong_digest.digest[0] ^= 1;
        let call = Call::Command(edit);
        for request in [&call, &Call::Command(wrong_digest)] {
            refused(
                &mut peer,
                request,
                Error::InvalidParams(InvalidParamsDetail {
                    field: "input.whole".into(),
                    rule: ParamRule::Unsupported,
                }),
            )
            .await;
        }
        assert_eq!(
            lookup(&mut peer, key.request_id, digest).await,
            StatusOutcome::Unknown
        );
        drop(peer);
        drop(host);
        let store = f.open();
        assert_eq!(
            store.request_status(key, digest).unwrap(),
            store::RequestStatus::Unknown
        );
        // Only the initial grant and doc.create.
        assert_eq!(store.test_read().unwrap().ops().unwrap().len(), 2);
        store.close().unwrap();

        let (tx, rx) = tokio::sync::oneshot::channel();
        let host = f.start_with(|_, env| {
            env.tune_engine = Some(Box::new(move |engine| {
                engine.test_fail_next_diff_check();
                assert!(tx.send(engine.test_reader()).is_ok());
            }));
        });
        let reader = rx.await.unwrap();
        let (mut peer, _) = host.client().await;
        let tip = reader.live_tip(&[]).unwrap();
        let unexpected = match peer.call(&call).await {
            Ok(Response::Error(Error::BuilderDefect(Empty {}))) => None,
            other => Some(format!("{other:?}")),
        };
        assert!(
            matches!(
                peer.call(&Call::RepoStatus(Empty {})).await,
                Ok(Response::Result(Reply::RepoStatus(s))) if s.repo == f.repo
            ),
            "connection must stay open after a builder defect"
        );
        assert_eq!(unexpected, None, "expected BuilderDefect with empty detail");
        assert_eq!(
            lookup(&mut peer, key.request_id, digest).await,
            StatusOutcome::Unknown
        );
        // Read the store directly while the same writer still holds its lock.
        assert_eq!(
            reader.request_status(key, digest).unwrap(),
            store::RequestStatus::Unknown
        );
        assert_eq!(reader.live_tip(&[]).unwrap(), tip);
        let receipt = committed(&mut peer, &call).await;
        assert_eq!(
            lookup(&mut peer, key.request_id, digest).await,
            StatusOutcome::Receipt(receipt)
        );
        drop(peer);
        drop(host);
        let store = f.open();
        assert_eq!(store.text(&doc).unwrap().as_deref(), Some("hello"));
        store.close().unwrap();
    });
}
