//! P6 part 3: real process entry, launcher and host on the local filesystem.
#![cfg(unix)]

mod common;
use common::{
    host::{server_binary, signal},
    *,
};
use deve_ledger::{Descriptor, store::Options};
use deve_model::{code::Code, wire::*};
use std::{
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, symlink},
        process::CommandExt,
    },
    process::Command,
    time::Instant,
};
use tokio::{io::AsyncReadExt, net::UnixStream};

#[test]
fn host_memory_allowance() {
    let f = Fixture::new();
    let bad =
        Running::spawn(f.command(&["host", "--memory", "127999999"])).output(Instant::now() + WAIT);
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("at least 128 MB"),
        "{bad:?}"
    );
    assert!(!f.socket().exists());

    let mut spawn = f.command(&["repo", "status"]);
    spawn.env("DEVE_MEMORY", "127MB");
    let (message, _) = failed(spawn);
    assert!(message.contains("at least 128 MB"), "{message}");
    assert!(!f.socket().exists());

    for (args, memory, source, slots, instances, redb) in [
        (
            &["host", "--spawned"][..],
            "512000000",
            "DEVE_MEMORY",
            12,
            2,
            32 << 20,
        ),
        (
            &["host", "--spawned", "--memory", "1GB"][..],
            "1000000000",
            "--memory",
            23,
            4,
            (125 << 20) / 4,
        ),
    ] {
        let mut cmd = f.command(args);
        cmd.env("DEVE_MEMORY", "512MB");
        let mut host = ready_command(&f, cmd);
        let log = f.log();
        assert!(
            log.contains(&format!("memory bytes={memory} source={source} ")),
            "{log}"
        );
        assert!(
            log.contains(&format!(
                " redb={redb} instances={instances} connections={slots} "
            )),
            "{log}"
        );
        async_test(async {
            let mut held = Vec::new();
            for _ in 0..slots {
                held.push(common::host::raw_to(&f).await);
            }
            let mut extra = UnixStream::connect(f.socket()).await.unwrap();
            let mut reply = String::new();
            extra.read_to_string(&mut reply).await.unwrap();
            assert!(reply.starts_with("HTTP/1.1 503 "), "{reply}");
            // Retiring a reservation is asynchronous. Let the real launcher
            // retry 503 while the other clients stay. Its own 128 MB setting
            // would allow only three connections on a new host.
            drop(held.pop().unwrap());
            let mut join = f.command(&["repo", "status"]);
            join.env("DEVE_MEMORY", "128MB");
            let output = Running::spawn(join).output(Instant::now() + WAIT);
            assert!(output.status.success(), "{output:?}");
        });
        signal(host.child().id() as i32, libc::SIGTERM);
        let out = host.output(Instant::now() + WAIT);
        assert!(out.status.success(), "{out:?}");
        f.closed();
    }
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
        assert!(!f.log_path().exists());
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
    for (file_mode, dir_mode, cause) in [
        (
            None,
            0o700,
            "device key I/O failed: No such file or directory (os error 2)",
        ),
        (
            Some(0o644),
            0o700,
            "the device key must be a regular file with mode 0600 owned by the current UID",
        ),
        (
            Some(0o600),
            0o755,
            "the device key directory must be a private directory owned by the current UID",
        ),
    ] {
        let mut f = Fixture::new();
        let key = f.device.join("device.key");
        let pem = fs::read_to_string(&key).unwrap();
        if let Some(bits) = file_mode {
            mode(&key, bits);
        } else {
            f.device = f.base.path().join("empty");
            private(&f.device);
        }
        mode(&f.device, dir_mode);
        let line = check_start_refusal(&f);
        for part in pem.lines() {
            assert!(!line.contains(part), "device key in diagnostics");
        }
        let mut lines = line.lines();
        assert_eq!(lines.next(), Some("deve repo status: DeviceKeyUnavailable"));
        assert_eq!(lines.next(), Some("this device's key cannot be read"));
        assert!(
            lines
                .next()
                .unwrap()
                .starts_with(&format!("  deve host: DeviceKey::open: {cause}"))
        );
        assert!(lines.next().is_none());
    }
    for code in [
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
            Code::PinMismatch => f.repo.0[0] ^= 1,
            Code::SchemaUnsupported => {
                // This edit models what a writer could commit through redb alone.
                std::fs::remove_file(f.store.join("ledger.sums")).unwrap();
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
        let line = check_start_refusal(&f);
        assert_eq!(line.lines().count(), 2, "{line}");
        let first = format!("deve repo status: {}\n", code.name());
        assert!(line.starts_with(&first), "{code:?} {line}");
        if code == Code::SchemaUnsupported {
            assert!(line.contains("found=42"));
        }
    }
}

fn no_instance_files(f: &Fixture) {
    for entry in fs::read_dir(&f.run).unwrap() {
        assert_eq!(
            entry.unwrap().path(),
            f.socket().with_extension("process.log")
        );
    }
}

fn check_start_refusal(f: &Fixture) -> String {
    let keys = hashes(&f.device);
    let ledger = f.store.join("ledger.redb");
    let inode = || ledger.metadata().ok().map(|m| m.ino());
    let before = inode();
    let (line, events) = failed(f.command(&["repo", "status"]));
    assert!(events.is_empty());
    if let Ok(name) = deve_local::endpoint::SocketName::new(&f.device)
        && f.run.join(name.as_str()).exists()
    {
        // A refusal of a store leaves the listener available to other stores.
        assert!(f.device.join("device.key").exists());
        async_test(writes::end_host(f));
    }
    no_instance_files(f);
    assert_eq!(hashes(&f.device), keys);
    assert_eq!(inode(), before);
    line
}

#[test]
fn cli_child_cause() {
    let mut f = Fixture::empty();
    let parent = f.store.clone();
    f.store.push("denied");
    private(&f.store);
    mode(&parent, 0o600);
    // The command finds the same without a host.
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
    let denied = io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        line,
        format!("deve repo status: StoreIo\n{:?}: {denied}\n", f.store)
    );
    assert!(events.is_empty());
    let [PipeEvent::Failed(failure)] = &reports[..] else {
        panic!("{reports:?}")
    };
    assert_eq!(failure.code, Code::StoreIo);
    use deve_model::json::Encode;
    assert_eq!(failure.detail.to_json(), "{}");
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
        stop(&f, ready(&f, deve()), sig, connected);
    }
    // An upgraded peer has sent no hello. Even this task is owed its
    // time to drain. The instance knows nothing about it.
    let f = Fixture::new();
    let mut host = ready(&f, deve());
    let pid = host.child().id() as i32;
    async_test(async {
        let io = UnixStream::connect(f.socket()).await.unwrap();
        let held = common::host::over(io, &f, &deve_protocol::limits::HostLimits::default()).await;
        assert!(!f.log().contains("connected id="));
        signal(pid, libc::SIGHUP);
        until(Instant::now() + WAIT, || {
            f.log().lines().any(|l| l == "draining")
        });
        assert!(host.child().try_wait().unwrap().is_none());
        signal(pid, libc::SIGTERM);
        drop(held);
    });
    let output = host.output(Instant::now() + WAIT);
    assert!(output.status.success(), "{output:?}");
    f.closed();
}

fn ignoring_signals(f: &Fixture) -> Command {
    let mut cmd = f.command(&["host", "--spawned"]);
    // SAFETY: signal is async-signal-safe and affects only the child.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                if libc::signal(sig, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    cmd
}

#[test]
fn ipc_signal_shutdown_inherited_ignore() {
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let f = Fixture::new();
        stop(&f, ready_command(&f, ignoring_signals(&f)), sig, false);
    }
}

#[test]
fn failed_publication_inherited_ignore() {
    let f = Fixture::new();
    check_occupied(&f, ignoring_signals(&f));
}

#[test]
fn ready_requires_publication() {
    let f = Fixture::new();
    check_occupied(&f, f.command(&["host", "--spawned"]));
}

fn check_occupied(f: &Fixture, cmd: Command) {
    fs::write(f.socket(), b"occupied").unwrap();
    let (_, events) = failed(cmd);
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

fn inherited_pipe(cmd: &mut Command, minimum: i32) -> io::PipeReader {
    use std::os::fd::AsRawFd;

    let (reader, writer) = io::pipe().unwrap();
    // SAFETY: F_DUPFD is async-signal-safe and gives only the child
    // a fresh descriptor without CLOEXEC. The closure owns the writer.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(writer.as_raw_fd(), libc::F_DUPFD, minimum) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    reader
}

#[test]
fn spawned_host_releases_the_commands_pipes() {
    let f = Fixture::new();
    let mut cmd = f.command(&["repo", "status"]);
    let pipes = [3, 1001].map(|minimum| inherited_pipe(&mut cmd, minimum));
    let end = Instant::now() + WAIT;
    let output = Running::spawn(cmd).output(end);
    assert!(output.status.success(), "{output:?}");
    let closed = pipes.each_ref().map(hung_up);
    async_test_within(WAIT, async {
        let (_, stream) = status(&f).await;
        let pid = stream.peer_cred().unwrap().pid().unwrap();
        signal(pid, libc::SIGTERM);
        drop(stream);
        until(end, || writes::ended(pid));
    });
    assert_eq!(closed, [true, true], "EOF at command exit (ordinary, high)");
}

#[test]
fn spawned_survives_closed_stderr() {
    let f = Fixture::new();
    let mut host = listener(&f);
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

fn failed_code(reports: &[PipeEvent]) -> Code {
    let Some(PipeEvent::Failed(failure)) = reports.last() else {
        panic!("no failure report: {reports:?}")
    };
    failure.code
}

/// `--descriptor` is the public descriptor only `init` supplies: with it the
/// product host publishes a missing store; without it, or with one that does
/// not hash to the pin, nothing is created.
#[test]
fn cli_host_descriptor_creates_the_store() {
    use deve_app::launch::descriptor_to_hex;
    let ledger = |f: &Fixture| f.store.join("ledger.redb");
    let f = Fixture::empty();
    let hex = descriptor_to_hex(&descriptor());
    assert_eq!(hex.len(), 96);
    // No descriptor: a directory with no store is missing one.
    let (_, reports) = failed(f.command(&["host", "--spawned"]));
    assert_eq!(failed_code(&reports), Code::StoreMissing);
    assert!(!ledger(&f).exists());
    // A descriptor of the wrong shape never reaches the host.
    for bad in [&hex[..95], "zz", ""] {
        let out = f
            .command(&["host", "--spawned", "--descriptor", bad])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty(), "{out:?}");
    }
    // A well-formed one that does not hash to the pin is refused, creating nothing.
    let other = Descriptor {
        nonce: [3; 16],
        ..descriptor()
    };
    let (_, reports) = failed(f.command(&[
        "host",
        "--spawned",
        "--descriptor",
        &descriptor_to_hex(&other),
    ]));
    assert_eq!(failed_code(&reports), Code::StoreCorrupt);
    assert!(!ledger(&f).exists());
    // The right one publishes the store and serves it.
    let host = ready_command(&f, f.command(&["host", "--spawned", "--descriptor", &hex]));
    assert!(ledger(&f).exists());
    stop(&f, host, libc::SIGTERM, false);
}

#[test]
fn ipc_server_build_host() {
    let target = tempfile::tempdir().unwrap();
    let binary = server_binary(target.path());
    let f = Fixture::new();
    stop(&f, ready(&f, &binary), libc::SIGTERM, false);
}

#[test]
fn cli_spawn_race() {
    let binary = deve();
    for _ in 0..10 {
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
            .arg(binary)
            .args(["repo", "status"])
            .stdin(read.try_clone().unwrap());
            f.args(&mut cmd);
            // Wait for even a late child to reach executable entry, where
            // it closes this writer. Only then can we count the hosts.
            families.push(inherited_pipe(&mut cmd, 3));
            clients.push(Running::spawn(cmd));
        }
        until(end, || {
            (0..8).all(|i| f.base.path().join(i.to_string()).exists())
        });
        drop(release); // EOF releases all eight blocked processes.
        let outputs: Vec<_> = clients.into_iter().map(|child| child.output(end)).collect();
        until(end, || families.iter().all(hung_up));
        async_test(async {
            let stream = UnixStream::connect(f.socket()).await.unwrap();
            let peer = stream.peer_cred().unwrap();
            assert_eq!(peer.uid(), f.run.metadata().unwrap().uid());
            let pid = peer.pid().unwrap();
            drop(stream);
            // The CLIs have exited, so no more children can start. Wait
            // out the losers before stopping the winner or one could take
            // over. Only the socket peer is ever signalled.
            let mut ps = Command::new("ps");
            ps.args(["-axww", "-o", "pid=,command="]);
            let processes = Running::spawn(ps).output(end);
            assert!(processes.status.success());
            let device = f.device.to_str().unwrap();
            let hosts: Vec<i32> = String::from_utf8_lossy(&processes.stdout)
                .lines()
                .filter(|line| line.contains(" host --spawned ") && line.contains(device))
                .map(|line| line.split_whitespace().next().unwrap().parse().unwrap())
                .collect();
            assert!(hosts.contains(&pid));
            until(end, || hosts.iter().all(|&p| p == pid || writes::ended(p)));
            let log = f.log();
            let logs: Vec<_> = fs::read_dir(&f.run)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|s| s == "log"))
                .collect();
            signal(pid, libc::SIGTERM);
            until(end, || writes::ended(pid));
            assert_eq!(logs.len(), 2);
            assert!(logs.contains(&f.log_path()));
            assert!(logs.contains(&f.socket().with_extension("process.log")));
            assert_eq!(log.lines().filter(|l| *l == "ready").count(), 1);
            assert_eq!(
                log.lines().filter(|l| l.starts_with("connected ")).count(),
                8,
                "{log}"
            );
        });
        f.closed();
        let expected = format!(
            "repo: {}\ninstance: {}\nstate: uninitialized\nreadable_versions: [1]\nfolder: none\n",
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
    let out = Command::new(deve()).arg("recover").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("--store <DIR>")
    );
    let f = Fixture::new();
    let out = f
        .command(&["repo", "status"])
        .arg("--spawned")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    // The time is over before there is a host to wait for.
    let mut cmd = f.command(&["repo", "status"]);
    cmd.args(["--deadline-ms", "0"]);
    assert_eq!(
        failed(cmd).0,
        "deve repo status: DeadlineExceeded\nthe time of --deadline-ms ran out\n"
    );
}

#[test]
fn manual_host_and_locked_start() {
    let mut f = Fixture::new();
    let mut cmd = f.command(&["host"]);
    let inherited = inherited_pipe(&mut cmd, 3);
    let mut host = Running::spawn(cmd);
    let log = f.log_path();
    until(Instant::now() + WAIT, || {
        fs::read_to_string(&log).is_ok_and(|s| s.lines().next() == Some("ready"))
    });
    assert!(!hung_up(&inherited), "a manual host keeps the pipe");
    // Contact the existing host, then try the same store via a second
    // runtime directory. Only the device election can fail here.
    let out = Running::spawn(f.command(&["repo", "status"])).output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    let original = f.run.clone();
    f.run = f.base.path().join("other");
    private(&f.run);
    let mut cmd = f.command(&["repo", "status"]);
    cmd.args(["--deadline-ms", "1500"]);
    let (line, events) = failed(cmd);
    assert!(
        line.starts_with("deve repo status: DeviceLocked\n"),
        "{line}"
    );
    for dir in [&f.device, &f.run] {
        assert!(line.contains(dir.to_str().unwrap()), "{line}");
    }
    assert!(events.is_empty());
    no_instance_files(&f);
    f.run = original;
    signal(host.child().id() as i32, libc::SIGTERM);
    let out = host.output(Instant::now() + WAIT);
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{out:?}"
    );
    f.closed();
}
