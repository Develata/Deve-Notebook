//! Observe the production binary from outside its store. Every outcome
//! must preserve names, inode identities, contents and change times.

use super::{Fixture, TableDefinition, deve, edit_store, fixture, ready, run};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Eq, PartialEq)]
struct Entry {
    path: PathBuf,
    ino: u64,
    changed: (i64, i64),
    digest: Option<[u8; 32]>,
}

fn image(dir: &Path) -> Vec<Entry> {
    let mut paths = vec![dir.to_owned()];
    paths.extend(fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()));
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let meta = path.symlink_metadata().unwrap();
            Entry {
                ino: meta.ino(),
                changed: (meta.ctime(), meta.ctime_nsec()),
                // The withheld table is compared directly after restoring access.
                digest: (meta.is_file() && meta.mode() & 0o777 != 0)
                    .then(|| Sha256::digest(fs::read(&path).unwrap()).into()),
                path,
            }
        })
        .collect()
}

fn attempt(f: &Fixture, pin: &str, scratch: &Path, error: Option<&str>) {
    let mut command = Command::new(deve());
    command
        .env_clear()
        .env("TMPDIR", scratch)
        .args(["check", "--store"])
        .arg(&f.store)
        .args(["--repo", pin]);
    let before = image(&f.store);
    let out = run(command);
    assert_eq!(before, image(&f.store));
    match error {
        None => {
            assert_eq!(out.status.code(), Some(0), "{out:?}");
            assert!(out.stderr.is_empty(), "{out:?}");
            assert_eq!(
                String::from_utf8(out.stdout).unwrap(),
                "Checked a private copy. The original store was unchanged. This check cannot \
                 establish freshness or full logical consistency.\n"
            );
        }
        Some(code) => {
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert!(out.stdout.is_empty(), "{out:?}");
            assert_eq!(
                String::from_utf8(out.stderr).unwrap(),
                format!("deve check: {code}\n")
            );
        }
    }
}

pub(super) fn check(f: &Fixture, error: Option<&str>) {
    let temp = tempfile::tempdir_in(f.base.path()).unwrap();
    attempt(f, &f.pin(), temp.path(), error);
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn original_is_read_only_on_success_and_refusal() {
    let f = fixture();
    let temp = tempfile::tempdir_in(f.base.path()).unwrap();
    let mut pin = f.pin();
    let before = image(&f.store);
    let store = f.store.to_str().unwrap();
    for args in [
        &["--store", store][..],
        &["--repo", &pin],
        &["--store", store, "--repo", "12"],
        &["--store", store, "--repo", &pin, "--json"],
    ] {
        let mut command = Command::new(deve());
        command
            .env_clear()
            .env("DEVE_STORE", store)
            .env("TMPDIR", temp.path())
            .arg("check")
            .args(args);
        let out = run(command);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert_eq!(image(&f.store), before);
    }
    check(&f, None);
    pin.replace_range(..1, if pin.starts_with('0') { "1" } else { "0" });
    attempt(&f, &pin, temp.path(), Some("PinMismatch"));
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    attempt(&f, &f.pin(), &f.store, Some("StoreIo"));
    attempt(&f, &f.pin(), &temp.path().join("absent"), Some("StoreIo"));
    assert!(!temp.path().join("absent").exists());

    let orphan = f.store.join(".ledger.sums.tmp");
    fs::write(&orphan, b"interrupted publication").unwrap();
    struct Restore<'a>(&'a Path);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0, Permissions::from_mode(0o700));
        }
    }
    let restore = Restore(&f.store);
    for item in fs::read_dir(&f.store).unwrap() {
        fs::set_permissions(item.unwrap().path(), Permissions::from_mode(0o400)).unwrap();
    }
    fs::set_permissions(&f.store, Permissions::from_mode(0o500)).unwrap();
    check(&f, None);
    drop(restore);
    fs::remove_file(f.store.join(".ledger.redb.lock")).unwrap();
    fs::remove_file(f.store.join("ledger.sums")).unwrap();
    check(&f, None);
}

#[test]
fn host_and_publication_exclude_a_check_but_a_crash_does_not() {
    let f = fixture();
    let publisher = File::options()
        .write(true)
        .open(f.store.join(".ledger.redb.lock"))
        .unwrap();
    publisher.try_lock().unwrap();
    check(&f, Some("StoreLocked"));
    drop(publisher);
    let host = ready(&f, deve());
    check(&f, Some("StoreLocked"));
    // Running kills and reaps the process without a clean close.
    drop(host);
    assert!(!f.store.join("ledger.sums").exists());
    check(&f, None);
}

#[test]
fn verify_recorded_blocks_and_tables_even_when_the_header_matches() {
    let f = fixture();
    let path = f.store.join("ledger.sums");
    let mut sums = fs::read(&path).unwrap();
    let end = sums.len() - 16;
    let mut short = sums[..end - 16].to_vec();
    let tail = Sha256::digest(&short);
    short.extend_from_slice(&tail[..16]);
    fs::write(&path, short).unwrap();
    check(&f, Some("StoreCorrupt"));
    fs::write(&path, &sums).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();
    // A privileged test user can still read a mode-000 file.
    let withheld = File::open(&path).is_err();
    check(&f, withheld.then_some("StoreIo"));
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), sums);

    let ledger = f.store.join("ledger.redb");
    let mut data = fs::read(&ledger).unwrap();
    let observed = sums[..end]
        .chunks_exact(16)
        .enumerate()
        .skip(1)
        .find(|(_, s)| s.iter().any(|b| *b != 0))
        .unwrap()
        .0;
    for at in [observed * 4096, 12] {
        data[at] ^= 1;
        fs::write(&ledger, &data).unwrap();
        check(&f, Some("StoreCorrupt"));
        data[at] ^= 1;
    }
    fs::write(&ledger, []).unwrap();
    check(&f, Some("StoreCorrupt"));
    fs::write(&ledger, &data).unwrap();
    // A valid trailing digest and matching header. Only the claim about
    // one non-header block has changed.
    let block = sums[..end]
        .chunks_exact_mut(16)
        .skip(1)
        .find(|s| s.iter().any(|b| *b != 0))
        .unwrap();
    block[0] ^= 1;
    block[1] |= 1;
    let digest = Sha256::digest(&sums[..end]);
    sums[end..].copy_from_slice(&digest[..16]);
    fs::write(&path, &sums).unwrap();
    check(&f, Some("StoreCorrupt"));
    sums[end] ^= 1;
    fs::write(&path, &sums).unwrap();
    check(&f, Some("StoreCorrupt"));
    fs::write(&path, b"short").unwrap();
    check(&f, Some("StoreCorrupt"));

    // redb can open the file, but the application needs this table.
    edit_store(&f, |txn| {
        assert!(
            txn.delete_table(TableDefinition::<&[u8], &[u8]>::new("heights"))
                .unwrap()
        );
    });
    check(&f, Some("DerivedMissing"));
}

#[test]
fn a_damaged_value_outside_the_binding_is_detected_without_a_table() {
    let f = fixture();
    let marker = b"this opaque value belongs to the physical integrity test only";
    // Put the same value in both candidate roots. A repository check
    // inspects neither this key nor its value. A page walk must inspect it.
    for n in 0_u8..2 {
        edit_store(&f, |txn| {
            let mut meta = txn
                .open_table(TableDefinition::<&[u8], &[u8]>::new("meta"))
                .unwrap();
            meta.insert(b"test-check".as_slice(), marker.as_slice())
                .unwrap();
            meta.insert(b"test-round".as_slice(), [n].as_slice())
                .unwrap();
        });
    }
    assert!(!f.store.join("ledger.sums").exists());
    check(&f, None);
    let path = f.store.join("ledger.redb");
    let mut bytes = fs::read(&path).unwrap();
    let locations: Vec<_> = bytes
        .windows(marker.len())
        .enumerate()
        .filter_map(|(at, b)| (b == marker).then_some(at))
        .collect();
    assert!(!locations.is_empty());
    for at in locations {
        bytes[at + 15] ^= 1;
    }
    fs::write(path, bytes).unwrap();
    check(&f, Some("StoreCorrupt"));
}

/// The supplied scratch factory is called after acquisition. Probe an
/// opener at this point, before handing the checker any writable file.
#[test]
fn source_lock_is_held_without_blocking_startup_or_writing_a_named_scratch() {
    use deve_ledger::store::{Options, Store, StoreError};
    let f = fixture();
    let before = image(&f.store);
    let named = tempfile::NamedTempFile::new_in(f.base.path()).unwrap();
    let result = Store::check(&f.store, f.repo, |store| {
        let lock = File::options()
            .write(true)
            .open(store.join(".ledger.redb.lock"))?;
        lock.try_lock()
            .expect("the publication probe should have ended");
        drop(lock);
        assert!(matches!(
            Store::open(store, f.repo, Options::default(), &|| None),
            Err(StoreError::StoreLocked)
        ));
        named.reopen()
    });
    assert!(matches!(result, Err(StoreError::Io(_))));
    assert_eq!(named.as_file().metadata().unwrap().len(), 0);
    assert_eq!(image(&f.store), before);
    Store::check(&f.store, f.repo, |_| {
        // An independent reader is allowed, including in another process.
        check(&f, None);
        tempfile::tempfile_in(f.base.path())
    })
    .unwrap();
    assert_eq!(image(&f.store), before);
    f.open().close().unwrap();
}

#[test]
fn incomplete_scratch_write_refuses_the_check() {
    let f = fixture();
    let before = image(&f.store);
    let scratch = tempfile::tempdir_in(f.base.path()).unwrap();
    // Limit only this child's regular-file writes. EFBIG on a partial
    // copy tests error handling without filling a real filesystem.
    let mut command = Command::new("/bin/sh");
    command
        .env_clear()
        .env("TMPDIR", scratch.path())
        .args(["-c", "trap '' XFSZ && ulimit -f 1 && exec \"$@\"", "capped"])
        .arg(deve())
        .args(["check", "--store"])
        .arg(&f.store)
        .args(["--repo", &f.pin()]);
    let result = run(command);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert_eq!(result.stderr, b"deve check: StoreIo\n");
    assert!(result.stdout.is_empty());
    assert_eq!(image(&f.store), before);
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
}

#[test]
fn a_lost_report_says_the_check_completed() {
    let f = fixture();
    let before = image(&f.store);
    let (_, gone) = std::os::unix::net::UnixStream::pair().unwrap();
    let out = Command::new(deve())
        .env_clear()
        .args(["check", "--store"])
        .arg(&f.store)
        .args(["--repo", &f.pin()])
        .stdout(std::os::fd::OwnedFd::from(gone))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        out.stderr.starts_with(b"deve check: the check passed, "),
        "{out:?}"
    );
    assert_eq!(image(&f.store), before);
}
