//! Cross-process device publication and unlock locking.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deve_app::device::{DeviceKey, KeyStore};
use tempfile::tempdir;

const SCRATCH: &str = "DEVE_P4A_PROCESS_TEST_DIR";
const SLOT: &str = "DEVE_P4A_PROCESS_TEST_SLOT";

fn child(test: &str, scratch: &Path, slot: usize) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(SCRATCH, scratch)
        .env(SLOT, slot.to_string())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "child process did not reach its checkpoint"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_success(child: &mut Child) {
    wait_until(|| match child.try_wait().unwrap() {
        None => false,
        Some(status) => {
            assert!(status.success(), "child test failed: {status}");
            true
        }
    });
}

#[test]
fn processes_share_one_device_key() {
    if let Some(scratch) = std::env::var_os(SCRATCH) {
        let scratch = Path::new(&scratch);
        let slot = std::env::var(SLOT).unwrap();
        fs::write(scratch.join(format!("{slot}.ready")), []).unwrap();
        wait_until(|| scratch.join("start").exists());
        let key = DeviceKey::open_or_create(&scratch.join("device")).unwrap();
        fs::write(scratch.join(format!("{slot}.pub")), key.public_key().0).unwrap();
        return;
    }

    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    const PROCESSES: usize = 8;
    let mut children: Vec<_> = (0..PROCESSES)
        .map(|slot| child("processes_share_one_device_key", scratch, slot))
        .collect();
    wait_until(|| (0..PROCESSES).all(|slot| scratch.join(format!("{slot}.ready")).exists()));
    fs::write(scratch.join("start"), []).unwrap();
    for process in &mut children {
        wait_for_success(process);
    }

    let device_dir = scratch.join("device");
    let winner = DeviceKey::open_or_create(&device_dir).unwrap().public_key();
    for slot in 0..PROCESSES {
        assert_eq!(
            fs::read(scratch.join(format!("{slot}.pub"))).unwrap(),
            winner.0
        );
    }
    assert_eq!(fs::read_dir(device_dir).unwrap().count(), 1);
}

#[cfg(feature = "owner")]
#[test]
fn unlock_lock_waits_across_processes() {
    use deve_app::unlock::UnlockLock;

    if let Some(scratch) = std::env::var_os(SCRATCH) {
        let scratch = Path::new(&scratch);
        let lock_path = scratch.join("unlock");
        let file = fs::OpenOptions::new().write(true).open(&lock_path).unwrap();
        assert!(matches!(
            file.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        fs::write(scratch.join("blocked"), []).unwrap();
        let _guard = UnlockLock::acquire(&lock_path).unwrap();
        fs::write(scratch.join("acquired"), []).unwrap();
        return;
    }
    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    let guard = UnlockLock::acquire(&scratch.join("unlock")).unwrap();
    let mut process = child("unlock_lock_waits_across_processes", scratch, 0);
    wait_until(|| scratch.join("blocked").exists());
    assert!(process.try_wait().unwrap().is_none());
    assert!(!scratch.join("acquired").exists());
    drop(guard);
    wait_for_success(&mut process);
    assert!(scratch.join("acquired").exists());
}
