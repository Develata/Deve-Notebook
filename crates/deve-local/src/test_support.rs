//! Deterministic synchronization for the multiprocess filesystem tests.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

const SCRATCH: &str = "DEVE_P4A_UNIT_TEST_DIR";
const SLOT: &str = "DEVE_P4A_UNIT_TEST_SLOT";
const STOP: &str = "DEVE_P4A_UNIT_TEST_STOP";
const WATCH_LOCK: &str = "DEVE_P4A_UNIT_TEST_WATCH_LOCK";

pub fn worker() -> Option<(PathBuf, String)> {
    let scratch = std::env::var_os(SCRATCH)?;
    Some((PathBuf::from(scratch), std::env::var(SLOT).unwrap()))
}

pub fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "child process did not reach its checkpoint"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

type Observer = Box<dyn FnMut(&str)>;

thread_local! {
    /// What else the current thread does at a checkpoint.
    static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
}

/// Run `body`, and `observer` at each checkpoint that this thread passes meanwhile.
pub fn observed<T>(observer: impl FnMut(&str) + 'static, body: impl FnOnce() -> T) -> T {
    struct Remove;
    impl Drop for Remove {
        fn drop(&mut self) {
            OBSERVER.take();
        }
    }
    let _remove = Remove;
    OBSERVER.set(Some(Box::new(observer)));
    body()
}

/// The checkpoints that `body` passes, in order.
pub fn traced(body: impl FnOnce()) -> Vec<String> {
    let stages = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&stages);
    observed(move |stage| log.borrow_mut().push(stage.to_owned()), body);
    stages.take()
}

/// What an fsync covered: the names in a directory, or a file's bytes.
enum Durable {
    Names(Vec<CString>),
    Bytes(Vec<u8>),
}

thread_local! {
    /// By device and inode, what this thread's last fsync covered. Linux gives the inode of
    /// a removed file to a new one, so no record may outlive its scratch directory, or its
    /// process ([`forget_synced`]).
    static DURABLE: RefCell<HashMap<(u64, u64), Durable>> = RefCell::default();
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

fn inode(metadata: &fs::Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

/// Record only a successful sync, and only on an armed test thread.
pub fn synced(
    file: &File,
    result: std::io::Result<()>,
    directory: Option<&crate::key_file::Directory>,
) -> std::io::Result<()> {
    result?;
    if !RECORDING.get() {
        return Ok(());
    }
    let metadata = file.metadata().unwrap();
    let durable = match directory {
        Some(dir) => Durable::Names(dir.names()?),
        None => {
            let mut bytes = vec![0; usize::try_from(metadata.len()).unwrap()];
            file.read_exact_at(&mut bytes, 0).unwrap();
            Durable::Bytes(bytes)
        }
    };
    DURABLE.with_borrow_mut(|all| all.insert(inode(&metadata), durable));
    Ok(())
}

/// Start a fresh fsync log on this thread, as for a new process.
pub fn forget_synced() {
    RECORDING.set(true);
    DURABLE.take();
}

/// Whether this thread's fsyncs cover this name in its directory.
fn name_is_durable(path: &Path) -> bool {
    let directory = inode(&path.parent().unwrap().metadata().unwrap());
    let name = path.file_name().unwrap().as_encoded_bytes();
    DURABLE.with_borrow(|all| match all.get(&directory) {
        Some(Durable::Names(names)) => names.iter().any(|durable| durable.to_bytes() == name),
        _ => false,
    })
}

/// Whether a power loss now would leave `path` as it is: every name on the way to it from
/// `scratch`, and its bytes, if this thread wrote them.
pub fn is_durable(scratch: &Path, path: &Path, wrote: bool) -> bool {
    let mut names = path.ancestors().take_while(|path| *path != scratch);
    let file = inode(&path.metadata().unwrap());
    let bytes = DURABLE.with_borrow(|all| match all.get(&file) {
        Some(Durable::Bytes(bytes)) => *bytes == fs::read(path).unwrap(),
        _ => !wrote,
    });
    bytes && names.all(name_is_durable)
}

/// Whether a power loss now would leave `path` gone.
pub fn is_durably_gone(path: &Path) -> bool {
    let directory = inode(&path.parent().unwrap().metadata().unwrap());
    let known = DURABLE.with_borrow(|all| all.contains_key(&directory));
    known && !path.exists() && !name_is_durable(path)
}

thread_local! {
    static IDENTITY: Cell<Option<fn(&str)>> = const { Cell::new(None) };
}

pub fn observe_identity(observer: fn(&str)) {
    IDENTITY.set(Some(observer));
}

pub fn checkpoint(stage: &str) {
    // The observer may pass checkpoints of its own. Those are not observed.
    if let Some(mut observer) = OBSERVER.take() {
        observer(stage);
        OBSERVER.set(Some(observer));
    }
    if let Some(observe) = IDENTITY.get() {
        observe(stage);
    }
    if let Some((scratch, slot)) = worker() {
        let passed = scratch.join(format!("{slot}.{stage}"));
        // A test's umask can keep it from writing the file again.
        if !passed.exists() {
            fs::write(passed, []).unwrap();
        }
        PASSED.set(PASSED.get() + 1);
        let stop = std::env::var(STOP).unwrap_or_default();
        if stop == stage {
            wait_until(|| scratch.join(format!("{slot}.continue")).exists());
        } else if stop == format!("#{}", PASSED.get()) {
            fs::write(scratch.join(format!("{slot}.stopped")), []).unwrap();
            wait_until(|| scratch.join(format!("{slot}.continue")).exists());
        }
    }
}

thread_local! {
    /// How many checkpoints this thread of a child process has passed.
    static PASSED: Cell<usize> = const { Cell::new(0) };
}
pub fn observe_contention(name: &CStr, file: &File) {
    if std::env::var_os(WATCH_LOCK).is_some_and(|watch| watch.as_encoded_bytes() == name.to_bytes())
    {
        assert!(matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)));
        checkpoint("blocked");
    }
}

pub struct Process(Child);

impl Process {
    pub fn spawn(test: &str, scratch: &Path, slot: &str, stop: &str, watch_lock: &str) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(SCRATCH, scratch)
            .env(SLOT, slot)
            .env(STOP, stop)
            .env(WATCH_LOCK, watch_lock)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(child)
    }

    pub fn wait_success(&mut self) {
        wait_until(|| match self.0.try_wait().unwrap() {
            None => false,
            Some(status) => {
                assert!(status.success(), "child test failed: {status}");
                true
            }
        });
    }

    pub fn kill(&mut self) -> ExitStatus {
        self.0.kill().unwrap();
        self.0.wait().unwrap()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
