//! Real local transports and stores. Only child entries set a private umask.
#![cfg(unix)]

use deve_app::{
    device::{DeviceKey, Domain, KeyStore},
    host::{self, Config, Env, Hooks, Point, RunError, Stop},
};
use deve_ledger::{
    Descriptor,
    store::{LockFault, Options, Store, StoreError, with_repair_observer},
};
use deve_local::endpoint::{self, SocketName};
use deve_model::{
    BranchId,
    code::Code,
    json::{self, Encode, Outgoing},
    session::proof_message,
    wire::*,
};
use deve_protocol::{
    client::{Client, Event, Response},
    limits::HostLimits,
};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    runtime::{Builder, Handle, Runtime},
    sync::oneshot,
};
const WAIT: Duration = Duration::from_secs(10);

// Like the slice A socket tests, re-enter under the correct inherited mask.
// The client, host, and all inspection barriers live in the same process.
fn child(test: &str) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-ec",
        r#"umask 077; exec "$1" --exact "$2" --nocapture"#,
        "sh",
    ])
    .arg(std::env::current_exe().unwrap())
    .arg(test)
    .env("DEVE_HOST_TEST", test);
    cmd
}
fn private() -> bool {
    let current = thread::current();
    let name = current.name().unwrap();
    if std::env::var("DEVE_HOST_TEST").as_deref() == Ok(name) {
        return true;
    }
    let result = child(name).output().unwrap();
    assert!(
        result.status.success(),
        "{:?}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    false
}

fn config(base: &Path) -> Config {
    let repo = deve_ledger::repo_id(&deve_ledger::public_key(&[9; 32]), &[2; 16]);
    let mut cfg = Config::new(base.join("store"), repo, base.join("device"));
    cfg.runtime_dir = Some(base.join("run"));
    cfg.drain = Duration::from_secs(3);
    cfg
}
fn fixture() -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let cfg = config(dir.path());
    for path in [
        dir.path(),
        cfg.runtime_dir.as_ref().unwrap(),
        &cfg.initial.as_ref().unwrap().store,
    ] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    DeviceKey::open_or_create(&cfg.device_dir).unwrap();
    let descriptor = Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    };
    // Force a real commit at state 3. A read-only redb open can reuse its
    // allocator after an abort without ever invoking the repair observer.
    let mut initial = Options::default();
    initial.limits.chars -= 1;
    Store::create(
        &cfg.initial.as_ref().unwrap().store,
        &descriptor,
        cfg.initial.as_ref().unwrap().repo,
        initial,
        &|| Some(1),
    )
    .unwrap()
    .close()
    .unwrap();
    (dir, cfg)
}
fn path(cfg: &Config) -> PathBuf {
    endpoint::socket_path(
        cfg.runtime_dir.as_ref().unwrap(),
        &SocketName::new(&cfg.device_dir).unwrap(),
    )
    .unwrap()
}
fn instance_log(cfg: &Config) -> PathBuf {
    let store = &cfg.initial.as_ref().unwrap().store;
    let name = deve_local::state::name(&store.canonicalize().unwrap());
    let run = cfg.runtime_dir.as_ref().unwrap();
    run.join(name).with_extension("log")
}
fn open(cfg: &Config) -> Result<Store, StoreError> {
    Store::open(
        &cfg.initial.as_ref().unwrap().store,
        cfg.initial.as_ref().unwrap().repo,
        Options::default(),
        &|| Some(2),
    )
}
fn reopen(cfg: &Config, repair: bool) {
    let repaired = Arc::new(AtomicBool::new(false));
    let flag = repaired.clone();
    with_repair_observer(move |_| flag.store(true, Ordering::SeqCst), || open(cfg))
        .unwrap()
        .close()
        .unwrap();
    assert_eq!(repaired.load(Ordering::SeqCst), repair);
}

struct Hit {
    thread: thread::ThreadId,
    point: Point,
    _release: Option<mpsc::Sender<()>>,
    task: Option<tokio::task::Id>,
    time: tokio::time::Instant,
}
struct Trace {
    observe: Arc<dyn Hooks>,
    tx: mpsc::Sender<Hit>,
    gates: Vec<Point>,
}
impl Hooks for Trace {
    fn reached(&self, point: Point) {
        self.observe.reached(point);
        let gate = self.gates.contains(&point).then(mpsc::channel);
        let (tx, rx) = gate.unzip();
        let _ = self.tx.send(Hit {
            thread: thread::current().id(),
            point,
            _release: tx,
            task: tokio::task::try_id(),
            time: tokio::time::Instant::now(),
        });
        if let Some(wait) = rx {
            let _ = wait.recv_timeout(WAIT);
        }
    }
}

struct Running {
    stop: Option<oneshot::Sender<()>>,
    handle: Handle,
    events: mpsc::Receiver<Hit>,
    thread: thread::JoinHandle<Result<(), RunError>>,
}
impl Running {
    fn start(cfg: &Config, mut env: Env, gates: &[Point]) -> Self {
        let (stop, rx) = oneshot::channel();
        let (tx, events) = mpsc::channel();
        env.stop = Stop::Channel(rx);
        env.hooks = Arc::new(Trace {
            observe: env.hooks,
            tx,
            gates: gates.to_vec(),
        });
        let handle = env.runtime.handle().clone();
        let cfg = cfg.clone();
        let thread = thread::spawn(move || host::run(cfg, env));
        Self {
            stop: Some(stop),
            handle,
            events,
            thread,
        }
    }
    fn until(&self, point: Point) -> Hit {
        loop {
            let hit = self
                .events
                .recv_timeout(WAIT)
                .unwrap_or_else(|e| panic!("waiting for {point:?}: {e}"));
            if hit.point == point {
                return hit;
            }
        }
    }
    // Waits until every point was reached as often as listed, in any order,
    // and keeps those hits (a kept gated hit holds its gate). The host reports
    // from two threads: `Queued` follows a job into the queue, so the engine
    // can reach `Status` for it before the connection reports `Queued`. Waiting
    // for one point and then the other would count the wrong events.
    fn until_counts(&self, counts: &[(Point, usize)]) -> Vec<Hit> {
        let mut left = counts.to_vec();
        let mut kept = Vec::new();
        while left.iter().any(|(_, n)| *n > 0) {
            let hit = self
                .events
                .recv_timeout(WAIT)
                .unwrap_or_else(|e| panic!("waiting for {left:?}: {e}"));
            if let Some((_, n)) = left.iter_mut().find(|(p, n)| *p == hit.point && *n > 0) {
                *n -= 1;
                kept.push(hit);
            }
        }
        kept
    }
    fn request(&mut self) {
        self.stop.take().unwrap().send(()).unwrap();
    }
    fn join(self) {
        self.thread.join().unwrap().unwrap();
    }
    fn finish(mut self) {
        self.request();
        self.join();
    }
}
fn runtime() -> Runtime {
    Builder::new_current_thread().enable_all().build().unwrap()
}

fn hello(repo: deve_model::RepoId, instance: Bytes) -> Call<'static> {
    Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "test".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
        repo,
        instance,
        descriptor: None,
    })
}
type Connected = (Client<tokio::net::UnixStream>, UnixStream, HelloResult);
async fn connect(cfg: &Config) -> Connected {
    greet(cfg).await.unwrap()
}
async fn greet(cfg: &Config) -> Result<Connected, StartFailure> {
    let raw = UnixStream::connect(path(cfg)).unwrap();
    raw.set_nonblocking(true).unwrap();
    let stream = tokio::net::UnixStream::from_std(raw.try_clone().unwrap()).unwrap();
    let instance = Bytes(
        cfg.initial
            .as_ref()
            .unwrap()
            .store
            .canonicalize()
            .unwrap()
            .as_os_str()
            .as_bytes()
            .to_vec(),
    );
    let mut client = Client::connect(
        stream,
        &cfg.limits,
        cfg.initial.as_ref().unwrap().repo,
        instance.clone(),
    )
    .await
    .unwrap();
    match client
        .call(&hello(cfg.initial.as_ref().unwrap().repo, instance))
        .await
        .unwrap()
    {
        Response::Result(Reply::Hello(h)) => Ok((client, raw, h)),
        Response::Error(Error::OpenFailed(f)) => Err(f),
        other => panic!("hello: {other:?}"),
    }
}
fn sign(key: &DeviceKey, message: &[u8; 99]) -> Signature {
    Signature(key.sign(Domain::LocalSession, message).unwrap())
}

#[test]
fn hello_status_refusal_and_bind() {
    if !private() {
        return;
    }
    let (dir, cfg) = fixture();
    let run = Running::start(&cfg, Env::product().unwrap(), &[]);
    run.until(Point::Ready);
    let host = DeviceKey::open(&cfg.device_dir).unwrap();
    let other = DeviceKey::open_or_create(&dir.path().join("other")).unwrap();
    runtime().block_on(async {
        let mut previous = None;
        for key in [&host, &other] {
            let (mut client, _, h) = connect(&cfg).await;
            assert_eq!(h.host_key, host.public_key());
            assert_ne!(previous, Some(h.challenge.clone()));
            previous = Some(h.challenge);
            let status = client.call(&Call::RepoStatus(Empty {})).await.unwrap();
            let Response::Result(Reply::RepoStatus(status)) = status else {
                panic!("status")
            };
            assert_eq!(status.state, RepoState::Uninitialized);
            assert_eq!(status.readable_versions, [1]);
            let tree = Call::ViewGet(ViewGet {
                branch: BranchId::MAIN,
                at: At::Tip,
                scope: Scope::Tree,
                page: None,
            });
            let answer = client.call(&tree).await.unwrap();
            assert!(matches!(answer, Response::Result(Reply::ViewGet(_))));
            let refused = Call::StreamClose(StreamClose { subscription: 1 });
            let answer = client.call(&refused).await.unwrap();
            assert!(matches!(answer, Response::Error(Error::InvalidParams(_))));
            // Streams ask for no more than a read: no bind, no genesis.
            let open = Call::StreamOpen(StreamOpen {
                branch: BranchId::MAIN,
                scope: Scope::Tree,
                window_bytes: MESSAGE_BYTES as u32,
            });
            let answer = client.call(&open).await.unwrap();
            assert!(matches!(answer, Response::Result(Reply::StreamOpen(_))));
            let end = tokio::time::timeout(Duration::from_secs(12), client.next_event());
            let event = end.await.expect("the snapshot").unwrap();
            assert!(matches!(event, Event::Installable(_)), "{event:?}");
            let bind = client
                .bind(key.public_key(), |m| Some(sign(key, m)))
                .await
                .unwrap();
            let Response::Result(Reply::SessionBind(b)) = bind else {
                panic!("bind")
            };
            assert_eq!(b.key, key.public_key());
            assert_eq!(b.author, h.author);
        }
        let (mut client, _, _) = connect(&cfg).await;
        let bad = client
            .bind(other.public_key(), |m| {
                Some(Signature(other.sign(Domain::OpSig, m).unwrap()))
            })
            .await
            .unwrap();
        assert!(matches!(bad, Response::Error(Error::BadSessionProof(_))));
    });
    let switches: Vec<_> = run
        .events
        .try_iter()
        .filter_map(|hit| match hit.point {
            Point::SessionSwitched(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(switches, [2]);
    run.finish();
    reopen(&cfg, false);
}

// Client handles handshake and hello. Its one-outstanding-call API hides
// Close codes, so take over the same descriptor for pipelining and Close.
fn frames(cfg: &Config) -> (UnixStream, HelloResult) {
    let (client, stream, h) = runtime().block_on(connect(cfg));
    drop(client);
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    (stream, h)
}
fn send(s: &mut UnixStream, id: &str, call: &Call<'_>) {
    let text = Outgoing::Call(id, call).to_json();
    let mut bytes = vec![0x81];
    if text.len() < 126 {
        bytes.push(0x80 | text.len() as u8);
    } else {
        bytes.push(0xfe);
        bytes.extend((text.len() as u16).to_be_bytes());
    }
    let mask = [1, 2, 3, 4];
    bytes.extend(mask);
    bytes.extend(text.bytes().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    s.write_all(&bytes).unwrap();
}
fn receive(s: &mut UnixStream, opcode: u8) -> Vec<u8> {
    let mut header = [0; 2];
    s.read_exact(&mut header).unwrap();
    assert_eq!(header[0], 0x80 | opcode);
    let len = match header[1] {
        126 => {
            s.read_exact(&mut header).unwrap();
            u16::from_be_bytes(header) as usize
        }
        n @ 0..=125 => n as usize,
        _ => panic!("unexpected frame"),
    };
    let mut bytes = vec![0; len];
    s.read_exact(&mut bytes).unwrap();
    bytes
}
fn result(s: &mut UnixStream, id: &str, method: Method) {
    let text = String::from_utf8(receive(s, 1)).unwrap();
    let json::Incoming::Result(answer) = json::incoming(&text).unwrap() else {
        panic!("expected result")
    };
    assert_eq!(answer.id, id);
    answer.decode(method).unwrap();
}
fn clean_close(s: &mut UnixStream) {
    assert_eq!(receive(s, 8), 1001u16.to_be_bytes());
    assert_eq!(s.read(&mut [0]).unwrap(), 0);
}

#[test]
fn one_writer_from_open_through_close() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut run = Running::start(&cfg, Env::product().unwrap(), &[]);
    let writer = run.until(Point::StoreOpened).thread;
    assert_eq!(run.until(Point::EngineBuilt).thread, writer);
    assert_ne!(run.until(Point::Ready).thread, writer);
    let (mut socket, _) = frames(&cfg);
    send(&mut socket, "2", &Call::RepoStatus(Empty {}));
    result(&mut socket, "2", Method::RepoStatus);
    assert_eq!(run.until(Point::Status).thread, writer);
    drop(socket);
    run.request();
    assert_eq!(run.until(Point::StoreClosed).thread, writer);
    run.join();
}

#[test]
fn bind_follows_queued_status() {
    if !private() {
        return;
    }
    let (dir, cfg) = fixture();
    let run = Running::start(&cfg, Env::product().unwrap(), &[Point::Status]);
    run.until(Point::Ready);
    let (mut s, h) = frames(&cfg);
    let key = DeviceKey::open_or_create(&dir.path().join("other")).unwrap();
    send(&mut s, "2", &Call::RepoStatus(Empty {}));
    let held = run.until(Point::Status);
    let proof = proof_message(
        cfg.initial.as_ref().unwrap().repo,
        &h.challenge.0,
        key.public_key(),
    );
    send(
        &mut s,
        "3",
        &Call::SessionBind(SessionBind {
            key: key.public_key(),
            signature: sign(&key, &proof),
        }),
    );
    run.until(Point::BindQueued);
    drop(held);
    result(&mut s, "2", Method::RepoStatus);
    result(&mut s, "3", Method::SessionBind);
    for expected in [Point::Answer(1), Point::SessionSwitched(1), Point::Bound(1)] {
        assert_eq!(run.events.recv_timeout(WAIT).unwrap().point, expected);
    }
    run.finish();
    clean_close(&mut s);
}

#[test]
fn drain_orders_answers_and_unlock() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut run = Running::start(
        &cfg,
        Env::product().unwrap(),
        &[Point::Status, Point::SocketRemoved],
    );
    run.until(Point::Ready);
    let (mut a, _) = frames(&cfg);
    let (mut b, _) = frames(&cfg);
    let call = Call::RepoStatus(Empty {});
    send(&mut a, "2", &call);
    // The two handshakes queued two session opens: this call is the third job.
    let held = run
        .until_counts(&[(Point::Status, 1), (Point::Queued, 3)])
        .into_iter()
        .find(|hit| hit.point == Point::Status)
        .unwrap();
    send(&mut a, "3", &call);
    send(&mut b, "2", &call);
    // Both are queued before the stop, so the stop can drop neither.
    run.until_counts(&[(Point::Queued, 2)]);
    run.request();
    run.until(Point::Draining);
    assert!(UnixStream::connect(path(&cfg)).is_err());
    assert!(path(&cfg).exists());
    assert!(matches!(open(&cfg), Err(StoreError::StoreLocked)));
    send(&mut b, "late", &call);
    run.until(Point::Dropped);
    // Nor a call the session would answer by itself.
    let subscribe = Call::StreamOpen(StreamOpen {
        branch: BranchId([0; 16]),
        scope: Scope::Tree,
        window_bytes: 2 << 20,
    });
    send(&mut b, "open", &subscribe);
    run.until(Point::Dropped);
    drop(held);
    let mut sent = Vec::new();
    let removed = loop {
        let hit = run.events.recv_timeout(WAIT).unwrap();
        match hit.point {
            Point::SocketRemoved => break hit,
            Point::Halt(_) | Point::Close(_) | Point::Answer(_) => sent.push(hit.point),
            _ => (),
        }
    };
    for id in [1, 2] {
        let actual: Vec<_> = sent
            .iter()
            .copied()
            .filter(|p| matches!(*p,Point::Halt(i)|Point::Answer(i)|Point::Close(i) if i==id))
            .collect();
        let mut expected = vec![Point::Halt(id), Point::Answer(id)];
        if id == 1 {
            expected.push(Point::Answer(id));
        }
        expected.push(Point::Close(id));
        assert_eq!(actual, expected);
    }
    result(&mut a, "2", Method::RepoStatus);
    result(&mut a, "3", Method::RepoStatus);
    clean_close(&mut a);
    result(&mut b, "2", Method::RepoStatus);
    clean_close(&mut b);
    assert!(!path(&cfg).exists());
    assert!(matches!(open(&cfg), Err(StoreError::StoreLocked)));
    drop(removed);
    run.join();
    reopen(&cfg, false);
}

#[test]
fn admission_burst_inline() {
    if !private() {
        return;
    }
    let (_dir, mut cfg) = fixture();
    cfg.limits = HostLimits {
        connections: 1,
        handshake_ms: 5000,
        ..Default::default()
    };
    cfg.limits.wire.read_deadline_ms = 120000;
    let run = Running::start(&cfg, Env::product().unwrap(), &[]);
    run.until(Point::Ready);
    let (mut held, _) = frames(&cfg);
    let owner = run.until(Point::Reserved).task;
    let alive = run.handle.metrics().num_alive_tasks();
    let socket = path(&cfg);
    let rt = runtime();
    for _ in 0..=1000 {
        let start = Instant::now();
        let text = rt.block_on(async {
            use tokio::io::AsyncReadExt;
            tokio::time::timeout(Duration::from_secs(1), async {
                let mut refused = tokio::net::UnixStream::connect(&socket).await.unwrap();
                let mut text = String::new();
                refused.read_to_string(&mut text).await.unwrap();
                text
            })
            .await
            .unwrap()
        });
        assert_eq!(
            text,
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        loop {
            let hit = run.events.recv_timeout(WAIT).unwrap();
            assert_ne!(hit.point, Point::Reserved);
            if hit.point == Point::Rejected {
                assert_eq!(hit.task, owner);
                break;
            }
        }
        assert_eq!(run.handle.metrics().num_alive_tasks(), alive);
    }
    send(&mut held, "2", &Call::RepoStatus(Empty {}));
    result(&mut held, "2", Method::RepoStatus);
    run.finish();
}

#[test]
fn peer_before_reservation() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut env = Env::product().unwrap();
    env.peer_uid = |s| Ok(s.peer_cred()?.uid().wrapping_add(1));
    let run = Running::start(&cfg, env, &[]);
    run.until(Point::Ready);
    runtime().block_on(async {
        use tokio::io::AsyncReadExt;
        let mut raw = tokio::net::UnixStream::connect(path(&cfg)).await.unwrap();
        let n = tokio::time::timeout(Duration::from_secs(1), raw.read(&mut [0]))
            .await
            .expect("peer must be dropped before upgrade")
            .unwrap();
        assert_eq!(n, 0);
    });
    assert!(
        !run.events
            .try_iter()
            .any(|hit| hit.point == Point::Reserved)
    );
    run.finish();
    let log = fs::read_to_string(path(&cfg).with_extension("process.log")).unwrap();
    let uid = cfg
        .initial
        .as_ref()
        .unwrap()
        .store
        .metadata()
        .unwrap()
        .uid()
        .wrapping_add(1);
    assert_eq!(
        log.lines()
            .filter(|s| *s == format!("peer_refused uid={uid}"))
            .count(),
        1
    );
    assert!(!log.contains("connected"));
    let run = Running::start(&cfg, Env::product().unwrap(), &[]);
    run.until(Point::Ready);
    let _client = frames(&cfg);
    run.until(Point::Reserved);
    run.finish();
}
fn paused() -> Env {
    let mut env = Env::product().unwrap();
    env.runtime = Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    // Keep Tokio from automatically jumping to the next deadline while
    // the test thread inspects the host or the writer is running.
    env.runtime.spawn(async {
        loop {
            tokio::task::yield_now().await;
        }
    });
    env
}
fn advance(run: &Running, ms: u64) {
    let (tx, rx) = mpsc::channel();
    run.handle.spawn(async move {
        tokio::time::advance(Duration::from_millis(ms)).await;
        let _ = tx.send(());
    });
    rx.recv_timeout(WAIT).unwrap_or_else(|e| {
        panic!(
            "advancing {ms}ms: {e}, events: {:?}",
            run.events.try_iter().map(|h| h.point).collect::<Vec<_>>()
        )
    });
}
#[test]
fn device_lock_lives_through_the_last_stop_notification() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut run = Running::start(&empty(&cfg), Env::product().unwrap(), &[Point::Closed]);
    run.until(Point::Ready);
    run.request();
    let end = run.until(Point::Closed);
    let directory = deve_local::key_file::Directory::open_private(&cfg.device_dir).unwrap();
    assert!(matches!(
        directory.file().try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(end);
    run.join();
    directory.file().try_lock().unwrap();
}

#[test]
fn idle_deadline_and_listener() {
    if !private() {
        return;
    }
    let (_dir, mut cfg) = fixture();
    let manual = Running::start(&cfg, paused(), &[]);
    manual.until(Point::Grace);
    advance(&manual, 1_200_000);
    manual.until(Point::StoreClosed);
    reopen(&cfg, false);
    let (client, _) = frames(&cfg);
    drop(client);
    manual.finish();

    cfg.spawned = true;
    let grace = cfg.grace.as_millis() as u64;
    let run = Running::start(&cfg, paused(), &[Point::IdleExpired]);
    run.until(Point::Grace);
    advance(&run, grace - 1);
    assert!(matches!(open(&cfg), Err(StoreError::StoreLocked)));
    advance(&run, 1);
    run.until(Point::StoreClosed);
    let start = run.until(Point::IdleArmed).time;
    advance(&run, 599_999);
    assert!(!run.thread.is_finished());
    assert!(run.events.try_recv().is_err());
    run.handle
        .spawn(tokio::time::advance(Duration::from_millis(1)));
    let fired = run.until(Point::IdleExpired);
    assert_eq!(fired.time - start, Duration::from_secs(600));
    assert!(
        UnixStream::connect(path(&cfg)).is_err(),
        "timer observed before listener close"
    );
    drop(fired);
    run.join();
    reopen(&cfg, false);
}

#[test]
fn client_and_engine_reset_idle() {
    if !private() {
        return;
    }
    let (_dir, mut cfg) = fixture();
    cfg.spawned = true;
    cfg.limits.wire.read_deadline_ms = 2_000_000;
    let grace = cfg.grace.as_millis() as u64;
    let run = Running::start(&cfg, paused(), &[Point::Status]);
    run.until(Point::Grace);
    advance(&run, grace);
    run.until(Point::IdleArmed);
    advance(&run, 599_000);
    let (mut client, _) = frames(&cfg);
    advance(&run, 1000);
    send(&mut client, "2", &Call::RepoStatus(Empty {}));
    let held = run.until(Point::Status);
    drop(client);
    run.until(Point::Disconnected);
    advance(&run, 601_000);
    assert!(
        !run.events
            .try_iter()
            .any(|hit| matches!(hit.point, Point::IdleArmed | Point::Draining))
    );
    drop(held);
    run.until(Point::Grace);
    advance(&run, grace);
    let rearmed = run.until(Point::IdleArmed).time;
    advance(&run, 599_999);
    assert!(run.events.try_recv().is_err());
    run.handle
        .spawn(tokio::time::advance(Duration::from_millis(1)));
    assert_eq!(
        run.until(Point::IdleExpired).time - rearmed,
        Duration::from_secs(600)
    );
    run.join();
}

#[test]
fn deadline_drops_transport_but_waits_for_engine() {
    if !private() {
        return;
    }
    let (_dir, mut cfg) = fixture();
    cfg.drain = Duration::from_millis(50);
    let mut run = Running::start(&cfg, paused(), &[Point::Status]);
    run.until(Point::Ready);
    let (mut stream, _) = frames(&cfg);
    send(&mut stream, "2", &Call::RepoStatus(Empty {}));
    let held = run.until(Point::Status);
    run.request();
    run.until(Point::Draining);
    advance(&run, 51);
    assert_eq!(stream.read(&mut [0]).unwrap(), 0);
    assert!(matches!(open(&cfg), Err(StoreError::StoreLocked)));
    assert!(path(&cfg).exists());
    drop(held);
    run.join();
    reopen(&cfg, false);
}

#[derive(Clone, Default)]
struct Pipe(Arc<Mutex<Vec<u8>>>);
impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Pipe {
    fn events(&self) -> Vec<PipeEvent> {
        let data = self.0.lock().unwrap();
        assert_eq!(data.last(), Some(&b'\n'));
        std::str::from_utf8(&data)
            .unwrap()
            .lines()
            .map(|line| json::pipe(line).unwrap().event)
            .collect()
    }
}
fn failure(cfg: &Config, mut env: Env, code: Code, opening: bool) -> StartDetail {
    let pipe = Pipe::default();
    env.pipe = Some(Box::new(pipe.clone()));
    let (tx, rx) = oneshot::channel();
    drop(tx);
    env.stop = Stop::Channel(rx);
    let Err(RunError::Start { failure: error, .. }) = host::run(cfg.clone(), env) else {
        panic!("expected startup failure")
    };
    assert_eq!(error.code, code);
    let mut expected = vec![];
    if opening {
        expected.push(PipeEvent::Opening);
    }
    expected.push(PipeEvent::Failed(error.clone()));
    assert_eq!(pipe.events(), expected);
    if cfg.device_dir.exists() {
        assert!(!path(cfg).exists());
    } else {
        assert_eq!(
            fs::read_dir(cfg.runtime_dir.as_ref().unwrap())
                .unwrap()
                .count(),
            0
        );
    }
    error.detail
}
#[test]
fn failures_before_publication() {
    if !private() {
        return;
    }
    let (dir, cfg) = fixture();
    let mut bad = cfg.clone();
    bad.runtime_dir = Some(dir.path().join("missing"));
    assert_eq!(
        failure(&bad, Env::product().unwrap(), Code::EndpointRefused, false).reason,
        Some(EndpointReason::Missing)
    );
    let mut bad = cfg.clone();
    bad.device_dir = dir.path().join("missing");
    failure(
        &bad,
        Env::product().unwrap(),
        Code::DeviceKeyUnavailable,
        false,
    );
    assert!(!bad.device_dir.exists());
    let mut bad = cfg.clone();
    bad.initial.as_mut().unwrap().store = dir.path().join("empty");
    fs::create_dir(&bad.initial.as_ref().unwrap().store).unwrap();
    failure(&bad, Env::product().unwrap(), Code::StoreMissing, true);
    let file = bad.initial.as_ref().unwrap().store.join("ledger.redb");
    assert!(!file.exists());
    fs::write(&file, []).unwrap();
    failure(&bad, Env::product().unwrap(), Code::StoreCorrupt, true);
    assert_eq!(file.metadata().unwrap().len(), 0);
    let mut bad = cfg.clone();
    bad.initial.as_mut().unwrap().repo.0[0] ^= 1;
    failure(&bad, Env::product().unwrap(), Code::PinMismatch, true);
    let mut env = Env::product().unwrap();
    env.options.limits.events -= 1;
    failure(&cfg, env, Code::LimitsLowered, true);
    let held = open(&cfg).unwrap();
    failure(&cfg, Env::product().unwrap(), Code::StoreLocked, true);
    held.close().unwrap();
    for fault in [LockFault::Lock, LockFault::Unlock] {
        let file = cfg.initial.as_ref().unwrap().store.join("ledger.redb");
        let before = fs::read(&file).unwrap();
        let mut env = Env::product().unwrap();
        env.options.lock_fault = Some(fault);
        failure(&cfg, env, Code::LocksUnsupported, true);
        assert_eq!(before, fs::read(file).unwrap());
    }
    let log = instance_log(&cfg);
    assert!(!log.exists());
    fs::create_dir(&log).unwrap();
    let detail = failure(&cfg, Env::product().unwrap(), Code::EndpointRefused, true);
    assert_eq!(detail.reason, Some(EndpointReason::Io));
    assert_eq!(
        detail.path.unwrap().0,
        log.canonicalize().unwrap().as_os_str().as_bytes()
    );
    assert!(detail.errno.is_some());
    reopen(&cfg, false);
    // This edit models what a writer could commit through redb alone.
    std::fs::remove_file(cfg.initial.as_ref().unwrap().store.join("ledger.sums")).unwrap();
    let db = redb::Database::open(cfg.initial.as_ref().unwrap().store.join("ledger.redb")).unwrap();
    let txn = db.begin_write().unwrap();
    let meta = redb::TableDefinition::<&[u8], &[u8]>::new("meta");
    txn.open_table(meta)
        .unwrap()
        .insert(b"schema".as_slice(), [1, 0, 0, 0, 42].as_slice())
        .unwrap();
    txn.commit().unwrap();
    db.close().unwrap();
    assert_eq!(
        failure(&cfg, Env::product().unwrap(), Code::SchemaUnsupported, true).found,
        Some(42)
    );
}

struct ChangeMode(PathBuf);
impl Hooks for ChangeMode {
    fn reached(&self, point: Point) {
        if point == Point::BeforePublish {
            fs::set_permissions(&self.0, fs::Permissions::from_mode(0o750)).unwrap();
        }
    }
}
/// `init` hands the host the public descriptor: with it the host publishes a
/// store that is not there yet, and only when it hashes to the pin (S1 §1).
/// A start names a table redb refuses to open as corruption.
#[test]
fn a_table_of_another_definition_fails_the_start_as_corruption() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut store = open(&cfg).unwrap();
    store.test_retype_table("aliases").unwrap();
    store.close().unwrap();
    failure(&cfg, Env::product().unwrap(), Code::StoreCorrupt, true);
}

#[test]
fn descriptor_creates_the_store_only_when_it_matches_the_pin() {
    if !private() {
        return;
    }
    let (dir, cfg) = fixture();
    let mut fresh = cfg.clone();
    fresh.initial.as_mut().unwrap().store = dir.path().join("fresh");
    fs::create_dir(&fresh.initial.as_ref().unwrap().store).unwrap();
    fs::set_permissions(
        &fresh.initial.as_ref().unwrap().store,
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let ledger = fresh.initial.as_ref().unwrap().store.join("ledger.redb");
    let right = Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    };
    // No descriptor: an empty directory is a missing store, and stays empty.
    failure(&fresh, Env::product().unwrap(), Code::StoreMissing, true);
    assert!(!ledger.exists());
    // A descriptor that does not hash to the pin creates nothing.
    for wrong in [
        Descriptor {
            nonce: [3; 16],
            ..right
        },
        Descriptor {
            root_key: deve_ledger::public_key(&[8; 32]),
            ..right
        },
    ] {
        let mut bad = fresh.clone();
        bad.initial.as_mut().unwrap().descriptor = Some(wrong);
        failure(&bad, Env::product().unwrap(), Code::StoreCorrupt, true);
        assert!(!ledger.exists());
    }
    // The matching one publishes the store and serves it.
    let mut good = fresh.clone();
    good.initial.as_mut().unwrap().descriptor = Some(right);
    let run = Running::start(&good, Env::product().unwrap(), &[]);
    run.until(Point::Ready);
    run.finish();
    assert!(ledger.exists());
    open(&fresh).unwrap().close().unwrap();
    // On a store that exists the same descriptor only opens it.
    let run = Running::start(&good, Env::product().unwrap(), &[]);
    run.until(Point::Ready);
    run.finish();
    // A descriptor of another repository is refused whether or not a store
    // exists, and the existing store is left as it is.
    let before = fs::read(&ledger).unwrap();
    let mut stranger = fresh.clone();
    stranger.initial.as_mut().unwrap().descriptor = Some(Descriptor {
        nonce: [3; 16],
        ..right
    });
    failure(&stranger, Env::product().unwrap(), Code::StoreCorrupt, true);
    assert_eq!(fs::read(&ledger).unwrap(), before);
    open(&fresh).unwrap().close().unwrap();
}

#[test]
fn recheck_before_publish() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut env = Env::product().unwrap();
    env.hooks = Arc::new(ChangeMode(cfg.runtime_dir.clone().unwrap()));
    // If the recheck disappears, stop immediately on the unexpected success.
    let detail = failure(&cfg, env, Code::EndpointRefused, true);
    assert_eq!(detail.reason, Some(EndpointReason::Mode));
    reopen(&cfg, false);
}

#[test]
fn stop_held_before_publish() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let mut env = Env::product().unwrap();
    let pipe = Pipe::default();
    env.pipe = Some(Box::new(pipe.clone()));
    let mut run = Running::start(&cfg, env, &[Point::EngineBuilt, Point::Published]);
    let held = run.until(Point::EngineBuilt);
    assert_eq!(pipe.events(), [PipeEvent::Opening]);
    assert!(matches!(open(&cfg), Err(StoreError::StoreLocked)));
    assert!(!path(&cfg).exists());
    run.request();
    drop(held);
    let published = run.until(Point::Published);
    assert!(path(&cfg).exists());
    assert_eq!(pipe.events(), [PipeEvent::Opening]);
    drop(published);
    run.join();
    assert_eq!(pipe.events(), [PipeEvent::Opening, PipeEvent::Ready]);
    assert!(!path(&cfg).exists());
    reopen(&cfg, false);
}
struct Crash {
    point: Point,
    ready: mpsc::Sender<()>,
}
impl Hooks for Crash {
    fn reached(&self, point: Point) {
        if point == self.point {
            panic!("never log the panic payload");
        }
        if point == Point::Ready {
            self.ready.send(()).unwrap();
        }
    }
}
fn crash_child(base: &Path, role: &str) {
    host::log::install_panic_hook();
    let cfg = config(base);
    let mut env = Env::product().unwrap();
    let (stop, rx) = oneshot::channel();
    env.stop = Stop::Channel(rx);
    let (ready, go) = mpsc::channel();
    env.hooks = Arc::new(Crash {
        point: match role {
            "io" => Point::Ready,
            "task" => Point::Queued,
            "open" => Point::StoreOpened,
            _ => Point::Status,
        },
        ready,
    });
    let client = cfg.clone();
    thread::spawn(move || {
        if go.recv_timeout(WAIT).is_ok() {
            let (mut stream, _) = frames(&client);
            send(&mut stream, "2", &Call::RepoStatus(Empty {}));
            let _ = stream.read(&mut [0]);
        }
        drop(stop);
    });
    let _ = host::run(cfg, env);
    std::process::exit(3);
}

#[test]
fn panic_aborts() {
    if let Some(base) = std::env::var_os("DEVE_HOST_CRASH_DIR") {
        crash_child(
            Path::new(&base),
            &std::env::var("DEVE_HOST_CRASH_ROLE").unwrap(),
        );
        return;
    }
    for role in ["engine", "io", "open", "task"] {
        let (dir, cfg) = fixture();
        let status = child("panic_aborts")
            .env("DEVE_HOST_CRASH_DIR", dir.path())
            .env("DEVE_HOST_CRASH_ROLE", role)
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status;
        assert_eq!(status.signal(), Some(libc::SIGABRT), "{role}: {status}");
        assert_eq!(path(&cfg).exists(), role != "open");
        let log = fs::read_to_string(path(&cfg).with_extension("process.log")).unwrap();
        let panic = log.lines().last().unwrap();
        assert!(panic.starts_with("panic host.rs:"), "{log}");
        let site = panic.split_ascii_whitespace().nth(1).unwrap();
        assert!(site["host.rs:".len()..].parse::<u32>().is_ok());
        assert_eq!(panic.contains("instance="), role != "io");
        if role != "io" {
            use sha2::{Digest, Sha256};
            let owner = Sha256::digest(
                cfg.initial
                    .as_ref()
                    .unwrap()
                    .store
                    .canonicalize()
                    .unwrap()
                    .as_os_str()
                    .as_bytes(),
            );
            assert!(panic.ends_with(&format!("instance={owner:x}")), "{panic}");
        }
        assert!(!panic.contains("payload"));
        assert_eq!(
            log.lines().filter(|line| line.starts_with("panic")).count(),
            1
        );
        if role != "open" {
            let instance_log = fs::read_to_string(instance_log(&cfg)).unwrap();
            assert!(!instance_log.contains("panic "));
            assert_eq!(instance_log.contains("connected id=1"), role != "io");
        }
        reopen(&cfg, true);
    }
}
fn second_device_store(first: &Config, other: &Path) -> Config {
    let mut cfg = config(other);
    cfg.device_dir = first.device_dir.clone();
    cfg.runtime_dir = first.runtime_dir.clone();
    cfg
}

fn empty(cfg: &Config) -> Config {
    let mut cfg = cfg.clone();
    cfg.initial = None;
    cfg
}

// The crashed process never unwinds its writer. The other store is held
// inside open at the actual instant of the crash, on every attempt.
fn interrupted(a: &Config, b: &Config, role: &str) -> ! {
    struct PanicAt(Point);
    impl Hooks for PanicAt {
        fn reached(&self, p: Point) {
            if p == self.0 {
                panic!("interrupted writer or connection")
            }
        }
    }
    host::log::install_panic_hook();
    let mut env = paused();
    env.hooks = Arc::new(PanicAt(if role == "task" {
        Point::Queued
    } else {
        Point::Status
    }));
    let run = Running::start(&empty(a), env, &[Point::Opening]);
    run.until(Point::Ready);
    let dial = |cfg: &Config| {
        let cfg = cfg.clone();
        thread::spawn(move || frames(&cfg))
    };
    let first = dial(a);
    drop(run.until(Point::Opening));
    let (mut client, _) = first.join().unwrap();
    advance(&run, 1_800_000);
    let _second = dial(b);
    let _held = run.until(Point::Opening);
    match role {
        "kill" => {
            // SAFETY: the child signals only itself and has reached the barrier.
            #[allow(unsafe_code)]
            unsafe {
                libc::raise(libc::SIGKILL);
            }
        }
        "unowned" => panic!("no repository on this thread"),
        _ => {
            send(&mut client, "x", &Call::RepoStatus(Empty {}));
            let _ = client.read(&mut [0]);
        }
    }
    std::process::exit(2)
}

#[test]
fn repeated_crashes_stop_only_the_suspect() {
    const NAME: &str = "repeated_crashes_stop_only_the_suspect";
    if let Some(base) = std::env::var_os("DEVE_CRASH_FIRST") {
        let a = config(Path::new(&base));
        let b = second_device_store(
            &a,
            Path::new(&std::env::var_os("DEVE_CRASH_SECOND").unwrap()),
        );
        interrupted(&a, &b, &std::env::var("DEVE_CRASH_AT").unwrap());
    }
    if !private() {
        return;
    }
    for kind in ["panic", "kill", "unowned"] {
        let (left, a) = fixture();
        let (right, _) = fixture();
        let b = second_device_store(&a, right.path());
        for attempt in 0..3 {
            let role = if kind == "panic" && attempt == 1 {
                "task"
            } else {
                kind
            };
            let status = child(NAME)
                .env("DEVE_CRASH_FIRST", left.path())
                .env("DEVE_CRASH_SECOND", right.path())
                .env("DEVE_CRASH_AT", role)
                .current_dir(left.path())
                .output()
                .unwrap()
                .status;
            assert_eq!(
                status.signal(),
                Some(if kind == "kill" {
                    libc::SIGKILL
                } else {
                    libc::SIGABRT
                }),
                "{kind} {attempt}"
            );
        }
        let host = Running::start(&empty(&a), paused(), &[]);
        host.until(Point::Ready);
        let (suspect, healthy) = if kind == "kill" { (&b, &a) } else { (&a, &b) };
        let live = frames(healthy);
        if kind == "unowned" {
            drop(frames(suspect));
        } else {
            assert!(
                matches!(runtime().block_on(greet(suspect)),
                Err(failure) if failure.code == Code::RepeatedCrash),
                "{kind}"
            );
        }
        drop(live);
        host.finish();
        if kind == "unowned" {
            continue;
        }

        // A named start is the operator's override. Less than an hour
        // open leaves the strikes, an uninterrupted hour clears them.
        for enough in [false, true] {
            let host = Running::start(suspect, paused(), &[]);
            host.until(Point::Ready);
            let live = frames(suspect);
            host.until(Point::SessionOpened);
            let grace = suspect.grace.as_millis() as u64;
            advance(&host, 3_600_000 - if enough { grace } else { 1 });
            drop(live);
            if enough {
                // The grace and the hour end at the same instant.
                host.until(Point::Grace);
                advance(&host, grace);
                host.until(Point::StoreClosed);
            }
            host.finish();
            let automatic = Running::start(&empty(suspect), Env::product().unwrap(), &[]);
            automatic.until(Point::Ready);
            let result = runtime().block_on(greet(suspect));
            assert_eq!(result.is_ok(), enough, "{kind}");
            if let Err(failure) = &result {
                assert_eq!(failure.code, Code::RepeatedCrash);
            }
            drop(result);
            automatic.finish();
        }
    }
}

struct BrokenPipe;
impl Write for BrokenPipe {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn broken_pipe_and_replaced_socket() {
    if !private() {
        return;
    }
    let (_dir, cfg) = fixture();
    let socket = path(&cfg);
    let log = instance_log(&cfg);
    fs::write(&log, b"old log").unwrap();
    let mut env = Env::product().unwrap();
    env.pipe = Some(Box::new(BrokenPipe));
    let run = Running::start(&cfg, env, &[]);
    run.until(Point::Ready);
    assert_eq!(fs::read_to_string(&log).unwrap(), "ready\n");
    assert_eq!(log.metadata().unwrap().mode() & 0o7777, 0o600);
    let (mut client, _) = frames(&cfg);
    let replacement = socket.with_extension("new");
    let listener = std::os::unix::net::UnixListener::bind(&replacement).unwrap();
    let inode = replacement.metadata().unwrap().ino();
    fs::rename(&replacement, &socket).unwrap();
    run.finish();
    clean_close(&mut client);
    assert_eq!(socket.metadata().unwrap().ino(), inode);
    drop(listener);
    reopen(&cfg, false);
}

#[test]
fn log_refuses_links_without_truncating() {
    if !private() {
        return;
    }
    let (dir, cfg) = fixture();
    let target = dir.path().join("keep");
    fs::write(&target, b"keep").unwrap();
    let log = instance_log(&cfg);
    fs::hard_link(&target, &log).unwrap();
    let detail = failure(&cfg, Env::product().unwrap(), Code::EndpointRefused, true);
    assert_eq!(detail.reason, Some(EndpointReason::Io));
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    reopen(&cfg, false);
}

#[test]
fn diagnostics_precede_failure_and_stay_off_wire() {
    let (dir, cfg) = fixture();
    for admission in [true, false] {
        let mut bad = cfg.clone();
        let blocked = dir.path().join("blocked");
        if admission {
            bad.limits.calls = 0;
        } else {
            fs::create_dir(&blocked).unwrap();
            bad.initial.as_mut().unwrap().store = blocked.join("store");
            fs::create_dir(&bad.initial.as_ref().unwrap().store).unwrap();
            fs::set_permissions(&blocked, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let trace = Pipe::default();
        let mut env = Env::product().unwrap();
        env.stop = Stop::Channel(oneshot::channel().1);
        env.pipe = Some(Box::new(trace.clone()));
        env.diagnostics = Box::new(trace.clone());
        let result = host::run(bad.clone(), env);
        if !admission {
            fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let Err(RunError::Start {
            failure,
            cause: Some(cause),
        }) = result
        else {
            panic!("missing diagnostic: {result:?}");
        };
        if admission {
            assert!(cause.starts_with("Admission::new: limits"));
        } else {
            assert_eq!(
                cause,
                format!(
                    "store canonicalize: PermissionDenied (errno {})",
                    libc::EACCES
                )
            );
        }
        assert_eq!(failure.code, Code::StoreIo);
        assert_eq!(failure.detail.to_json(), "{}");
        let line = PipeLine {
            event: PipeEvent::Failed(failure),
        }
        .to_json();
        assert_eq!(
            *trace.0.lock().unwrap(),
            format!("deve host: {cause}\n{line}\n").as_bytes()
        );
    }
    let mut env = Env::product().unwrap();
    env.diagnostics = Box::new(BrokenPipe);
    let mut bad = cfg;
    bad.limits.calls = 0;
    failure(&bad, env, Code::StoreIo, false);
}

#[test]
fn failed_before_ready_removes_socket_and_closes_store() {
    if !private() {
        return;
    }
    struct RedirectFailure;
    impl Hooks for RedirectFailure {
        fn reached(&self, _: Point) {}
        fn before_ready(&self) -> io::Result<()> {
            Err(io::Error::from_raw_os_error(libc::EMFILE))
        }
    }
    let (_dir, cfg) = fixture();
    let mut env = Env::product().unwrap();
    env.hooks = Arc::new(RedirectFailure);
    let diagnostics = Pipe::default();
    env.diagnostics = Box::new(diagnostics.clone());
    let detail = failure(&cfg, env, Code::StoreIo, true);
    assert_eq!(detail.to_json(), "{}");
    assert!(
        diagnostics
            .0
            .lock()
            .unwrap()
            .starts_with(b"deve host: before ready: ")
    );
    reopen(&cfg, false);
}
