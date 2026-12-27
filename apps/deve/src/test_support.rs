//! Deterministic synchronization for the multiprocess filesystem tests.
pub(crate) use deve_local::test_support::*;
use std::path::Path;
#[cfg(feature = "owner")]
use std::path::PathBuf;
#[cfg(feature = "owner")]
thread_local! { pub(crate) static SIGNATURES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)}; }

#[cfg(feature = "owner")]
pub(crate) fn root_signature() {
    SIGNATURES.set(SIGNATURES.get() + 1);
    checkpoint("root-signature");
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

#[cfg(feature = "owner")]
pub(crate) fn identity(stage: &str) {
    if stage == "generating" {
        ROOT_DRAWS.set(
            crate::identity_tests::ROOT_SEED
                .get()
                .map(|seed| (seed, false)),
        );
    }
    #[cfg(feature = "owner")]
    crate::identity_tests::initialization::observe(stage);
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
        forget_synced();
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
