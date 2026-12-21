//! Shared store, product process and pipe fixtures.
use deve_app::{device::DeviceKey, endpoint::SocketName};
use deve_ledger::{
    Descriptor,
    store::{Options, Store, with_repair_observer},
};
use deve_model::{RepoId, json, wire::*};
use deve_protocol::{
    client::{Client, Response},
    limits::HostLimits,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead},
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};
use tokio::{net::UnixStream, runtime::Builder, time::timeout};

const TEST_BUILD: &str = env!("CARGO_BIN_EXE_deve");

/// The product's binary, built by its own invocation. Cargo unifies features
/// across a test build, so the binary it makes for the tests may carry the
/// ledger's `testkit`. Built once per test process, into a directory of its
/// own under the target directory, where a later run finds it fresh.
pub fn deve() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        // <target>/<profile>/deve
        let target = Path::new(TEST_BUILD).ancestors().nth(2).unwrap();
        let product = target.join("product");
        let status = Command::new(env!("CARGO"))
            .args(["build", "--locked", "-p", "deve"])
            .env("CARGO_TARGET_DIR", &product)
            .status()
            .unwrap();
        assert!(status.success(), "{status:?}");
        product.join("debug/deve")
    })
}
pub const WAIT: Duration = Duration::from_secs(12);

pub fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

pub fn private(path: &Path) {
    fs::create_dir(path).unwrap();
    mode(path, 0o700);
}

pub struct Fixture {
    pub base: tempfile::TempDir,
    pub repo: RepoId,
    pub store: PathBuf,
    pub device: PathBuf,
    pub run: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let f = Self::empty();
        // Force a durable raise on open so an abort can be detected on reopen.
        let mut options = Options::default();
        options.limits.chars -= 1;
        f.create(options);
        f
    }

    pub fn empty() -> Self {
        let base = tempfile::tempdir_in("/tmp").unwrap();
        mode(base.path(), 0o700);
        let store = base.path().join("store");
        let run = base.path().join("run");
        let device = base.path().join("device");
        private(&store);
        private(&run);
        DeviceKey::open_or_create(&device).unwrap();
        let desc = descriptor();
        let repo = deve_ledger::repo_id(&desc.root_key, &desc.nonce);
        Self {
            base,
            repo,
            store,
            device,
            run,
        }
    }

    pub fn create(&self, options: Options<'_>) {
        Store::create(&self.store, &descriptor(), self.repo, options, &|| Some(1))
            .unwrap()
            .close()
            .unwrap();
    }

    pub fn pin(&self) -> String {
        self.repo.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn socket(&self) -> PathBuf {
        self.run
            .join(SocketName::new(self.repo, &self.store).unwrap().as_str())
    }

    pub fn args(&self, cmd: &mut Command) {
        cmd.arg("--store")
            .arg(&self.store)
            .arg("--repo")
            .arg(self.pin())
            .arg("--device-dir")
            .arg(&self.device)
            .arg("--runtime-dir")
            .arg(&self.run);
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(deve());
        cmd.args(args);
        self.args(&mut cmd);
        cmd
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.socket().with_extension("log")).unwrap()
    }

    pub fn closed(&self) {
        assert!(!self.socket().try_exists().unwrap());
        let log = self.log();
        assert!(
            log.lines().last().unwrap().starts_with("closed ms="),
            "{log}"
        );
        with_repair_observer(
            |_| panic!("unexpected repair after shutdown"),
            || Store::open(&self.store, self.repo, Options::default(), &|| Some(2)),
        )
        .unwrap()
        .close()
        .unwrap();
    }
}

// The process receives only a repository pin, a device and an existing store.
// The descriptor carries only a public key. There is no owner file.
pub fn descriptor() -> Descriptor {
    Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    }
}

pub struct Running(Option<Child>);

impl Running {
    pub fn spawn(mut cmd: Command) -> Self {
        Self(Some(
            cmd.stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        ))
    }

    pub fn child(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }

    pub fn output(mut self, end: Instant) -> Output {
        until(end, || self.child().try_wait().unwrap().is_some());
        self.0.take().unwrap().wait_with_output().unwrap()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn until(end: Instant, mut done: impl FnMut() -> bool) {
    while !done() {
        assert!(Instant::now() < end, "process deadline exceeded");
        thread::sleep(Duration::from_millis(5));
    }
}

pub fn failed(cmd: Command) -> (String, Vec<PipeEvent>) {
    let out = Running::spawn(cmd).output(Instant::now() + WAIT);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let events = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|line| json::pipe(line).unwrap().event)
        .collect();
    (String::from_utf8(out.stderr).unwrap(), events)
}

pub fn hashes(dir: &Path) -> BTreeMap<PathBuf, [u8; 32]> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            (path, Sha256::digest(bytes).into())
        })
        .collect()
}

pub fn ready(f: &Fixture, binary: &Path) -> Running {
    let mut cmd = Command::new(binary);
    cmd.env_clear()
        .current_dir(f.base.path())
        .args(["host", "--spawned"]);
    f.args(&mut cmd);
    // SAFETY: only change the new process, using the async-signal-safe umask.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            libc::umask(0);
            Ok(())
        });
    }
    let mut host = Running::spawn(cmd);
    let stdout = host.child().stdout.take().unwrap();
    let rx = lines(stdout);
    for event in [PipeEvent::Opening, PipeEvent::Ready] {
        let line = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(json::pipe(&line).unwrap().event, event);
    }
    let meta = f.socket().symlink_metadata().unwrap();
    assert!(meta.file_type().is_socket());
    assert_eq!(meta.mode() & 0o777, 0o700);
    host
}

pub fn lines(stdout: std::process::ChildStdout) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in io::BufReader::new(stdout).lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    rx
}

pub fn async_test(task: impl Future<Output = ()>) {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            timeout(WAIT, task).await.expect("IPC deadline");
        });
}

pub async fn status(f: &Fixture) -> (Client<UnixStream>, UnixStream) {
    check_status(f, RepoState::Uninitialized).await
}

pub async fn check_status(f: &Fixture, expected: RepoState) -> (Client<UnixStream>, UnixStream) {
    let raw = std::os::unix::net::UnixStream::connect(f.socket()).unwrap();
    raw.set_nonblocking(true).unwrap();
    let tap = UnixStream::from_std(raw.try_clone().unwrap()).unwrap();
    let io = UnixStream::from_std(raw).unwrap();
    let instance = Bytes(
        f.store
            .canonicalize()
            .unwrap()
            .as_os_str()
            .as_bytes()
            .to_vec(),
    );
    let mut client = Client::connect(io, &HostLimits::default(), f.repo, instance.clone())
        .await
        .unwrap();
    let hello = Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "entry".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
    });
    let Response::Result(Reply::Hello(h)) = client.call(&hello).await.unwrap() else {
        panic!("expected hello")
    };
    assert_eq!((h.repo, &h.instance), (f.repo, &instance));
    let Response::Result(Reply::RepoStatus(s)) =
        client.call(&Call::RepoStatus(Empty {})).await.unwrap()
    else {
        panic!("expected repo.status")
    };
    assert_eq!((s.repo, &s.instance), (f.repo, &instance));
    assert_eq!(s.state, expected);
    assert_eq!(s.readable_versions, [1]);
    (client, tap)
}
