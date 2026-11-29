//! B6.0: one writer per database file, across processes, under redb 5.0.0
//! (`docs/work/1b-b6.md`, "redb"; architecture §5's process model).
//!
//! The test re-runs its own binary as a second process, which tries to open
//! the database the first process holds. redb's default
//! `ConcurrencyMode::ExclusiveWriter` locks the whole file (`File::try_lock`,
//! `flock(LOCK_EX | LOCK_NB)` on Unix), so the second open must fail with
//! `DatabaseAlreadyOpen`, and succeed once the first handle is dropped.

use redb::{Database, DatabaseError};
use std::path::Path;
use std::process::Command;

/// Set in the child: the database path it should try to open.
const CHILD_ENV: &str = "DEVE_B6_REDB_LOCK_CHILD";

/// The child's exit codes.
const OPENED: i32 = 10;
const ALREADY_OPEN: i32 = 11;
const OTHER_ERROR: i32 = 12;

/// The child half: does nothing unless the parent set `CHILD_ENV`.
#[test]
fn child_probe() {
    let Ok(path) = std::env::var(CHILD_ENV) else {
        return;
    };
    let code = match Database::create(&path) {
        Ok(_) => OPENED,
        Err(DatabaseError::DatabaseAlreadyOpen) => ALREADY_OPEN,
        Err(e) => {
            eprintln!("child: unexpected error: {e}");
            OTHER_ERROR
        }
    };
    std::process::exit(code);
}

/// Runs `child_probe` in a new process against `path`; returns its exit code.
fn probe(path: &Path) -> i32 {
    let exe = std::env::current_exe().expect("test binary path");
    let status = Command::new(exe)
        .args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, path)
        .status()
        .expect("spawning the child");
    status.code().expect("child exited normally")
}

#[test]
fn a_second_process_cannot_open_a_held_database() {
    let dir = std::env::temp_dir().join(format!("deve-b6-redb-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.redb");
    let db = Database::create(&path).expect("first open");
    assert_eq!(
        probe(&path),
        ALREADY_OPEN,
        "the held file must refuse a second process"
    );
    drop(db);
    assert_eq!(probe(&path), OPENED, "the released file must open");
    std::fs::remove_dir_all(&dir).unwrap();
}
