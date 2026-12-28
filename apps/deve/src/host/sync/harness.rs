//! Two real writers and a byte gate at each socket. No account state.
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
#[path = "../../../../../crates/deve-ledger/tests/common/mod.rs"]
mod common;
#[path = "../../../../../crates/deve-ledger/tests/support/mod.rs"]
mod support;
use super::session::{Binding, Progress, Session};
use deve_core::sync::MemoryShare;
use deve_model::wire::sync::EndPoint;
use deve_protocol::{server::Admission, sync::Socket};
use tokio::sync::mpsc;
type Reports = mpsc::UnboundedReceiver<(bool, Progress)>;
impl Host {
    fn session(&self, local: EndPoint, n: u8) -> (Session, Reports) {
        let (tx, rx) = mpsc::unbounded_channel();
        let files = self.files.clone();
        (
            Session {
                binding: Binding::fixture(n),
                local,
                queue: self.worker.queue.clone(),
                tip: self.worker.tip.clone(),
                reader: self.reader.clone(),
                follower: self.places.enter().unwrap(),
                pool: MemoryShare::new(4096).follower(1 << 24, files),
                permit: Admission::new(Default::default())
                    .unwrap()
                    .reserve()
                    .unwrap(),
                caps: deve_ledger::store::Pending::PEER_LIMITS,
                slots: 1,
                report: Box::new(move |out, p| {
                    let _ = tx.send((out, p.clone()));
                }),
            },
            rx,
        )
    }
}
fn start(
    session: Session,
    link: Link,
    server: bool,
) -> tokio::task::JoinHandle<Result<(), deve_model::wire::sync::Abort>> {
    tokio::task::spawn_local(async move {
        let socket = Socket::upgrade(link, server, "ws://localhost/sync")
            .await
            .unwrap();
        session.run(socket).await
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
            let [tx, rx] = Link::pair();
            let first = start(x, tx, false);
            let second = start(y, rx, true);
            for reports in [&mut left, &mut right] {
                let (_, initial) = reports.recv().await.unwrap();
                assert!(initial.scan.is_none() && initial.covered.is_none());
                for _ in 0..2 {
                    let (_, p) = reports.recv().await.unwrap();
                    assert!(p.covered.is_some());
                    assert_eq!(p.scan, p.covered);
                }
            }
            first.abort();
            assert!(first.await.is_err());
            assert!(second.await.unwrap().is_err());
            assert_eq!((pool.usage().0, pool.usage().1), (0, 0));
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
        let mut tip = host.worker.tip.clone();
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

fn run(f: impl Future<Output = ()>) {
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
    files: super::scratch::Files,
    places: super::places::Places,
    reader: Reader,
    dir: tempfile::TempDir,
}
impl Host {
    fn new(names: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store");
        std::fs::create_dir(&path).unwrap();
        let repo = support::repo("R1");
        let cfg = Config::new(path.clone(), repo, dir.path().join("device"));
        let key = DeviceKey::open_or_create(&cfg.device_dir).unwrap();
        let host = key.public_key();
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
        let files =
            super::scratch::Files::prepare(&store, &dir.path().join("runs"), 0, |_| {}).unwrap();
        let engine =
            Engine::new(store, &path, 1 << 20, Box::new(key), Box::new(|| Some(42))).unwrap();
        let session = engine.open_session(host).unwrap();
        let worker = Worker::start(
            engine,
            session,
            host,
            &cfg,
            path.as_os_str().as_encoded_bytes(),
            Services {
                clock: Arc::new(|| Some(42)),
                hooks: Arc::new(()),
                log: None,
                scope: None,
            },
        )
        .unwrap();
        Self {
            worker,
            files,
            places: super::places::Places::new(6),
            reader,
            dir,
        }
    }
    fn close(self) {
        drop(self.reader);
        self.worker.shutdown().unwrap();
    }
}

#[derive(Clone, Default)]
struct Gate(Rc<RefCell<(usize, bool, Option<Waker>)>>);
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
        Pin::new(&mut self.0).poll_read(cx, b)
    }
}
impl AsyncWrite for Link {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let mut gate = this.1.0.borrow_mut();
        if gate.0 == 0 {
            if gate.1 {
                return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
            }
            gate.2 = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let n = std::task::ready!(Pin::new(&mut this.0).poll_write(cx, &b[..gate.0.min(b.len())]))?;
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
        assert_ne!(*a.worker.tip.borrow(), *b.worker.tip.borrow());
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
