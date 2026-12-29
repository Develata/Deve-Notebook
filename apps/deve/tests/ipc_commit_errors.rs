//! A write whose commit, or what follows it, fails: what the old host says and
//! sends, and what the next one finds (P6, "Failures").
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture, Running, WAIT,
    faults::*,
    host::{Host, Raw, hello, lookup, raw_to, run},
    reads::{Peer, committed, refused},
    streams::*,
};
use deve_app::host::{self, Config, Env, Hooks, Point};
use deve_ledger::store::{
    ErrorClass, RequestStatus, Store, StoreError, ViewUpdateFault, with_repair_observer,
    with_view_update_fault,
};
use deve_model::wire::*;
use deve_protocol::{client::Client, limits::HostLimits};
use std::{
    cell::Cell,
    env, fs,
    io::{BufRead, BufReader},
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::Command as Process,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::Instant,
};
use tokio::net::UnixStream;
/// A subscriber that has read its whole first snapshot, and nothing since.
async fn watching(host: &Host<'_>, scope: Scope) -> Raw {
    let (mut raw, _) = host.connected().await;
    raw_open(&mut raw, "s", scope, WINDOW).await;
    until_push(&mut raw, "snapshot.end").await;
    raw
}

/// Send the write and take the fatal answer and the Close: no receipt.
async fn fails(host: &Host<'_>, call: &Call<'_>, expected: Error<'_>, cause: &str) {
    let (mut raw, _) = host.connected().await;
    raw.call("w", call).await;
    raw.error(Some("w"), expected).await;
    raw.close(1011, cause).await;
}

/// A client, past `hello`, of a host that runs elsewhere.
async fn client_to(f: &Fixture) -> Peer {
    let io = UnixStream::connect(f.socket()).await.unwrap();
    let mut client = Client::connect(io, &HostLimits::default(), f.repo, f.instance())
        .await
        .unwrap();
    client.call(&hello(f.repo, f.instance())).await.unwrap();
    client
}

/// The text another read sees.
async fn text(peer: &mut Peer, prepared: &Prepared) -> String {
    read_text(peer, prepared.doc, At::Tip).await.0.string()
}

/// The same two sockets of B carry every receipt and every stream event,
/// including during A's failure and while its store is closing.
#[test]
fn one_writer_stops_and_the_other_keeps_every_receipt() {
    use deve_ledger::store::damage::{Damage, trace};
    #[derive(Clone, Copy, Debug)]
    enum Fault {
        Page,
        Commit,
        View,
        Full,
    }
    run(async {
        for fault in [Fault::Page, Fault::Commit, Fault::View, Fault::Full] {
            let a = Fixture::initialized();
            let before = prepare(&a).await;
            let saved = before.write(&a, "confirmed ");
            let (id, digest) = request(&saved);
            let head = {
                let h = a.start();
                committed(peer(&h).await.call(&saved).await.unwrap())
            };
            let mut b = Fixture::of_another_repository();
            b.device = a.device.clone();
            b.run = a.run.clone();
            b.grant_in(b.open());
            let watch = Watch::default();
            let host = a.start_cold(|_, env| {
                env.hooks = Arc::new(watch.clone());
                env.engine_scope = Some(Box::new(move |run| match fault {
                    Fault::Page => run(),
                    Fault::Commit => deve_ledger::store::with_commit_failure(run),
                    Fault::Full => {
                        let (_, seen) = trace(&[(1, Damage::Full)], run);
                        assert_eq!(seen.hits, 1);
                    }
                    Fault::View => with_view_update_fault(1, ViewUpdateFault::Io, run),
                }));
            });
            let mut scene = Scene::new(&b, client_to(&b).await).await;
            let mut stream = Follower::open(client_to(&b).await, scene.scope()).await;
            let mut receipts = vec![];
            let mut record = async |scene: &mut Scene<'_>, stream: &mut Follower| {
                let call = scene.splices(&[(0, 0, "b")]);
                scene.head = committed(scene.peer.call(&call).await.unwrap());
                receipts.push((request(&call), scene.head));
                stream.commit().await;
                assert_eq!(stream.held.string(), "b".repeat(receipts.len()));
            };
            record(&mut scene, &mut stream).await;

            let call = splice_call(&a, 201, before.doc, head, &[(0, 0, "uncertain ")]);
            let restore = matches!(fault, Fault::Page).then(|| damage_receipt(&a, digest));
            let held = watch.hold(Point::StoreClosed);
            let fail = async {
                if matches!(fault, Fault::Page) {
                    let read = Call::RequestStatus(deve_model::wire::RequestStatus {
                        request_id: id,
                        digest,
                    });
                    fails(
                        &host,
                        &read,
                        Error::StoreCorrupt(FatalDetail { outcome: None }),
                        "StoreCorrupt",
                    )
                    .await;
                } else {
                    fails(&host, &call, Error::StoreIo(unknown()), "StoreIo").await;
                }
                watch.until(Point::StoreClosed, 1).await;
            };
            both(fail, record(&mut scene, &mut stream)).await;
            record(&mut scene, &mut stream).await;
            drop(held);
            let reason = host.failed_instance();
            match (fault, reason) {
                (Fault::Page, StoreError::StoreCorrupt("changed ledger block")) => {
                    restore.unwrap()()
                }
                (Fault::Commit, StoreError::Commit(_)) | (Fault::View, StoreError::Io(_)) => (),
                (Fault::Full, StoreError::Io(e)) if e.kind() == std::io::ErrorKind::StorageFull => {
                }
                (_, cause) => panic!("{fault:?} got {cause:?}"),
            }
            let (mut back, ()) = both(peer(&host), record(&mut scene, &mut stream)).await;
            // A's own log began afresh with this opening.
            let code = if matches!(fault, Fault::Page) {
                "StoreCorrupt"
            } else {
                "StoreIo"
            };
            let name = deve_local::state::name(&a.store.canonicalize().unwrap());
            let line = format!("store_failed cause={code} instance={name}\n");
            assert!(!a.log().contains("store_failed") && a.process_log().contains(&line));
            assert_eq!(committed(back.call(&saved).await.unwrap()), head);
            let durable = matches!(fault, Fault::View);
            let (uncertain, hash) = request(&call);
            let state = lookup(&mut back, uncertain, hash).await;
            if durable {
                assert!(matches!(state, StatusOutcome::Receipt(_)));
            } else {
                assert_eq!(state, StatusOutcome::Unknown);
            }
            assert_eq!(
                text(&mut back, &before).await,
                if durable {
                    "uncertain confirmed base"
                } else {
                    "confirmed base"
                }
            );
            assert_eq!(scene.read(At::Tip).await.0, stream.held);
            for &((id, digest), op) in &receipts {
                let StatusOutcome::Receipt(r) = lookup(&mut scene.peer, id, digest).await else {
                    panic!("B lost its receipt after {fault:?}")
                };
                assert_eq!(r.ops[0].op, op);
            }
            let doc = scene.doc;
            let expected = stream.held;
            drop((back, scene, stream.peer, host));
            let next = b.start();
            let mut checked = peer(&next).await;
            assert_eq!(read_text(&mut checked, doc, At::Tip).await.0, expected);
            for ((id, digest), op) in receipts {
                let StatusOutcome::Receipt(r) = lookup(&mut checked, id, digest).await else {
                    panic!("B lost a receipt on restart")
                };
                assert_eq!(r.ops[0].op, op);
            }
        }
    });
}

#[test]
fn ipc_commit_error_no_receipt() {
    run(async {
        for error in COMMIT_ERRORS {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            let call = prepared.write(&f, "new ");
            let host = commit_failing(&f, error);
            fails(&host, &call, Error::StoreIo(unknown()), "StoreIo").await;
            // The host ends with the first cause, whatever closing the store
            // then answers: only the failed publishing leaves it unclosable.
            match (error, stopped_by(host)) {
                (CommitError::Refused | CommitError::Published, StoreError::Commit(_)) => {}
                (CommitError::Returned, StoreError::InjectedSettlementFault(_)) => {}
                (_, other) => panic!("{error:?}: {other:?}"),
            }
            assert!(
                f.log().contains("store_failed cause=StoreIo"),
                "{}",
                f.log()
            );
            assert_eq!(
                f.log().contains("close_failed"),
                error == CommitError::Published,
                "{}",
                f.log()
            );
            // The fault was where it says.
            let kept = recorded(&f, &call);
            match error {
                CommitError::Refused => assert_eq!(kept, RequestStatus::Unknown),
                CommitError::Published | CommitError::Returned => {
                    assert!(matches!(kept, RequestStatus::Receipt(_)), "{kept:?}");
                }
            }
        }
    });
}

#[test]
fn ipc_commit_error_no_event() {
    run(async {
        for error in COMMIT_ERRORS {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            let call = prepared.write(&f, "new ");
            let host = commit_failing(&f, error);
            let mut subscriber = watching(&host, prepared.scope()).await;
            let (mut writer, _) = host.connected().await;
            writer.call("w", &call).await;
            // The next thing the subscriber gets is the Close: no push of the
            // commit comes before it.
            subscriber.close(1011, "StoreIo").await;
            writer.error(Some("w"), Error::StoreIo(unknown())).await;
            let _ = stopped_by(host);
        }
    });
}

#[test]
fn ipc_commit_error_resend() {
    run(async {
        for error in COMMIT_ERRORS {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            let call = prepared.write(&f, "new ");
            let (id, digest) = request(&call);
            let host = commit_failing(&f, error);
            fails(&host, &call, Error::StoreIo(unknown()), "StoreIo").await;
            let _ = stopped_by(host);
            // This is the next open. Only the error of the publishing sync
            // leaves the header unclean, and the commit is there once either
            // way.
            let (repaired, before) = repairing(|| op_count(&f));
            assert_eq!(repaired, error == CommitError::Published, "{error:?}");

            let host = f.start();
            let mut peer = peer(&host).await;
            let found = lookup(&mut peer, id, digest).await;
            let op = committed(peer.call(&call).await.unwrap());
            match (error, found) {
                (CommitError::Refused, StatusOutcome::Unknown) => {}
                (CommitError::Published | CommitError::Returned, StatusOutcome::Receipt(r)) => {
                    assert_eq!(r.ops[0].op, op, "the original receipt");
                }
                (_, found) => panic!("{error:?}: {found:?}"),
            }
            assert_eq!(committed(peer.call(&call).await.unwrap()), op);
            assert_eq!(text(&mut peer, &prepared).await, "new base");
            drop(host);
            let made = match error {
                CommitError::Refused => 1,
                CommitError::Published | CommitError::Returned => 0,
            };
            assert_eq!(op_count(&f), before + made, "one effect: {error:?}");
        }
    });
}

#[test]
fn ipc_commit_error_resume() {
    run(async {
        for error in COMMIT_ERRORS {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            let call = prepared.write(&f, "new ");
            let scope = prepared.scope();
            let host = commit_failing(&f, error);
            fails(&host, &call, Error::StoreIo(unknown()), "StoreIo").await;
            let _ = stopped_by(host);

            let host = f.start();
            let mut back = peer(&host).await;
            let call_resume = resume(scope.clone(), prepared.cursor.clone(), prepared.fingerprint);
            subscribe(&mut back, &call_resume).await;
            if error == CommitError::Refused {
                // Nothing was committed: nothing comes until the resend.
                quiet(&mut back).await;
                committed(peer(&host).await.call(&call).await.unwrap());
            }
            let mut held = prepared.held;
            held.apply(&installable(&mut back).await.content);
            assert_eq!(held.string(), "new base");
            quiet(&mut back).await;
            drop(host);

            // Replay is unavailable once the delivery log is numbered anew:
            // the old cursor is refused, and a new stream's snapshot holds what
            // was committed.
            Store::recover_derived(&f.store, f.repo, Default::default()).unwrap();
            let host = f.start();
            let old = resume(scope.clone(), prepared.cursor, prepared.fingerprint);
            let generation = Error::CursorInvalidNewGeneration(Empty {});
            refused(&mut peer(&host).await, &old, generation).await;
            let fresh = Follower::open(peer(&host).await, scope).await;
            assert_eq!(fresh.held.string(), "new base");
        }
    });
}

#[test]
fn ipc_view_update_failure() {
    run(async {
        for (fault, cause) in [
            (ViewUpdateFault::Io, "StoreIo"),
            (ViewUpdateFault::Corrupt, "StoreCorrupt"),
            (ViewUpdateFault::RedbCorrupt, "StoreCorrupt"),
        ] {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            let call = prepared.write(&f, "new ");
            let (id, digest) = request(&call);
            let watch = Watch::default();
            let host = f.start_with(|_, env| {
                env.hooks = Arc::new(watch.clone());
                env.engine_scope = Some(Box::new(move |run| with_view_update_fault(1, fault, run)));
            });
            let mut subscriber = watching(&host, prepared.scope()).await;
            let expected = match fault {
                ViewUpdateFault::Io => Error::StoreIo(unknown()),
                ViewUpdateFault::Corrupt | ViewUpdateFault::RedbCorrupt => {
                    Error::StoreCorrupt(unknown())
                }
            };
            let (mut writer, _) = host.connected().await;
            writer.call("w", &call).await;
            subscriber.close(1011, cause).await;
            writer.error(Some("w"), expected).await;
            writer.close(1011, cause).await;
            watch.told_before_answer(&[1, 2], 2);
            let stopped = stopped_by(host);
            assert_eq!(
                stopped.class() == ErrorClass::Corrupt,
                !matches!(fault, ViewUpdateFault::Io),
                "{stopped:?}"
            );

            // The commit was durable: the next host has its receipt.
            let host = f.start();
            let mut peer = peer(&host).await;
            let StatusOutcome::Receipt(found) = lookup(&mut peer, id, digest).await else {
                panic!("the recorded receipt")
            };
            assert_eq!(committed(peer.call(&call).await.unwrap()), found.ops[0].op);
            assert_eq!(text(&mut peer, &prepared).await, "new base");
        }
    });
}

const CHILD: &str = "DEVE_PANIC_HOST";
const CUT: &str = "DEVE_PANIC_CUT";

/// Prints a line once the host is ready.
struct SaysReady;
impl Hooks for SaysReady {
    fn reached(&self, point: Point) {
        if point == Point::Ready {
            println!("@ready");
        }
    }
}

#[test]
#[ignore = "the host process of ipc_engine_panic"]
fn panicking_host_child() {
    let Some(dir) = env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    println!(); // end libtest's own line
    host::log::install_panic_hook();
    let cut = match env::var(CUT).unwrap().as_str() {
        "before" => Cut::BeforeCommit,
        "published" => Cut::Published,
        other => panic!("{other}"),
    };
    let repo = deve_ledger::repo_id(&common::descriptor().root_key, &common::descriptor().nonce);
    let mut config = Config::new(dir.join("store"), repo, dir.join("device"));
    config.runtime_dir = Some(dir.join("run"));
    let mut env = Env::product().unwrap();
    env.hooks = Arc::new(SaysReady);
    let die = dir.join("die");
    env.engine_scope = Some(Box::new(move |run| {
        let armed = move || {
            if die.exists() {
                panic!("the engine thread");
            }
        };
        observe(cut, armed, run)
    }));
    host::run(config, env).unwrap();
}

/// The fixture's host in its own process, whose engine thread panics at `cut`.
fn panicking_host(f: &Fixture, cut: &str) -> Running {
    let mut command = Process::new(env::current_exe().unwrap());
    command
        .args([
            "--ignored",
            "--exact",
            "panicking_host_child",
            "--nocapture",
        ])
        .env(CHILD, f.base.path())
        .env(CUT, cut);
    let mut running = Running::spawn(command);
    let out = running.child().stdout.take().unwrap();
    let (ready, said) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.ends_with("@ready") {
                let _ = ready.send(());
            }
        }
    });
    said.recv_timeout(WAIT).expect("the host is ready");
    running
}

/// Whether opening the store now repairs it, as after a store not closed.
/// What `run` gives, and whether an open inside it had to repair the store.
fn repairing<T>(run: impl FnOnce() -> T) -> (bool, T) {
    let repaired = Rc::new(Cell::new(false));
    let seen = Rc::clone(&repaired);
    let value = with_repair_observer(move |_| seen.set(true), run);
    (repaired.get(), value)
}

fn open_repairs(f: &Fixture) -> bool {
    repairing(|| {
        Store::open(&f.store, f.repo, Default::default(), &|| Some(2))
            .unwrap()
            .close()
            .unwrap();
    })
    .0
}

#[test]
fn ipc_engine_panic() {
    run(async {
        for cut in ["before", "published"] {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            // A clean stop leaves nothing to repair.
            assert!(!open_repairs(&f));
            let running = panicking_host(&f, cut);
            let mut subscriber = raw_to(&f).await;
            raw_open(&mut subscriber, "s", prepared.scope(), WINDOW).await;
            until_push(&mut subscriber, "snapshot.end").await;
            let mut writer = raw_to(&f).await;
            // A commit of this process before the one it dies at: redb then
            // has to repair what was not closed.
            let mut other = client_to(&f).await;
            let first = committed(other.call(&prepared.write(&f, "one ")).await.unwrap());
            until_push(&mut subscriber, "commit.end").await;

            let call = splice_call(&f, 201, prepared.doc, first, &[(0, 0, "new ")]);
            let (id, digest) = request(&call);
            fs::write(f.base.path().join("die"), []).unwrap();
            writer.call("b", &call).await;
            // Every connection ends, with nothing sent first.
            assert_eq!(writer.rest().await, b"");
            assert_eq!(subscriber.rest().await, b"");
            let output = running.output(Instant::now() + WAIT);
            assert_eq!(output.status.signal(), Some(libc::SIGABRT));
            assert!(f.process_log().contains("panic "), "{}", f.process_log());
            assert!(f.process_log().contains("instance="));
            assert!(open_repairs(&f), "{cut}: the store was closed as if clean");

            let host = f.start();
            let mut peer = peer(&host).await;
            let found = lookup(&mut peer, id, digest).await;
            assert_eq!(
                matches!(found, StatusOutcome::Receipt(_)),
                cut == "published",
                "{cut}: {found:?}"
            );
            let op = committed(peer.call(&call).await.unwrap());
            assert_eq!(committed(peer.call(&call).await.unwrap()), op);
            assert_eq!(text(&mut peer, &prepared).await, "new one base");
        }
    });
}
