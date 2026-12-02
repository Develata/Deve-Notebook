//! Deterministic synchronization for the multiprocess filesystem tests.

use std::ffi::CStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const SCRATCH: &str = "DEVE_P4A_UNIT_TEST_DIR";
const SLOT: &str = "DEVE_P4A_UNIT_TEST_SLOT";
const STOP: &str = "DEVE_P4A_UNIT_TEST_STOP";
const WATCH_LOCK: &str = "DEVE_P4A_UNIT_TEST_WATCH_LOCK";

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

pub(crate) fn checkpoint(stage: &str) {
    if let Some((scratch, slot)) = worker() {
        fs::write(scratch.join(format!("{slot}.{stage}")), []).unwrap();
        if std::env::var(STOP).as_deref() == Ok(stage) {
            wait_until(|| scratch.join(format!("{slot}.continue")).exists());
        }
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
