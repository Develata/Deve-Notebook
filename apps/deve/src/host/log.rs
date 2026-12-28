//! A bounded, single-write event log. No user-supplied strings.
use deve_local::{
    endpoint::{CheckedDirectory, SocketName},
    key_file::uid,
};

use deve_model::wire::RequestId;
use std::{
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
}
#[derive(Clone)]
pub(super) struct Log(Arc<Mutex<Sink>>);

// Only the entry installs a hook, for one host per process. Independent
// library invocations without a hook never publish a log globally.
static PANIC_LOG: OnceLock<OnceLock<Weak<Mutex<Sink>>>> = OnceLock::new();

/// Install once in the host process before opening the store.
pub fn install_panic_hook() {
    let target = PANIC_LOG.get_or_init(OnceLock::new);
    std::panic::set_hook(Box::new(move |info| {
        if let Some(log) = target.get().and_then(Weak::upgrade)
            && let Some(location) = info.location()
        {
            panic_line(&log, location.file(), location.line());
        }
        std::process::abort();
    }));
}

fn panic_line(log: &Mutex<Sink>, file: &str, line: u32) {
    if let Ok(mut sink) = log.try_lock() {
        let file = file.rsplit('/').next().unwrap_or("?");
        let _ = sink.line(format_args!("panic {file}:{line}"));
    }
}

pub(super) enum Event {
    Ready,
    Peer(u32),
    Credentials,
    Accept(i32),
    Connected(u64),
    Draining,
    Closed(u128),
    CloseFailed,
    /// The store stops the host: the first cause's code.
    StoreFailed(&'static str),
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
        (Self(Arc::new(Mutex::new(Sink { file, bytes: 0 }))), reader)
    }

    pub(super) fn open(dir: &CheckedDirectory, name: &SocketName) -> io::Result<Self> {
        let name = CString::new(format!("{}.log", name.as_str())).unwrap();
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
        let log = Self(Arc::new(Mutex::new(Sink { file, bytes: 0 })));
        if let Some(target) = PANIC_LOG.get() {
            let _ = target.set(Arc::downgrade(&log.0));
        }
        Ok(log)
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
            "memory bytes={} source={} views={} replicas={} redb={} connections={} connection_bytes={}",
            a.bytes, a.source, config.view_budget, config.replica_budget, config.cache_bytes,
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
            Accept(errno) => sink.line(format_args!("accept_failed errno={errno}")),
            Connected(id) => sink.line(format_args!("connected id={id}")),
            Draining => sink.line(format_args!("draining")),
            Closed(ms) => sink.line(format_args!("closed ms={ms}")),
            CloseFailed => sink.line(format_args!("close_failed")),
            StoreFailed(cause) => sink.line(format_args!("store_failed cause={cause}")),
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
    fn line(&mut self, args: std::fmt::Arguments<'_>) -> io::Result<()> {
        let mut buf = [0; 256];
        let mut dst = &mut buf[..];
        writeln!(dst, "{args}")?;
        let len = 256 - dst.len();
        if self.bytes + len > BOUND {
            self.file.set_len(0)?;
            self.file.rewind()?;
            self.bytes = 0;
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
    fn bounded_lines_and_nonblocking_panic() {
        let log = Mutex::new(Sink {
            file: tempfile::tempfile().unwrap(),
            bytes: 0,
        });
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
