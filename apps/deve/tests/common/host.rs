//! In-process host with a real store, engine thread and Unix endpoint.
#[path = "grant.rs"]
pub mod grant;
use grant::grant;

use super::{Fixture, WAIT, async_test};
use deve_app::{
    device::{DeviceKey, KeyStore},
    host::{self, Config, Env, Hooks, Point, Stop},
};
use deve_ledger::{
    Descriptor,
    store::{Options, Settlement, Store, codec},
};
use deve_model::{
    Frontier, OpId, SignerKey,
    json::{self, Encode, Incoming, Outgoing},
    request::RequestV1,
    wire::*,
};
use deve_protocol::{
    client::{Client, Response},
    limits::HostLimits,
};
use std::{
    env, io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    process::Command,
    sync::{Arc, mpsc},
    thread,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::oneshot,
};

// host::run requires a private umask. Re-enter this test alone, like host.rs,
// without changing the mask of concurrent tests or adding a product switch.
pub fn run(test: impl Future<Output = ()>) {
    const CHILD: &str = "deve-ipc-test";
    if env::args_os().next().as_deref() == Some(CHILD.as_ref()) {
        return async_test(test);
    }
    let current = thread::current();
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .arg0(CHILD)
        .args(["--exact", current.name().unwrap(), "--nocapture"]);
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

impl Fixture {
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
        let mut store = f.open();
        let key = codec::RequestKey {
            creating_key: f.key(),
            request_id: [1; 16],
        };
        let frame = grant(f.repo, key.creating_key, 1, Frontier::root());
        let frames = [frame.as_slice()];
        let digest = RequestV1::signed_entry(f.repo, &frames).unwrap().digest();
        let result = store
            .settle_entry(key, f.repo, digest, &frames, &|| Some(1))
            .unwrap();
        let Settlement::Receipt(receipt) = result else {
            panic!("{result:?}")
        };
        assert_eq!(receipt.state, codec::ReceiptState::Committed);
        assert_eq!(receipt.op_count, 1);
        store.close().unwrap();
        f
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
        let mut config = Config::new(self.store.clone(), self.repo, self.device.clone());
        config.runtime_dir = Some(self.run.clone());
        let mut env = Env::product().unwrap();
        configure(&mut config, &mut env);
        let (stop, rx) = oneshot::channel();
        env.stop = Stop::Channel(rx);
        let (tx, ready) = mpsc::channel();
        env.hooks = Arc::new(Ready(tx, env.hooks));
        let limits = config.limits.clone();
        let worker = thread::spawn(move || host::run(config, env));
        let host = Host {
            fixture: self,
            limits,
            stop: Some(stop),
            worker: Some(worker),
        };
        ready.recv_timeout(WAIT).expect("host readiness");
        host
    }
}

struct Ready(mpsc::Sender<()>, Arc<dyn Hooks>);
impl Hooks for Ready {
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
    fixture: &'a Fixture,
    pub limits: HostLimits,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<Result<(), host::RunError>>>,
}

impl Drop for Host<'_> {
    fn drop(&mut self) {
        let _ = self.stop.take().unwrap().send(());
        let joined = self.worker.take().unwrap().join();
        if !thread::panicking() {
            joined.unwrap().unwrap();
        }
    }
}

pub fn hello() -> Call<'static> {
    Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "ipc".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
    })
}

impl Host<'_> {
    pub async fn stream(&self) -> UnixStream {
        UnixStream::connect(self.fixture.socket()).await.unwrap()
    }

    pub async fn client(&self) -> (Client<UnixStream>, HelloResult) {
        let f = self.fixture;
        let mut c = Client::connect(self.stream().await, &self.limits, f.repo, f.instance())
            .await
            .unwrap();
        match c.call(&hello()).await.unwrap() {
            Response::Result(Reply::Hello(h)) => (c, h),
            other => panic!("expected hello, got {other:?}"),
        }
    }

    pub async fn raw(&self) -> Raw {
        let f = self.fixture;
        let mut io = self.stream().await;
        // Use the protocol's upgrade. Take over before the first call because
        // Client checks outgoing calls and discards the peer's Close reason.
        drop(
            Client::connect(&mut io, &self.limits, f.repo, f.instance())
                .await
                .unwrap(),
        );
        Raw {
            io,
            max: self.limits.wire.message_bytes as usize,
        }
    }

    pub async fn connected(&self) -> (Raw, HelloResult) {
        let mut raw = self.raw().await;
        let h = raw.hello().await;
        (raw, h)
    }
}

pub struct Raw {
    io: UnixStream,
    max: usize,
}

impl Raw {
    pub async fn send(&mut self, text: &str) {
        self.pipeline(&[text]).await;
    }

    pub async fn pipeline(&mut self, messages: &[&str]) {
        let mut bytes = Vec::new();
        for text in messages {
            bytes.reserve(text.len() + 14);
            bytes.push(0x81);
            match text.len() {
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
            bytes.extend(text.bytes().enumerate().map(|(i, b)| b ^ mask[i % 4]));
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

    async fn receive(&mut self, opcode: u8) -> Vec<u8> {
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
        assert_eq!(self.io.read(&mut [0]).await.unwrap(), 0);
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
        self.call("hello", &hello()).await;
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
