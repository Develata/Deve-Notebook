//! P6 part 3. Faults live in this test executable, never in the CLI.
#![cfg(unix)]

mod common;
use common::*;
use deve_app::host::{self, Env, Hooks, Point, Stop};
use deve_ledger::store::{
    CrashEvent, LockFault, Options, Store, with_crash_observer, with_repair_observer,
};
use deve_local::launch;
use deve_model::{code::Code, json, wire::*};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt, symlink},
        net::{UnixListener, UnixStream},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

fn config(store: PathBuf, device: PathBuf, run: PathBuf) -> host::Config {
    let d = descriptor();
    let mut cfg = host::Config::new(store, deve_ledger::repo_id(&d.root_key, &d.nonce), device);
    cfg.runtime_dir = Some(run);
    cfg
}

fn command(f: &Fixture, role: &str) -> Command {
    let mut cmd = Command::new(env::current_exe().unwrap());
    cmd.args(["--ignored", "--exact", "host_child", "--nocapture"])
        .env("ROW_ROLE", role)
        .env("ROW_STORE", &f.store)
        .env("ROW_DEVICE", &f.device)
        .env("ROW_RUN", &f.run)
        .stdin(Stdio::piped());
    // SAFETY: change only the child's inherited mask, before exec.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            libc::umask(0o777);
            Ok(())
        });
    }
    cmd
}

fn barrier(name: &str) {
    println!("@{name}");
    io::stdout().flush().unwrap();
    io::stdin().read_exact(&mut [0]).unwrap();
}

struct Hold(Point);
impl Hooks for Hold {
    fn reached(&self, p: Point) {
        if p == self.0 {
            barrier(&format!("{p:?}"));
        }
    }
}

struct Waiter(PathBuf);
impl Hooks for Waiter {
    fn reached(&self, point: Point) {
        if point == Point::Opening {
            // The two ledger observers replace the same TLS scope. Keep the
            // repair observer and independently prove contention on this inode.
            let lock = fs::File::open(self.0.join(".ledger.redb.lock")).unwrap();
            assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
            println!("@contended");
        }
    }
}

fn path_var(key: &str) -> PathBuf {
    env::var_os(key).expect(key).into()
}

#[test]
#[ignore = "re-executed host with a private umask"]
fn host_child() {
    let Ok(role) = env::var("ROW_ROLE") else {
        return;
    };
    // SAFETY: dedicated process, before host startup or any file creation.
    #[allow(unsafe_code)]
    unsafe {
        assert_eq!(libc::umask(0o077), 0o777);
    }
    println!(); // end libtest's prefix before the first pipe event
    let mut cfg = config(
        path_var("ROW_STORE"),
        path_var("ROW_DEVICE"),
        path_var("ROW_RUN"),
    );
    let mut services = Env::product().unwrap();
    services.pipe = Some(Box::new(io::stdout()));
    let (_stop, rx) = tokio::sync::oneshot::channel();
    services.stop = Stop::Channel(rx);
    match role.as_str() {
        "built" => services.hooks = Arc::new(Hold(Point::EngineBuilt)),
        "published" => services.hooks = Arc::new(Hold(Point::Published)),
        "ready" => services.hooks = Arc::new(Hold(Point::Ready)),
        "waiter" => services.hooks = Arc::new(Waiter(cfg.initial.as_ref().unwrap().store.clone())),
        "lock" => services.options.lock_fault = Some(LockFault::Lock),
        "unlock" => services.options.lock_fault = Some(LockFault::Unlock),
        "stale" => services.before_unlink = Box::new(|| barrier("unlink")),
        "retry" => services.hooks = Arc::new(Opening),
        "peer" => services.peer_uid = |s| Ok(s.peer_cred()?.uid().wrapping_add(1)),
        "idle" => {
            cfg.spawned = true;
            assert_eq!(cfg.idle, Duration::from_secs(600));
            services.runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()
                .unwrap();
            services.hooks = Arc::new(Hold(Point::IdleExpired));
        }
        "open" | "plain" | "filesystem" => (),
        _ => panic!("unknown host role {role}"),
    }
    services.opening_scope = Some(Box::new(move |run| match role.as_str() {
        "open" => with_crash_observer(
            |event| match event {
                CrashEvent::Barrier {
                    site: "publication_lock",
                    phase: "before",
                    ..
                } => barrier("publication_lock"),
                CrashEvent::Barrier {
                    site: "redb_open",
                    phase: "before",
                    ..
                } => barrier("redb_open"),
                _ => (),
            },
            false,
            run,
        ),
        "waiter" => with_repair_observer(|_| println!("@repair"), run),
        "lock" | "unlock" | "filesystem" => with_crash_observer(
            |event| {
                if let CrashEvent::Barrier { site, phase, .. } = event {
                    assert!(
                        !matches!(
                            (site, phase),
                            ("lock_probe" | "redb_open", "after")
                                | (
                                    "write"
                                        | "header_with_magic"
                                        | "header_without_magic"
                                        | "set_len",
                                    _
                                )
                        ),
                        "unsafe open reached {site}.{phase}"
                    );
                }
            },
            false,
            run,
        ),
        _ => run(),
    }));
    match host::run(cfg, services) {
        Err(host::RunError::Start { .. }) => std::process::exit(1),
        other => other.unwrap(),
    }
}

struct Host {
    process: Running,
    pipe: mpsc::Receiver<String>,
}
impl Host {
    fn start(f: &Fixture, role: &str) -> Self {
        let mut process = Running::spawn(command(f, role));
        let pipe = lines(process.child().stdout.take().unwrap());
        let host = Self { process, pipe };
        assert_eq!(host.event(), PipeEvent::Opening);
        host
    }
    fn next(&self) -> String {
        loop {
            let line = self
                .pipe
                .recv_timeout(WAIT)
                .expect("host pipe deadline or premature exit");
            if line.starts_with(['{', '@']) {
                return line;
            }
        }
    }
    fn event(&self) -> PipeEvent {
        json::pipe(&self.next()).unwrap().event
    }
    fn release(&mut self) {
        self.process
            .child()
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"+")
            .unwrap();
    }
    fn kill(mut self) {
        self.process.child().kill().unwrap();
        assert_eq!(
            self.process.child().wait().unwrap().signal(),
            Some(libc::SIGKILL)
        );
    }
    fn serves(&self, f: &Fixture) {
        assert_eq!(self.event(), PipeEvent::Ready);
        async_test(async {
            drop(status(f).await);
        });
    }
    fn failed(self, code: Code) -> StartDetail {
        let PipeEvent::Failed(error) = self.event() else {
            panic!("expected failed {code:?}")
        };
        assert_eq!(error.code, code);
        let out = self.process.output(Instant::now() + WAIT);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        error.detail
    }
}

fn empty(dir: &Path) {
    assert_eq!(
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| !e
                .as_ref()
                .unwrap()
                .file_name()
                .as_encoded_bytes()
                .ends_with(b".process.log"))
            .count(),
        0,
        "unexpected socket or log in {dir:?}"
    );
}

#[test]
fn ipc_host_lock_before_endpoint() {
    let mut f = Fixture::new();
    let mut first = Host::start(&f, "built");
    assert_eq!(first.next(), "@EngineBuilt");
    empty(&f.run);
    let original = std::mem::replace(&mut f.run, f.base.path().join("other"));
    private(&f.run);
    let (_, events) = failed(f.command(&["host", "--spawned"]));
    assert_eq!(
        events,
        [PipeEvent::Failed(StartFailure::new(Code::DeviceLocked))]
    );
    for retry in [false, true] {
        locked_launch(&f, retry);
    }
    empty(&f.run);
    f.run = original;
    first.release();
    first.serves(&f);
}

#[test]
fn ipc_host_lock_takeover() {
    let mut f = Fixture::new();
    // The initial limits force a real commit. Killing before redb_open alone
    // would leave a clean file and never exercise the repair callback.
    let dirty = Host::start(&f, "built");
    assert_eq!(dirty.next(), "@EngineBuilt");
    dirty.kill();
    let mut opener = Host::start(&f, "open");
    assert_eq!(opener.next(), "@publication_lock");
    opener.release();
    assert_eq!(opener.next(), "@redb_open");
    empty(&f.run);
    // A second device competes for redb independently of the first election.
    another_device(&mut f);
    let waiter = Host::start(&f, "waiter");
    assert_eq!(waiter.next(), "@contended");
    opener.kill();
    assert_eq!(waiter.next(), "@repair");
    let mut line = waiter.next();
    while line == "@repair" {
        line = waiter.next();
    }
    assert_eq!(json::pipe(&line).unwrap().event, PipeEvent::Ready);
    async_test(async {
        drop(status(&f).await);
    });
}

fn unsupported(f: &Fixture, role: &str) {
    let files = hashes(&f.store);
    Host::start(f, role).failed(Code::LocksUnsupported);
    assert_eq!(hashes(&f.store), files);
    empty(&f.run);
}

#[test]
fn ipc_locks_unsupported() {
    let f = Fixture::new();
    for role in ["lock", "unlock"] {
        unsupported(&f, role);
    }
}

#[test]
#[ignore = "requires DEVE_NOLOCK_DIR on a filesystem refusing OFD and flock"]
fn ipc_locks_unsupported_real_filesystem() {
    let root = env::var_os("DEVE_NOLOCK_DIR")
        .expect("set DEVE_NOLOCK_DIR to a writable directory refusing both OFD locks and flock");
    let mut f = Fixture::new();
    let copy = tempfile::tempdir_in(root).unwrap();
    for name in ["ledger.redb", ".ledger.redb.lock"] {
        fs::copy(f.store.join(name), copy.path().join(name)).unwrap();
    }
    f.store = copy.path().to_owned();
    probe_locks(&f.store.join("ledger.redb"));
    unsupported(&f, "filesystem");
}

fn probe_locks(path: &Path) {
    use std::os::fd::AsRawFd;
    let file = fs::File::options()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    // SAFETY: zero start and length cover the file, the descriptor is live,
    // and F_OFD_SETLK takes a pointer to the platform's flock.
    #[allow(unsafe_code)]
    let ofd = unsafe {
        let mut lock: libc::flock = std::mem::zeroed();
        lock.l_type = libc::F_WRLCK as _;
        lock.l_whence = libc::SEEK_SET as _;
        (libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) < 0).then(io::Error::last_os_error)
    };
    drop(file);
    let file = fs::File::options()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let flock = file.try_lock();
    let unsupported = |e: &io::Error| {
        matches!(
            e.raw_os_error(),
            Some(libc::EINVAL | libc::ENOTSUP | libc::ENOSYS)
        ) || e.raw_os_error() == Some(libc::EOPNOTSUPP)
    };
    assert!(
        ofd.as_ref().is_some_and(unsupported)
            && matches!(&flock,Err(fs::TryLockError::Error(e)) if unsupported(e)),
        "NOT TESTED: need both locks unsupported at {path:?}, OFD error={ofd:?}, flock={flock:?}"
    );
}

fn identity(path: &Path) -> (u64, u64) {
    let m = path.symlink_metadata().unwrap();
    (m.dev(), m.ino())
}
fn name_in_use(host: Host) {
    assert_eq!(
        host.failed(Code::EndpointRefused).reason,
        Some(EndpointReason::NameInUse)
    );
}

#[test]
fn ipc_stale_socket() {
    let f = Fixture::new();
    let path = f.socket();
    let first = Host::start(&f, "published");
    assert_eq!(first.next(), "@Published");
    let m = path.symlink_metadata().unwrap();
    assert!(m.file_type().is_socket());
    assert_eq!(m.mode() & 0o777, 0o700);
    first.kill();
    assert_eq!(
        UnixStream::connect(&path).unwrap_err().raw_os_error(),
        Some(libc::ECONNREFUSED)
    );
    let mut next = Host::start(&f, "stale");
    assert_eq!(next.next(), "@unlink");
    assert_eq!(identity(&path), (m.dev(), m.ino()));
    next.release();
    next.serves(&f);
    next.kill();
    fs::remove_file(&path).unwrap();

    fs::write(&path, b"keep").unwrap();
    let id = identity(&path);
    name_in_use(Host::start(&f, "plain"));
    assert_eq!(identity(&path), id);
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    fs::remove_file(&path).unwrap();

    let live = UnixListener::bind(&path).unwrap();
    let id = identity(&path);
    name_in_use(Host::start(&f, "plain"));
    assert_eq!(identity(&path), id);
    live.set_nonblocking(true).unwrap();
    drop(live.accept().unwrap()); // host's stale probe
    let _client = UnixStream::connect(&path).unwrap();
    drop(live.accept().unwrap());
    drop(live);

    // Also swap in a socket, so merely checking the file type cannot pass.
    for regular in [false, true] {
        // The name is stale once the listener dropped just before is closed
        // everywhere: a child that another test's thread is starting holds a
        // copy until it execs, and a host finds the name alive for that long.
        until(Instant::now() + WAIT, || {
            UnixStream::connect(&path).is_err_and(|e| e.raw_os_error() == Some(libc::ECONNREFUSED))
        });
        let mut host = Host::start(&f, "stale");
        assert_eq!(host.next(), "@unlink");
        let replacement = f.run.join("replacement");
        if regular {
            fs::write(&replacement, b"new").unwrap();
        } else {
            drop(UnixListener::bind(&replacement).unwrap());
        }
        let id = identity(&replacement);
        assert_ne!(id, identity(&path));
        fs::rename(&replacement, &path).unwrap();
        host.release();
        name_in_use(host);
        assert_eq!(identity(&path), id);
    }
    assert_eq!(fs::read(&path).unwrap(), b"new");
}

fn expected_name(repo: [u8; 32], path: &[u8]) -> String {
    let digest = Sha256::digest([b"deve-notebook.endpoint\0".as_slice(), &repo, path].concat());
    format!("{digest:x}")[..32].to_owned()
}

#[test]
fn ipc_macos_socket_limit() {
    // The raw vector from endpoint/name.rs has no real directory or descriptor.
    // Pin the oracle with it, then compare against a real host's bound name.
    assert_eq!(
        expected_name(std::array::from_fn(|i| i as u8), b"/var/deve/\xffstore"),
        "d89da0d6f30d695a7d2ccec49c18fc32"
    );
    let mut f = Fixture::new();
    let base = f.base.path().canonicalize().unwrap();
    let log = expected_name(
        f.repo.0,
        f.store.canonicalize().unwrap().as_os_str().as_bytes(),
    );
    assert_eq!(f.log_path().file_stem().unwrap(), log.as_str());
    let d = f.device.metadata().unwrap();
    let name = format!("{:016x}{:016x}", d.dev(), d.ino());
    for n in [70, 71] {
        f.run = base.join(format!("é{}", "x".repeat(n - 3 - base.as_os_str().len())));
        private(&f.run);
        let path = f.run.join(&name);
        assert_eq!(path.as_os_str().len(), n + 33);
        if n == 70 {
            let host = ready(&f, deve());
            assert!(path.symlink_metadata().unwrap().file_type().is_socket());
            async_test(async { drop(status(&f).await) });
            drop(host);
        } else {
            let (_, events) = failed(f.command(&["host", "--spawned"]));
            let [PipeEvent::Failed(e)] = &events[..] else {
                panic!("{events:?}")
            };
            assert_eq!(e.code, Code::EndpointRefused);
            assert_eq!(e.detail.reason, Some(EndpointReason::TooLong));
            assert_eq!(
                e.detail.path.as_ref().unwrap().0,
                path.as_os_str().as_bytes()
            );
            let (msg, _) = failed(f.command(&["repo", "status"]));
            assert!(
                msg.contains("EndpointRefused:TooLong")
                    && msg.contains("104 bytes, limit 103")
                    && msg.contains("--runtime-dir"),
                "{msg}"
            );
            empty(&f.run);
            // A second pin and store still use exactly this device name.
            f.repo.0 = std::array::from_fn(|i| i as u8);
            f.store = PathBuf::from("/");
            let (_, events) = failed(f.command(&["host", "--spawned"]));
            let [PipeEvent::Failed(e)] = &events[..] else {
                panic!("{events:?}")
            };
            assert_eq!(e.detail.reason, Some(EndpointReason::TooLong));
            assert_eq!(
                e.detail.path.as_ref().unwrap().0,
                f.run.join(&name).as_os_str().as_bytes()
            );
        }
    }
}

fn cli_status(f: &Fixture, state: &str) {
    let out = Running::spawn(f.command(&["repo", "status"])).output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.lines().any(|l| l == format!("state: {state}")),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|l| l == format!("instance: {}", f.store.canonicalize().unwrap().display())),
        "{text}"
    );
}

#[test]
fn one_device_routes_restored_copies_by_path() {
    let a = Fixture::new();
    let mut b = Fixture::new();
    b.run = a.run.clone();
    b.device = a.device.clone();
    assert_eq!(a.repo, b.repo);
    assert_eq!(a.socket(), b.socket());
    initialize(&a);
    let mut host = listener(&a);
    async_test(async {
        let first = check_status(&a, RepoState::Initialized).await;
        let second = status(&b).await;
        for tap in [&first.1, &second.1] {
            assert_eq!(
                tap.peer_cred().unwrap().pid(),
                Some(host.child().id() as i32)
            );
        }
        assert_ne!(a.log_path(), b.log_path());
        assert!(a.log_path().exists() && b.log_path().exists());
    });
    b.repo.0[0] ^= 1;
    let (msg, _) = failed(b.command(&["repo", "status"]));
    assert!(msg.contains("PinMismatch"), "{msg}");
    cli_status(&a, "initialized");
}

#[test]
fn ipc_two_databases_one_repo_id() {
    let a = Fixture::new();
    let mut b = Fixture::new();
    b.run = a.run.clone();
    assert_eq!(a.repo, b.repo);
    assert_ne!(a.socket(), b.socket());
    initialize(&a);
    let _first = ready(&a, deve());
    let _second = ready(&b, deve());
    async_test(async {
        drop(check_status(&a, RepoState::Initialized).await);
        drop(status(&b).await);
    });
    cli_status(&a, "initialized");
    cli_status(&b, "uninitialized");
    // Misroute the second name to the first listener. A matching pin
    // alone must never be enough for launch to accept this hello.
    let saved = b.run.join("saved");
    fs::rename(b.socket(), &saved).unwrap();
    symlink(a.socket(), b.socket()).unwrap();
    let (msg, _) = failed(b.command(&["repo", "status"]));
    assert!(msg.contains("StoreLocked"), "{msg}");
}

fn initialize(f: &Fixture) {
    use deve_ledger::{RULES_V1, Response, State, encode, encode_frame, public_key, sign_op};
    use deve_model::{
        ActorId, ActorKind, AuthorEntry, BranchId, Caps, Grant, IntentId, Op, Payload,
        ProposalScope, Target,
    };
    let body = encode(&Op {
        rules: RULES_V1,
        repo: f.repo,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: descriptor().root_key,
        author: ActorId::ROOT,
        grant: None,
        intent: IntentId::from_u64(1),
        parents: Default::default(),
        auth_deps: Default::default(),
        payload: Payload::Grant(Grant {
            grantee: public_key(&[2; 32]),
            authors: vec![AuthorEntry {
                actor: ActorId([3; 32]),
                kind: ActorKind::Person,
                label: "author".into(),
            }],
            main: true,
            proposals: ProposalScope::None,
            caps: Caps(Caps::ALL_V1),
            lease_term: 0,
            enrolment: None,
            label: "device".into(),
        }),
    });
    let frame = encode_frame(&body, &sign_op(&[9; 32], &body));
    let mut store = Store::open(&f.store, f.repo, Options::default(), &|| Some(2)).unwrap();
    assert_eq!(
        store.deliver(&frame, &|| Some(2)).unwrap(),
        Response::New(State::Admitted)
    );
    store.close().unwrap();
}

// launch owns stdin and both output pipes. A separate bidirectional pipe
// holds this attempt just before election, across the deadline.
struct Opening;
impl Hooks for Opening {
    fn reached(&self, p: Point) {
        if p == Point::Device {
            let mut pipe = UnixStream::connect(path_var("ROW_GATE")).unwrap();
            pipe.set_read_timeout(Some(WAIT)).unwrap();
            pipe.write_all(&std::process::id().to_ne_bytes()).unwrap();
            pipe.read_exact(&mut [0]).unwrap();
        }
    }
}

fn locked_launch(f: &Fixture, retry: bool) {
    use std::{cell::RefCell, rc::Rc};
    let gate = f.base.path().join("gate");
    // The first host must report DeviceLocked within deadline - backoff for the
    // retry to be due. A debug test binary re-executed under a loaded machine
    // can take over a second, so the whole scale is generous: the row asserts
    // the order of the three durations, not their size.
    let deadline = Duration::from_millis(4500);
    let mut cfg = launch::Config::new(
        f.repo,
        Bytes(
            f.store
                .canonicalize()
                .unwrap()
                .as_os_str()
                .as_bytes()
                .to_vec(),
        ),
        f.device.clone(),
        f.store.metadata().unwrap().uid(),
        deadline,
    );
    cfg.runtime_dir = Some(f.run.clone());
    cfg.backoff = if retry {
        Duration::from_millis(1050)
    } else {
        Duration::from_secs(6)
    };
    // The launcher caps the delay at max_backoff, which is 2 s by default.
    cfg.max_backoff = cfg.backoff;
    let backoff = cfg.backoff;
    let mut commands = vec![command(f, "plain")];
    let listener = retry.then(|| UnixListener::bind(&gate).unwrap());
    if retry {
        let mut cmd = command(f, "retry");
        cmd.env("ROW_GATE", &gate);
        commands.push(cmd);
    }
    let mut commands = commands.into_iter();
    let times = Rc::new(RefCell::new(Vec::new()));
    let attempts = times.clone();
    let services = launch::Env {
        child: Box::new(move || {
            attempts.borrow_mut().push(Instant::now());
            commands
                .next()
                .expect("unexpected spawn during backoff or after deadline")
        }),
    };
    let before = Instant::now();
    async_test(async {
        let result = launch::start(cfg, services).await;
        assert!(
            matches!(result, Err(launch::StartError::Failed { ref failure, diagnostic: Some(ref msg) })
                if failure.code == Code::DeviceLocked && msg.contains(f.device.to_str().unwrap())
                    && msg.contains(f.run.to_str().unwrap())),
            "expected remembered DeviceLocked, got {:?}",
            result.err()
        );
    });
    assert!(before.elapsed() >= deadline);
    let times = times.borrow();
    assert_eq!(times.len(), if retry { 2 } else { 1 });
    if let Some(listener) = listener {
        listener.set_nonblocking(true).unwrap();
        let (mut gate, _) = listener
            .accept()
            .expect("replacement did not reach opening");
        gate.set_read_timeout(Some(WAIT)).unwrap();
        let mut bytes = [0; 4];
        gate.read_exact(&mut bytes).unwrap();
        let pid = i32::from_ne_bytes(bytes);
        assert!(pid > 1);
        gate.write_all(b"+").unwrap();
        let mut status = 0;
        // SAFETY: reap just the detached test child that reported this PID.
        #[allow(unsafe_code)]
        until(Instant::now() + WAIT, || unsafe {
            libc::waitpid(pid, &mut status, libc::WNOHANG) == pid
        });
        assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 1);
        assert!(times[1] - times[0] >= backoff, "respawn without backoff");
    }
}

fn another_device(f: &mut Fixture) {
    f.device = f.base.path().join("second-device");
    deve_app::device::DeviceKey::open_or_create(&f.device).unwrap();
}

#[test]
fn ipc_one_database_two_paths() {
    let mut f = Fixture::new();
    let mut owner = Host::start(&f, "ready");
    assert_eq!(owner.event(), PipeEvent::Ready);
    assert_eq!(owner.next(), "@Ready");
    let original = f.store.clone();
    let socket = f.socket();
    let original_device = f.device.clone();
    another_device(&mut f);
    f.store = f.base.path().join("B");
    private(&f.store);
    fs::hard_link(original.join("ledger.redb"), f.store.join("ledger.redb")).unwrap();
    Host::start(&f, "plain").failed(Code::StoreLocked);
    assert_ne!(
        identity(&original.join(".ledger.redb.lock")),
        identity(&f.store.join(".ledger.redb.lock"))
    );
    assert!(!f.socket().exists() && !f.log_path().exists());
    f.device = original_device;
    f.store = f.base.path().join("alias");
    symlink(original, &f.store).unwrap();
    assert_eq!(socket, f.socket());
    owner.release();
    cli_status(&f, "uninitialized");
}

/// An idle winner has already dropped the listener but still holds the
/// directory lock. Let it finish only after an actual losing election.
#[test]
fn a_client_arriving_during_exit_starts_the_successor() {
    let f = Fixture::new();
    let first = Host::start(&f, "idle");
    assert_eq!(first.event(), PipeEvent::Ready);
    assert_eq!(first.next(), "@IdleExpired");
    let spawner = spawned::Spawner::new(f.base.path());
    let (exe, device, run) = (spawner.exe.clone(), f.device.clone(), f.run.clone());
    let mut cfg = launch::Config::new(
        f.repo,
        f.instance(),
        device.clone(),
        f.device.metadata().unwrap().uid(),
        WAIT,
    );
    cfg.runtime_dir = Some(run.clone());
    let mut commands = 0;
    let mut first = Some(first);
    let env = launch::Env {
        child: Box::new(move || {
            commands += 1;
            if commands == 2 {
                let mut ending = first.take().unwrap();
                ending.release();
                assert!(
                    ending
                        .process
                        .output(Instant::now() + WAIT)
                        .status
                        .success()
                );
            }
            launch::host_command(launch::Host {
                program: &exe,
                device_dir: &device,
                runtime_dir: Some(&run),
            })
        }),
    };
    async_test(async {
        let client = launch::start(cfg, env).await.unwrap();
        assert_eq!(client.host_key(), Some(f.key()));
        let pids = spawner.pids();
        assert_eq!(pids.len(), 2);
        let (_, stream) = status(&f).await;
        assert_eq!(stream.peer_cred().unwrap().pid(), Some(pids[1]));
        drop((stream, client));
        writes::end_host(&f).await;
    });
    f.closed();
}

#[test]
fn no_store_before_a_valid_name() {
    let f = Fixture::new();
    let mut host = listener(&f);
    let directory = deve_local::key_file::Directory::open_private(&f.device).unwrap();
    assert!(matches!(
        directory.file().try_lock(),
        Err(fs::TryLockError::WouldBlock)
    ));
    assert!(!f.log_path().exists());
    let mut copies = Vec::new();
    async_test(async {
        for _ in 0..2 {
            let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
            let waiting = common::host::over(io, &f, &Default::default()).await;
            copies.push(waiting);
        }
        f.open().close().unwrap();
        assert!(!f.log_path().exists());
        let clients = [status(&f).await, status(&f).await];
        for (_, stream) in &clients {
            assert_eq!(
                stream.peer_cred().unwrap().pid(),
                Some(host.child().id() as i32)
            );
        }
        assert!(f.log_path().exists());
        drop(clients);
        copies.clear();
    });
    common::host::signal(host.child().id() as i32, libc::SIGTERM);
    assert!(host.output(Instant::now() + WAIT).status.success());
    directory.file().try_lock().unwrap();
    f.closed();
}

#[test]
fn ipc_idle_exit() {
    let f = Fixture::new();
    let mut child = Host::start(&f, "idle");
    assert_eq!(child.event(), PipeEvent::Ready);
    assert_eq!(child.next(), "@IdleExpired");
    assert!(UnixStream::connect(f.socket()).is_err());
    child.release();
    let out = child.process.output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    f.closed();
}

#[test]
#[ignore = "release only, about eleven minutes on the real clock"]
fn ipc_idle_exit_real() {
    let f = Fixture::new();
    let mut host = ready(&f, deve());
    let start = Instant::now();
    thread::sleep(Duration::from_secs(60));
    let mut disconnect = None;
    async_test(async {
        let connection = status(&f).await;
        disconnect = Some(Instant::now());
        drop(connection);
    });
    let disconnected = disconnect.unwrap();
    eprintln!("disconnected at {:?}", start.elapsed());
    // At ~650 s from ready, past an unreset timer. Allow ten seconds
    // of scheduler jitter before the true 600 s idle boundary.
    thread::sleep(Duration::from_secs(590));
    assert!(host.child().try_wait().unwrap().is_none());
    assert!(f.socket().exists());
    eprintln!(
        "alive at {:?}, idle {:?}",
        start.elapsed(),
        disconnected.elapsed()
    );
    let out = host.output(disconnected + Duration::from_secs(630));
    let idle = disconnected.elapsed();
    eprintln!("exit at {:?}, idle {idle:?}", start.elapsed());
    assert!(out.status.success(), "{out:?}");
    assert!((Duration::from_secs(600)..=Duration::from_secs(630)).contains(&idle));
    f.closed();
}

// The production peer check runs before reservation and before HTTP.
const UPGRADE: &[u8] = b"GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: deve.v1\r\n\r\n";

fn refused_log(f: &Fixture, uid: u32) {
    let log = f.process_log();
    let expected = format!("peer_refused uid={uid}");
    assert_eq!(
        log.lines().filter(|line| *line == expected).count(),
        1,
        "{log}"
    );
    assert!(!log.contains("connected"), "{log}");
}

/// Bounds the reads of a client the host may refuse at once. macOS answers
/// `EINVAL` if the host has closed by now, and then a read does not wait.
fn bound_reads(peer: &UnixStream) {
    if let Err(e) = peer.set_read_timeout(Some(WAIT)) {
        assert_eq!(e.raw_os_error(), Some(libc::EINVAL), "{e}");
    }
}

#[test]
fn ipc_peer_uid_refusal() {
    let f = Fixture::new();
    let host = Host::start(&f, "peer");
    assert_eq!(host.event(), PipeEvent::Ready);
    let mut peer = UnixStream::connect(f.socket()).unwrap();
    bound_reads(&peer);
    // A silent peer must be refused without waiting for an upgrade.
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    refused_log(&f, f.store.metadata().unwrap().uid().wrapping_add(1));
}

use std::os::fd::AsFd;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering::SeqCst},
};
type Credentials = fn(&tokio::net::UnixStream) -> io::Result<u32>;
// Each script server runs alone in its own test process. Delegate to the
// actual product callback, retaining a descriptor, never changing its result.
static CREDENTIALS: OnceLock<Credentials> = OnceLock::new();
static TAP: Mutex<Option<UnixStream>> = Mutex::new(None);
fn observe_peer(stream: &tokio::net::UnixStream) -> io::Result<u32> {
    let uid = CREDENTIALS.get().unwrap()(stream)?;
    *TAP.lock().unwrap() = Some(stream.as_fd().try_clone_to_owned()?.into());
    Ok(uid)
}

#[derive(Default)]
struct Admissions(AtomicUsize);
impl Hooks for Admissions {
    fn reached(&self, point: Point) {
        if point == Point::Reserved {
            self.0.fetch_add(1, SeqCst);
        }
    }
}

fn check_unread() {
    use std::os::fd::AsRawFd;
    let tap = TAP
        .lock()
        .unwrap()
        .take()
        .expect("missing peer credential check");
    let mut buf = [0; UPGRADE.len()];
    until(Instant::now() + WAIT, || {
        // SAFETY: the live duplicate shares the receive queue with the server.
        // MSG_PEEK leaves every byte in place, including on a partial arrival.
        #[allow(unsafe_code)]
        let n = unsafe {
            libc::recv(
                tap.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::MSG_PEEK,
            )
        };
        if n < 0 {
            assert_eq!(io::Error::last_os_error().kind(), io::ErrorKind::WouldBlock);
            return false;
        }
        assert_ne!(n, 0, "client closed before sending its upgrade");
        assert_eq!(
            &buf[..n as usize],
            &UPGRADE[..n as usize],
            "host consumed request bytes"
        );
        n as usize == UPGRADE.len()
    });
    // Dropping the last descriptor lets the client observe EOF or reset.
}

#[test]
#[ignore = "scripts/peer-uid-refusal.sh server"]
fn ipc_peer_uid_refusal_server() {
    let dir = path_var("ROW_DIR");
    let f = Fixture::new();
    let uid: u32 = env::var("ROW_UID").unwrap().parse().unwrap();
    let control = env::var("ROW_CASE").unwrap() == "control";
    assert_eq!(uid == f.store.metadata().unwrap().uid(), control);
    let path = dir.join("socket");
    let listener = UnixListener::bind(&path).unwrap();
    mode(&path, 0o666);
    assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o711);
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o666);
    let mut services = Env::product().unwrap();
    services.listener = Some(listener);
    if !control {
        CREDENTIALS.set(services.peer_uid).unwrap();
        services.peer_uid = observe_peer;
    }
    let reservations = Arc::new(Admissions::default());
    services.hooks = reservations.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    services.stop = Stop::Channel(rx);
    let cfg = config(f.store.clone(), f.device.clone(), f.run.clone());
    let server = thread::spawn(move || host::run(cfg, services));
    let end = Instant::now() + Duration::from_secs(90);
    until(end, || {
        fs::read_to_string(f.log_path()).is_ok_and(|s| s.contains("ready"))
    });
    fs::write(dir.join("published"), path.as_os_str().as_bytes()).unwrap();
    fs::rename(dir.join("published"), dir.join("path")).unwrap();
    let verdict = || fs::read_to_string(dir.join("verdict")).unwrap();
    if !control {
        until(end, || {
            f.process_log().contains("peer_refused") || !verdict().is_empty()
        });
        if f.process_log().contains("peer_refused") {
            refused_log(&f, uid);
            assert_eq!(reservations.0.load(SeqCst), 0);
            check_unread();
        }
    }
    until(end, || !verdict().is_empty());
    let answer = verdict();
    tx.send(()).unwrap();
    server.join().unwrap().unwrap();
    if control {
        assert_eq!(answer, "answered", "same-user control was not served");
        assert!(f.log().contains("connected id=1"));
    } else {
        assert_eq!(answer, "refused", "other UID was answered");
        refused_log(&f, uid);
    }
    assert_eq!(reservations.0.load(SeqCst), usize::from(control));
    assert!(path.exists(), "host removed the caller's socket");
    f.closed();
}

#[test]
#[ignore = "scripts/peer-uid-refusal.sh client"]
fn ipc_peer_uid_refusal_client() {
    let dir = path_var("ROW_DIR");
    let uid: u32 = env::var("ROW_UID").unwrap().parse().unwrap();
    // SAFETY: getuid has no arguments or side effects.
    #[allow(unsafe_code)]
    unsafe {
        assert_eq!(libc::getuid(), uid);
    }
    let path = fs::read_to_string(dir.join("path")).unwrap();
    let mut stream = UnixStream::connect(path).unwrap();
    bound_reads(&stream);
    // The read below judges, also if the host has closed before this.
    if let Err(e) = stream.write_all(UPGRADE) {
        assert_eq!(e.kind(), io::ErrorKind::BrokenPipe, "{e}");
    }
    let mut first = [0];
    let verdict = match stream.read(&mut first) {
        Ok(0) => "refused",
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => "refused",
        Ok(_) => "answered",
        Err(e) => panic!("unexpected response: {e}"),
    };
    fs::write(dir.join("verdict"), verdict).unwrap();
    if verdict == "answered" {
        let mut line = String::new();
        use io::BufRead;
        io::BufReader::new(stream).read_line(&mut line).unwrap();
        assert_eq!(first, [b'H']);
        assert!(line.starts_with("TTP/1.1 101 "), "{line}");
    }
}
