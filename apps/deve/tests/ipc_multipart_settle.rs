//! Multipart settlement, interruption and resource ownership through the Unix host.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture, WAIT,
    host::{Host, Raw, result, run, status, untouched},
    upload::{Wire, small_parts, two_parts},
};
use deve_app::host::{Hooks, Point};
use deve_ledger::{
    State,
    store::{
        self,
        codec::{self, RequestKey},
    },
};
use deve_model::{RepoId, code::Code, request::RequestV1, wire::*};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use tokio::runtime::{Builder, Handle};

fn signed(f: &Fixture, n: u8, repo: RepoId, frame: &[u8]) -> Wire {
    Wire::new(
        f.key(),
        [n; 16],
        &RequestV1::signed_entry(repo, &[frame]).unwrap(),
    )
}

fn upload(f: &Fixture, n: u8) -> Wire {
    let frame = two_parts(f.repo, f.key(), n, [f.genesis()].into());
    signed(f, n, f.repo, &frame)
}

async fn assemble(peer: &mut Raw, wire: &Wire, width: usize) -> u32 {
    let count = wire.parts(width);
    let start = peer.begin(wire, count).await;
    assert_eq!(start.received, 0);
    for i in 0..count {
        assert_eq!(peer.part(wire, width, start.upload_id, i).await, i + 1);
    }
    start.upload_id
}

async fn finish_reply(peer: &mut Raw) -> WriteAnswer {
    let text = peer.text().await;
    let Reply::WriteFinish(answer) = result(&text, "finish", Method::WriteFinish) else {
        unreachable!()
    };
    answer
}

fn receipt(wire: &Wire, answer: WriteAnswer) -> Box<Receipt> {
    let WriteOutcome::Receipt(r) = answer.outcome else {
        panic!("{answer:?}")
    };
    assert_eq!(r.creating_key, wire.key);
    assert_eq!(r.request_id, wire.id);
    assert_eq!(r.digest, wire.digest);
    r
}

fn committed(wire: &Wire, answer: WriteAnswer) -> Box<Receipt> {
    let r = receipt(wire, answer);
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(r.op_count, 1);
    assert_eq!(r.ops.len(), 1);
    assert!(r.ops[0].new);
    r
}

// Reopen independently and account for both the genesis and the tested request.
fn recorded(f: &Fixture, r: &Receipt) {
    let store = f.open();
    let key = RequestKey {
        creating_key: f.key(),
        request_id: r.request_id,
    };
    let store::RequestStatus::Receipt(saved) = store.request_status(key, r.digest).unwrap() else {
        panic!("missing terminal request")
    };
    assert_eq!(store.table_rows("requests").unwrap().len(), 2);
    assert_eq!(r.repo, f.repo);
    assert_eq!(saved.fingerprint, r.fingerprint);
    assert_eq!(saved.op_count, r.op_count);
    let ops = store.test_read().unwrap().ops().unwrap();
    assert!(ops.contains(&(f.genesis(), State::Admitted)));
    match &r.state {
        ReceiptState::Committed => {
            assert_eq!(saved.state, codec::ReceiptState::Committed);
            assert_eq!(
                saved.inline_ops,
                [codec::ReceiptOp {
                    id: r.ops[0].op,
                    new: true
                }]
            );
            assert_eq!(ops.len(), 2);
            assert_ne!(r.ops[0].op, f.genesis());
            assert!(ops.contains(&(r.ops[0].op, State::Admitted)));
        }
        ReceiptState::Rejected(rejection) => {
            assert_eq!(
                saved.state,
                codec::ReceiptState::Rejected {
                    code: rejection.code.name().into(),
                    failing: rejection.failing.as_ref().map(|f| codec::Failing {
                        index: f.index,
                        op: f.op
                    }),
                }
            );
            assert!(saved.inline_ops.is_empty());
            assert_eq!(ops.len(), 1);
        }
    }
    store.close().unwrap();
}

fn advance(handle: &Handle, seconds: u64) {
    let (tx, rx) = mpsc::channel();
    handle.spawn(async move {
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tx.send(()).unwrap();
    });
    rx.recv_timeout(WAIT).unwrap();
}

#[test]
// Repeating part zero cannot extend the deadline or create a claim.
fn ipc_multipart_deadline() {
    run(async {
        let f = Fixture::initialized();
        let wire = upload(&f, 2);
        let mut clock = None;
        let host = f.start_with(|config, env| {
            small_parts(&mut config.limits.wire);
            let runtime = Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()
                .unwrap();
            // This closure runs inside the client's runtime.
            std::mem::replace(&mut env.runtime, runtime).shutdown_background();
            clock = Some(env.runtime.handle().clone());
            // Keep the paused host from auto-advancing while the client awaits I/O.
            env.runtime.spawn(async {
                loop {
                    tokio::task::yield_now().await;
                }
            });
        });
        let clock = clock.unwrap();
        let (mut peer, hello) = host.connected().await;
        assert_eq!(hello.limits.assembly_ms, 60_000);
        let width = hello.limits.part_bytes as usize;
        assert!(wire.parts(width) > 1);
        let id = peer.begin(&wire, wire.parts(width)).await.upload_id;
        assert_eq!(peer.part(&wire, width, id, 0).await, 1);
        for seconds in [30, 29] {
            advance(&clock, seconds);
            assert_eq!(peer.part(&wire, width, id, 0).await, 1);
        }
        advance(&clock, 2);
        peer.call("late", &wire.part(id, 1, &wire.chunk(width, 1)))
            .await;
        peer.error(Some("late"), Error::UnknownUpload(Empty {}))
            .await;
        untouched(&f, host, wire.id, wire.digest).await;
    });
}

// Block only the first repo.status on the writer, leaving the socket driver free.
struct Trace {
    tx: mpsc::Sender<Point>,
    resume: Mutex<Option<mpsc::Receiver<()>>>,
}

impl Hooks for Trace {
    fn reached(&self, point: Point) {
        let _ = self.tx.send(point);
        if point == Point::Status
            && let Some(rx) = self.resume.lock().unwrap().take()
        {
            let _ = rx.recv_timeout(WAIT);
        }
    }
}

struct Watch {
    events: mpsc::Receiver<Point>,
    resume: mpsc::Sender<()>,
}

fn watched(f: &Fixture, configure: impl FnOnce(&mut Limits)) -> (Host<'_>, Watch) {
    let (tx, events) = mpsc::channel();
    let (resume, rx) = mpsc::channel();
    let host = f.start_with(|config, env| {
        configure(&mut config.limits.wire);
        env.hooks = Arc::new(Trace {
            tx,
            resume: Mutex::new(Some(rx)),
        });
    });
    (host, Watch { events, resume })
}

impl Watch {
    fn until_counts(&self, mut queued: usize, mut point: Option<Point>) {
        while queued > 0 || point.is_some() {
            let hit = self
                .events
                .recv_timeout(WAIT)
                .unwrap_or_else(|e| panic!("waiting for {queued} queued and {point:?}: {e}"));
            if hit == Point::Queued {
                queued = queued.checked_sub(1).expect("unexpected queued job");
            } else if Some(hit) == point {
                point = None;
            }
        }
    }

    async fn hold(&self, peer: &mut Raw, hellos: usize) {
        peer.call("status", &Call::RepoStatus(Empty {})).await;
        // Each hello queues Open. The writer can reach Status before its Queued.
        self.until_counts(hellos + 1, Some(Point::Status));
    }
}

async fn status_reply(peer: &mut Raw) {
    let text = peer.text().await;
    let Reply::RepoStatus(s) = result(&text, "status", Method::RepoStatus) else {
        unreachable!()
    };
    assert_eq!(s.state, RepoState::Initialized);
}

/// A pending registration owns a slot even after its client has dropped
/// the socket. Holding Status fixes the order without a wall-clock race.
#[test]
fn ipc_short_hellos_while_the_engine_is_held() {
    use deve_protocol::{
        client::{Client, Failure},
        transport::Error,
    };

    run(async {
        let f = Fixture::initialized();
        let (host, watch) = watched(&f, |_| {});
        let (mut a, _) = host.connected().await;
        let (mut b, _) = host.connected().await;
        watch.hold(&mut a, 2).await;
        let spare = host.limits.connections - 2;
        assert!(spare > 0);

        for _ in 0..spare {
            drop(host.connected().await);
            watch.until_counts(1, Some(Point::Disconnected));
        }
        let try_one = || async {
            Client::connect(host.stream().await, &host.limits, f.repo, f.instance()).await
        };
        let next = try_one().await;
        watch.resume.send(()).unwrap();
        assert!(matches!(next, Err(Failure::Transport(Error::Busy))));
        status_reply(&mut a).await;
        // This second engine turn is after the Closed jobs and their retirement.
        b.call("status", &Call::RepoStatus(Empty {})).await;
        status_reply(&mut b).await;

        let mut fresh = Vec::new();
        for _ in 0..spare {
            fresh.push(host.connected().await.0);
        }
        assert!(matches!(
            try_one().await,
            Err(Failure::Transport(Error::Busy))
        ));
    });
}

#[test]
// Disconnect releases a partial upload, so a complete retry starts at zero and commits once.
fn ipc_multipart_retry() {
    run(async {
        let f = Fixture::initialized();
        let wire = upload(&f, 2);
        let (host, watch) = watched(&f, |limits| {
            small_parts(limits);
            // A leaked partial upload would prevent the retry from reserving its bytes.
            limits.assemblies_bytes = wire.bytes.len() as u64;
        });
        let (mut first, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        assert!(wire.parts(width) > 1);
        let id = first.begin(&wire, wire.parts(width)).await.upload_id;
        assert_eq!(first.part(&wire, width, id, 0).await, 1);
        drop(first);
        watch.until_counts(1, Some(Point::Disconnected));
        assert_eq!(
            status(&host, wire.id, wire.digest).await,
            StatusOutcome::Unknown
        );
        let (mut second, _) = host.connected().await;
        let id = assemble(&mut second, &wire, width).await;
        let r = committed(&wire, second.finish(&wire, id).await);
        drop(host);
        recorded(&f, &r);
    });
}

#[test]
// Both finishes are queued before either can settle, and return the same single commit.
fn ipc_multipart_race() {
    run(async {
        let f = Fixture::initialized();
        let wire = upload(&f, 2);
        let (host, watch) = watched(&f, small_parts);
        let (mut a, hello) = host.connected().await;
        let (mut b, _) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        let left = assemble(&mut a, &wire, width).await;
        let right = assemble(&mut b, &wire, width).await;
        watch.hold(&mut a, 2).await;
        a.call("finish", &wire.finish(left)).await;
        b.call("finish", &wire.finish(right)).await;
        watch.until_counts(2, None);
        watch.resume.send(()).unwrap();
        status_reply(&mut a).await;
        let r = committed(&wire, finish_reply(&mut a).await);
        assert_eq!(committed(&wire, finish_reply(&mut b).await), r);
        drop(host);
        recorded(&f, &r);
    });
}

#[test]
// Losing the connection with finish still queued leaves the original receipt for a retry.
fn ipc_multipart_lost_reply() {
    run(async {
        let f = Fixture::initialized();
        let wire = upload(&f, 2);
        let (host, watch) = watched(&f, small_parts);
        let (mut first, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        let id = assemble(&mut first, &wire, width).await;
        watch.hold(&mut first, 1).await;
        first.call("finish", &wire.finish(id)).await;
        watch.until_counts(1, None);
        drop(first);
        watch.until_counts(0, Some(Point::Disconnected));
        // The engine receives finish before Closed, which retains queued writes.
        // Read the original settlement before a second finish could mask a lost write.
        watch.resume.send(()).unwrap();
        let StatusOutcome::Receipt(original) = status(&host, wire.id, wire.digest).await else {
            panic!("queued finish did not settle after disconnect")
        };
        let (mut second, _) = host.connected().await;
        let retry = committed(&wire, second.upload(&wire, width).await);
        assert_eq!(retry, original);
        drop(host);
        recorded(&f, &retry);
    });
}

#[test]
// A well-framed grant with a damaged signature assembles and records a B5 rejection.
fn ipc_multipart_damaged_frame() {
    run(async {
        let f = Fixture::initialized();
        let mut frame = two_parts(f.repo, f.key(), 2, [f.genesis()].into());
        let op = deve_ledger::op_id(deve_ledger::parse_frame(&frame).unwrap().body);
        *frame.last_mut().unwrap() ^= 1; // The signature is the final 64 bytes.
        let wire = signed(&f, 2, f.repo, &frame);
        let host = f.start_with(|config, _| small_parts(&mut config.limits.wire));
        let (mut peer, hello) = host.connected().await;
        let r = receipt(
            &wire,
            peer.upload(&wire, hello.limits.part_bytes as usize).await,
        );
        assert_eq!(
            r.state,
            ReceiptState::Rejected(Rejection {
                code: Code::BadSignature,
                failing: Some(FailingOp {
                    index: 0,
                    op: Some(op)
                }),
            })
        );
        assert_eq!(r.op_count, 0);
        assert!(r.ops.is_empty());
        assert_eq!(
            status(&host, wire.id, wire.digest).await,
            StatusOutcome::Receipt(r.clone())
        );
        drop(host);
        recorded(&f, &r);
    });
}

async fn mismatch(peer: &mut Raw, wire: &Wire, width: usize, repo: RepoId) {
    let id = assemble(peer, wire, width).await;
    peer.call("finish", &wire.finish(id)).await;
    peer.error(Some("finish"), Error::RepositoryMismatch(HostRepo { repo }))
        .await;
}

#[test]
// The wrapper repository wins over local frames and even a pre-existing conflicting digest.
fn ipc_repository_mismatch_multipart() {
    run(async {
        let f = Fixture::initialized();
        let frame = two_parts(f.repo, f.key(), 2, [f.genesis()].into());
        let mut other = f.repo;
        other.0[0] ^= 1;
        let bad = signed(&f, 2, other, &frame);
        let good = signed(&f, 2, f.repo, &frame);
        let host = f.start_with(|config, _| small_parts(&mut config.limits.wire));
        let (mut peer, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        mismatch(&mut peer, &bad, width, f.repo).await;
        untouched(&f, host, bad.id, bad.digest).await;

        // A lookup before step 3a would now return RequestConflict.
        let host = f.start_with(|config, _| small_parts(&mut config.limits.wire));
        let (mut peer, _) = host.connected().await;
        let r = committed(&good, peer.upload(&good, width).await);
        mismatch(&mut peer, &bad, width, f.repo).await;
        assert_eq!(
            status(&host, good.id, good.digest).await,
            StatusOutcome::Receipt(r)
        );
    });
}

async fn limited(peer: &mut Raw, wire: &Wire, width: usize, limit: AssemblyLimitKind) {
    peer.call("compete", &wire.begin(wire.parts(width))).await;
    peer.error(
        Some("compete"),
        Error::AssemblyLimit(AssemblyLimitDetail { limit }),
    )
    .await;
}

#[test]
// Competing begins preserve the live upload and cannot spend a queued finish's charge.
fn ipc_assembly_contention() {
    run(async {
        let f = Fixture::initialized();
        let wire = upload(&f, 2);
        let local = upload(&f, 3);
        let remote = upload(&f, 4);
        let (host, watch) = watched(&f, |limits| {
            small_parts(limits);
            // Exactly one grant fits on the host.
            limits.assemblies_bytes = wire.bytes.len() as u64;
        });
        let (mut a, hello) = host.connected().await;
        let (mut b, _) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        let count = wire.parts(width);
        let id = a.begin(&wire, count).await.upload_id;
        assert_eq!(a.part(&wire, width, id, 0).await, 1);
        limited(&mut a, &local, width, AssemblyLimitKind::Connection).await;
        limited(&mut b, &remote, width, AssemblyLimitKind::Host).await;
        for index in 1..count {
            assert_eq!(a.part(&wire, width, id, index).await, index + 1);
        }

        watch.hold(&mut a, 2).await;
        a.call("finish", &wire.finish(id)).await;
        watch.until_counts(1, None);
        limited(&mut b, &remote, width, AssemblyLimitKind::Host).await;
        watch.resume.send(()).unwrap();
        status_reply(&mut a).await;
        let r = committed(&wire, finish_reply(&mut a).await);

        // The answer alone need not imply release. In the same connection's FIFO
        // the finish job drops its payload before the next repo.status runs.
        a.call("status", &Call::RepoStatus(Empty {})).await;
        status_reply(&mut a).await;
        let reopened = b.begin(&remote, remote.parts(width)).await;
        assert_eq!(reopened.received, 0);
        b.call("abort", &remote.abort(reopened.upload_id)).await;
        assert!(matches!(
            result(&b.text().await, "abort", Method::WriteAbort),
            Reply::WriteAbort(_)
        ));
        assert_eq!(a.begin(&local, local.parts(width)).await.received, 0);
        for refused in [&local, &remote] {
            assert_eq!(
                status(&host, refused.id, refused.digest).await,
                StatusOutcome::Unknown
            );
        }
        drop(host);
        recorded(&f, &r);
    });
}

#[test]
// A digest that does not recompute from the assembled bytes is refused at finish.
// The assembly is spent and nothing is recorded under either digest.
fn ipc_multipart_digest_mismatch() {
    run(async {
        let f = Fixture::initialized();
        let honest = upload(&f, 2);
        let mut wire = honest.clone();
        wire.digest[0] ^= 1;
        let host = f.start_with(|config, _| small_parts(&mut config.limits.wire));
        let (mut peer, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        let id = assemble(&mut peer, &wire, width).await;
        peer.call("finish", &wire.finish(id)).await;
        peer.error(
            Some("finish"),
            Error::DigestMismatch(ComputedDigest {
                computed: honest.digest,
            }),
        )
        .await;
        peer.call("again", &wire.finish(id)).await;
        peer.error(Some("again"), Error::UnknownUpload(Empty {}))
            .await;
        for digest in [wire.digest, honest.digest] {
            assert_eq!(status(&host, wire.id, digest).await, StatusOutcome::Unknown);
        }
        untouched(&f, host, wire.id, wire.digest).await;
    });
}
