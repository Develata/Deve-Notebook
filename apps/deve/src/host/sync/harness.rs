//! Two real writers and a byte gate at each socket. No account state.
pub(in crate::host) use super::scratch::support;
use crate::{
    device::{DeviceKey, KeyStore},
    host::{
        Config,
        engine::{Services, Worker},
    },
};
use deve_core::Engine;
use deve_ledger::{
    Descriptor,
    store::{Reader, Store},
};
use std::{
    cell::RefCell,
    io,
    pin::Pin,
    rc::Rc,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::UnixStream,
    task::LocalSet,
};
pub(in crate::host) fn frame(x: &support::Signed) -> Vec<u8> {
    deve_ledger::encode_frame(&x.body, &x.signature)
}
pub(in crate::host) fn insertion(w: &support::World, n: u64, text: String) -> support::Signed {
    let mut x = w.get("t0").clone();
    x.op.intent = deve_model::IntentId::from_u64(n);
    x.op.payload = deve_model::Payload::Insert { pos: 0, text };
    x.body = deve_ledger::encode(&x.op);
    x.id = deve_ledger::op_id(&x.body);
    x.signature = deve_ledger::sign_op(&support::seed("D1"), &x.body);
    x
}
mod faults;
mod live;
pub(in crate::host) mod membership;
mod turns;
#[test]
fn uncertain_peer_commit_stops_every_lane() {
    run(async {
        let a = Host::new(&["g1"]);
        let mut b = Host::at(
            &[],
            None,
            None,
            Some(Box::new(|run| deve_ledger::store::with_commit_failure(run))),
        );
        let (x, mut left) = a.session(EndPoint::Dialler, 1);
        let (y, _) = b.session(EndPoint::Acceptor, 1);
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        (&mut b.worker.stopped).await.unwrap();
        assert!(first.await.unwrap().is_err());
        assert!(second.await.unwrap().is_err());
        assert_eq!(*b.worker.queue.tip.borrow(), 0);
        for _ in 0..16 {
            let Ok((out, p)) = left.try_recv() else { break };
            assert!(!out || p.covered.is_none());
        }
        a.close();
        assert!(b.worker.shutdown().is_err());
    })
}
#[test]
fn startup_never_sweeps_a_live_owner() {
    use crate::host::{Env, Stop};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let root = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let host = Host::new(&["g1"]);
    let repo = host.reader.repo();
    let path = host.dir.path().join("store");
    let token = deve_local::state::name(&path.canonicalize().unwrap());
    let mut cfg = Config::new(path, repo, host.dir.path().join("device"));
    cfg.runtime_dir = Some(root.path().to_owned());
    let directory = root.path().join(format!("{token}.sync"));
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = std::os::unix::net::UnixListener::bind(root.path().join("ipc")).unwrap();
    socket.set_nonblocking(true).unwrap();
    let run = || {
        let mut env = Env::product().unwrap();
        env.listener = Some(socket.try_clone().unwrap());
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(()).unwrap();
        env.stop = Stop::Channel(rx);
        crate::host::run(cfg.clone(), env)
    };
    let file = directory.join(format!(".deve-compare-{:032x}", 88));
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&file)
        .unwrap();
    assert!(
        matches!(run(),Err(crate::host::RunError::Start{failure,..}) if failure.code==deve_model::code::Code::StoreLocked)
    );
    assert!(file.exists());
    let Host {
        worker,
        reader,
        dir,
        ..
    } = host;
    drop(reader);
    worker.shutdown().unwrap();
    run().unwrap();
    assert!(!file.exists());
    drop(dir);
}

#[test]
fn waiting_root_reoffer_and_local_delivery() {
    use deve_ledger::store::{PeerFrame, Pending};
    run(async {
        let w = support::World::build();
        let host = Host::new(&[]);
        let revocation = frame(w.get("rv1"));
        for _ in 0..2 {
            let data = revocation.clone();
            let mask = host
                .worker
                .queue
                .visit(&Default::default(), true, move |engine| {
                    let mut page = super::intake::Intake::new(1, vec![0]);
                    page.slice(
                        engine,
                        &[PeerFrame {
                            wire: &data,
                            received: None,
                        }],
                        Pending::default(),
                        Default::default(),
                    )?
                    .unwrap();
                    Ok(page.withheld)
                })
                .await
                .unwrap();
            assert_eq!(mask.0, [1]);
            assert_eq!(
                host.reader.at_cut(|v| v.record_state(w.id("rv1"))).unwrap(),
                None
            );
        }
        host.worker
            .queue
            .visit(&Default::default(), false, move |engine| {
                engine.deliver_product_slice(&[&revocation], Default::default(), &|| None)?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            host.reader.at_cut(|v| v.record_state(w.id("rv1"))).unwrap(),
            Some(deve_ledger::State::Parked)
        );
        assert_eq!(*host.worker.queue.tip.borrow(), 0);
        host.append(frame(w.get("g1"))).await;
        assert_eq!(
            host.reader.at_cut(|v| v.record_state(w.id("rv1"))).unwrap(),
            Some(deve_ledger::State::Admitted)
        );
        host.close();
    })
}
#[test]
fn silent_follower_expires() {
    run(async {
        let a = Host::new(&["g1"]);
        let b = Host::new(&["g1"]);
        let (x, mut left) = a.session(EndPoint::Dialler, 1);
        let (y, mut right) = b.session(EndPoint::Acceptor, 1);
        let [tx, rx] = Link::pair();
        let gate = rx.1.clone();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        observation(&mut left, true, 1).await;
        observation(&mut right, true, 1).await;
        tokio::time::pause();
        gate.set(0, false);
        // Drain already buffered final credits before a full silence interval.
        for _ in 0..37 {
            tokio::time::advance(Duration::from_secs(1)).await;
            tokio::task::yield_now().await;
        }
        assert!(first.is_finished());
        assert_eq!(
            first.await.unwrap(),
            Err(deve_model::wire::sync::Abort::Timeout)
        );
        second.abort();
        let _ = second.await;
        a.close();
        b.close();
    })
}
#[test]
fn paused_hello_deadline() {
    run(async {
        let a = Host::new(&[]);
        let (x, _) = a.session(EndPoint::Dialler, 1);
        let [tx, rx] = Link::pair();
        let task = start(x, tx, false);
        let mut peer = Socket::upgrade(rx, true, "ws://localhost/sync")
            .await
            .unwrap();
        let _hello = std::future::poll_fn(|cx| peer.poll_read(cx)).await.unwrap();
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(11)).await;
        assert_eq!(
            task.await.unwrap(),
            Err(deve_model::wire::sync::Abort::Timeout)
        );
        a.close();
    });
}
#[test]
fn locked_sweep_and_exhaustion() {
    use std::{
        fs,
        io::{BufRead, Write},
        process::{Command, Stdio},
    };
    const CHILD: &str = "DEVE_TURNS_CHILD";
    let tmp = tempfile::tempdir().unwrap();
    let root = std::env::var_os(CHILD)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    let path = root.join("store");
    let repo = support::repo("R1");
    let cfg = Config::new(path.clone(), repo, root.join("keys"));
    let scratch = root.join("case.sync");
    let stale = scratch.join(format!(".deve-compare-{:032x}", 55));
    if std::env::var_os(CHILD).is_some() {
        fs::create_dir(&path).unwrap();
        let mut store = Store::create(
            &path,
            &Descriptor {
                root_key: support::key("R"),
                nonce: [0; 16],
            },
            repo,
            Default::default(),
            &|| Some(42),
        )
        .unwrap();
        store
            .deliver(&frame(support::World::build().get("g1")), &|| Some(42))
            .unwrap();
        let mut resources = Resources::prepare(
            &store,
            cfg.initial.as_ref().unwrap(),
            &root,
            "case",
            true,
            |r| assert_eq!(r.unwrap(), 0),
        )
        .unwrap();
        assert!(resources.exhausted());
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&stale)
            .unwrap();
        println!("held");
        io::stdout().flush().unwrap();
        std::io::Read::read_exact(&mut io::stdin(), &mut [0]).unwrap();
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "host::sync::harness::locked_sweep_and_exhaustion",
            "--nocapture",
        ])
        .env(CHILD, &root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let ready = io::BufReader::new(child.stdout.take().unwrap())
        .lines()
        .take(12)
        .any(|l| l.unwrap().ends_with("held"));
    let open = || Store::open(&path, repo, Default::default(), &|| Some(42));
    let restart = || {
        let store = open()?;
        let _host = Resources::prepare(
            &store,
            cfg.initial.as_ref().unwrap(),
            &root,
            "case",
            false,
            |r| assert_eq!(r.unwrap(), 0),
        )
        .unwrap();
        Ok::<_, deve_ledger::store::StoreError>(store)
    };
    let locked = matches!(restart(), Err(deve_ledger::store::StoreError::StoreLocked));
    let kept = stale.exists();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready && locked && kept);
    let store = restart().unwrap();
    assert!(!stale.exists());
    assert!(
        store
            .state(&support::World::build().id("g1"))
            .unwrap()
            .is_some()
    );
    store.close().unwrap();
}

impl Host {
    async fn append(&self, frame: Vec<u8>) {
        let before = *self.worker.queue.tip.borrow();
        self.worker
            .queue
            .visit(&Default::default(), false, move |engine| {
                engine.deliver_product_slice(&[&frame], Default::default(), &|| Some(1))?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(*self.worker.queue.tip.borrow(), before + 1);
    }
}
async fn observation(reports: &mut Reports, source: bool, number: u64) -> Progress {
    for _ in 0..32 {
        let (out, p) = reports.recv().await.unwrap();
        if out == source && p.scan.as_ref().is_some_and(|v| v.number >= number) {
            return p;
        }
    }
    panic!("missing observation")
}
#[test]
fn gap_follows_and_recompares() {
    run(async {
        let w = support::World::build();
        let a = Host::new(&["g1", "c0"]);
        let b = Host::limited(&["g1", "c0"], Some(3));
        let big = insertion(&w, 2221, "abcdef".into());
        a.append(frame(&big)).await;
        let (mut x, mut left) = a.session(EndPoint::Dialler, 1);
        let (mut y, mut right) = b.session(EndPoint::Acceptor, 1);
        y.caps = Default::default();
        // Each would rest at once, but for the gap.
        (x.quiet, y.quiet) = Default::default();
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        let p = observation(&mut left, true, 3).await;
        assert!(p.gap && p.covered.is_none());
        a.append(frame(w.get("m1"))).await;
        let p = observation(&mut right, false, 4).await;
        assert!(p.gap && p.covered.is_none());
        assert_eq!(b.reader.at_cut(|v| v.record_state(big.id)).unwrap(), None);
        assert!(first.await.unwrap().is_ok() | second.await.unwrap().is_ok());
        let (x, mut left) = a.session(EndPoint::Dialler, 2);
        let (y, _) = b.session(EndPoint::Acceptor, 2);
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        let p = observation(&mut left, true, 4).await;
        assert!(!p.gap && p.covered == p.scan);
        assert!(matches!(
            b.reader.at_cut(|v| v.record_state(big.id)).unwrap(),
            Some(deve_ledger::State::Held(_))
        ));
        first.abort();
        let _ = first.await;
        let _ = second.await;
        a.close();
        b.close();
    });
}

#[test]
fn final_wake_in_both_directions() {
    run(async {
        let w = support::World::build();
        let a = Host::new(&["g1", "c0"]);
        let b = Host::new(&["g1", "c0"]);
        let (x, mut left) = a.session(EndPoint::Dialler, 1);
        let (y, mut right) = b.session(EndPoint::Acceptor, 1);
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        observation(&mut left, true, 2).await;
        observation(&mut right, true, 2).await;
        a.append(frame(w.get("t0"))).await;
        observation(&mut right, false, 3).await;
        b.append(frame(w.get("m1"))).await;
        observation(&mut left, false, 4).await;
        for (host, name) in [(&a, "m1"), (&b, "t0")] {
            assert_eq!(
                host.reader.at_cut(|v| v.record_state(w.id(name))).unwrap(),
                Some(deve_ledger::State::Admitted)
            );
        }
        first.abort();
        let _ = first.await;
        let _ = second.await;
        a.close();
        b.close();
    })
}
use super::peer::{Peer, Stream, Watched, upgrade_failed};
use super::resources::{Resources, early::Contact};
use super::session::{Binding, Progress, Session};
use deve_model::wire::sync::{Abort, EndPoint, Push};
use deve_protocol::sync::Socket;
use tokio::sync::mpsc;
type Reports = mpsc::UnboundedReceiver<(bool, Progress)>;
type Seen = Box<dyn Fn(&Push) -> bool>;
/// One end before it has a socket.
struct End {
    session: Session,
    local: EndPoint,
    binding: u8,
    retry: Rc<super::session::Retry>,
    report: mpsc::UnboundedSender<(bool, Progress)>,
    handoff: Seen,
    ignore: Seen,
}
impl std::ops::Deref for End {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.session
    }
}
impl std::ops::DerefMut for End {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}
impl End {
    async fn meet(self, io: impl Stream + 'static) -> Result<(Session, Box<Peer>), Abort> {
        let (io, last_read) = Watched::new(io);
        let server = self.local == EndPoint::Acceptor;
        let socket = Socket::upgrade(io, server, "ws://localhost/sync")
            .await
            .map_err(upgrade_failed)?;
        let report = self.report;
        let mut peer = Peer::new(
            (support::key("D2"), self.session.queue.repo),
            self.local,
            Binding::fixture(self.binding),
            (socket, last_read),
            self.retry,
            move |out, p| {
                let _ = report.send((out, p.clone()));
            },
        );
        peer.wire.handoff = self.handoff;
        peer.wire.ignore = self.ignore;
        Ok((self.session, peer))
    }
    async fn run(self, io: impl Stream + 'static) -> Result<(), Abort> {
        let (session, peer) = self.meet(io).await?;
        let rested = session.run(peer).await?;
        assert!(rested.is_none(), "nobody has asked for the place");
        Ok(())
    }
}
impl Host {
    async fn connect(
        &self,
        io: Link,
        contact: Contact<'_>,
        report: impl Fn(bool, &Progress) + 'static,
    ) -> Result<(), Abort> {
        let sync = self.worker.sync.as_ref().unwrap();
        let queue = self.worker.queue.clone();
        sync.connect(&queue, io, contact, self.retry.clone(), report)
            .await
            .map(|rested| assert!(rested.is_none(), "nobody has asked for the place"))
    }
    fn session(&self, local: EndPoint, n: u8) -> (End, Reports) {
        let follower = self.worker.sync.as_ref().unwrap().places.enter().unwrap();
        self.with_follower(local, n, follower)
    }
    fn with_follower(
        &self,
        local: EndPoint,
        n: u8,
        follower: Arc<super::places::Follower>,
    ) -> (End, Reports) {
        let (report, rx) = mpsc::unbounded_channel();
        let sync = self.worker.sync.as_ref().unwrap();
        let mut session = sync.session(&self.worker.queue, follower).unwrap();
        session.slots = 1;
        // Only the tests of rest are to see it.
        session.quiet = Duration::from_secs(3600);
        let end = End {
            session,
            local,
            binding: n,
            retry: self.retry.clone(),
            report,
            handoff: Box::new(|_| true),
            ignore: Box::new(|_| false),
        };
        (end, rx)
    }
}
fn start(
    session: End,
    link: Link,
    server: bool,
) -> tokio::task::JoinHandle<Result<(), deve_model::wire::sync::Abort>> {
    tokio::task::spawn_local(async move {
        assert_eq!(server, session.local == EndPoint::Acceptor);
        session.run(link).await
    })
}
#[test]
fn two_cuts_and_reconnect() {
    run(async {
        let a = Host::new(&["g1", "c0", "t0"]);
        let b = Host::new(&["g1", "tX"]);
        for n in 1..=2 {
            let (x, mut left) = a.session(EndPoint::Dialler, n);
            let (y, mut right) = b.session(EndPoint::Acceptor, n);
            let pool = x.pool.clone();
            let baseline = pool.usage().0;
            assert!(baseline > 0, "first follower reserves the writer");
            let (another, _) = a.session(EndPoint::Dialler, 3);
            assert_eq!(pool.usage().0, baseline, "one serial writer");
            drop(another);
            assert_eq!(pool.usage().0, baseline);
            let [tx, rx] = Link::pair();
            let first = start(x, tx, false);
            let second = start(y, rx, true);
            for reports in [&mut left, &mut right] {
                let (_, initial) = reports.recv().await.unwrap();
                assert!(initial.scan.is_none() && initial.covered.is_none());
                let mut seen = [false; 2];
                for _ in 0..16 {
                    let (source, p) = reports.recv().await.unwrap();
                    assert!(p.covered.is_some());
                    assert_eq!(p.scan, p.covered);
                    seen[usize::from(source)] = true;
                    if seen == [true, true] {
                        break;
                    }
                }
                assert_eq!(seen, [true, true]);
            }
            if n == 2 {
                let id = support::World::build().id("tX");
                assert_eq!(
                    a.reader.at_cut(|v| v.record_state(id)).unwrap(),
                    Some(deve_ledger::State::Admitted)
                );
            }
            first.abort();
            assert!(first.await.is_err());
            assert!(second.await.unwrap().is_err());
            // Work that another thread had begun keeps its share until it returns.
            let back = async {
                while (pool.usage().0, pool.usage().1) != (0, 0) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            };
            let back = tokio::time::timeout(Duration::from_secs(10), back).await;
            back.expect("the share of a closed session comes back");
            assert!(deve_core::sync::Frozen::capture(&a.reader, &pool).is_err());
        }
        let w = support::World::build();
        for name in ["g1", "c0", "t0", "tX"] {
            for h in [&a, &b] {
                assert_eq!(
                    h.reader.at_cut(|v| v.record_state(w.id(name))).unwrap(),
                    Some(deve_ledger::State::Admitted)
                );
            }
        }
        a.close();
        b.close();
    });
}

#[test]
fn consumed_prefix_publishes_only_admissions() {
    use crate::host::engine::turns::Attempt;
    use deve_ledger::store::{DeliverySliceLimits, PeerFrame, Pending};
    run(async {
        let host = Host::new(&[]);
        let peer = Arc::new(Attempt::default());
        let mut tip = host.worker.queue.tip.clone();
        let world = support::World::build();
        let wires = ["c0", "g1", "g1"].map(|name| {
            let x = world.get(name);
            deve_ledger::encode_frame(&x.body, &x.signature)
        });
        let mut page = super::intake::Intake::new(9, vec![1, 4, 8]);
        for (i, advanced) in [false, true, false].into_iter().enumerate() {
            let data = wires.clone();
            page = host
                .worker
                .queue
                .visit(&peer, true, move |engine| {
                    let input = data.each_ref().map(|wire| PeerFrame {
                        wire,
                        received: None,
                    });
                    page.slice(
                        engine,
                        &input[page.consumed..],
                        Pending::default(),
                        DeliverySliceLimits {
                            frames: 1,
                            ..Default::default()
                        },
                    )?
                    .unwrap();
                    Ok(page)
                })
                .await
                .unwrap();
            assert_eq!(page.consumed, i + 1);
            assert_eq!(tip.has_changed().unwrap(), advanced);
            tip.borrow_and_update();
        }
        assert!(page.complete());
        assert_eq!(page.withheld.0, [2, 0]);
        assert_eq!(*tip.borrow(), 1);
        host.close();
    });
}

pub(in crate::host) fn run(f: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    LocalSet::new().block_on(&runtime, async {
        tokio::time::timeout(Duration::from_secs(90), f)
            .await
            .unwrap()
    });
}

struct Host {
    worker: Worker,

    retry: Rc<super::session::Retry>,
    reader: Reader,
    dir: tempfile::TempDir,
}
impl Host {
    fn new(names: &[&str]) -> Self {
        Self::limited(names, None)
    }
    fn limited(names: &[&str], limit: Option<u64>) -> Self {
        Self::at(names, limit, None, None)
    }
    fn at(
        names: &[&str],
        limit: Option<u64>,
        root: Option<std::path::PathBuf>,
        scope: Option<crate::host::EngineScope>,
    ) -> Self {
        Self::with_delivery(names, limit, root, scope, Default::default())
    }
    fn with_delivery(
        names: &[&str],
        limit: Option<u64>,
        root: Option<std::path::PathBuf>,
        scope: Option<crate::host::EngineScope>,
        delivery: deve_ledger::store::DeliveryBudget,
    ) -> Self {
        Self::timed(names, limit, root, scope, delivery, Arc::new(|| Some(42)))
    }
    fn timed(
        names: &[&str],
        limit: Option<u64>,
        root: Option<std::path::PathBuf>,
        scope: Option<crate::host::EngineScope>,
        delivery: deve_ledger::store::DeliveryBudget,
        clock: crate::host::engine::HostClock,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = root.as_deref().unwrap_or(dir.path());
        let path = root.join("store");
        let exists = path.exists();
        std::fs::create_dir_all(&path).unwrap();
        let repo = support::repo("R1");
        let cfg = Config::new(path.clone(), repo, root.join("device"));
        let key = DeviceKey::open_or_create(&cfg.device_dir).unwrap();
        let host = key.public_key();
        let mut store = if exists {
            Store::open(&path, repo, Default::default(), &|| Some(42)).unwrap()
        } else {
            Store::create(
                &path,
                &Descriptor {
                    root_key: support::key("R"),
                    nonce: [0; 16],
                },
                repo,
                deve_ledger::store::Options {
                    delivery,
                    limits: limit
                        .map(deve_ledger::store::Limits::uniform)
                        .unwrap_or_default(),
                    ..Default::default()
                },
                &|| Some(42),
            )
            .unwrap()
        };
        let world = support::World::build();
        for name in names {
            let op = world.get(name);
            store
                .deliver(&deve_ledger::encode_frame(&op.body, &op.signature), &|| {
                    Some(42)
                })
                .unwrap();
        }
        let reader = store.reader();
        let resources = Resources::prepare(
            &store,
            cfg.initial.as_ref().unwrap(),
            root,
            "test",
            true,
            |r| assert_eq!(r.unwrap(), 0),
        );
        let engine =
            Engine::new(store, &path, 1 << 20, Box::new(key), Box::new(|| Some(42))).unwrap();
        let session = engine.open_session(host).unwrap();
        let worker = Worker::start_sync(
            engine,
            session,
            host,
            &cfg,
            path.as_os_str().as_encoded_bytes(),
            Services {
                clock,
                hooks: Arc::new(()),
                log: None,
                scope,
            },
            resources,
        )
        .unwrap();
        Self {
            worker,
            retry: Default::default(),
            reader,
            dir,
        }
    }
    fn close(self) {
        drop(self.reader);
        self.worker.shutdown().unwrap();
    }
}

type GateState = (usize, bool, Option<Waker>);
#[derive(Clone, Default)]
struct Gate(
    Rc<RefCell<GateState>>,
    Rc<std::cell::Cell<usize>>,
    Option<Arc<super::resources::Authority>>,
);
impl Gate {
    fn set(&self, bytes: usize, cut: bool) {
        let wake = self.0.replace((bytes, cut, None)).2;
        if let Some(w) = wake {
            w.wake()
        }
    }
}
struct Link(UnixStream, Gate);
impl Link {
    fn pair() -> [Self; 2] {
        let (a, b) = UnixStream::pair().unwrap();
        [a, b].map(|s| {
            let g = Gate::default();
            g.set(usize::MAX, false);
            Self(s, g)
        })
    }
}
impl AsyncRead for Link {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        b: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(auth) = &self.1.2 {
            auth.check_callback();
        }
        Pin::new(&mut self.0).poll_read(cx, b)
    }
}
impl AsyncWrite for Link {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if let Some(auth) = &this.1.2 {
            auth.check_callback();
        }
        let mut gate = this.1.0.borrow_mut();
        if gate.0 == 0 {
            if gate.1 {
                return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
            }
            gate.2 = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let n = std::task::ready!(Pin::new(&mut this.0).poll_write(cx, &b[..gate.0.min(b.len())]))?;
        // Count empty WebSocket ping frames even if data also flowed.
        if n > 0 && b.first() == Some(&0x89) {
            this.1.1.set(this.1.1.get() + 1);
        }
        gate.0 -= n;
        Poll::Ready(Ok(n))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[test]
fn separate_hosts_and_byte_cut() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    run(async {
        let a = Host::new(&["g1"]);
        let b = Host::new(&[]);
        assert_ne!(a.dir.path(), b.dir.path());
        assert_ne!(*a.worker.queue.tip.borrow(), *b.worker.queue.tip.borrow());
        let [mut x, mut y] = Link::pair();
        x.1.set(2, true);
        assert!(x.write_all(b"abc").await.is_err());
        drop(x);
        let mut bytes = Vec::new();
        y.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, b"ab");
        a.close();
        b.close();
    });
}
