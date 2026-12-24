//! Real worker and protocol driver over in-memory byte streams.
mod finish;
mod requests;

use super::*;
use crate::host::test_grant as grant;
use crate::{
    device::{DeviceKey, Domain, KeyStore},
    host::{MissingLimits, answer::Connection},
};
use deve_ledger::{
    Descriptor,
    store::{Options, RequestStatus as Status, SettlementFault, Store},
};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, OpId,
    json::{Encode, Outgoing},
    request::{Command, CommandBase, CommandV1, RequestForm, RequestV1},
};
use deve_protocol::{
    client::{self, Response},
    server::{self, Admission},
};
use std::{os::unix::ffi::OsStrExt, sync::Mutex, time::Duration};
use tokio::{io::DuplexStream, task::LocalSet};

fn run(f: impl Future<Output = ()>) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    // A hang guard, not a speed check. It cannot interrupt blocking calls, so it
    // also counts store opens and commits, which stall under file system load.
    LocalSet::new().block_on(&rt, async {
        tokio::time::timeout(Duration::from_secs(60), f)
            .await
            .unwrap()
    });
}

/// A clock that holds the engine's thread in the first write that asks it:
/// the clock, the word that it is asked, and the way to let it go.
fn held_clock() -> (
    HostClock,
    oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (started, running) = oneshot::channel();
    let (release, gate) = std::sync::mpsc::channel();
    let held = Mutex::new(Some((started, gate)));
    let clock: HostClock = Arc::new(move || {
        if let Some((started, gate)) = held.lock().unwrap().take() {
            started.send(()).unwrap();
            gate.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        Some(1)
    });
    (clock, running, release)
}

struct Db {
    dir: tempfile::TempDir,
    config: Config,
    context: server::Context,
}

impl Db {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("keys");
        let host_key = DeviceKey::open_or_create(&keys).unwrap().public_key();
        let descriptor = Descriptor {
            root_key: deve_ledger::public_key(&[9; 32]),
            nonce: [2; 16],
        };
        let repo = deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce);
        Store::create(dir.path(), &descriptor, repo, Options::default(), &|| {
            Some(1)
        })
        .unwrap()
        .close()
        .unwrap();
        let config = Config::new(dir.path().to_owned(), repo, keys);
        let context = server::Context {
            repo,
            host_key,
            root_key: descriptor.root_key,
            instance: Bytes(
                dir.path()
                    .canonicalize()
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec(),
            ),
            challenge: Bytes32([1; 32]),
        };
        Self {
            dir,
            config,
            context,
        }
    }

    fn store(&self) -> Store {
        Store::open(
            self.dir.path(),
            self.config.repo,
            Options::default(),
            &|| Some(1),
        )
        .unwrap()
    }

    fn engine(&self, store: Store) -> Engine {
        let key = DeviceKey::open(&self.config.device_dir).unwrap();
        Engine::new(
            store,
            self.dir.path(),
            0,
            Box::new(key),
            Box::new(|| Some(1)),
        )
        .unwrap()
    }

    fn start(&self, engine: Engine, clock: HostClock, hooks: Arc<dyn Hooks>) -> Worker {
        let host = self.context.host_key;
        let instance = &self.context.instance.0;
        let services = Services {
            clock,
            hooks,
            log: None,
            #[cfg(feature = "testkit")]
            scope: None,
        };
        let session = engine.open_session(host).unwrap();
        Worker::start(engine, session, host, &self.config, instance, services).unwrap()
    }

    fn worker(&self) -> Worker {
        self.start(
            self.engine(self.store()),
            Arc::new(|| Some(1)),
            Arc::new(()),
        )
    }

    fn grant(&self, id: u8, parents: Frontier) -> Vec<u8> {
        grant::grant(self.context.repo, self.context.host_key, id, parents)
    }

    fn entry(&self, id: u8, frame: &[u8]) -> EntrySubmit {
        let repo = self.context.repo;
        EntrySubmit {
            repo,
            creating_key: self.context.host_key,
            request_id: [id; 16],
            digest: RequestV1::signed_entry(repo, &[frame]).unwrap().digest(),
            frames: Frames::new([frame]).unwrap(),
        }
    }

    fn command(&self, id: u8, cmd: Command<'static>) -> Call<'static> {
        let repo = self.context.repo;
        let command = CommandV1::new(grant::AUTHOR, cmd).unwrap();
        let digest = RequestV1 {
            repo,
            form: RequestForm::Command(command.clone()),
        }
        .digest();
        Call::Command(CommandCall {
            creating_key: self.context.host_key,
            request_id: [id; 16],
            digest,
            repo,
            method_version: 1,
            command,
        })
    }

    /// A connection that has said `hello` and been welcomed.
    async fn connect(&self, worker: &Worker, conn: u64) -> Peer {
        let mut peer = self.dial(worker, conn).await;
        assert!(matches!(
            peer.call(&hello()).await,
            Response::Result(Reply::Hello(_))
        ));
        peer
    }

    /// A connection whose inbox the test reads itself.
    fn register(&self, worker: &Worker, conn: u64) -> server::Inbox {
        let (tx, inbox) = server::channel();
        let reservation = Admission::new(self.config.limits.clone())
            .unwrap()
            .reserve()
            .unwrap();
        worker.queue.send(Job::Register {
            conn,
            tx,
            guard: reservation.codec_guard(),
        });
        inbox
    }

    /// A connection that has not said `hello` yet.
    async fn dial(&self, worker: &Worker, conn: u64) -> Peer {
        let (server_io, io) = tokio::io::duplex(128 << 10);
        let (tx, inbox) = server::channel();
        let reservation = Admission::new(self.config.limits.clone())
            .unwrap()
            .reserve()
            .unwrap();
        let queue = worker.queue.clone();
        let opening = Some(tx.clone());
        queue.send(Job::Register {
            conn,
            tx,
            guard: reservation.codec_guard(),
        });
        let host = Connection {
            conn,
            queue,
            closed: false,
            binding: worker.binding,
            hello: worker.hello.clone(),
            opening,
        };
        let driver = tokio::task::spawn_local(server::serve(
            server_io,
            reservation,
            self.context.clone(),
            host,
            inbox,
        ));
        Peer {
            client: client::Client::connect(
                io,
                &self.config.limits,
                self.context.repo,
                self.context.instance.clone(),
            )
            .await
            .unwrap(),
            driver,
        }
    }
}

fn hello() -> Call<'static> {
    Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "test".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
    })
}

struct Peer {
    client: client::Client<DuplexStream>,
    driver: tokio::task::JoinHandle<Result<(), server::DriverError>>,
}

impl Peer {
    async fn call(&mut self, call: &Call<'_>) -> Response<'_> {
        self.client.call(call).await.unwrap()
    }

    async fn write(&mut self, call: &Call<'_>) -> WriteAnswer {
        match self.call(call).await {
            Response::Result(Reply::Command(w) | Reply::EntrySubmit(w) | Reply::WriteFinish(w)) => {
                w
            }
            other => panic!("{other:?}"),
        }
    }

    async fn disconnect(self) {
        self.driver.abort();
        let _ = self.driver.await;
    }
}

/// A next base is the whole set as a version, its few heads with it.
fn assert_version(base: Option<NextBase>, expected: &Frontier) {
    let Some(NextBase::Version(version)) = base else {
        panic!("{base:?}")
    };
    assert_eq!(version.count as usize, expected.len());
    assert_eq!(version.heads, Some(expected.iter().copied().collect()));
}

fn committed(w: &WriteAnswer) -> &Receipt {
    let WriteOutcome::Receipt(r) = &w.outcome else {
        panic!("{w:?}")
    };
    assert_eq!(r.state, ReceiptState::Committed);
    r
}

fn base(id: u8) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        intent: IntentId([id; 16]),
        base: Frontier::root(),
    }
}

#[test]
fn writes_resend_and_next_base() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut first = db.connect(&worker, 1).await;
        let genesis = db.entry(1, &db.grant(1, Frontier::root()));
        let entry = first.write(&Call::EntrySubmit(genesis)).await;
        assert_eq!(entry.next_base, None);
        assert_eq!(committed(&entry).op_count, 1);
        let create = Command::DocCreate {
            parent: NodeId::ROOT,
            name: "one",
            base: base(2),
        };
        let call = db.command(2, create.clone());
        // The author is fixed at hello. Only the new session sees the grant.
        assert!(matches!(
            first.call(&call).await,
            Response::Error(Error::AuthorNotBound(_))
        ));
        let mut peer = db.connect(&worker, 2).await;
        let write = peer.write(&call).await;
        assert_eq!(committed(&write).op_count, 1);
        assert_eq!(peer.write(&call).await, write);

        let alias = db.command(
            3,
            Command::BranchAliasPut {
                name: "work",
                expected: None,
                to: BranchId([4; 16]),
                intent: IntentId([3; 16]),
            },
        );
        let put = peer.write(&alias).await;
        assert_eq!(committed(&put).op_count, 0);
        assert_eq!(put.next_base, None);
        let remove = db.command(
            5,
            Command::BranchAliasRemove {
                name: "work",
                expected: BranchId([4; 16]),
                intent: IntentId([5; 16]),
            },
        );
        let removed = peer.write(&remove).await;
        assert_eq!(committed(&removed).op_count, 0);
        assert_eq!(removed.next_base, None);
        let bad = db.command(
            4,
            Command::TreeDelete {
                node: NodeId([9; 32]),
                base: base(4),
            },
        );
        let rejected = peer.write(&bad).await;
        assert!(
            matches!(rejected.outcome, WriteOutcome::Receipt(r) if matches!(r.state, ReceiptState::Rejected(_)))
        );
        assert_eq!(rejected.next_base, None);

        first.disconnect().await;
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
        let engine = db.engine(db.store());
        let ids = committed(&write).ops.iter().map(|op| op.op);
        let expected = engine.next_base(&create, ids).unwrap().unwrap();
        assert_version(write.next_base, &expected);
        engine.close().unwrap();
    });
}

#[test]
fn arrival_refusals_leave_no_claim_or_record() {
    run(async {
        let db = Db::new();
        let store = db.store();
        let reader = store.reader();
        let worker = db.start(db.engine(store), Arc::new(|| Some(1)), Arc::new(()));
        let mut peer = db.connect(&worker, 1).await;
        let frame = db.grant(1, Frontier::root());
        let entry = db.entry(1, &frame);
        let key = RequestKey {
            creating_key: entry.creating_key,
            request_id: entry.request_id,
        };
        let mut wrong = entry.clone();
        wrong.digest[0] ^= 1;
        let mut foreign = entry.clone();
        foreign.repo = RepoId([0; 32]);
        foreign.digest = RequestV1::signed_entry(foreign.repo, &[&frame])
            .unwrap()
            .digest();
        for (attempt, error) in [
            (
                wrong,
                Error::DigestMismatch(ComputedDigest {
                    computed: entry.digest,
                }),
            ),
            (
                foreign.clone(),
                Error::RepositoryMismatch(HostRepo { repo: entry.repo }),
            ),
        ] {
            let call = Call::EntrySubmit(attempt);
            assert!(matches!(peer.call(&call).await, Response::Error(e) if e == error));
            assert_eq!(
                reader.request_status(key, entry.digest).unwrap(),
                Status::Unknown
            );
        }
        committed(&peer.write(&Call::EntrySubmit(entry.clone())).await);
        assert!(matches!(
            peer.call(&Call::EntrySubmit(foreign)).await,
            Response::Error(Error::RepositoryMismatch(_))
        ));
        assert!(matches!(
            reader.request_status(key, entry.digest).unwrap(),
            Status::Receipt(_)
        ));
        drop(reader);
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

// Observe the job itself: relying on the ledger's own pin check would return
// the same error while still allowing an unnecessary writer transaction.
#[test]
fn arrival_order_before_lookup() {
    let db = Db::new();
    let (tx, rx) = mpsc::channel();
    let queue = Queue {
        tx,
        repo: db.config.repo,
        activity: Arc::default(),
        draining: Rc::default(),
        hooks: Arc::new(()),
    };
    let (tx, mut inbox) = server::channel();
    let opened = db.engine(db.store()).open_session(db.context.host_key);
    let (_publish, published) = watch::channel(Ok(opened.unwrap()));
    let host = Connection {
        conn: 1,
        queue,
        closed: false,
        binding: Binding {
            instance_hash: [0; 32],
            repo: db.config.repo,
            generation: [0; 16],
        },
        hello: published,
        opening: Some(tx),
    };
    let reservation = Admission::new(Default::default())
        .unwrap()
        .reserve()
        .unwrap();
    let mut session = server::Session::new(reservation, db.context.clone(), host).unwrap();
    let send = |session: &mut server::Session<Connection>, call: Call<'_>| {
        let text = Outgoing::Call("1", &call).to_json();
        session.receive(0, server::Input::Text(&text)).unwrap();
        rx.try_recv().unwrap()
    };
    assert!(matches!(send(&mut session, hello()), Job::Open(..)));
    let Some(Completion::Opened(ticket, author)) = inbox.try_recv() else {
        panic!("hello is answered without the engine")
    };
    session.opened(ticket, author).unwrap();
    session.take_reply().unwrap();
    let mut entry = db.entry(1, b"frame");
    entry.repo = RepoId([0; 32]);
    let computed = RequestV1::signed_entry(entry.repo, &[b"frame"])
        .unwrap()
        .digest();
    for (digest, expected) in [
        (
            entry.digest,
            Error::DigestMismatch(ComputedDigest { computed }),
        ),
        (
            computed,
            Error::RepositoryMismatch(HostRepo {
                repo: db.config.repo,
            }),
        ),
    ] {
        entry.digest = digest;
        let Job::Refuse(_, t, error) = send(&mut session, Call::EntrySubmit(entry.clone())) else {
            panic!("a refusal must precede every lookup")
        };
        assert_eq!(error, expected);
        assert!(session.reply(t.answer(Err(&error)).ok().unwrap()).is_ok());
        session.take_reply().unwrap();
        assert!(matches!(rx.try_recv(), Ok(Job::ReplyFree(_))));
    }
}

fn op_id(frame: &[u8]) -> OpId {
    deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

async fn waiting(peer: &mut Peer, entry: &EntrySubmit, count: u32) -> RequestMissing {
    let w = peer.write(&Call::EntrySubmit(entry.clone())).await;
    assert_eq!(w.next_base, None);
    let WriteOutcome::Waiting(waiting) = w.outcome else {
        panic!("{w:?}")
    };
    assert_eq!(waiting.count, count);
    RequestMissing {
        request_id: entry.request_id,
        digest: entry.digest,
        judgment: waiting.judgment,
        page: 0,
    }
}

async fn expired(peer: &mut Peer, m: RequestMissing) {
    assert!(matches!(
        peer.call(&Call::RequestMissing(m)).await,
        Response::Error(Error::PageCursorInvalidWaitingExpired(_))
    ));
}

async fn page(peer: &mut Peer, m: RequestMissing, expected: &[OpId]) {
    let Response::Result(Reply::RequestMissing(r)) = peer.call(&Call::RequestMissing(m)).await
    else {
        panic!("missing page")
    };
    assert_eq!(r.missing, expected);
}

#[test]
fn rejudgment_and_settlement_expire_lists() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut peer = db.connect(&worker, 1).await;
        let genesis = db.grant(1, Frontier::root());
        committed(&peer.write(&Call::EntrySubmit(db.entry(1, &genesis))).await);
        let parent = db.grant(2, [op_id(&genesis)].into());
        let child = db.entry(3, &db.grant(3, [op_id(&parent)].into()));
        let old = waiting(&mut peer, &child, 1).await;
        page(&mut peer, old.clone(), &[op_id(&parent)]).await;
        let other = DeviceKey::open_or_create(&db.dir.path().join("other")).unwrap();
        let mut bound = db.connect(&worker, 3).await;
        let proof = bound
            .client
            .bind(other.public_key(), |m| {
                Some(Signature(other.sign(Domain::LocalSession, m).unwrap()))
            })
            .await
            .unwrap();
        assert!(matches!(proof, Response::Result(Reply::SessionBind(_))));
        expired(&mut bound, old.clone()).await;
        bound.disconnect().await;
        peer.disconnect().await;
        let mut peer = db.connect(&worker, 2).await;
        page(&mut peer, old.clone(), &[op_id(&parent)]).await;
        let new = waiting(&mut peer, &child, 1).await;
        assert_ne!(new.judgment, old.judgment);
        expired(&mut peer, old).await;
        committed(&peer.write(&Call::EntrySubmit(db.entry(2, &parent))).await);
        page(&mut peer, new.clone(), &[op_id(&parent)]).await;
        committed(&peer.write(&Call::EntrySubmit(child)).await);
        expired(&mut peer, new).await;
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn missing_pages_and_oldest_eviction() {
    run(async {
        for limits in [
            MissingLimits {
                entries: 2,
                bytes: 1 << 20,
            },
            MissingLimits {
                entries: 10,
                bytes: 80 << 10,
            },
        ] {
            let mut db = Db::new();
            db.config.missing = limits;
            let worker = db.worker();
            let mut peer = db.connect(&worker, 1).await;
            committed(
                &peer
                    .write(&Call::EntrySubmit(
                        db.entry(1, &db.grant(1, Frontier::root())),
                    ))
                    .await,
            );
            let ids: Vec<_> = (1..=1025).map(OpId::from_u64).collect();
            let entry = |n| db.entry(n, &db.grant(n, ids.iter().copied().collect()));
            let first = waiting(&mut peer, &entry(2), 1025).await;
            let second = waiting(&mut peer, &entry(3), 1025).await;
            page(&mut peer, first.clone(), &ids[..1024]).await;
            page(
                &mut peer,
                RequestMissing {
                    page: 1,
                    ..first.clone()
                },
                &ids[1024..],
            )
            .await;
            let third = waiting(&mut peer, &entry(4), 1025).await;
            expired(&mut peer, first).await;
            page(&mut peer, second, &ids[..1024]).await;
            page(&mut peer, third.clone(), &ids[..1024]).await;
            peer.disconnect().await;
            worker.queue.wait_idle().await;
            worker.shutdown().unwrap();
            let worker = db.worker();
            let mut peer = db.connect(&worker, 1).await;
            expired(&mut peer, third).await;
            peer.disconnect().await;
            worker.queue.wait_idle().await;
            worker.shutdown().unwrap();
        }
    });
}

#[test]
fn hello_does_not_wait_for_the_engine() {
    run(async {
        let db = Db::new();
        let (started, running) = oneshot::channel();
        let (release, gate) = mpsc::channel();
        let block = Mutex::new(Some((started, gate)));
        let clock = Arc::new(move || {
            if let Some((started, gate)) = block.lock().unwrap().take() {
                started.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(20)).unwrap();
            }
            Some(2)
        });
        let worker = db.start(db.engine(db.store()), clock, Arc::new(()));
        let mut first = db.connect(&worker, 1).await;
        let entry = db.entry(1, &db.grant(1, Frontier::root()));
        let status = Call::RequestStatus(RequestStatus {
            request_id: entry.request_id,
            digest: entry.digest,
        });
        let init = Call::EntrySubmit(entry);
        let first = tokio::task::spawn_local(async move {
            committed(&first.write(&init).await);
            first.disconnect().await;
        });
        running.await.unwrap();
        // The engine's thread is inside the write. A new client is greeted all
        // the same, and what it asks next finds its session.
        let second = tokio::time::timeout(Duration::from_secs(5), db.connect(&worker, 2)).await;
        let mut second = second.expect("hello waited for the engine");
        release.send(()).unwrap();
        first.await.unwrap();
        assert!(matches!(
            second.call(&status).await,
            Response::Result(Reply::RequestStatus(_))
        ));
        second.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

struct Events(tokio::sync::mpsc::UnboundedSender<Point>);
impl Hooks for Events {
    fn reached(&self, point: Point) {
        let _ = self.0.send(point);
    }
}

#[test]
fn a_draining_host_does_not_answer_hello() {
    run(async {
        let db = Db::new();
        let (events, mut reached) = tokio::sync::mpsc::unbounded_channel();
        let worker = db.start(
            db.engine(db.store()),
            Arc::new(|| Some(1)),
            Arc::new(Events(events)),
        );
        let mut late = db.dial(&worker, 1).await;
        worker.queue.draining.set(true);
        let ask = hello();
        let answer = tokio::time::timeout(Duration::from_secs(1), late.call(&ask)).await;
        assert!(answer.is_err(), "a draining host answered hello");
        // The host has read the `hello` and dropped it.
        assert!(std::iter::from_fn(|| reached.try_recv().ok()).any(|p| p == Point::Dropped));
        late.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn queued_write_survives_disconnect_and_drain() {
    run(async {
        let db = Db::new();
        let (started, running) = oneshot::channel();
        let (release, gate) = mpsc::channel();
        let block = Mutex::new(Some((started, gate)));
        let clock = Arc::new(move || {
            if let Some((started, gate)) = block.lock().unwrap().take() {
                started.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            Some(2)
        });
        let (events, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let worker = db.start(db.engine(db.store()), clock, Arc::new(Events(events)));
        let mut first = db.connect(&worker, 1).await;
        let mut second = db.connect(&worker, 2).await;
        let genesis = db.grant(1, Frontier::root());
        let entry = db.entry(2, &db.grant(2, [op_id(&genesis)].into()));
        let request = RequestKey {
            creating_key: entry.creating_key,
            request_id: entry.request_id,
        };
        let digest = entry.digest;
        let init = Call::EntrySubmit(db.entry(1, &genesis));
        let first = tokio::task::spawn_local(async move {
            committed(&first.write(&init).await);
            first.disconnect().await;
        });
        running.await.unwrap();
        while rx.try_recv().is_ok() {}
        let abort = second.driver.abort_handle();
        let pending = tokio::task::spawn_local(async move {
            let _ = second.client.call(&Call::EntrySubmit(entry)).await;
        });
        assert_eq!(rx.recv().await, Some(Point::Queued));
        let (done, drained) = oneshot::channel();
        worker.queue.send(Job::Drain(done));
        abort.abort();
        assert_eq!(rx.recv().await, Some(Point::Disconnected));
        assert!(!worker.queue.idle());
        release.send(()).unwrap();
        first.await.unwrap();
        pending.await.unwrap();
        drained.await.unwrap();
        assert!(worker.queue.idle());
        worker.shutdown().unwrap();
        let store = db.store();
        assert!(store.reader().initialized().unwrap());
        assert!(matches!(
            store.request_status(request, digest).unwrap(),
            Status::Receipt(_)
        ));
        store.close().unwrap();
    });
}

#[test]
fn fatal_write_has_unknown_outcome_and_stops_the_queue() {
    run(async {
        let db = Db::new();
        let mut store = db.store();
        store.fail_settlement_at(SettlementFault::AfterCommit);
        // The failing write is held in its clock until the other is queued.
        let (clock, running, release) = held_clock();
        let (events, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut worker = db.start(db.engine(store), clock, Arc::new(Events(events)));
        let mut a = db.connect(&worker, 1).await;
        let mut b = db.connect(&worker, 2).await;
        let mut idle = db.register(&worker, 3);
        let entry = Call::EntrySubmit(db.entry(1, &db.grant(1, Frontier::root())));
        let other = Call::EntrySubmit(db.entry(2, &db.grant(2, Frontier::root())));
        let first = tokio::task::spawn_local(async move {
            assert!(matches!(
                a.call(&entry).await,
                Response::Error(Error::StoreIo(FatalDetail {
                    outcome: Some(FatalOutcome::Unknown)
                }))
            ));
            a
        });
        running.await.unwrap();
        while rx.try_recv().is_ok() {}
        let second = tokio::task::spawn_local(async move {
            assert!(matches!(
                b.call(&other).await,
                Response::Error(Error::StoreStopped(StopCause {
                    cause: ErrorCode::StoreIo
                }))
            ));
            b
        });
        assert_eq!(rx.recv().await, Some(Point::Queued));
        release.send(()).unwrap();
        let (a, mut b) = (first.await.unwrap(), second.await.unwrap());
        (&mut worker.stopped).await.unwrap();
        // Each connection was told to stop before the failing answer was handed
        // over, so neither takes a message after it.
        let sent: Vec<Point> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|p| matches!(p, Point::Halt(_) | Point::Answer(_)))
            .collect();
        let at = |wanted| sent.iter().position(|p| *p == wanted);
        for conn in [1, 2] {
            assert!(
                at(Point::Halt(conn)).is_some_and(|halt| Some(halt) < at(Point::Answer(1))),
                "{sent:?}"
            );
        }
        // A connection that comes after the stop is told so at `hello`.
        let mut late = db.dial(&worker, 4).await;
        assert!(matches!(
            late.call(&hello()).await,
            Response::Error(Error::StoreStopped(StopCause {
                cause: ErrorCode::StoreIo
            }))
        ));
        // A call made now is never read: the drain's Close ends the wait.
        let unread = tokio::task::spawn_local(async move {
            let ended = b.client.call(&Call::RepoStatus(Empty {})).await;
            assert!(ended.is_err(), "{ended:?}");
            b
        });
        let mut after = db.register(&worker, 5);
        let (done, drained) = oneshot::channel();
        worker.queue.send(Job::Drain(done));
        let b = unread.await.unwrap();
        let mut closing = vec![Point::Close(3), Point::Close(5)];
        while !closing.is_empty() {
            let point = rx.recv().await.expect("the engine closes every connection");
            closing.retain(|wanted| *wanted != point);
        }
        // A Close the engine sends after the failure comes with the cause, to
        // the connection that was open then and to the one that came later.
        let told = |inbox: &mut server::Inbox| -> Vec<server::Completion> {
            std::iter::from_fn(|| inbox.try_recv()).collect()
        };
        use server::Completion::{Close, Halt};
        const CAUSE: Option<ErrorCode> = Some(ErrorCode::StoreIo);
        assert!(matches!(
            told(&mut idle)[..],
            [Halt(CAUSE), Halt(None), Halt(CAUSE), Close]
        ));
        assert!(matches!(
            told(&mut after)[..],
            [Halt(None), Halt(CAUSE), Close]
        ));
        worker.queue.send(Job::Closed(3));
        worker.queue.send(Job::Closed(5));
        late.disconnect().await;
        a.disconnect().await;
        b.disconnect().await;
        drained.await.unwrap();
        worker.queue.wait_idle().await;
        assert!(matches!(
            worker.shutdown(),
            Err(StoreError::InjectedSettlementFault(
                SettlementFault::AfterCommit
            ))
        ));
    });
}

fn paged_entry(db: &Db, engine: &mut Engine) -> (deve_ledger::store::Receipt, [OpId; 3]) {
    // Use repeated signed occurrences to cheaply produce three real section-1
    // pages. Each page contributes one independent head to the control base.
    let genesis = db.grant(1, Frontier::root());
    let key = |n| RequestKey {
        creating_key: db.context.host_key,
        request_id: [n; 16],
    };
    let repo = db.context.repo;
    let submit = |engine: &mut Engine, n, frames: &[&[u8]]| {
        let digest = RequestV1::signed_entry(repo, frames).unwrap().digest();
        let deve_ledger::store::Settlement::Receipt(r) = engine
            .settle_entry(key(n), repo, digest, frames, &|| Some(1))
            .unwrap()
        else {
            panic!()
        };
        r
    };
    submit(engine, 1, &[&genesis]);
    let [a, b, c] = [2, 3, 4].map(|n| db.grant(n, [op_id(&genesis)].into()));
    let mut frames = vec![a.as_slice(); 2049];
    frames[1024] = &b;
    frames[2048] = &c;
    let r = submit(engine, 2, &frames);
    assert_eq!(r.op_count, 2049);
    (r, [op_id(&a), op_id(&b), op_id(&c)])
}

#[test]
fn next_base_includes_every_op_page() {
    let db = Db::new();
    let mut engine = db.engine(db.store());
    let (r, heads) = paged_entry(&db, &mut engine);
    let cmd = Command::DocCreate {
        parent: NodeId::ROOT,
        name: "doc",
        base: base(5),
    };
    let expected = engine.next_base(&cmd, heads).unwrap().unwrap();
    assert_eq!(expected.len(), 3);
    let mut reads = Reads::new(db.config.reads).unwrap();
    let base = settle::next_base(&engine, &mut reads, &cmd, &r).unwrap();
    assert_version(Some(base), &expected);
    engine.close().unwrap();
}
