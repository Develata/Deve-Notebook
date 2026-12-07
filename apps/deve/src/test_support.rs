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

pub(crate) fn checkpoint(stage: &str) {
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
        fs::write(scratch.join(format!("{slot}.{stage}")), []).unwrap();
        if std::env::var(STOP).as_deref() == Ok(stage) {
            wait_until(|| scratch.join(format!("{slot}.continue")).exists());
        }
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
