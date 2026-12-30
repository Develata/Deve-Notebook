use super::*;
use deve_protocol::parts::UploadPlan;

impl Peer {
    async fn upload(&mut self, plan: &UploadPlan) -> WriteAnswer {
        match self.client.upload(plan).await.unwrap() {
            Response::Result(Reply::WriteFinish(w)) => w,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn finish_settles_an_entry_like_a_single_write() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut peer = db.connect(&worker, 1).await;
        let grant = db.grant(1, Frontier::root());
        let entry = db.entry(1, &grant);
        let frames = [grant.as_slice()];
        let request = RequestV1::signed_entry(entry.repo, &frames).unwrap();
        let plan = UploadPlan::write(entry.creating_key, entry.request_id, &request).unwrap();
        let write = peer.upload(&plan).await;
        let receipt = committed(&write);
        assert_eq!(receipt.op_count, 1);
        assert_eq!(write.next_base, None);
        let status = Call::RequestStatus(RequestStatus {
            request_id: entry.request_id,
            digest: entry.digest,
        });
        let Response::Result(Reply::RequestStatus(s)) = peer.call(&status).await else {
            panic!("expected request.status")
        };
        assert_eq!(s.outcome, StatusOutcome::Receipt(Box::new(receipt.clone())));
        assert_eq!(peer.upload(&plan).await, write);
        assert_eq!(peer.write(&Call::EntrySubmit(entry)).await, write);
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

fn create() -> Command<'static> {
    Command::DocCreate {
        parent: NodeId::ROOT,
        name: "doc",
        base: base(2),
    }
}

#[test]
fn finish_settles_a_command_with_next_base() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut first = db.connect(&worker, 1).await;
        let grant = db.entry(1, &db.grant(1, Frontier::root()));
        committed(&first.write(&Call::EntrySubmit(grant)).await);
        first.disconnect().await;

        let mut peer = db.connect(&worker, 2).await;
        let plan = |id, cmd| {
            let Call::Command(c) = db.command(id, cmd) else {
                unreachable!()
            };
            let request = RequestV1 {
                repo: c.repo,
                form: RequestForm::Command(c.command),
            };
            UploadPlan::write(c.creating_key, c.request_id, &request).unwrap()
        };
        let write = peer.upload(&plan(2, create())).await;
        committed(&write);
        assert!(write.next_base.is_some());
        let delete = Command::TreeDelete {
            node: NodeId([9; 32]),
            base: base(3),
        };
        let rejected = peer.upload(&plan(3, delete)).await;
        assert!(
            matches!(rejected.outcome, WriteOutcome::Receipt(r) if matches!(r.state, ReceiptState::Rejected(_)))
        );
        assert_eq!(rejected.next_base, None);
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn finish_a_frontier_registers_it() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut peer = db.connect(&worker, 1).await;
        let plan = UploadPlan::frontier(&Frontier::root()).unwrap();
        // The empty set is a set: a version of no heads, named like any other.
        assert!(matches!(
            peer.client.upload(&plan).await.unwrap(),
            Response::Result(Reply::FrontierFinish(r))
                if r.version.count == 0 && r.version.heads == Some(vec![])
        ));
        assert!(matches!(
            peer.call(&Call::RepoStatus(Empty {})).await,
            Response::Result(Reply::RepoStatus(s)) if s.repo == db.context.repo
        ));
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn finish_checks_decode_then_digest_then_repository() {
    let db = Db::new();
    let mut engine = db.engine(db.store());
    let pin = db.context.repo;
    let key = RequestKey {
        creating_key: db.context.host_key,
        request_id: [2; 16],
    };
    let session = engine.open_session(key.creating_key).unwrap();
    let mut writer = settle::Writer {
        engine: &mut engine,
        missing: &mut Missing::new(db.config.missing),
        reads: &mut Reads::new(db.config.reads).unwrap(),
        clock: &|| Some(1),
        session: &session,
        log: None,
    };
    let mut refuse = |bytes: &[u8], digest, expected| {
        let result = writer
            .write(key, pin, digest, Method::WriteFinish, bytes)
            .unwrap();
        assert_eq!(result, Err(expected));
        assert_eq!(
            writer.engine.request_status(key, digest).unwrap(),
            Status::Unknown
        );
    };
    let wrong = [0; 32];
    refuse(&[], wrong, receipt::invalid("request", ParamRule::Length));
    let mut request = RequestV1::command(pin, grant::AUTHOR, create()).unwrap();
    let mismatch = |computed| Error::DigestMismatch(ComputedDigest { computed });
    refuse(&request.encode(), wrong, mismatch(request.digest()));
    request.repo = RepoId([0; 32]);
    let foreign = request.encode();
    refuse(
        &foreign,
        request.digest(),
        Error::RepositoryMismatch(HostRepo { repo: pin }),
    );
    refuse(&foreign, wrong, mismatch(request.digest()));
    engine.close().unwrap();
}

/// The tip is what wakes the streams: a commit whose views failed to update
/// does not move it, though core has taken its position by then.
#[cfg(feature = "testkit")]
#[test]
fn a_failed_view_update_publishes_no_tip() {
    use deve_ledger::store::{ViewUpdateFault, with_view_update_fault};
    run(async {
        let db = Db::new();
        // With room for views, making a node updates a resident one.
        let key = Box::new(DeviceKey::open(&db.config.device_dir).unwrap());
        let engine = Engine::new(
            db.store(),
            db.dir.path(),
            8 << 20,
            key,
            Box::new(|| Some(1)),
        )
        .unwrap();
        let host = db.context.host_key;
        let session = engine.open_session(host).unwrap();
        let services = Services {
            clock: Arc::new(|| Some(1)),
            hooks: Arc::new(()),
            log: None,
            // The first update of a resident document.
            scope: Some(Box::new(|run| {
                with_view_update_fault(1, ViewUpdateFault::Io, run)
            })),
        };
        let instance = &db.context.instance.0;
        let mut worker =
            Worker::start(engine, session, host, &db.config, instance, services).unwrap();
        let mut a = db.connect(&worker, 1).await;
        let grant = db.entry(1, &db.grant(1, Frontier::root()));
        committed(&a.write(&Call::EntrySubmit(grant)).await);
        a.disconnect().await;
        // A new hello takes the author the grant names.
        let mut a = db.connect(&worker, 2).await;
        let before = *worker.queue.tip.borrow();
        assert!(matches!(
            a.call(&db.command(2, create())).await,
            Response::Error(Error::StoreIo(_))
        ));
        (&mut worker.stopped).await.unwrap();
        a.disconnect().await;
        worker.queue.wait_idle().await;
        assert_eq!(*worker.queue.tip.borrow(), before);
        assert!(worker.shutdown().is_err());
    });
}

/// The host publishes nothing after a failure. A commit that updated its views
/// and then failed to read its answer has moved core's tip: no stream is woken
/// for it.
#[cfg(feature = "testkit")]
#[test]
fn a_failed_answer_publishes_no_tip() {
    run(async {
        let db = Db::new();
        let engine = Engine::new(
            db.store(),
            db.dir.path(),
            8 << 20,
            Box::new(DeviceKey::open(&db.config.device_dir).unwrap()),
            Box::new(|| Some(1)),
        )
        .unwrap();
        let host = db.context.host_key;
        let session = engine.open_session(host).unwrap();
        let services = Services {
            clock: Arc::new(|| Some(1)),
            hooks: Arc::new(()),
            log: None,
            scope: Some(Box::new(|run| {
                faults::ANSWER.set(true);
                run()
            })),
        };
        let instance = &db.context.instance.0;
        let mut worker =
            Worker::start(engine, session, host, &db.config, instance, services).unwrap();
        let mut a = db.connect(&worker, 1).await;
        let grant = db.entry(1, &db.grant(1, Frontier::root()));
        committed(&a.write(&Call::EntrySubmit(grant)).await);
        a.disconnect().await;
        let mut a = db.connect(&worker, 2).await;
        let before = *worker.queue.tip.borrow();
        assert!(matches!(
            a.call(&db.command(2, create())).await,
            Response::Error(Error::StoreIo(_))
        ));
        (&mut worker.stopped).await.unwrap();
        a.disconnect().await;
        worker.queue.wait_idle().await;
        assert_eq!(*worker.queue.tip.borrow(), before);
        assert!(worker.shutdown().is_err());
    });
}

/// A session that cannot be read again stops the host and takes nothing from
/// the answer of the commit that was settled before it.
#[cfg(feature = "testkit")]
#[test]
fn a_failed_session_refresh_keeps_the_settled_answer() {
    run(async {
        let db = Db::new();
        let engine = Engine::new(
            db.store(),
            db.dir.path(),
            8 << 20,
            Box::new(DeviceKey::open(&db.config.device_dir).unwrap()),
            Box::new(|| Some(1)),
        )
        .unwrap();
        let host = db.context.host_key;
        let session = engine.open_session(host).unwrap();
        let (events, mut reached) = tokio::sync::mpsc::unbounded_channel();
        let services = Services {
            clock: Arc::new(|| Some(1)),
            hooks: Arc::new(Events(events)),
            log: None,
            scope: Some(Box::new(|run| {
                faults::REFRESH.set(true);
                run()
            })),
        };
        let instance = &db.context.instance.0;
        let mut worker =
            Worker::start(engine, session, host, &db.config, instance, services).unwrap();
        let mut a = db.connect(&worker, 1).await;
        let grant = db.entry(1, &db.grant(1, Frontier::root()));
        let write = a.write(&Call::EntrySubmit(grant)).await;
        assert_eq!(committed(&write).op_count, 1);
        (&mut worker.stopped).await.unwrap();
        // The connection had the cause before the answer it asked for.
        let sent: Vec<Point> = std::iter::from_fn(|| reached.try_recv().ok())
            .filter(|p| matches!(p, Point::Halt(_) | Point::Answer(_)))
            .collect();
        assert_eq!(sent, [Point::Halt(1), Point::Answer(1)]);
        a.disconnect().await;
        worker.queue.wait_idle().await;
        assert!(worker.shutdown().is_err());
    });
}

/// A failed run of pushes has no answer to come ahead of: every connection has
/// the cause at once, without a drain.
#[cfg(feature = "testkit")]
#[test]
fn a_failed_run_of_pushes_tells_every_connection() {
    run(async {
        let db = Db::new();
        let engine = Engine::new(
            db.store(),
            db.dir.path(),
            8 << 20,
            Box::new(DeviceKey::open(&db.config.device_dir).unwrap()),
            Box::new(|| Some(1)),
        )
        .unwrap();
        let host = db.context.host_key;
        let session = engine.open_session(host).unwrap();
        let (events, mut reached) = tokio::sync::mpsc::unbounded_channel();
        let services = Services {
            clock: Arc::new(|| Some(1)),
            hooks: Arc::new(Events(events)),
            log: None,
            scope: Some(Box::new(|run| {
                faults::PULL.set(true);
                run()
            })),
        };
        let instance = &db.context.instance.0;
        let mut worker =
            Worker::start(engine, session, host, &db.config, instance, services).unwrap();
        let mut idle = db.register(&worker, 1);
        let mut subscriber = db.connect(&worker, 2).await;
        let open = Call::StreamOpen(StreamOpen {
            branch: BranchId::MAIN,
            scope: Scope::Tree,
            window_bytes: 2 << 20,
        });
        assert!(matches!(
            subscriber.call(&open).await,
            Response::Result(Reply::StreamOpen(_))
        ));
        (&mut worker.stopped).await.unwrap();
        let mut told = vec![Point::Halt(1), Point::Halt(2)];
        while !told.is_empty() {
            let point = reached.recv().await.expect("the engine tells both");
            told.retain(|wanted| *wanted != point);
        }
        assert!(matches!(
            idle.try_recv(),
            Some(server::Completion::Halt(Some(ErrorCode::StoreIo)))
        ));
        assert!(idle.try_recv().is_none());
        worker.queue.send(Work::Closed(1));
        subscriber.disconnect().await;
        worker.queue.wait_idle().await;
        assert!(worker.shutdown().is_err());
    });
}

/// The three places that can find the store failed, and one order after each:
/// every connection has the cause before the greeting's watch says it, before
/// the host is told to stop and before the next answer.
#[cfg(feature = "testkit")]
#[test]
fn every_failure_is_broadcast_before_it_is_said_elsewhere() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Site {
        Write,
        Refresh,
        Run,
    }
    run(async {
        for site in [Site::Write, Site::Refresh, Site::Run] {
            let db = Db::new();
            let mut store = db.store();
            if site == Site::Write {
                store.fail_settlement_at(SettlementFault::AfterCommit);
            }
            let engine = Engine::new(
                store,
                db.dir.path(),
                8 << 20,
                Box::new(DeviceKey::open(&db.config.device_dir).unwrap()),
                Box::new(|| Some(1)),
            )
            .unwrap();
            let host = db.context.host_key;
            let session = engine.open_session(host).unwrap();
            let (seen, mut points) = tokio::sync::mpsc::unbounded_channel();
            let (reached, held) = tokio::sync::oneshot::channel();
            let (release, gate) = std::sync::mpsc::channel();
            // The connection that is served is the last the broadcast comes to.
            let hooks = HoldAt {
                point: Point::Halt(1),
                seen,
                held: Mutex::new(Some((reached, gate))),
            };
            let services = Services {
                clock: Arc::new(|| Some(1)),
                hooks: Arc::new(hooks),
                log: None,
                scope: Some(Box::new(move |run| {
                    faults::REFRESH.set(site == Site::Refresh);
                    faults::PULL.set(site == Site::Run);
                    run()
                })),
            };
            let instance = &db.context.instance.0;
            let mut worker =
                Worker::start(engine, session, host, &db.config, instance, services).unwrap();
            let _idle = db.register(&worker, 2);
            let mut a = db.connect(&worker, 1).await;
            let call = match site {
                Site::Run => Call::StreamOpen(StreamOpen {
                    branch: BranchId::MAIN,
                    scope: Scope::Tree,
                    window_bytes: 2 << 20,
                }),
                _ => Call::EntrySubmit(db.entry(1, &db.grant(1, Frontier::root()))),
            };
            let failing = tokio::task::spawn_local(async move {
                let _ = a.client.call(&call).await;
                a
            });
            held.await.unwrap();
            assert!(worker.queue.hello.borrow().is_ok(), "{site:?}: the watch");
            assert!(worker.stopped.try_recv().is_err(), "{site:?}: the stop");
            let answered =
                std::iter::from_fn(|| points.try_recv().ok()).any(|p| p == Point::Answer(1));
            assert!(!answered, "{site:?}: the answer");
            release.send(()).unwrap();
            (&mut worker.stopped).await.unwrap();
            failing.await.unwrap().disconnect().await;
            worker.queue.send(Work::Closed(2));
            worker.queue.wait_idle().await;
            assert!(worker.shutdown().is_err());
        }
    });
}
