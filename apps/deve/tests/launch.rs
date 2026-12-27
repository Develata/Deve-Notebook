//! Exercise the CLI launcher against real local sockets and detached children.
#![cfg(unix)]

use deve_app::{device::DeviceKey, host};
use deve_ledger::{
    Descriptor,
    store::{Options, Store},
};
use deve_local::{
    endpoint::{self, SocketName},
    launch::{self, Config, Env, FinalError, StartError, TimeoutReason},
};
use deve_model::{
    RepoId,
    code::Code,
    json::Encode,
    wire::{Bytes, Call, Empty, PipeEvent, PipeLine, Reply, StartDetail, StartFailure},
};
use deve_protocol::client::Response;
use std::{
    cell::Cell,
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, symlink},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{self, Command},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    runtime::{Builder, Runtime},
    sync::oneshot,
};

const WAIT: Duration = Duration::from_secs(5);
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn runtime() -> Runtime {
    Builder::new_current_thread().enable_all().build().unwrap()
}

// Isolate process-wide fd counts and inherit the host's required umask.
fn private() -> bool {
    let current = thread::current();
    let name = current.name().unwrap();
    if std::env::var("LAUNCH_CASE").as_deref() == Ok(name) {
        return true;
    }
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", name, "--nocapture"])
        .env("LAUNCH_CASE", name);
    // SAFETY: umask is async-signal-safe and affects only the new process.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            libc::umask(0o077);
            Ok(())
        });
    }
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn host_config(base: &Path) -> host::Config {
    let repo = deve_ledger::repo_id(&deve_ledger::public_key(&[9; 32]), &[2; 16]);
    let mut cfg = host::Config::new(base.join("store"), repo, base.join("device"));
    cfg.runtime_dir = Some(base.join("run"));
    cfg
}
fn fixture() -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let host = host_config(dir.path());
    for path in [dir.path(), &host.store, host.runtime_dir.as_ref().unwrap()] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let store = host.store.canonicalize().unwrap();
    let mut cfg = Config::new(
        host.repo,
        Bytes(store.as_os_str().as_bytes().to_vec()),
        store.metadata().unwrap().uid(),
        WAIT,
    );
    cfg.runtime_dir = host.runtime_dir;
    cfg.poll_interval = ms(8);
    cfg.backoff = ms(40);
    cfg.max_backoff = ms(500);
    (dir, cfg)
}
fn init(base: &Path) -> host::Config {
    let cfg = host_config(base);
    DeviceKey::open_or_create(&cfg.device_dir).unwrap();
    let descriptor = Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    };
    Store::create(
        &cfg.store,
        &descriptor,
        cfg.repo,
        Options::default(),
        &|| Some(1),
    )
    .unwrap()
    .close()
    .unwrap();
    cfg
}
fn path(cfg: &Config) -> PathBuf {
    endpoint::socket_path(
        cfg.runtime_dir.as_ref().unwrap(),
        &SocketName::new(
            cfg.repo,
            Path::new(std::ffi::OsStr::from_bytes(&cfg.instance.0)),
        )
        .unwrap(),
    )
    .unwrap()
}
fn no_spawn() -> Env {
    Env {
        child: Box::new(|| panic!("unexpected spawn")),
    }
}
fn script(base: &Path, roles: &'static [&'static str]) -> (Env, Rc<Cell<usize>>) {
    let base = base.to_owned();
    let count = Rc::new(Cell::new(0));
    let attempts = count.clone();
    let child = Box::new(move || {
        let i = attempts.get();
        let role = roles.get(i).expect("unexpected replacement");
        attempts.set(i + 1);
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "--ignored", "entry", "--nocapture"])
            .env("LAUNCH_ROLE", role)
            .env("LAUNCH_BASE", &base)
            .env("LAUNCH_INDEX", i.to_string());
        cmd
    });
    (Env { child }, count)
}
fn failure(code: Code) -> StartFailure {
    StartFailure {
        code,
        detail: StartDetail {
            found: (code == Code::SchemaUnsupported).then_some(47),
            path: None,
            reason: None,
            errno: None,
        },
    }
}
fn report(event: PipeEvent) {
    println!("{}", PipeLine { event }.to_json());
}

#[test]
#[ignore = "entry for re-executed children"]
fn entry() {
    let Some(role) = std::env::var_os("LAUNCH_ROLE") else {
        return;
    };
    let base = PathBuf::from(std::env::var_os("LAUNCH_BASE").unwrap());
    let index = std::env::var("LAUNCH_INDEX").unwrap();
    let pid = process::id();
    fs::write(base.join(&index), pid.to_string()).unwrap();
    // SAFETY: getsid(0) reads the calling process's session ID.
    #[allow(unsafe_code)]
    let sid = unsafe { libc::getsid(0) };
    assert_eq!(sid as u32, pid);
    // Terminate libtest's prefix before the first JSON line.
    println!();
    match role.to_str().unwrap() {
        "early" => (),
        "opening" => report(PipeEvent::Opening),
        "ready" => {
            report(PipeEvent::Opening);
            report(PipeEvent::Ready);
        }
        "signal" => {
            // SAFETY: raise targets only this disposable child.
            #[allow(unsafe_code)]
            unsafe {
                libc::raise(libc::SIGKILL);
            }
        }
        "failed" => {
            report(PipeEvent::Opening);
            report(PipeEvent::Failed(failure(Code::SchemaUnsupported)));
            println!("bad json");
        }
        // Takes a moment to exit after its report, as a host may.
        "lingers" => {
            report(PipeEvent::Failed(failure(Code::StoreIo)));
            thread::sleep(ms(100));
        }
        "locked" | "locked_full" => {
            report(PipeEvent::Failed(failure(Code::StoreLocked)));
            if role == "locked_full" {
                fs::rename(base.join("hidden"), base.join("run")).unwrap();
            }
        }
        "verbose" => {
            use std::io::Write;
            let mut stderr = io::stderr().lock();
            stderr.write_all(&vec![b'x'; 2 * 1024 * 1024]).unwrap();
            stderr.write_all(b"last").unwrap();
            report(PipeEvent::Failed(failure(Code::StoreIo)));
            // Do not close stderr until the parent has already decided.
            let start = Instant::now();
            while !base.join("release").exists() && start.elapsed() < WAIT {
                thread::sleep(ms(5));
            }
        }
        "diagnostic_exit" => {
            eprintln!("exit {index}");
        }
        "alive" => {
            eprintln!("still alive");
            report(PipeEvent::Ready);
            // SAFETY: this process will not write to stdout again.
            #[allow(unsafe_code)]
            unsafe {
                libc::close(libc::STDOUT_FILENO);
            }
            let start = Instant::now();
            while !base.join("release").exists() && start.elapsed() < WAIT {
                thread::sleep(ms(5));
            }
        }
        "host" => {
            let mut cfg = host_config(&base);
            cfg.spawned = true;
            cfg.idle = ms(400);
            let mut env = host::Env::product().unwrap();
            env.pipe = Some(Box::new(io::stdout()));
            host::run(cfg, env).unwrap();
            process::exit(0);
        }
        _ => panic!("unknown role"),
    }
    process::exit(if index == "0" { 15 } else { 37 });
}

fn wait(base: &Path, index: usize, flags: i32) -> io::Result<Option<process::ExitStatus>> {
    let pid = fs::read_to_string(base.join(index.to_string()))
        .unwrap()
        .parse::<i32>()
        .unwrap();
    let mut status = 0;
    // SAFETY: pid identifies our own child and status is writable.
    #[allow(unsafe_code)]
    match unsafe { libc::waitpid(pid, &mut status, flags) } {
        -1 => Err(io::Error::last_os_error()),
        0 => Ok(None),
        _ => Ok(Some(process::ExitStatus::from_raw(status))),
    }
}
fn reaped(base: &Path, count: usize) {
    for i in 0..count {
        assert_eq!(
            wait(base, i, libc::WNOHANG).unwrap_err().raw_os_error(),
            Some(libc::ECHILD)
        );
    }
}
fn fds() -> usize {
    fs::read_dir(if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    })
    .unwrap()
    .count()
}

#[test]
fn cli_start_after_exit() {
    if !private() {
        return;
    }
    let runtime = runtime();
    let before = fds();
    for roles in [
        &["early", "early"],
        &["opening", "opening"],
        &["ready", "ready"],
        &["early", "signal"],
    ] {
        let (dir, cfg) = fixture();
        let (env, count) = script(dir.path(), roles);
        let started = Instant::now();
        let delay = cfg.backoff;
        let Err(StartError::HostDied { status, .. }) = runtime.block_on(launch::start(cfg, env))
        else {
            panic!("expected HostDied for {roles:?}");
        };
        assert_eq!(count.get(), 2);
        assert!(started.elapsed() >= delay);
        if roles[1] == "signal" {
            assert_eq!(status.signal(), Some(libc::SIGKILL));
        } else {
            assert_eq!(status.code(), Some(37));
        }
        reaped(dir.path(), 2);
        assert_eq!(fds(), before);
    }
    let (dir, cfg) = fixture();
    init(dir.path());
    let (env, count) = script(dir.path(), &["ready", "host"]);
    runtime.block_on(async {
        let mut client = launch::start(cfg, env).await.unwrap();
        assert_eq!(count.get(), 2);
        reaped(dir.path(), 1);
        assert!(matches!(
            client.call(&Call::RepoStatus(Empty {})).await,
            Ok(Response::Result(Reply::RepoStatus(_)))
        ));
    });
    assert!(wait(dir.path(), 1, 0).unwrap().unwrap().success());
    assert_eq!(fds(), before);
}

struct Trace {
    ready: mpsc::Sender<()>,
    rejected: AtomicUsize,
    stall_hello: AtomicBool,
}
impl host::Hooks for Trace {
    fn reached(&self, point: host::Point) {
        match point {
            host::Point::Ready => self.ready.send(()).unwrap(),
            host::Point::Rejected => {
                self.rejected.fetch_add(1, Ordering::Relaxed);
            }
            // Hold the I/O thread after the hello was decoded and enqueued.
            host::Point::Queued if self.stall_hello.swap(false, Ordering::Relaxed) => {
                thread::sleep(ms(500));
            }
            _ => {}
        }
    }
}
fn with_host(connections: u32, test: impl FnOnce(&Path, Config, &Trace)) {
    let (dir, cfg) = fixture();
    let mut host = init(dir.path());
    host.limits.connections = connections;
    let mut env = host::Env::product().unwrap();
    let (stop, rx) = oneshot::channel();
    env.stop = host::Stop::Channel(rx);
    let (ready, wait) = mpsc::channel();
    let trace = Arc::new(Trace {
        ready,
        rejected: AtomicUsize::new(0),
        stall_hello: AtomicBool::new(false),
    });
    env.hooks = trace.clone();
    let handle = thread::spawn(move || host::run(host, env));
    wait.recv_timeout(WAIT).unwrap();
    test(dir.path(), cfg, &trace);
    stop.send(()).unwrap();
    handle.join().unwrap().unwrap();
}

#[test]
fn cli_start_host_full() {
    if !private() {
        return;
    }
    with_host(1, |base, mut cfg, trace| {
        runtime().block_on(async {
            let _held = launch::start(cfg.clone(), no_spawn()).await.unwrap();
            for locked in [false, true] {
                cfg.deadline = if locked { ms(1500) } else { ms(350) };
                let before = trace.rejected.load(Ordering::Relaxed);
                let (env, count) = if locked {
                    // The child makes the full listener visible after its report.
                    fs::rename(base.join("run"), base.join("hidden")).unwrap();
                    script(base, &["locked_full"])
                } else {
                    script(base, &[])
                };
                let started = Instant::now();
                let result = launch::start(cfg.clone(), env).await;
                let rejected = trace.rejected.load(Ordering::Relaxed) - before;
                let error = result.err().expect("full host admitted the CLI");
                assert!(
                    matches!(
                        error,
                        StartError::HostStartTimeout {
                            reason: TimeoutReason::ConnectionLimit,
                            ..
                        }
                    ),
                    "locked={locked}, {rejected} rejections, {error:?}"
                );
                assert!((cfg.deadline..cfg.deadline + ms(600)).contains(&started.elapsed()));
                assert!(rejected >= 2);
                assert_eq!(count.get(), usize::from(locked));
                reaped(base, count.get());
            }
        })
    });
}

#[test]
fn final_hello_errors() {
    if !private() {
        return;
    }
    with_host(8, |base, cfg, _| {
        runtime().block_on(async {
            let mut repo = cfg.clone();
            repo.repo = RepoId([77; 32]);
            let mut instance = cfg.clone();
            let other = base.join("other");
            fs::create_dir(&other).unwrap();
            instance.instance = Bytes(
                other
                    .canonicalize()
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec(),
            );
            for wrong in [repo, instance] {
                // Route both names to the real host, keeping its hello unchanged.
                symlink(path(&cfg), path(&wrong)).unwrap();
                assert!(matches!(
                    launch::start(wrong, no_spawn()).await,
                    Err(StartError::Final(FinalError::Repository))
                ));
            }
            // With what the host said of it.
            let mut version = cfg.clone();
            version.hello.version = 2;
            let mut capability = cfg;
            capability.hello.required_capabilities = ["future"].into_iter().collect();
            for (wrong, said) in [
                (version, r#"{"reason":{"version":{"supported":[1]}}}"#),
                (capability, r#"{"reason":{"capability":{"index":0}}}"#),
            ] {
                match launch::start(wrong, no_spawn()).await {
                    Err(StartError::Incompatible(detail)) => assert_eq!(detail.to_json(), said),
                    other => panic!("{:?}", other.err()),
                }
            }
        })
    });
}

/// A host that speaks another protocol is there all the same, and gets no rival. Any other
/// refusal of the upgrade says nothing about that.
#[test]
fn only_a_refused_subprotocol_is_final() {
    let refused = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    for (answer, fatal) in [
        (refused.to_owned(), true),
        (refused.replace("400", "404"), false),
        (refused.replace("0\r\n", "2\r\n") + "no", false),
    ] {
        let (dir, mut cfg) = fixture();
        cfg.deadline = ms(600);
        runtime().block_on(async {
            let listener = UnixListener::bind(path(&cfg)).unwrap();
            let host = tokio::spawn(async move {
                loop {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut upgrade = Vec::new();
                    while !upgrade.ends_with(b"\r\n\r\n") {
                        upgrade.push(stream.read_u8().await.unwrap());
                    }
                    stream.write_all(answer.as_bytes()).await.unwrap();
                }
            });
            let spawned = Rc::new(Cell::new(0));
            let count = spawned.clone();
            let child = Box::new(move || {
                count.set(count.get() + 1);
                let mut child = Command::new("/bin/sleep");
                child.arg("2");
                child
            });
            let result = launch::start(cfg, Env { child }).await;
            assert_eq!(spawned.get(), usize::from(!fatal));
            assert_eq!(
                matches!(result, Err(StartError::Final(FinalError::Version))),
                fatal,
                "{:?}",
                result.err()
            );
            host.abort();
        });
        drop(dir);
    }
}

/// The launcher looks at its clock and at the endpoint however much its child writes.
#[test]
fn a_child_that_never_stops_writing_holds_nobody() {
    let (dir, mut cfg) = fixture();
    cfg.deadline = ms(700);
    runtime().block_on(async {
        let started = Instant::now();
        let child = Box::new(|| Command::new("/usr/bin/yes"));
        let result = launch::start(cfg.clone(), Env { child }).await;
        let took = started.elapsed();
        assert!(
            matches!(result, Err(StartError::HostStartTimeout { .. })),
            "{:?}",
            result.err()
        );
        assert!(
            (cfg.deadline..cfg.deadline + ms(1000)).contains(&took),
            "{took:?}"
        );
    });
    drop(dir);
}

#[test]
fn peer_before_any_byte() {
    let (_dir, mut cfg) = fixture();
    cfg.uid ^= 1;
    cfg.deadline = ms(300);
    runtime().block_on(async {
        let listener = UnixListener::bind(path(&cfg)).unwrap();
        let reader = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.read_to_end(&mut Vec::new()).await.unwrap()
        });
        let result = launch::start(cfg, no_spawn()).await;
        assert_eq!(reader.await.unwrap(), 0);
        assert!(matches!(result, Err(StartError::Final(FinalError::Peer))));
    });
}

#[test]
fn drain_last_report_before_exit() {
    if !private() {
        return;
    }
    let (dir, cfg) = fixture();
    let (mut env, count) = script(dir.path(), &["failed"]);
    let child = Env {
        child: Box::new(move || {
            // Hold the current-thread reactor until the sole child has exited.
            // WNOWAIT leaves the status and every byte for the launcher.
            tokio::spawn(async {
                let mut info = std::mem::MaybeUninit::uninit();
                // SAFETY: valid out pointer, no access to uninitialized contents.
                #[allow(unsafe_code)]
                let rc = unsafe {
                    libc::waitid(
                        libc::P_ALL,
                        0,
                        info.as_mut_ptr(),
                        libc::WEXITED | libc::WNOWAIT,
                    )
                };
                assert_eq!(rc, 0);
            });
            (env.child)()
        }),
    };
    let Err(StartError::Failed { failure: error, .. }) =
        runtime().block_on(launch::start(cfg, child))
    else {
        panic!("missing child failure")
    };
    assert_eq!(error, failure(Code::SchemaUnsupported));
    assert_eq!(count.get(), 1);
    reaped(dir.path(), 1);
}

#[test]
fn remembered_lock_and_backoff_deadline() {
    let (dir, mut cfg) = fixture();
    // Leave room for two actual execs even under parallel test load.
    cfg.deadline = ms(1800);
    cfg.growth = 100;
    cfg.max_backoff = ms(4000);
    // The replacement contributes no report. The first lock must survive it.
    let (env, count) = script(dir.path(), &["locked", "early"]);
    let start = Instant::now();
    assert!(matches!(
        runtime().block_on(launch::start(cfg, env)),
        Err(StartError::StoreLocked)
    ));
    assert!((ms(1800)..ms(3000)).contains(&start.elapsed()));
    assert_eq!(count.get(), 2);
    reaped(dir.path(), 2);
}

#[test]
fn alive_after_pipe_eof_and_timeout() {
    let (dir, mut cfg) = fixture();
    cfg.deadline = ms(1200);
    let (env, count) = script(dir.path(), &["alive"]);
    let result = runtime().block_on(launch::start(cfg, env));
    assert!(matches!(
        result,
        Err(StartError::HostStartTimeout {
            reason: TimeoutReason::Ready,
            diagnostic: Some(ref d)
        }) if d == "still alive\n"
    ));
    assert_eq!(count.get(), 1);
    assert!(wait(dir.path(), 0, libc::WNOHANG).unwrap().is_none());
    fs::write(dir.path().join("release"), []).unwrap();
    assert_eq!(wait(dir.path(), 0, 0).unwrap().unwrap().code(), Some(15));
}

#[test]
fn first_exit_needs_a_poll_before_replacement() {
    let (dir, mut cfg) = fixture();
    cfg.deadline = ms(1200);
    cfg.backoff = ms(2000);
    cfg.max_backoff = cfg.backoff;
    let (env, count) = script(dir.path(), &["early"]);
    let Err(StartError::HostStartTimeout {
        reason: TimeoutReason::Exit(status),
        ..
    }) = runtime().block_on(launch::start(cfg, env))
    else {
        panic!("expected first exit")
    };
    assert_eq!(status.code(), Some(15));
    assert_eq!(count.get(), 1);
    reaped(dir.path(), 1);
}

#[test]
fn stalled_hello_after_upgrade() {
    if !private() {
        return;
    }
    with_host(4, |_, mut cfg, trace| {
        trace.stall_hello.store(true, Ordering::Relaxed);
        cfg.deadline = ms(300);
        cfg.attempt_timeout = ms(100);
        let result = runtime().block_on(launch::start(cfg, no_spawn()));
        assert!(!trace.stall_hello.load(Ordering::Relaxed));
        assert!(matches!(
            result,
            Err(StartError::HostStartTimeout {
                reason: TimeoutReason::NoProgress,
                ..
            })
        ));
    });
}

#[test]
fn stalled_peer_is_not_a_disconnect() {
    let (_dir, mut cfg) = fixture();
    cfg.deadline = ms(240);
    cfg.attempt_timeout = ms(35);
    runtime().block_on(async {
        let listener = UnixListener::bind(path(&cfg)).unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = accepted.clone();
        let peer = tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                held.push(listener.accept().await.unwrap());
                count.fetch_add(1, Ordering::Relaxed);
            }
        });
        let start = Instant::now();
        assert!(matches!(
            launch::start(cfg, no_spawn()).await,
            Err(StartError::HostStartTimeout {
                reason: TimeoutReason::NoProgress,
                ..
            })
        ));
        assert!((ms(240)..ms(650)).contains(&start.elapsed()));
        assert!(accepted.load(Ordering::Relaxed) >= 2);
        peer.abort();
        assert!(peer.await.unwrap_err().is_cancelled());
    });
}

#[test]
fn failure_during_a_stalled_upgrade() {
    let (dir, mut cfg) = fixture();
    cfg.attempt_timeout = ms(2500);
    let socket = path(&cfg);
    let (mut env, count) = script(dir.path(), &["failed"]);
    let mut listener = None;
    let child = Env {
        child: Box::new(move || {
            listener.replace(UnixListener::bind(&socket).unwrap());
            (env.child)()
        }),
    };
    let start = Instant::now();
    let Err(StartError::Failed { failure: error, .. }) =
        runtime().block_on(launch::start(cfg, child))
    else {
        panic!("missing child failure")
    };
    // A live child can still be exiting after its terminal report.
    if let Err(e) = wait(dir.path(), 0, 0) {
        assert_eq!(e.raw_os_error(), Some(libc::ECHILD));
    }
    assert_eq!(error, failure(Code::SchemaUnsupported));
    assert_eq!(count.get(), 1);
    assert!(start.elapsed() < ms(1800));
}

#[test]
fn a_host_that_refused_is_reaped() {
    let (dir, cfg) = fixture();
    let (env, count) = script(dir.path(), &["lingers"]);
    let Err(StartError::Failed { failure: error, .. }) =
        runtime().block_on(launch::start(cfg, env))
    else {
        panic!("missing child failure")
    };
    assert_eq!(error, failure(Code::StoreIo));
    assert_eq!(count.get(), 1);
    // No zombie: there is no child left to wait for.
    reaped(dir.path(), 1);
}

#[test]
fn refused_and_disconnected_allow_spawn() {
    for disconnect in [false, true] {
        let (dir, cfg) = fixture();
        let socket = path(&cfg);
        let (env, count) = script(dir.path(), &["early", "early"]);
        runtime().block_on(async {
            let listener = UnixListener::bind(socket).unwrap();
            if disconnect {
                tokio::spawn(async move {
                    drop(listener.accept().await.unwrap());
                });
            } else {
                drop(listener);
            }
            assert!(matches!(
                launch::start(cfg, env).await,
                Err(StartError::HostDied { .. })
            ));
        });
        assert_eq!(count.get(), 2);
        reaped(dir.path(), 2);
    }
}

#[test]
fn other_connect_errors_are_terminal() {
    let (_dir, cfg) = fixture();
    let socket = path(&cfg);
    symlink(&socket, &socket).unwrap();
    let Err(StartError::Io(e)) = runtime().block_on(launch::start(cfg, no_spawn())) else {
        panic!("expected ELOOP");
    };
    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
}

#[test]
fn stderr_tail_never_requires_eof() {
    let (dir, cfg) = fixture();
    let (env, _) = script(dir.path(), &["verbose"]);
    let result = runtime().block_on(launch::start(cfg, env));
    let alive = wait(dir.path(), 0, libc::WNOHANG).unwrap().is_none();
    fs::write(dir.path().join("release"), []).unwrap();
    assert!(alive, "waited for the diagnostic pipe to close");
    wait(dir.path(), 0, 0).unwrap();
    let Err(StartError::Failed {
        failure: report,
        diagnostic: Some(tail),
    }) = result
    else {
        panic!("missing failure or diagnostic");
    };
    assert_eq!(report, failure(Code::StoreIo));
    assert_eq!(tail, "x".repeat(4092) + "last");

    let (dir, cfg) = fixture();
    let (env, _) = script(dir.path(), &["diagnostic_exit", "diagnostic_exit"]);
    assert!(matches!(runtime().block_on(launch::start(cfg, env)),
        Err(StartError::HostDied { diagnostic: Some(d), .. }) if d == "exit 1\n"));
}
