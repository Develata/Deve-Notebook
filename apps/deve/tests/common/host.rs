//! Socket host fixtures, product process and in-process test host.
#[path = "grant.rs"]
pub mod grant;
use grant::{AUTHOR, grant};

use super::{Fixture, WAIT, async_test_within};
use deve_app::{
    device::{DeviceKey, KeyStore},
    host::{self, Config, Env, Hooks, Point, Stop},
};
use deve_ledger::{
    Descriptor,
    store::{
        self, Options, Settlement, Store,
        codec::{self, RequestKey},
    },
};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, OpId, SignerKey,
    json::{self, Encode, Incoming, Outgoing},
    request::{Command, CommandBase, CommandV1, RequestForm, RequestV1},
    wire::*,
};
use deve_protocol::{
    client::{Client, Response},
    limits::HostLimits,
};
use std::{
    env, io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    process::Command as Process,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::oneshot,
};

// host::run requires a private umask. Re-enter this test alone, like host.rs,
// without changing the mask of concurrent tests or adding a product switch.
pub fn run(test: impl Future<Output = ()>) {
    run_within(super::DEADLINE, test);
}

/// `run` for a case that names its own limit.
pub fn run_within(limit: Duration, test: impl Future<Output = ()>) {
    const CHILD: &str = "deve-ipc-test";
    if env::args_os().next().as_deref() == Some(CHILD.as_ref()) {
        return async_test_within(limit, test);
    }
    let current = thread::current();
    let mut command = Process::new(env::current_exe().unwrap());
    command.arg0(CHILD).args([
        "--exact",
        current.name().unwrap(),
        "--nocapture",
        "--include-ignored",
    ]);
    // SAFETY: umask is async-signal-safe and only runs in the child before exec.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(|| {
            libc::umask(0o077);
            Ok(())
        });
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

// The writer runs on an OS thread. Keep paused time from skipping to the
// next deadline merely because the I/O thread is waiting for it.
pub fn pause(env: &mut Env) -> tokio::runtime::Handle {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    runtime.spawn(async {
        loop {
            tokio::task::yield_now().await;
        }
    });
    std::mem::replace(&mut env.runtime, runtime).shutdown_background();
    env.runtime.handle().clone()
}

pub async fn advance(handle: &tokio::runtime::Handle, ms: u64) {
    handle
        .spawn(tokio::time::advance(Duration::from_millis(ms)))
        .await
        .unwrap();
}

impl Fixture {
    /// Snapshot only a closed ledger. Restore both files in place to keep
    /// the same store identity in rollback and cursor tests.
    pub fn backup(&self) -> tempfile::TempDir {
        let snapshot = tempfile::tempdir_in(self.base.path()).unwrap();
        for file in ["ledger.redb", "ledger.sums"] {
            std::fs::copy(self.store.join(file), snapshot.path().join(file)).unwrap();
        }
        snapshot
    }

    pub fn restore(&self, snapshot: &tempfile::TempDir) {
        for file in ["ledger.redb", "ledger.sums"] {
            std::fs::copy(snapshot.path().join(file), self.store.join(file)).unwrap();
        }
    }

    pub fn with_descriptor(desc: Descriptor) -> Self {
        let f = Self::empty_for(&desc);
        f.create_with(&desc, Options::default());
        f
    }

    pub fn key(&self) -> SignerKey {
        DeviceKey::open(&self.device).unwrap().public_key()
    }

    pub fn open(&self) -> Store {
        Store::open(&self.store, self.repo, Options::default(), &|| Some(2)).unwrap()
    }

    pub fn initialized() -> Self {
        let f = Self::new();
        f.grant_in(f.open());
        f
    }

    /// Grant this device its author in `store`, and close it.
    pub fn grant_in(&self, mut store: Store) {
        let key = codec::RequestKey {
            creating_key: self.key(),
            request_id: [1; 16],
        };
        let frame = grant(self.repo, key.creating_key, 1, Frontier::root());
        let frames = [frame.as_slice()];
        let digest = RequestV1::signed_entry(self.repo, &frames)
            .unwrap()
            .digest();
        let result = store
            .settle_entry(key, self.repo, digest, &frames, &|| Some(1))
            .unwrap();
        let Settlement::Receipt(receipt) = result else {
            panic!("{result:?}")
        };
        assert_eq!(receipt.state, codec::ReceiptState::Committed);
        assert_eq!(receipt.op_count, 1);
        store.close().unwrap();
    }

    pub fn genesis(&self) -> OpId {
        let frame = grant(self.repo, self.key(), 1, Frontier::root());
        deve_ledger::op_id(deve_ledger::parse_frame(&frame).unwrap().body)
    }

    pub fn entry(&self, id: u8, frame: &[u8]) -> EntrySubmit {
        EntrySubmit {
            repo: self.repo,
            creating_key: self.key(),
            request_id: [id; 16],
            digest: RequestV1::signed_entry(self.repo, &[frame])
                .unwrap()
                .digest(),
            frames: Frames::new([frame]).unwrap(),
        }
    }

    pub fn instance(&self) -> Bytes {
        Bytes(
            self.store
                .canonicalize()
                .unwrap()
                .as_os_str()
                .as_bytes()
                .to_vec(),
        )
    }

    pub fn start(&self) -> Host<'_> {
        self.start_with(|_, _| {})
    }

    pub fn start_with(&self, configure: impl FnOnce(&mut Config, &mut Env)) -> Host<'_> {
        self.start_within(WAIT, configure)
    }

    /// `start_with` for a store whose open takes longer than `WAIT`.
    pub fn start_within(
        &self,
        wait: Duration,
        configure: impl FnOnce(&mut Config, &mut Env),
    ) -> Host<'_> {
        self.launch(wait, false, configure)
    }

    /// Keep reads cold even when a debug redb walks every page at open.
    pub fn start_cold(&self, configure: impl FnOnce(&mut Config, &mut Env)) -> Host<'_> {
        self.launch(WAIT, true, configure)
    }

    fn launch(
        &self,
        wait: Duration,
        cold: bool,
        configure: impl FnOnce(&mut Config, &mut Env),
    ) -> Host<'_> {
        let mut config = Config::new(self.store.clone(), self.repo, self.device.clone());
        config.runtime_dir = Some(self.run.clone());
        let mut env = Env::product().unwrap();
        configure(&mut config, &mut env);
        let (stop, rx) = oneshot::channel();
        env.stop = Stop::Channel(rx);
        let (tx, ready) = mpsc::channel();
        let (report, failures) = mpsc::channel();
        env.hooks = Arc::new(Ready(tx, env.hooks, report));
        let limits = config.limits.clone();
        if cold {
            env.opening_scope = Some(Box::new(|open| store::damage::trace(&[], open).0));
        }
        let worker = thread::spawn(move || host::run(config, env));
        let host = Host {
            fixture: self,
            limits,
            stop: Some(stop),
            worker: Some(worker),
            failures,
        };
        ready.recv_timeout(wait).expect("host readiness");
        host
    }
}

struct Ready(
    mpsc::Sender<()>,
    Arc<dyn Hooks>,
    mpsc::Sender<store::StoreError>,
);
impl Hooks for Ready {
    fn instance_failed(&self, error: store::StoreError) {
        let _ = self.2.send(error);
    }

    fn folder_start(&self) {
        self.1.folder_start()
    }

    fn reached(&self, point: Point) {
        if point == Point::Ready {
            let _ = self.0.send(());
        }
        self.1.reached(point);
    }

    fn before_ready(&self) -> io::Result<()> {
        self.1.before_ready()
    }
}

pub struct Host<'a> {
    pub fixture: &'a Fixture,
    pub limits: HostLimits,
    stop: Option<oneshot::Sender<()>>,
    failures: mpsc::Receiver<store::StoreError>,
    worker: Option<thread::JoinHandle<Result<(), host::RunError>>>,
}

impl Host<'_> {
    /// The writer has closed and reported its first cause. The device is
    /// still listening and will serve the next hello.
    pub fn failed_instance(&self) -> store::StoreError {
        let cause = self
            .failures
            .recv_timeout(super::WAIT)
            .expect("instance failure");
        assert!(!self.worker.as_ref().unwrap().is_finished());
        assert!(self.fixture.socket().exists());
        cause
    }
}

impl Drop for Host<'_> {
    fn drop(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        let _ = self.stop.take().unwrap().send(());
        // A test that already fails does not wait for a host that may hang.
        if !thread::panicking() {
            worker.join().unwrap().unwrap();
        }
    }
}

pub fn signal(pid: i32, sig: i32) {
    assert!(pid > 1);
    // SAFETY: only target the child, or the verified peer on our private socket.
    #[allow(unsafe_code)]
    let rc = unsafe { libc::kill(pid, sig) };
    assert_eq!(rc, 0, "{}", io::Error::last_os_error());
}

/// Keep the server product separate from the owner build and test features.
pub fn server_binary(target: &std::path::Path) -> std::path::PathBuf {
    let cargo = |action: &str| {
        let mut cmd = Process::new(env!("CARGO"));
        cmd.args([action, "--locked", "-p", "deve", "--no-default-features"])
            .env("CARGO_TARGET_DIR", target);
        cmd
    };
    let binary = super::build_binary(cargo("build"));
    let out = cargo("tree")
        .args(["-e", "normal", "--prefix", "none"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let tree = std::str::from_utf8(&out.stdout).unwrap();
    assert!(tree.lines().any(|line| line.starts_with("deve v")));
    assert!(
        !tree
            .lines()
            .any(|line| line.starts_with("age v") || line.starts_with("bip39 v")),
        "{tree}"
    );
    binary
}

pub fn entry(f: &Fixture, n: u8) -> EntrySubmit {
    f.entry(n, &grant(f.repo, f.key(), n, [f.genesis()].into()))
}

pub fn command<'a>(f: &Fixture, n: u8, cmd: Command<'a>) -> CommandCall<'a> {
    command_as(f, n, AUTHOR, cmd)
}

pub fn command_as<'a>(
    f: &Fixture,
    n: u8,
    author: deve_model::ActorId,
    cmd: Command<'a>,
) -> CommandCall<'a> {
    let command = CommandV1::new(author, cmd).unwrap();
    let digest = RequestV1 {
        repo: f.repo,
        form: RequestForm::Command(command.clone()),
    }
    .digest();
    CommandCall {
        creating_key: f.key(),
        request_id: [n; 16],
        digest,
        repo: f.repo,
        method_version: 1,
        command,
    }
}

pub fn create(f: &Fixture) -> CommandCall<'static> {
    command(
        f,
        2,
        Command::DocCreate {
            parent: NodeId::ROOT,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: Frontier::root(),
                intent: IntentId([2; 16]),
            },
            name: "one",
        },
    )
}

pub async fn status(host: &Host<'_>, id: RequestId, digest: Digest) -> StatusOutcome {
    lookup(&mut host.client().await.0, id, digest).await
}

pub async fn lookup(
    client: &mut Client<UnixStream>,
    id: RequestId,
    digest: Digest,
) -> StatusOutcome {
    let call = Call::RequestStatus(RequestStatus {
        request_id: id,
        digest,
    });
    match client.call(&call).await.unwrap() {
        Response::Result(Reply::RequestStatus(r)) => r.outcome,
        other => panic!("{other:?}"),
    }
}

// A fresh default session observes no receipt or live claim. After shutdown
// check the store independently, including an op orphaned from its request.
pub async fn untouched(f: &Fixture, host: Host<'_>, id: RequestId, digest: Digest) {
    assert_eq!(status(&host, id, digest).await, StatusOutcome::Unknown);
    drop(host);
    let store = f.open();
    let key = RequestKey {
        creating_key: f.key(),
        request_id: id,
    };
    assert_eq!(
        store.request_status(key, digest).unwrap(),
        store::RequestStatus::Unknown
    );
    assert_eq!(store.table_rows("requests").unwrap().len(), 1);
    let ops = store.test_read().unwrap().ops().unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].0, f.genesis());
    store.close().unwrap();
}

pub fn hello(repo: deve_model::RepoId, instance: Bytes) -> Call<'static> {
    Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "ipc".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
        repo,
        instance,
        descriptor: None,
    })
}

impl Host<'_> {
    pub async fn stream(&self) -> UnixStream {
        UnixStream::connect(self.fixture.socket()).await.unwrap()
    }

    pub async fn client(&self) -> (Client<UnixStream>, HelloResult) {
        self.client_for(self.fixture).await
    }

    pub async fn client_for(&self, f: &Fixture) -> (Client<UnixStream>, HelloResult) {
        let mut c = Client::connect(self.stream().await, &self.limits, f.repo, f.instance())
            .await
            .unwrap();
        match c.call(&hello(f.repo, f.instance())).await.unwrap() {
            Response::Result(Reply::Hello(h)) => (c, h),
            other => panic!("expected hello, got {other:?}"),
        }
    }

    pub async fn raw(&self) -> Raw {
        upgraded(self.fixture, &self.limits).await
    }

    pub async fn connected(&self) -> (Raw, HelloResult) {
        let mut raw = self.raw().await;
        let h = raw.hello().await;
        (raw, h)
    }
}

pub struct Raw {
    repo: deve_model::RepoId,
    instance: Bytes,
    io: UnixStream,
    max: usize,
}

async fn upgraded(f: &Fixture, limits: &HostLimits) -> Raw {
    over(UnixStream::connect(f.socket()).await.unwrap(), f, limits).await
}

/// A connection over `io`, which reaches the host of `f`, before `hello`.
pub async fn over(mut io: UnixStream, f: &Fixture, limits: &HostLimits) -> Raw {
    // Use the protocol's upgrade. Take over before the first call because
    // Client checks outgoing calls and discards the peer's Close reason.
    drop(
        Client::connect(&mut io, limits, f.repo, f.instance())
            .await
            .unwrap(),
    );
    Raw {
        repo: f.repo,
        instance: f.instance(),
        io,
        max: limits.wire.message_bytes as usize,
    }
}

/// A connection, past `hello`, to a host of `f` that runs elsewhere.
pub async fn raw_to(f: &Fixture) -> Raw {
    let mut raw = upgraded(f, &HostLimits::default()).await;
    raw.hello().await;
    raw
}

impl Raw {
    pub async fn send(&mut self, text: &str) {
        self.pipeline(&[text]).await;
    }

    fn frame(bytes: &mut Vec<u8>, opcode: u8, len: usize, payload: &[u8]) {
        bytes.reserve(payload.len() + 14);
        bytes.push(opcode);
        match len {
            n @ 0..=125 => bytes.push(0x80 | n as u8),
            n @ 126..=65535 => {
                bytes.push(0xfe);
                bytes.extend((n as u16).to_be_bytes());
            }
            n => {
                bytes.push(0xff);
                bytes.extend((n as u64).to_be_bytes());
            }
        }
        let mut mask = [0; 4];
        getrandom::getrandom(&mut mask).unwrap();
        bytes.extend(mask);
        bytes.extend(payload.iter().enumerate().map(|(i, b)| *b ^ mask[i % 4]));
    }

    // A prefix can deliberately leave a frame incomplete, e.g. to prove
    // refusal from the header alone or hold a live read across an accept.
    pub async fn frame_prefix(&mut self, opcode: u8, len: usize, payload: &[u8]) {
        assert!(payload.len() <= len);
        let mut bytes = Vec::new();
        Self::frame(&mut bytes, opcode, len, payload);
        self.io.write_all(&bytes).await.unwrap();
    }

    pub async fn pipeline(&mut self, messages: &[&str]) {
        let mut bytes = Vec::new();
        for text in messages {
            Self::frame(&mut bytes, 0x81, text.len(), text.as_bytes());
        }
        // An oversized frame is refused from its header. The peer can close
        // while the body is still being written. Keep its reply and Close
        // available for inspection, and surface every ordinary send error.
        if let Err(e) = self.io.write_all(&bytes).await {
            assert!(
                messages.iter().any(|s| s.len() > self.max)
                    && matches!(
                        e.kind(),
                        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                    ),
                "{e}"
            );
        }
    }

    pub async fn call(&mut self, id: &str, call: &Call<'_>) {
        self.send(&Outgoing::Call(id, call).to_json()).await;
    }

    /// The next whole frame's payload, which must come in time.
    async fn receive(&mut self, opcode: u8) -> Vec<u8> {
        tokio::time::timeout(super::WAIT, self.frame_of(opcode))
            .await
            .expect("a frame in time")
    }

    async fn frame_of(&mut self, opcode: u8) -> Vec<u8> {
        assert_eq!(
            self.io.read_u8().await.unwrap(),
            0x80 | opcode,
            "unexpected WebSocket frame"
        );
        let len = match self.io.read_u8().await.unwrap() {
            n @ 0..=125 => u64::from(n),
            126 => u64::from(self.io.read_u16().await.unwrap()),
            127 => self.io.read_u64().await.unwrap(),
            _ => panic!("masked server frame"),
        };
        assert!(len <= MESSAGE_BYTES as u64);
        let mut bytes = vec![0; len as usize];
        self.io.read_exact(&mut bytes).await.unwrap();
        bytes
    }

    pub async fn text(&mut self) -> String {
        String::from_utf8(self.receive(1).await).unwrap()
    }

    pub async fn close(&mut self, code: u16, reason: &str) {
        let bytes = self.receive(8).await;
        assert_eq!(bytes[..2], code.to_be_bytes());
        assert_eq!(std::str::from_utf8(&bytes[2..]).unwrap(), reason);
        // A host that refuses a message from its header closes with the body unread.
        // The peer sees that as end of file on macOS and as a reset on Linux.
        match self.io.read(&mut [0]).await {
            Ok(0) => {}
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
            other => panic!("expected the connection to be closed, got {other:?}"),
        }
    }

    /// Reads until the host's end of the connection is gone, and gives what
    /// came. A dropped connection ends with no Close frame.
    pub async fn rest(&mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        match tokio::time::timeout(super::WAIT, self.io.read_to_end(&mut bytes))
            .await
            .expect("the connection ends")
        {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
            Err(e) => panic!("{e}"),
        }
        bytes
    }

    /// The next `n` bytes, so that a test can stop inside a frame.
    pub async fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut bytes = vec![0; n];
        tokio::time::timeout(super::WAIT, self.io.read_exact(&mut bytes))
            .await
            .expect("bytes in time")
            .unwrap();
        bytes
    }

    pub async fn error(&mut self, id: Option<&str>, expected: Error<'_>) {
        let text = self.text().await;
        match json::incoming(&text).unwrap() {
            Incoming::Error(actual, error) => {
                assert_eq!(actual.as_deref(), id, "{text}");
                assert_eq!(error, expected, "{text}");
            }
            _ => panic!("expected {expected:?}, got {text}"),
        }
    }

    pub async fn hello(&mut self) -> HelloResult {
        self.call("hello", &hello(self.repo, self.instance.clone()))
            .await;
        let text = self.text().await;
        let Reply::Hello(h) = result(&text, "hello", Method::Hello) else {
            unreachable!()
        };
        h
    }
}

pub fn result<'a>(text: &'a str, id: &str, method: Method) -> Reply<'a> {
    let Incoming::Result(answer) = json::incoming(text).unwrap() else {
        panic!("{text}")
    };
    assert_eq!(answer.id, id);
    answer.decode(method).unwrap()
}
