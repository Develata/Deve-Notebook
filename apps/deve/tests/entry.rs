//! P6 part 3: real process entry, launcher and host on the local filesystem.
#![cfg(unix)]

use deve_app::{device::DeviceKey, endpoint::SocketName};
use deve_ledger::{
    Descriptor,
    store::{Options, Store, with_repair_observer},
};
use deve_model::{RepoId, code::Code, json, wire::*};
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
        fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, net::UnixStream, runtime::Builder, time::timeout};

const DEVE: &str = env!("CARGO_BIN_EXE_deve");
const WAIT: Duration = Duration::from_secs(12);

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

fn private(path: &Path) {
    fs::create_dir(path).unwrap();
    mode(path, 0o700);
}

struct Fixture {
    base: tempfile::TempDir,
    repo: RepoId,
    store: PathBuf,
    device: PathBuf,
    run: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let f = Self::empty();
        // Force a durable raise on open so an abort can be detected on reopen.
        let mut options = Options::default();
        options.limits.chars -= 1;
        f.create(options);
        f
    }

    fn empty() -> Self {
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

    fn create(&self, options: Options<'_>) {
        Store::create(&self.store, &descriptor(), self.repo, options, &|| Some(1))
            .unwrap()
            .close()
            .unwrap();
    }

    fn pin(&self) -> String {
        self.repo.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn socket(&self) -> PathBuf {
        self.run
            .join(SocketName::new(self.repo, &self.store).unwrap().as_str())
    }

    fn args(&self, cmd: &mut Command) {
        cmd.arg("--store")
            .arg(&self.store)
            .arg("--repo")
            .arg(self.pin())
            .arg("--device-dir")
            .arg(&self.device)
            .arg("--runtime-dir")
            .arg(&self.run);
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(DEVE);
        cmd.args(args);
        self.args(&mut cmd);
        cmd
    }

    fn log(&self) -> String {
        fs::read_to_string(self.socket().with_extension("log")).unwrap()
    }

    fn closed(&self) {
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
fn descriptor() -> Descriptor {
    Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    }
}

struct Running(Option<Child>);

impl Running {
    fn spawn(mut cmd: Command) -> Self {
        Self(Some(
            cmd.stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        ))
    }

    fn child(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }

    fn output(mut self, end: Instant) -> Output {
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

fn until(end: Instant, mut done: impl FnMut() -> bool) {
    while !done() {
        assert!(Instant::now() < end, "process deadline exceeded");
        thread::sleep(Duration::from_millis(5));
    }
}

fn failed(cmd: Command) -> (String, Vec<PipeEvent>) {
    let out = Running::spawn(cmd).output(Instant::now() + WAIT);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let events = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|line| json::pipe(line).unwrap().event)
        .collect();
    (String::from_utf8(out.stderr).unwrap(), events)
}

fn hashes(dir: &Path) -> BTreeMap<PathBuf, [u8; 32]> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            (path, Sha256::digest(bytes).into())
        })
        .collect()
}

fn refused(f: &Fixture, reason: EndpointReason) {
    let store = hashes(&f.store);
    let keys = hashes(&f.device);
    let (line, events) = failed(f.command(&["host"]));
    assert!(events.is_empty());
    assert_eq!(line.lines().count(), 1);
    assert!(
        line.contains(&format!("EndpointRefused:{reason:?}")),
        "{line}"
    );
    assert!(line.contains(f.run.to_str().unwrap()), "{line}");
    assert!(line.contains("--runtime-dir"));
    #[cfg(target_os = "macos")]
    assert!(line.contains("chmod -N"));
    #[cfg(target_os = "linux")]
    assert!(line.contains("setfacl -b -k"));
    let (stderr, events) = failed(f.command(&["host", "--spawned"]));
    assert!(stderr.is_empty());
    let [PipeEvent::Failed(error)] = &events[..] else {
        panic!("must refuse before opening: {events:?}")
    };
    assert_eq!(error.code, Code::EndpointRefused);
    assert_eq!(error.detail.reason, Some(reason.clone()));
    let path = &error.detail.path.as_ref().unwrap().0;
    if reason == EndpointReason::Io {
        assert_eq!(error.detail.errno, Some(libc::EACCES as u32));
        assert!(line.contains(&format!("errno={}", libc::EACCES)));
    }
    if reason == EndpointReason::TooLong {
        assert!(line.contains(&format!("{} bytes, limit 103", path.len())));
    } else {
        assert_eq!(path, f.run.as_os_str().as_bytes());
    }
    assert_eq!(hashes(&f.store), store);
    assert_eq!(hashes(&f.device), keys);
    if reason != EndpointReason::Io {
        assert!(!f.socket().try_exists().unwrap_or_else(|e| {
            assert_eq!(e.kind(), io::ErrorKind::NotADirectory);
            false
        }));
        assert!(!f.socket().with_extension("log").exists());
    }
    if f.run.is_dir() && f.run.starts_with(f.base.path()) {
        assert_eq!(fs::read_dir(&f.run).unwrap().count(), 0);
    }
}

#[test]
fn cli_runtime_dir() {
    let mut f = Fixture::new();
    let run = f.run.clone();
    f.run = f.base.path().join("missing");
    refused(&f, EndpointReason::Missing);
    assert!(!f.run.exists());
    fs::write(&f.run, b"untouched").unwrap();
    refused(&f, EndpointReason::NotADirectory);
    assert_eq!(fs::read(&f.run).unwrap(), b"untouched");
    f.run = f.base.path().join("link");
    symlink(&run, &f.run).unwrap();
    refused(&f, EndpointReason::NotADirectory);
    f.run = "/usr".into();
    refused(&f, EndpointReason::Owner);
    f.run = run;
    mode(&f.run, 0o755);
    refused(&f, EndpointReason::Mode);
    let parent = f.base.path().join("parent");
    private(&parent);
    f.run = parent.join("run");
    private(&f.run);
    mode(&parent, 0o600);
    refused(&f, EndpointReason::Io);
    mode(&parent, 0o700);
    assert_eq!(fs::read_dir(&f.run).unwrap().count(), 0);

    f.run = f.base.path().join("x".repeat(72));
    private(&f.run);
    refused(&f, EndpointReason::TooLong);
    let (line, _) = failed(f.command(&["repo", "status"]));
    assert!(
        line.contains("EndpointRefused:TooLong")
            && line.contains("limit 103")
            && line.contains("--runtime-dir"),
        "{line}"
    );
}

fn acl(path: &Path, rule: &str) {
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

#[test]
fn cli_runtime_acl() {
    #[cfg(target_os = "macos")]
    let rules = ["deny delete_child", "deny write,file_inherit,only_inherit"];
    #[cfg(target_os = "linux")]
    let rules = ["u:0:---,m::---", "d:u::r-x,d:g::---,d:o::---"];
    for rule in rules {
        let f = Fixture::new();
        acl(&f.run, rule);
        assert_eq!(f.run.metadata().unwrap().mode() & 0o777, 0o700);
        refused(&f, EndpointReason::Acl);
    }
    let mut f = Fixture::new();
    #[cfg(target_os = "macos")]
    acl(
        &f.run,
        "deny write,file_inherit,directory_inherit,only_inherit",
    );
    #[cfg(target_os = "linux")]
    acl(&f.run, "d:u::rwx,d:g::---,d:o::---");
    f.run.push("inherited");
    private(&f.run);
    refused(&f, EndpointReason::Acl);
}

#[test]
fn cli_start_refused() {
    for code in [
        Code::DeviceKeyUnavailable,
        Code::StoreMissing,
        Code::PinMismatch,
        Code::LimitsLowered,
        Code::SchemaUnsupported,
    ] {
        let mut f = Fixture::empty();
        let mut options = Options::default();
        if code == Code::LimitsLowered {
            options.limits.events += 1;
        }
        if code != Code::StoreMissing {
            f.create(options);
        }
        let ledger = f.store.join("ledger.redb");
        match code {
            Code::DeviceKeyUnavailable => {
                f.device = f.base.path().join("empty");
                private(&f.device);
            }
            Code::PinMismatch => f.repo.0[0] ^= 1,
            Code::SchemaUnsupported => {
                let db = redb::Database::open(&ledger).unwrap();
                let txn = db.begin_write().unwrap();
                let meta = redb::TableDefinition::<&[u8], &[u8]>::new("meta");
                txn.open_table(meta)
                    .unwrap()
                    .insert(b"schema".as_slice(), [1, 0, 0, 0, 42].as_slice())
                    .unwrap();
                txn.commit().unwrap();
                db.close().unwrap();
            }
            _ => (),
        }
        let keys = hashes(&f.device);
        let inode = || ledger.metadata().ok().map(|m| m.ino());
        let before = inode();
        let (line, events) = failed(f.command(&["repo", "status"]));
        assert!(events.is_empty());
        assert_eq!(line.lines().count(), 1);
        assert!(line.starts_with(code.name()), "{code:?} {line}");
        if code == Code::SchemaUnsupported {
            assert!(line.contains("found=42"));
        }
        assert!(!f.socket().try_exists().unwrap());
        assert_eq!(fs::read_dir(&f.run).unwrap().count(), 0);
        assert_eq!(hashes(&f.device), keys);
        assert_eq!(inode(), before);
    }
}

#[test]
fn cli_child_cause() {
    let mut f = Fixture::empty();
    let parent = f.store.clone();
    f.store.push("denied");
    private(&f.store);
    mode(&parent, 0o600);
    let (line, events) = failed(f.command(&["repo", "status"]));
    let (manual, _) = failed(f.command(&["host"]));
    let (child, reports) = failed(f.command(&["host", "--spawned"]));
    mode(&parent, 0o700);
    let cause = format!(
        "deve host: store canonicalize: PermissionDenied (errno {})\n",
        libc::EACCES
    );
    assert_eq!(child, cause);
    assert_eq!(manual, cause);
    assert_eq!(line, format!("StoreIo\n  {cause}"));
    assert!(events.is_empty());
    let [PipeEvent::Failed(failure)] = &reports[..] else {
        panic!("{reports:?}")
    };
    assert_eq!(failure.code, Code::StoreIo);
    use deve_model::json::Encode;
    assert_eq!(failure.detail.to_json(), "{}");
}

fn signal(pid: i32, sig: i32) {
    assert!(pid > 1);
    // SAFETY: only target the child, or the verified peer on our private socket.
    #[allow(unsafe_code)]
    let rc = unsafe { libc::kill(pid, sig) };
    assert_eq!(rc, 0, "{}", io::Error::last_os_error());
}

fn ready(f: &Fixture, binary: &Path) -> Running {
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
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in io::BufReader::new(stdout).lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    for event in [PipeEvent::Opening, PipeEvent::Ready] {
        let line = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(json::pipe(&line).unwrap().event, event);
    }
    let meta = f.socket().symlink_metadata().unwrap();
    assert!(meta.file_type().is_socket());
    assert_eq!(meta.mode() & 0o777, 0o700);
    host
}

fn async_test(task: impl Future<Output = ()>) {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            timeout(WAIT, task).await.expect("IPC deadline");
        });
}

async fn status(f: &Fixture) -> (Client<UnixStream>, UnixStream) {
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
    assert!(matches!(
        client.call(&hello).await.unwrap(),
        Response::Result(Reply::Hello(_))
    ));
    let Response::Result(Reply::RepoStatus(s)) =
        client.call(&Call::RepoStatus(Empty {})).await.unwrap()
    else {
        panic!("expected repo.status")
    };
    assert_eq!((s.repo, &s.instance), (f.repo, &instance));
    assert_eq!(s.state, RepoState::Uninitialized);
    assert_eq!(s.readable_versions, [1]);
    (client, tap)
}

fn stop(f: &Fixture, mut host: Running, sig: i32, connected: bool) {
    async_test(async {
        let (client, mut tap) = status(f).await;
        let pid = host.child().id() as i32;
        if connected {
            signal(pid, sig);
            let mut close = Vec::new();
            tap.read_to_end(&mut close).await.unwrap();
            assert_eq!(close, [0x88, 2, 0x03, 0xe9], "Close 1001");
            drop(client);
        } else {
            drop((client, tap));
            signal(pid, sig);
        }
    });
    let output = host.output(Instant::now() + WAIT);
    assert!(output.status.success(), "{output:?}");
    f.closed();
}

#[test]
fn ipc_signal_shutdown() {
    for (sig, connected) in [
        (libc::SIGTERM, false),
        (libc::SIGINT, false),
        (libc::SIGHUP, false),
        (libc::SIGTERM, true),
    ] {
        let f = Fixture::new();
        stop(&f, ready(&f, Path::new(DEVE)), sig, connected);
    }
}

#[test]
fn ready_requires_publication() {
    let f = Fixture::new();
    fs::write(f.socket(), b"occupied").unwrap();
    let (_, events) = failed(f.command(&["host", "--spawned"]));
    assert!(
        matches!(&events[..], [PipeEvent::Opening, PipeEvent::Failed(e)]
        if e.detail.reason == Some(EndpointReason::NameInUse)),
        "{events:?}"
    );
    assert_eq!(fs::read(f.socket()).unwrap(), b"occupied");
}

fn hung_up(pipe: &impl std::os::fd::AsRawFd) -> bool {
    let mut poll = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one live pollfd, no timeout.
    #[allow(unsafe_code)]
    unsafe {
        libc::poll(&mut poll, 1, 0) == 1 && poll.revents & libc::POLLHUP != 0
    }
}

#[test]
fn spawned_survives_closed_stderr() {
    let f = Fixture::new();
    let mut host = ready(&f, Path::new(DEVE));
    let stderr = host.child().stderr.take().unwrap();
    // A nonblocking read at ready must see EOF, even with the host alive.
    let detached = hung_up(&stderr);
    drop(stderr);
    // The first connection emits a log diagnostic after the read end closes.
    // A second complete session proves the listener and engine both survived.
    async_test(async {
        drop(status(&f).await);
    });
    assert!(host.child().try_wait().unwrap().is_none());
    assert!(f.log().contains("connected id=1"));
    stop(&f, host, libc::SIGTERM, true);
    assert!(detached, "fd 2 still points at the launcher's pipe");
}

#[test]
fn ipc_server_build_host() {
    let target = tempfile::tempdir().unwrap();
    let cargo = |action: &str| {
        let mut cmd = Command::new(env!("CARGO"));
        cmd.args([action, "--locked", "-p", "deve", "--no-default-features"])
            .env("CARGO_TARGET_DIR", target.path());
        cmd
    };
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
    assert!(cargo("build").status().unwrap().success());
    let f = Fixture::new();
    let binary = target.path().join("debug/deve");
    stop(&f, ready(&f, &binary), libc::SIGTERM, false);
    // Part 4 must dispatch a command, signed entry and read to close this row.
}

#[test]
fn cli_spawn_race() {
    for _ in 0..3 {
        let f = Fixture::new();
        let end = Instant::now() + WAIT;
        let (read, release) = io::pipe().unwrap();
        let mut clients = Vec::new();
        let mut families = Vec::new();
        for i in 0..8 {
            let mut cmd = Command::new("/bin/sh");
            cmd.args([
                "-ec",
                r#": > "$1"; shift; read -r go || :; exec "$@""#,
                "sh",
            ])
            .arg(f.base.path().join(i.to_string()))
            .args([DEVE, "repo", "status"])
            .stdin(read.try_clone().unwrap());
            f.args(&mut cmd);
            // A CLI can get hello from the winner before its own child
            // reaches the store. Keep an independent lifetime pipe open in
            // that CLI and any descendant, including after setsid.
            use std::os::fd::AsRawFd;
            let (family, writer) = io::pipe().unwrap();
            families.push(family);
            // SAFETY: fcntl is async-signal-safe. Only clear CLOEXEC on
            // this child's copy of the owned writer, before the first exec.
            #[allow(unsafe_code)]
            unsafe {
                cmd.pre_exec(move || {
                    if libc::fcntl(writer.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            clients.push(Running::spawn(cmd));
        }
        until(end, || {
            (0..8).all(|i| f.base.path().join(i.to_string()).exists())
        });
        drop(release); // EOF releases all eight blocked processes.
        let outputs: Vec<_> = clients.into_iter().map(|child| child.output(end)).collect();
        // Stopping the winner earlier would let a late loser take over.
        until(end, || {
            families.iter().filter(|p| !hung_up(*p)).count() <= 1
        });
        assert_eq!(families.iter().filter(|p| !hung_up(*p)).count(), 1);
        async_test(async {
            let stream = UnixStream::connect(f.socket()).await.unwrap();
            let peer = stream.peer_cred().unwrap();
            assert_eq!(peer.uid(), f.run.metadata().unwrap().uid());
            let pid = peer.pid().unwrap();
            let log = f.log();
            let logs: Vec<_> = fs::read_dir(&f.run)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|s| s == "log"))
                .collect();
            signal(pid, libc::SIGTERM);
            assert_eq!(logs, [f.socket().with_extension("log")]);
            assert_eq!(log.lines().filter(|l| *l == "ready").count(), 1);
        });
        until(end, || families.iter().all(hung_up));
        f.closed();
        let expected = format!(
            "repo: {}\ninstance: {}\nstate: uninitialized\nreadable_versions: [1]\n",
            f.pin(),
            f.store.canonicalize().unwrap().display()
        );
        for out in outputs {
            assert!(out.status.success(), "{out:?}");
            assert!(out.stderr.is_empty(), "{out:?}");
            assert_eq!(out.stdout, expected.as_bytes());
        }
    }
}

#[test]
fn entry_arguments() {
    let out = Command::new(DEVE).arg("recover").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8(out.stderr).unwrap().contains("part 8"));
    let f = Fixture::new();
    let out = f
        .command(&["repo", "status"])
        .arg("--spawned")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let mut cmd = f.command(&["repo", "status"]);
    cmd.args(["--deadline-ms", "0"]);
    assert_eq!(failed(cmd).0, "HostStartTimeout: NoProgress\n");
}

#[test]
fn manual_host_and_locked_start() {
    let mut f = Fixture::new();
    let mut host = Running::spawn(f.command(&["host"]));
    let log = f.socket().with_extension("log");
    until(Instant::now() + WAIT, || {
        fs::read_to_string(&log).is_ok_and(|s| s.lines().next() == Some("ready"))
    });
    // Contact the existing host, then try the same store via a second
    // runtime directory. There the only possible child report is StoreLocked.
    let out = Running::spawn(f.command(&["repo", "status"])).output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    let original = f.run.clone();
    f.run = f.base.path().join("other");
    private(&f.run);
    let mut cmd = f.command(&["repo", "status"]);
    cmd.args(["--deadline-ms", "1500"]);
    let (line, events) = failed(cmd);
    assert_eq!(line, "StoreLocked\n");
    assert!(events.is_empty());
    assert_eq!(fs::read_dir(&f.run).unwrap().count(), 0);
    f.run = original;
    signal(host.child().id() as i32, libc::SIGTERM);
    let out = host.output(Instant::now() + WAIT);
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{out:?}"
    );
    f.closed();
}
