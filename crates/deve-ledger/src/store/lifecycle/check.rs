//! D117 G5. Only the scratch descriptor is handed to a writable database.

use super::{
    FINAL, LOCK, ReadRows, Result, Stop, StoreError, binding, guard, missing, open_guarded,
};
use crate::store::{Options, Reader, disk, reader::DatabaseOwner};
use deve_model::RepoId;
use redb::{ReadableDatabase, StorageBackend, backends::FileBackend};
use std::fs::{self, File, TryLockError};
use std::io;
use std::ops::Bound::Unbounded;
use std::path::Path;
use std::sync::Arc;

fn regular(path: &Path) -> Result<File> {
    if !fs::symlink_metadata(path).map_err(missing)?.is_file() {
        return Err(StoreError::StoreCorrupt("expected a regular store file"));
    }
    File::open(path).map_err(missing)
}

// An opener holds this file across the gap between its lock probe and
// redb's real lock. A restored ledger may have no lock file. Once our
// shared range is held, a later creator cannot pass that probe.
// Probe it, then release it. Holding the publication lock during a full
// check would make a later host wait instead of reporting StoreLocked.
fn probe_publisher(directory: &Path) -> Result<()> {
    let file = match regular(&directory.join(LOCK)) {
        Err(StoreError::StoreMissing) => return Ok(()),
        other => other?,
    };
    file.try_lock_shared().map_err(|e| match e {
        TryLockError::WouldBlock => StoreError::StoreLocked,
        TryLockError::Error(e) => StoreError::LocksUnsupported(e),
    })?;
    Ok(())
}

pub(in crate::store) fn store<T>(
    directory: &Path,
    pin: RepoId,
    scratch: impl FnOnce(&Path) -> io::Result<File>,
    read: impl FnOnce(&Reader) -> Result<T>,
) -> Result<T> {
    let directory = directory.canonicalize().map_err(missing)?;
    let source = FileBackend::new(regular(&directory.join(FINAL))?);
    if !source
        .try_lock_shared_range(Unbounded, Unbounded)
        .map_err(|e| StoreError::LocksUnsupported(e.into()))?
    {
        return Err(StoreError::StoreLocked);
    }
    probe_publisher(&directory)?;
    let stopped = Arc::new(Stop::default());
    let copy =
        guard::Guard::checked_copy(&source, &directory, scratch(&directory)?, stopped.clone())?;
    let db = open_guarded(copy, true, &stopped, super::CACHE_BYTES)?;
    let verify = || {
        let txn = db.begin_read()?;
        binding(&txn, pin)?;
        let rows = ReadRows::read(&txn)?;
        disk::check_frame_count(&rows)?;
        rows.check_admission_counts()?;
        crate::store::folder::View::open(&txn)?.check()
    };
    stopped.checked(verify())?;
    let owner = DatabaseOwner::new(db);
    let reader = owner.reader(
        pin,
        &stopped,
        &super::Versions::new(Options::default())?,
        #[cfg(feature = "testkit")]
        crate::store::testkit::Observations::default().view_observer(),
        #[cfg(feature = "testkit")]
        (super::Point::ReaderAdmission, super::Point::ReaderSnapshot),
    );
    let result = read(&reader)?;
    stopped.checked(owner.close())?;
    Ok(result)
}
