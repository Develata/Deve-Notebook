//! A bounded, single-write event log. No user-supplied strings.
use crate::device::agent;
use deve_local::{
    endpoint::{CheckedDirectory, SocketName},
    key_file::uid,
    state,
};

use deve_model::wire::RequestId;
use std::{
    collections::BTreeSet,
    ffi::CString,
    fs::{File, Permissions},
    io::{self, Seek, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};

const BOUND: usize = 256 * 1024;
struct Sink {
    file: File,
    bytes: usize,
    // Only failures already written in this log. Clearing on rollover
    // bounds this set by the same 256 KiB of lines, even under name churn.
    agents: BTreeSet<agent::Failure>,
}
#[derive(Clone)]
pub(super) struct Log(Arc<Mutex<Sink>>);

// Only the executable installs a hook. Library callers can run independent
// devices with independently scoped task and thread owners.
struct PanicTarget {
    log: Weak<Mutex<Sink>>,
    suspects: Weak<super::suspects::File>,
}
static PANIC_LOG: OnceLock<OnceLock<PanicTarget>> = OnceLock::new();

tokio::task_local! {
    /// The scope of each poll, including a panic before that poll returns.
    pub(super) static OWNER: Arc<std::path::Path>;
}

pub(super) fn owner() -> Option<Arc<std::path::Path>> {
    OWNER.try_with(Arc::clone).ok()
}

pub(super) fn inherit<T>(f: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let path = owner();
    move || match path {
        Some(p) => OWNER.sync_scope(p, f),
        None => f(),
    }
}

thread_local! {
    static IN_COMPARISON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// Comparison closures own disposable state and Reader handles only. Never
// unwind the writer or the thread owning the store through this boundary.
pub(super) fn comparison_job(job: impl FnOnce()) {
    IN_COMPARISON.set(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    IN_COMPARISON.set(false);
    drop(result);
}

/// Install once in the host process before opening the store.
pub fn install_panic_hook() {
    let target = PANIC_LOG.get_or_init(OnceLock::new);
    std::panic::set_hook(Box::new(move |info| {
        if let Some(log) = target.get().and_then(|t| t.log.upgrade())
            && let Some(location) = info.location()
        {
            panic_line(&log, location.file(), location.line());
        }
        if IN_COMPARISON.try_with(|flag| flag.get()).unwrap_or(false) {
            return;
        }
        if let Some(suspects) = target.get().and_then(|t| t.suspects.upgrade()) {
            suspects.abort(owner().as_deref());
        }
        std::process::abort();
    }));
}

fn panic_line(log: &Mutex<Sink>, file: &str, line: u32) {
    if let Ok(mut sink) = log.try_lock() {
        let file = file.rsplit('/').next().unwrap_or("?");
        if let Some(path) = owner() {
            let name = state::name(&path);
            let _ = sink.line(format_args!("panic {file}:{line} instance={name}"));
        } else {
            let _ = sink.line(format_args!("panic {file}:{line}"));
        }
    }
}

pub(super) enum Event {
    Ready,
    Peer(u32),
    Credentials,
    AgentKey(agent::Failure),
    Accept(i32),
    Connected(u64),
    Draining,
    Closed(u128),
    CloseFailed,
    /// The store stops the instance: the first cause's code.
    StoreFailed(&'static str),
    SyncScratch(Result<usize, io::ErrorKind>),
    PublishFailed,
    /// The host could not build a stream's push: a defect. The stream is reset.
    Stream(&'static str),
    /// The anchor checks of one settlement took long (S1 §11): their total.
    AnchorCheck {
        request: RequestId,
        total: Duration,
    },
}

struct Hex<'a>(&'a [u8]);

impl std::fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl Log {
    /// A log in an unnamed file, and a handle that reads it.
    #[cfg(test)]
    pub(super) fn scratch() -> (Self, File) {
        let file = tempfile::tempfile().unwrap();
        let reader = file.try_clone().unwrap();
        (Self(Arc::new(Mutex::new(Sink::new(file)))), reader)
    }

    /// The log of an instance, by its [state::name].
    pub(super) fn open(dir: &CheckedDirectory, name: &str) -> io::Result<Self> {
        Self::named(dir, format!("{name}.log"))
    }

    pub(super) fn process(
        dir: &CheckedDirectory,
        name: &SocketName,
        suspects: &Arc<super::suspects::File>,
    ) -> io::Result<Self> {
        let log = Self::named(dir, format!("{}.process.log", name.as_str()))?;
        if let Some(target) = PANIC_LOG.get() {
            let _ = target.set(PanicTarget {
                log: Arc::downgrade(&log.0),
                suspects: Arc::downgrade(suspects),
            });
        }
        Ok(log)
    }

    fn named(dir: &CheckedDirectory, name: String) -> io::Result<Self> {
        let name = CString::new(name).unwrap();
        // Directory::open_at adds O_NOFOLLOW and O_CLOEXEC and uses 0600.
        // Never truncate an existing hard link before validating its descriptor.
        let flags = libc::O_WRONLY | libc::O_NONBLOCK;
        let file = match dir
            .directory()
            .open_at(&name, flags | libc::O_CREAT | libc::O_TRUNC | libc::O_EXCL)
        {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                dir.directory().open_at(&name, flags)?
            }
            result => result?,
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.uid() != uid() || meta.nlink() != 1 {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        if meta.len() != 0 {
            file.set_len(0)?;
        }
        file.set_permissions(Permissions::from_mode(0o600))?;
        Ok(Self(Arc::new(Mutex::new(Sink::new(file)))))
    }
    /// For the log of the process. The next opening empties the store's own.
    pub(super) fn store_failed(&self, store: &std::path::Path, cause: &str) {
        let name = state::name(store);
        let mut sink = self.0.lock().expect("host log");
        let _ = sink.line(format_args!("store_failed cause={cause} instance={name}"));
    }

    pub(super) fn memory(&self, config: &super::Config) {
        let Some(a) = config.memory else { return };
        let mut sink = self.0.lock().expect("host log");
        if a.below_min {
            let _ = sink.line(format_args!(
                "less than 128 MB here, using the smallest sizes"
            ));
        }
        let _ = sink.line(format_args!(
            "memory bytes={} source={} views={} replicas={} redb={} instances={} connections={} connection_bytes={}",
            a.bytes, a.source, config.view_budget, config.replica_budget, config.cache_bytes, config.instances(),
            config.limits.connections, config.limits.connection_bytes
        ));
        let v = config.reads.versions;
        let m = config.missing;
        let _ = sink.line(format_args!(
            "memory versions={} version_bytes={} missing={} missing_bytes={}",
            v.entries, v.bytes, m.entries, m.bytes
        ));
    }

    pub(super) fn event(&self, event: Event) {
        use Event::*;
        let mut sink = self.0.lock().expect("host log");
        let _ = match event {
            Ready => sink.line(format_args!("ready")),
            Peer(id) => sink.line(format_args!("peer_refused uid={id}")),
            Credentials => sink.line(format_args!("credentials_failed")),
            AgentKey(failure) => sink.agent_key(failure),
            Accept(errno) => sink.line(format_args!("accept_failed errno={errno}")),
            Connected(id) => sink.line(format_args!("connected id={id}")),
            Draining => sink.line(format_args!("draining")),
            Closed(ms) => sink.line(format_args!("closed ms={ms}")),
            CloseFailed => sink.line(format_args!("close_failed")),
            StoreFailed(cause) => sink.line(format_args!("store_failed cause={cause}")),
            SyncScratch(Ok(n)) => sink.line(format_args!("sync_scratch retained={n}")),
            SyncScratch(Err(reason)) => sink.line(format_args!("sync_disabled scratch={reason:?}")),
            PublishFailed => sink.line(format_args!("publish_failed")),
            Stream(what) => sink.line(format_args!("stream_defect {what}")),
            AnchorCheck { request, total } => sink.line(format_args!(
                "anchor_check request={} total_ms={}",
                Hex(&request),
                total.as_millis()
            )),
        };
    }
}

impl Sink {
    fn new(file: File) -> Self {
        Self {
            file,
            bytes: 0,
            agents: BTreeSet::new(),
        }
    }

    fn agent_key(&mut self, failure: agent::Failure) -> io::Result<()> {
        if self.agents.contains(&failure) {
            return Ok(());
        }
        let entry = match failure.entry {
            Some(id) => Hex(&id).to_string(),
            None => "directory".to_owned(),
        };
        let io = failure
            .io
            .map(|kind| format!(" io={kind:?}"))
            .unwrap_or_default();
        self.line(format_args!(
            "agent_key_failed entry={entry} cause={}{}",
            failure.code, io
        ))?;
        self.agents.insert(failure);
        Ok(())
    }

    fn line(&mut self, args: std::fmt::Arguments<'_>) -> io::Result<()> {
        let mut buf = [0; 256];
        let mut dst = &mut buf[..];
        writeln!(dst, "{args}")?;
        let len = 256 - dst.len();
        if self.bytes + len > BOUND {
            self.file.set_len(0)?;
            self.file.rewind()?;
            self.bytes = 0;
            self.agents.clear();
            self.write(b"restarted\n")?;
        }
        self.write(&buf[..len])
    }
    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        let n = self.file.write(line)?;
        self.bytes += n;
        if n != line.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn agent_reports_follow_the_bounded_log() {
        let (log, mut reader) = Log::scratch();
        let problem = agent::Failure {
            entry: None,
            code: "DeviceKeyInsecureDirectory",
            io: None,
        };
        log.event(Event::AgentKey(problem));
        log.0.lock().unwrap().bytes = BOUND;
        log.event(Event::Ready);
        for _ in 0..2 {
            log.event(Event::AgentKey(problem));
        }
        reader.rewind().unwrap();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(
            text,
            "restarted\nready\nagent_key_failed entry=directory cause=DeviceKeyInsecureDirectory\n"
        );
    }

    #[test]
    fn bounded_lines_and_nonblocking_panic() {
        let log = Mutex::new(Sink::new(tempfile::tempfile().unwrap()));
        let mut sink = log.lock().unwrap();
        panic_line(&log, "private.rs", 123);
        assert_eq!(sink.bytes, 0);
        sink.file.write_all(&vec![b'x'; BOUND - 8]).unwrap();
        sink.bytes = BOUND - 8;
        sink.line(format_args!("1234567")).unwrap();
        assert_eq!(sink.file.metadata().unwrap().len(), BOUND as u64);
        drop(sink);
        panic_line(&log, "src/engine.rs", 42);
        let mut file = log.into_inner().unwrap().file;
        file.rewind().unwrap();
        assert!(file.metadata().unwrap().len() < 256);
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "restarted\npanic engine.rs:42\n");
    }
}

#[test]
fn comparison_hook_logs_and_returns() {
    use std::{io::Read, process::Command};
    const CHILD: &str = "DEVE_COMPARE_PANIC_CHILD";
    if std::env::var_os(CHILD).is_none() {
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .arg("comparison_hook_logs_and_returns")
                .env(CHILD, "1")
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    install_panic_hook();
    let (log, mut reader) = Log::scratch();
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
    let directory = deve_local::key_file::Directory::open_private(dir.path()).unwrap();
    let suspects = super::suspects::File::open(directory);
    let owner = dir.path().join("store");
    assert!(suspects.begin(&owner, false));
    assert!(
        PANIC_LOG
            .get()
            .unwrap()
            .set(PanicTarget {
                log: Arc::downgrade(&log.0),
                suspects: Arc::downgrade(&suspects),
            })
            .is_ok()
    );
    OWNER.sync_scope(Arc::from(owner.as_path()), || {
        comparison_job(|| panic!("never log this payload"))
    });
    assert!(!suspects.finished(&owner));
    reader.rewind().unwrap();
    let mut line = String::new();
    reader.read_to_string(&mut line).unwrap();
    assert!(line.starts_with("panic log.rs:") && !line.contains("payload"));
}
