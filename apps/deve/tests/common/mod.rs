//! Shared store, product process and pipe fixtures.
/// What the CLI's suites share.
#[allow(dead_code)]
pub mod cli;
/// Hosts that are killed at a point of a commit.
#[allow(dead_code)]
pub mod doomed;
/// Hosts that a fault stops.
#[allow(dead_code)]
pub mod faults;
#[allow(dead_code)]
pub mod host;
/// The CLI, killed at a step.
#[allow(dead_code)]
pub mod killed;
/// What the suites of the root key share.
#[cfg(feature = "owner")]
#[allow(dead_code)]
pub mod owner;
#[allow(dead_code)]
pub mod pages;
/// Helpers of the read suites.
#[allow(dead_code)]
pub mod reads;
/// A client's recovery after a lost reply.
#[allow(dead_code)]
pub mod recovery;
/// What the CLI's suites put between it and a host.
#[allow(dead_code)]
pub mod relay;
/// Hosts that a test can end.
#[allow(dead_code)]
pub mod spawned;
/// What the stream suites share.
#[allow(dead_code)]
pub mod streams;
#[allow(dead_code)]
pub mod upload;
/// What the suites of the CLI's writes share.
#[allow(dead_code)]
pub mod writes;

use deve_app::device::DeviceKey;
use deve_ledger::{
    Descriptor,
    store::{Options, Store, with_repair_observer},
};
use deve_local::endpoint::SocketName;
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
    os::fd::AsRawFd,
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

/// Cargo unifies test features, so build the product separately without
/// the ledger's testkit. Share the cache, but never execute a path that a
/// later Cargo invocation in another test process can replace. The copy lives
/// in `run-<pid>` and an exit handler removes it. A process that is killed
/// leaves its directory, and the next build under the lock removes the
/// directories of processes that are gone.
pub fn deve() -> &'static Path {
    static BUILT: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();

    extern "C" fn cleanup() {
        if let Some((dir, _)) = BUILT.get() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    let (_, binary) = BUILT.get_or_init(|| {
        let target = Path::new(TEST_BUILD).ancestors().nth(2).unwrap();
        let product = target.join("product");
        fs::create_dir_all(&product).unwrap();
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(product.join("build.lock"))
            .unwrap();
        // SAFETY: lock owns the descriptor through the build and copy.
        #[allow(unsafe_code)]
        while unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
            let error = io::Error::last_os_error();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error}");
        }
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .args(["build", "--locked", "-p", "deve"])
            .env("CARGO_TARGET_DIR", &product);
        // Match the tested product without enabling testkit in it.
        if !cfg!(feature = "owner") {
            cargo.arg("--no-default-features");
        }
        let source = build_binary(cargo);
        for entry in fs::read_dir(&product).unwrap().flatten() {
            let pid = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("run-"))
                .and_then(|pid| pid.parse::<i32>().ok());
            // SAFETY: signal 0 only probes whether the process exists.
            #[allow(unsafe_code)]
            if let Some(pid) = pid
                && unsafe { libc::kill(pid, 0) } != 0
                && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let dir = product.join(format!("run-{}", std::process::id()));
        // A directory of this PID is left by a dead process that had it before.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        mode(&dir, 0o700);
        let binary = dir.join("deve");
        fs::copy(source, &binary).unwrap();
        drop(lock);
        // SAFETY: statics outlive the exit callback.
        #[allow(unsafe_code)]
        let registered = unsafe { libc::atexit(cleanup) };
        assert_eq!(registered, 0);
        (dir, binary)
    });
    binary
}

/// Run `cargo build` and return the one `deve` executable it reports. The path
/// comes from Cargo's own message, so a `build.target` setting cannot move it.
pub fn build_binary(mut cargo: Command) -> PathBuf {
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    // Diagnostics stay text on stderr; stdout is one JSON line per artifact.
    let mut build = cargo
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut paths = Vec::new();
    for line in io::BufReader::new(build.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if line.contains(r#""reason":"compiler-artifact""#)
            && line.contains(r#""kind":["bin"]"#)
            && line.contains(r#""name":"deve""#)
            && let Some((_, rest)) = line.split_once(r#""executable":""#)
        {
            let path = rest.split('"').next().unwrap();
            assert!(!path.contains('\\'), "unsupported path {path}");
            paths.push(PathBuf::from(path));
        }
    }
    let status = build.wait().unwrap();
    assert!(status.success(), "{status:?}");
    assert_eq!(paths.len(), 1, "expected one deve executable: {paths:?}");
    paths.pop().unwrap()
}

pub const WAIT: Duration = Duration::from_secs(12);
/// A hang guard for a whole async test, not a speed check. It counts blocking
/// store work, which stalls under file system load, so it is far above `WAIT`.
const DEADLINE: Duration = Duration::from_secs(60);

pub fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

/// Add an ACL entry with the system's own tool.
#[allow(dead_code)]
pub fn acl(path: &Path, rule: &str) {
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("setfacl");
    #[cfg(target_os = "linux")]
    cmd.args(["-m", rule]);
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("chmod");
    #[cfg(target_os = "macos")]
    cmd.args(["+a", &format!("everyone {rule}")]);
    let output = cmd
        .arg(path)
        .output()
        .expect("ACL tool required (chmod +a on macOS or setfacl on Linux)");
    assert!(output.status.success(), "{cmd:?} {output:?}");
}

/// Take every ACL entry away again.
#[allow(dead_code)]
pub fn no_acl(path: &Path) {
    #[cfg(target_os = "linux")]
    let (tool, option) = ("setfacl", "-b");
    #[cfg(target_os = "macos")]
    let (tool, option) = ("chmod", "-N");
    assert!(
        Command::new(tool)
            .arg(option)
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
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
        Self::empty_for(&descriptor())
    }

    /// Another repository, and another store.
    #[allow(dead_code)]
    pub fn of_another_repository() -> Self {
        let descriptor = Descriptor {
            nonce: [3; 16],
            ..descriptor()
        };
        let f = Self::empty_for(&descriptor);
        f.create_with(&descriptor, Options::default());
        f
    }

    fn empty_for(desc: &Descriptor) -> Self {
        let base = tempfile::tempdir_in("/tmp").unwrap();
        mode(base.path(), 0o700);
        let store = base.path().join("store");
        let run = base.path().join("run");
        let device = base.path().join("device");
        private(&store);
        private(&run);
        DeviceKey::open_or_create(&device).unwrap();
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
        self.create_with(&descriptor(), options);
    }

    fn create_with(&self, desc: &Descriptor, options: Options<'_>) {
        Store::create(&self.store, desc, self.repo, options, &|| Some(1))
            .unwrap()
            .close()
            .unwrap();
    }

    pub fn pin(&self) -> String {
        self.repo.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn socket(&self) -> PathBuf {
        self.run
            .join(SocketName::new(&self.device).unwrap().as_str())
    }

    /// The places. Only a command that has a state root gets one, which is not there: a
    /// test never reads the account's own.
    pub fn args(&self, cmd: &mut Command) {
        if !cmd.get_args().any(|arg| arg == "host") {
            cmd.arg("--state-dir").arg(self.base.path().join("state"));
        }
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

    #[allow(dead_code)]
    pub fn process_log(&self) -> String {
        fs::read_to_string(self.socket().with_extension("process.log")).unwrap()
    }

    pub fn log_path(&self) -> PathBuf {
        self.run
            .join(deve_local::state::name(&self.store.canonicalize().unwrap()))
            .with_extension("log")
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.log_path()).unwrap()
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

    /// Its streams are read while it runs: a full pipe would stop it.
    pub fn output(mut self, end: Instant) -> Output {
        fn all(stream: Option<impl io::Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut stream) = stream {
                    stream.read_to_end(&mut bytes).unwrap();
                }
                bytes
            })
        }
        let (out, err) = (self.child().stdout.take(), self.child().stderr.take());
        let (out, err) = (all(out), all(err));
        until(end, || self.child().try_wait().unwrap().is_some());
        Output {
            status: self.0.take().unwrap().wait().unwrap(),
            stdout: out.join().unwrap(),
            stderr: err.join().unwrap(),
        }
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

/// A real device listener with no startup store. A successful `hello`
/// is the only operation that can give this server a store.
pub fn listener(f: &Fixture) -> Running {
    let mut cmd = Command::new(deve());
    cmd.env_clear()
        .current_dir(f.base.path())
        .args(["serve", "--spawned", "--device-dir"])
        .arg(&f.device)
        .arg("--runtime-dir")
        .arg(&f.run);
    let mut host = Running::spawn(cmd);
    let rx = lines(host.child().stdout.take().unwrap());
    let line = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(json::pipe(&line).unwrap().event, PipeEvent::Ready);
    assert!(
        f.socket()
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_socket()
    );
    host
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
    ready_command(f, cmd)
}

pub fn ready_command(f: &Fixture, cmd: Command) -> Running {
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
    async_test_within(DEADLINE, task);
}

/// A heavy case names its own limit.
pub fn async_test_within(limit: Duration, task: impl Future<Output = ()>) {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            timeout(limit, task).await.expect("IPC deadline");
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
        repo: f.repo,
        instance: instance.clone(),
        descriptor: None,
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
