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

const TABLE: &str = "ledger.sums";
const TEMP: &str = ".ledger.sums.tmp";

/// Exactly one sum per block in order, then a checksum over those sums.
/// Stream a table of a different length as well. Its own length is never
/// trusted to choose an allocation.
fn read(path: &Path, expected: usize, sums: &mut Vec<Sum>) -> io::Result<Option<u64>> {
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
    Ok((input.read(&mut [0])? == 0 && hash.finalize()[..16] == entry).then_some(n))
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
) -> Result<bool> {
    // An ordinary open can discard an unusable table and check the database.
    // An offline check must report a present but unreadable or torn witness.
    let whole = match read(&directory.join(TABLE), expected, sums) {
        Ok(Some(n)) => Some(n),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        _ if matches!(damaged, Damaged::Recheck) => None,
        Ok(None) => return Err(StoreError::StoreCorrupt("invalid checksum table")),
        Err(e) => return Err(e.into()),
    };
    #[cfg(feature = "testkit")]
    barrier(Point::SumsReadAfter);
    let Some(n) = whole else { return Ok(false) };
    if n != expected as u64 || sums.first() != Some(&header) {
        return Err(StoreError::StoreCorrupt(
            "ledger differs from its closed checksum table",
        ));
    }
    Ok(true)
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
pub(super) fn leave(directory: &Path, sums: &[Sum]) -> io::Result<()> {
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
    file.write_all(&hash.finalize()[..16])?;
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
