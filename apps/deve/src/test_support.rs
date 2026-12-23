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

#[cfg(feature = "owner")]
thread_local! { pub(crate) static SIGNATURES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)}; }

#[cfg(feature = "owner")]
pub(crate) fn root_signature() {
    SIGNATURES.set(SIGNATURES.get() + 1);
    checkpoint("root-signature");
}

pub(crate) fn worker() -> Option<(PathBuf, String)> {
    let scratch = std::env::var_os(SCRATCH)?;
    Some((PathBuf::from(scratch), std::env::var(SLOT).unwrap()))
}

#[cfg(feature = "owner")]
pub(crate) fn state_root() -> PathBuf {
    if let Some((scratch, _)) = worker() {
        return scratch.join("state");
    }
    thread_local! {
        static SCRATCH: tempfile::TempDir = tempfile::tempdir().unwrap();
    }
    SCRATCH.with(|scratch| scratch.path().join("state"))
}

pub(crate) fn wait_until(mut predicate: impl FnMut() -> bool) {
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
pub(crate) fn observed<T>(observer: impl FnMut(&str) + 'static, body: impl FnOnce() -> T) -> T {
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
pub(crate) fn traced(body: impl FnOnce()) -> Vec<String> {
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
    /// By device and inode, what this thread's last fsync covered.
    static DURABLE: RefCell<HashMap<(u64, u64), Durable>> = RefCell::default();
}

fn inode(metadata: &fs::Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

/// `file` was just fsynced. For a directory, `names` is what it holds.
pub(crate) fn synced(file: &File, names: Option<Vec<CString>>) {
    let metadata = file.metadata().unwrap();
    let durable = match names {
        Some(names) => Durable::Names(names),
        None => {
            let mut bytes = vec![0; usize::try_from(metadata.len()).unwrap()];
            file.read_exact_at(&mut bytes, 0).unwrap();
            Durable::Bytes(bytes)
        }
    };
    DURABLE.with_borrow_mut(|all| all.insert(inode(&metadata), durable));
}

/// Forget what was fsynced in directories, as a new process knows nothing of it.
pub(crate) fn forget_synced_names() {
    DURABLE.with_borrow_mut(|all| all.retain(|_, durable| matches!(durable, Durable::Bytes(_))));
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
pub(crate) fn is_durable(scratch: &Path, path: &Path, wrote: bool) -> bool {
    let mut names = path.ancestors().take_while(|path| *path != scratch);
    let file = inode(&path.metadata().unwrap());
    // A file of another process can have the inode of one that this thread wrote, and that
    // is gone: Linux uses the numbers again.
    let bytes = !wrote
        || DURABLE.with_borrow(|all| match all.get(&file) {
            Some(Durable::Bytes(bytes)) => *bytes == fs::read(path).unwrap(),
            _ => false,
        });
    bytes && names.all(name_is_durable)
}

/// Whether a power loss now would leave `path` gone.
pub(crate) fn is_durably_gone(path: &Path) -> bool {
    let directory = inode(&path.parent().unwrap().metadata().unwrap());
    let known = DURABLE.with_borrow(|all| all.contains_key(&directory));
    known && !path.exists() && !name_is_durable(path)
}

pub(crate) fn checkpoint(stage: &str) {
    // The observer may pass checkpoints of its own. Those are not observed.
    if let Some(mut observer) = OBSERVER.take() {
        observer(stage);
        OBSERVER.set(Some(observer));
    }
    #[cfg(feature = "owner")]
    if stage == "generating" {
        ROOT_DRAWS.set(
            crate::identity_tests::ROOT_SEED
                .get()
                .map(|seed| (seed, false)),
        );
    }
    #[cfg(feature = "owner")]
    crate::identity_tests::initialization::observe(stage);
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

/// Kill a child process at each checkpoint that `body` passes, one child for each, and
/// run `check` on what it left. In the child this only runs `body`. Each gets the child's
/// scratch directory, which `before` prepares.
///
/// # Panics
/// If `body` passes no checkpoint.
pub(crate) fn killed_at_every_checkpoint(
    test: &str,
    before: impl Fn(&Path),
    body: impl Fn(&Path),
    check: impl Fn(&Path, &str),
) {
    let scratch = tempfile::tempdir().unwrap();
    before(scratch.path());
    let stages = traced(|| body(scratch.path()));
    assert!(!stages.is_empty());
    for (n, stage) in stages.iter().enumerate() {
        let scratch = tempfile::tempdir().unwrap();
        // The last scratch directory is gone, and its inodes can come back in this one.
        DURABLE.take();
        before(scratch.path());
        let stop = format!("#{}", n + 1);
        let mut child = Process::spawn(test, scratch.path(), "child", &stop, "");
        wait_until(|| scratch.path().join("child.stopped").exists());
        assert!(scratch.path().join(format!("child.{stage}")).exists());
        child.kill();
        check(scratch.path(), stage);
    }
}

#[cfg(feature = "owner")]
thread_local! {static ROOT_DRAWS:std::cell::Cell<Option<(u8,bool)>>=const{std::cell::Cell::new(None)};}

#[cfg(feature = "owner")]
pub(crate) fn fixture_random(out: &mut [u8]) -> Result<(), crate::os_random::Error> {
    match ROOT_DRAWS.take() {
        Some((seed, false)) => {
            assert_eq!(out.len(), 32);
            out.fill(seed);
            ROOT_DRAWS.set(Some((seed, true)));
            Ok(())
        }
        Some((seed, true)) => {
            assert_eq!(out.len(), 16);
            out.fill(if seed == 1 { 0 } else { seed });
            Ok(())
        }
        None => crate::os_random::getrandom(out),
    }
}

pub(crate) fn observe_contention(name: &CStr, file: &File) {
    if std::env::var_os(WATCH_LOCK).is_some_and(|watch| watch.as_encoded_bytes() == name.to_bytes())
    {
        assert!(matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)));
        checkpoint("blocked");
    }
}

pub(crate) struct Process(Child);

impl Process {
    pub(crate) fn spawn(
        test: &str,
        scratch: &Path,
        slot: &str,
        stop: &str,
        watch_lock: &str,
    ) -> Self {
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

    pub(crate) fn wait_success(&mut self) {
        wait_until(|| match self.0.try_wait().unwrap() {
            None => false,
            Some(status) => {
                assert!(status.success(), "child test failed: {status}");
                true
            }
        });
    }

    pub(crate) fn kill(&mut self) -> ExitStatus {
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
