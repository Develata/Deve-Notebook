//! The table is disposable, except that a *whole* table that disagrees
//! with the ledger witnesses a different close, or a fault that the store
//! met (D138). Refuse it without removal.
use super::{Sum, UNSEEN};
#[cfg(feature = "testkit")]
use crate::store::{Point, crash::barrier};
use crate::store::{
    Result, StoreError,
    lifecycle::{sync_directory, writable},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
};

pub(in crate::store) const TABLE: &str = "ledger.sums";
const TEMP: &str = ".ledger.sums.tmp";

/// How a table was left. Only its writer knows, and the ledger's own header
/// does not tell (D138).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Left {
    /// By a store that had opened and met no fault of the disk.
    Sound,
    /// In any other way. The next open compares the whole file first.
    Suspect,
}

impl Left {
    /// The last checksum covers the sums and then this mark. A table is read
    /// as one of the other kind only after a collision, or if the disk gives
    /// back the last sector of an earlier table (H4 of the work item).
    fn seal(self, mut sums: Sha256) -> Sum {
        if self == Self::Suspect {
            sums.update(b"suspect");
        }
        sums.finalize()[..16].try_into().unwrap()
    }
}

/// Exactly one sum per block in order, then the seal over those sums.
/// Stream a table of a different length as well. Its own length is never
/// trusted to choose an allocation.
fn read(path: &Path, expected: usize, sums: &mut Vec<Sum>) -> io::Result<Option<(u64, Left)>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || !meta.len().is_multiple_of(16) || meta.len() < 16 {
        return Ok(None);
    }
    let n = meta.len() / 16 - 1;
    let mut input = BufReader::new(File::open(path)?);
    // If the ledger grew anomalously, a complete table of the old
    // length can refuse it before allocating for the new length.
    if n == expected as u64 {
        super::resize(sums, expected, UNSEEN)?;
    }
    let mut hash = Sha256::new();
    let mut entry = UNSEEN;
    for i in 0..n {
        input.read_exact(&mut entry)?;
        hash.update(entry);
        if i < sums.len() as u64 {
            sums[i as usize] = entry;
        }
    }
    input.read_exact(&mut entry)?;
    if input.read(&mut [0])? != 0 {
        return Ok(None);
    }
    let mut kinds = [Left::Sound, Left::Suspect].into_iter();
    let left = kinds.find(|left| left.seal(hash.clone()) == entry);
    Ok(left.map(|left| (n, left)))
}

pub(super) enum Damaged {
    Recheck,
    #[cfg(unix)]
    Refuse,
}

pub(super) fn load(
    directory: &Path,
    expected: usize,
    sums: &mut Vec<Sum>,
    header: Sum,
    damaged: Damaged,
) -> Result<Option<Left>> {
    // An ordinary open can discard an unusable table and check the database.
    // An offline check must report a present but unreadable or torn witness.
    let whole = match read(&directory.join(TABLE), expected, sums) {
        Ok(Some(table)) => Some(table),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        _ if matches!(damaged, Damaged::Recheck) => None,
        Ok(None) => return Err(StoreError::StoreCorrupt("invalid checksum table")),
        Err(e) => return Err(e.into()),
    };
    #[cfg(feature = "testkit")]
    barrier(Point::SumsReadAfter);
    let Some((n, left)) = whole else {
        return Ok(None);
    };
    if n != expected as u64 || sums.first() != Some(&header) {
        return Err(StoreError::StoreCorrupt(
            "ledger differs from its closed checksum table",
        ));
    }
    Ok(Some(left))
}

/// Only the publication lock holder consumes a table, before any writes.
/// Repeating a failed unlink/sync is safe, including after a process kill.
pub(in crate::store) fn remove(directory: &Path) -> io::Result<()> {
    match fs::remove_file(directory.join(TABLE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    // An orphan cannot be mistaken for the published table. Refusing to
    // overwrite it on close is safe even if it cannot be removed here.
    let _ = fs::remove_file(directory.join(TEMP));
    #[cfg(feature = "testkit")]
    barrier(Point::SumsRemoveAfter);
    sync_directory(directory)?;
    #[cfg(feature = "testkit")]
    barrier(Point::SumsRemovalSyncAfter);
    Ok(())
}

/// The ledger itself has already been synced under its lock.
pub(super) fn leave(directory: &Path, sums: &[Sum], left: Left) -> io::Result<()> {
    #[cfg(feature = "testkit")]
    barrier(Point::SumsLedgerSyncAfter);
    let temp = directory.join(TEMP);
    let file = writable().create_new(true).open(&temp)?;
    #[cfg(feature = "testkit")]
    barrier(Point::SumsCreateAfter);
    let mut file = BufWriter::new(file);
    let mut hash = Sha256::new();
    for chunk in sums.chunks(4096) {
        hash.update(chunk.as_flattened());
        file.write_all(chunk.as_flattened())?;
    }
    #[cfg(feature = "testkit")]
    barrier(Point::SumsBodyAfter);
    file.write_all(&left.seal(hash))?;
    file.into_inner()?.sync_all()?;
    #[cfg(feature = "testkit")]
    barrier(Point::SumsFileSyncAfter);
    fs::rename(temp, directory.join(TABLE))?;
    #[cfg(feature = "testkit")]
    barrier(Point::SumsRenameAfter);
    sync_directory(directory)?;
    #[cfg(feature = "testkit")]
    barrier(Point::SumsPublishAfter);
    Ok(())
}
