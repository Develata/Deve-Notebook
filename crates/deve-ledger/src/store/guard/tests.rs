//! Assertions on the storage boundary, independent of redb's page cache.
use super::*;
use crate::store::{ErrorClass, tests::Directory};
use proptest::prelude::*;
use redb::{ReadableDatabase, ReadableTable, backends::InMemoryBackend};
use std::fs;

fn open_memory(dir: &Path) -> (Guard<InMemoryBackend>, bool, Proof) {
    let file = InMemoryBackend::new();
    file.set_len(2 * BLOCK as u64).unwrap();
    file.write(12, &GEOMETRY).unwrap();
    Guard::new(file, Some(dir), Arc::default()).unwrap()
}

/// The next open of the same file, with the table that the last one left.
fn again<B: StorageBackend>(disk: Guard<B>, dir: &Path) -> crate::store::Result<Guard<B>> {
    assert!(dir.join("ledger.sums").is_file());
    Guard::new(disk.inner, Some(dir), Arc::default()).map(|(disk, full, _)| {
        assert!(!full && disk.from_table);
        disk
    })
}

#[test]
fn a_computed_checksum_cannot_be_the_unseen_marker() {
    assert!(matches!(remembered(UNSEEN), Err(Failure::Corrupt(_))));
    let mut present = UNSEEN;
    present[15] = 1;
    assert_eq!(remembered(present).unwrap(), present);
}

#[test]
fn the_checksum_vector_does_not_retain_spare_entries() {
    let mut sums = vec![];
    const GIB: usize = (1 << 30) / BLOCK;
    // Pinned toolchain, Vec payload only. This makes no claim about
    // allocator overhead, temporary reallocation peaks or elapsed time.
    for n in [1, 2, 3, 5, 10, GIB - 1, GIB, GIB, GIB - 1, 1, 0] {
        resize(&mut sums, n, UNSEEN).unwrap();
        assert_eq!(sums.len(), n);
        assert_eq!(sums.capacity() * size_of::<Sum>(), 16 * n);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn matches_bytes_across_partial_writes_and_regrowth(
        steps in prop::collection::vec((0..4u8, any::<u16>(), any::<u16>(), any::<u8>()), 1..60)
    ) {
        let (disk, _, _) = Guard::new(InMemoryBackend::new(), None, Arc::default()).unwrap();
        let mut model = vec![0; 3 * BLOCK];
        disk.set_len(model.len() as u64).unwrap();
        for (op, a, b, value) in steps {
            let at = a as usize % (model.len() + 1);
            let n = b as usize % (model.len() + 1 - at);
            match op {
                0 => {
                    let len = (a as usize % 7) * BLOCK;
                    disk.set_len(len as u64).unwrap();
                    model.resize(len, 0);
                }
                1 | 2 => {
                    disk.write(at as u64, &vec![value; n]).unwrap();
                    model[at..at+n].fill(value);
                }
                _ => {
                    let mut out = vec![0; n];
                    disk.read(at as u64, &mut out).unwrap();
                    prop_assert_eq!(out, &model[at..at+n]);
                }
            }
            let mut bytes = vec![0; model.len()];
            disk.read(0, &mut bytes).unwrap();
            prop_assert_eq!(&bytes, &model);
        }
    }
}

#[test]
fn first_header_and_length_are_remembered_before_redb_reads() {
    for change_length in [false, true] {
        let dir = Directory::new();
        let (disk, full, proof) = open_memory(&dir.0);
        assert!(full);
        if change_length {
            disk.inner.set_len(BLOCK as u64).unwrap();
        } else {
            // Even a short read checks the rest of the enclosing block.
            disk.inner.write(222, &[1]).unwrap();
        }
        let error = disk.read(0, &mut [0; 16]).unwrap_err();
        let first = StoreError::from(redb::Error::from(error));
        assert!(matches!(first, StoreError::StoreCorrupt(_)));
        assert_eq!(
            disk.stop.checked(Ok(())).unwrap_err().class(),
            ErrorClass::Corrupt
        );
        assert!(disk.write(0, &[7]).is_err());
        assert!(disk.set_len(0).is_err());
        assert!(disk.sync_data().is_err());
        proof.opened();
        disk.close().unwrap();
        // D138. The table was missing here before, and the next open would
        // have taken the changed header or length for the right one.
        let left = fs::read(dir.0.join("ledger.sums")).unwrap();
        assert_eq!(left.len(), 3 * 16);
        assert!(matches!(
            again(disk, &dir.0),
            Err(StoreError::StoreCorrupt(_))
        ));
        assert_eq!(fs::read(dir.0.join("ledger.sums")).unwrap(), left);
    }
}

// Model the table independently, including a short final copy buffer. A
// changed source block is admissible only if it had no recorded checksum.
// Even then the copy must remember the bytes it actually received.
#[cfg(unix)]
#[test]
fn check_copy_matches_the_raw_image_and_keeps_its_own_witness() {
    use redb::backends::FileBackend;
    use std::fs::File;
    for n in [2, 15, 16, 17, 33] {
        let mut data: Vec<_> = (0..n * BLOCK).map(|i| (i / BLOCK) as u8).collect();
        data[12..24].copy_from_slice(&GEOMETRY);
        let recorded: Vec<u8> = data
            .chunks_exact(BLOCK)
            .flat_map(|b| Sha256::digest(b).into_iter().take(16))
            .collect();
        let last = data.len() - 1;
        data[last] ^= 1;
        let dir = Directory::new();
        let ledger = dir.0.join("ledger.redb");
        let witness = dir.0.join("ledger.sums");
        fs::write(&ledger, &data).unwrap();
        let source = FileBackend::new(File::open(&ledger).unwrap());
        for known in [false, true] {
            let mut table = recorded.clone();
            if !known {
                table[16 * (n - 1)..].fill(0);
            }
            let tail = Sha256::digest(&table);
            table.extend_from_slice(&tail[..16]);
            fs::write(&witness, &table).unwrap();
            let path = dir.0.join("scratch");
            let scratch = File::options()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            fs::remove_file(path).unwrap();
            let copy = Guard::checked_copy(&source, &dir.0, scratch, Arc::default());
            if known {
                assert!(matches!(copy, Err(StoreError::StoreCorrupt(_))));
            } else {
                let disk = copy.unwrap();
                let mut read = vec![0; data.len()];
                disk.read(0, &mut read).unwrap();
                assert_eq!(read, data);
                disk.inner.write(last as u64, &[data[last] ^ 2]).unwrap();
                assert!(disk.read(last as u64, &mut [0]).is_err());
                assert_eq!(
                    disk.stop.checked(Ok(())).unwrap_err().class(),
                    ErrorClass::Corrupt
                );
                disk.close().unwrap();
            }
            assert_eq!(fs::read(&ledger).unwrap(), data);
            assert_eq!(fs::read(&witness).unwrap(), table);
        }
    }
}

#[test]
fn partial_write_does_not_bless_damaged_neighbouring_bytes() {
    let dir = Directory::new();
    let (disk, _, _) = open_memory(&dir.0);
    disk.write(BLOCK as u64, &[1; BLOCK]).unwrap();
    disk.inner.write((BLOCK + 123) as u64, &[2]).unwrap();
    assert!(disk.write((BLOCK - 1) as u64, &[3, 3]).is_err());
    let mut out = [0; 2];
    disk.inner.read((BLOCK - 1) as u64, &mut out).unwrap();
    assert_eq!(out, [0, 1]);
}

#[test]
fn no_table_before_success_or_after_unwinding() {
    let dir = Directory::new();
    let (disk, _, _) = open_memory(&dir.0);
    disk.close().unwrap();
    assert!(!dir.0.join("ledger.sums").exists());
    let (disk, _, proof) = open_memory(&dir.0);
    proof.opened();
    struct Unwind<'a>(&'a Guard<InMemoryBackend>);
    impl Drop for Unwind<'_> {
        fn drop(&mut self) {
            let _ = self.0.write(0, &[3]);
        }
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _write_on_drop = Unwind(&disk);
        panic!("test unwind")
    }));
    assert!(disk.len().is_err());
    disk.close().unwrap();
    assert!(!dir.0.join("ledger.sums").exists());
}

#[derive(Debug)]
struct Full(InMemoryBackend);
impl StorageBackend for Full {
    fn len(&self) -> Result<u64, BackendError> {
        self.0.len()
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        self.0.read(offset, out)
    }
    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.0.set_len(len)
    }
    fn sync_data(&self) -> Result<(), BackendError> {
        self.0.sync_data()
    }
    fn write(&self, _: u64, _: &[u8]) -> Result<(), BackendError> {
        Err(io::Error::from(io::ErrorKind::StorageFull).into())
    }
}

#[test]
fn a_full_disk_stays_the_cause_even_for_previous_io() {
    let (disk, _, _) = Guard::new(Full(InMemoryBackend::new()), None, Arc::default()).unwrap();
    disk.set_len(BLOCK as u64).unwrap();
    for result in [
        disk.write(0, &[1; BLOCK]),
        disk.read(0, &mut [0]),
        disk.sync_data(),
    ] {
        assert_eq!(
            io::Error::from(result.unwrap_err()).kind(),
            io::ErrorKind::StorageFull
        );
    }
    for suppressed in [
        Ok(()),
        Err(redb::StorageError::PreviousIo.into()),
        Err(redb::CommitError::Storage(redb::StorageError::PreviousIo).into()),
        Err(redb::CommitError::TransactionPoisoned.into()),
    ] {
        let error = disk.stop.read_result(suppressed).unwrap_err();
        assert!(matches!(error, StoreError::Io(e) if e.kind() == io::ErrorKind::StorageFull));
    }
    assert!(matches!(disk.stop.active(), Err(StoreError::StoreStopped)));
}

#[test]
fn concurrent_partial_writes_and_the_first_disk_error_are_serialized() {
    let dir = Directory::new();
    let (disk, _, proof) = open_memory(&dir.0);
    proof.opened();
    let base = BLOCK as u64;
    std::thread::scope(|scope| {
        for i in 0..8_u8 {
            let disk = &disk;
            scope.spawn(move || {
                for value in 0..16 {
                    disk.write(base + u64::from(i), &[i + value]).unwrap();
                }
            });
        }
    });
    let mut out = [0; 8];
    disk.read(base, &mut out).unwrap();
    assert_eq!(out, [15, 16, 17, 18, 19, 20, 21, 22]);
    disk.inner.write(base, &[99]).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let fault = disk.read(base, &mut [0; 1]).unwrap_err();
                let err = StoreError::from(redb::Error::from(fault));
                assert!(matches!(
                    err,
                    StoreError::StoreCorrupt("changed ledger block")
                ));
                assert!(disk.write(base, &[4; BLOCK]).is_err());
            });
        }
    });
    disk.inner.read(base, &mut out).unwrap();
    assert_eq!(out[0], 99);
    disk.close().unwrap();
    // D138. No table was left here before, so nothing would have remembered
    // that the store wrote 15. Now no open gets past the table until the
    // block is right.
    let copy = InMemoryBackend::new();
    copy.set_len(2 * base).unwrap();
    let mut bytes = [0; 2 * BLOCK];
    disk.inner.read(0, &mut bytes).unwrap();
    copy.write(0, &bytes).unwrap();
    assert!(matches!(
        again(disk, &dir.0),
        Err(StoreError::StoreCorrupt("changed ledger block"))
    ));
    copy.write(base, &[15]).unwrap();
    let (disk, full, _) = Guard::new(copy, Some(&dir.0), Arc::default()).unwrap();
    assert!(!full);
    disk.read(base, &mut out).unwrap();
    assert_eq!(out, [15, 16, 17, 18, 19, 20, 21, 22]);
}

/// A file in memory that survives its guard. Reads fail from the moment that
/// `reads_fail` is set, or that a write leaves the header flags of `fail_at`
/// (redb 5.0.0, header.rs: 2 recovery required, 4 a two-phase commit).
#[derive(Clone, Debug, Default)]
struct Kept(Arc<KeptFile>);
#[derive(Debug, Default)]
struct KeptFile {
    bytes: Mutex<Vec<u8>>,
    reads_fail: AtomicBool,
    fail_at: Mutex<Option<u8>>,
    /// A path, and for each read since then whether a file had that name.
    watched: Mutex<Option<(PathBuf, Vec<bool>)>>,
}
impl Kept {
    fn flags(&self) -> u8 {
        self.0.bytes.lock().unwrap()[9] & 6
    }
    fn flip(&self, block: usize) {
        self.0.bytes.lock().unwrap()[block * BLOCK + 5] ^= 1;
    }
    fn heal(&self) {
        *self.0.fail_at.lock().unwrap() = None;
        self.0.reads_fail.store(false, Ordering::Relaxed);
    }
}
impl StorageBackend for Kept {
    fn len(&self) -> Result<u64, BackendError> {
        Ok(self.0.bytes.lock().unwrap().len() as u64)
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        if let Some((path, reads)) = &mut *self.0.watched.lock().unwrap() {
            reads.push(path.is_file());
        }
        if self.0.reads_fail.load(Ordering::Relaxed) {
            return Err(io::Error::from_raw_os_error(5).into());
        }
        let at = offset as usize;
        out.copy_from_slice(&self.0.bytes.lock().unwrap()[at..at + out.len()]);
        Ok(())
    }
    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.0.bytes.lock().unwrap().resize(len as usize, 0);
        Ok(())
    }
    fn sync_data(&self) -> Result<(), BackendError> {
        Ok(())
    }
    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        let at = offset as usize;
        self.0.bytes.lock().unwrap()[at..at + data.len()].copy_from_slice(data);
        if at <= 9 && *self.0.fail_at.lock().unwrap() == Some(self.flags()) {
            self.0.reads_fail.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
}

const ROWS: redb::TableDefinition<u64, &[u8]> = redb::TableDefinition::new("rows");

fn redb_on(
    guard: Guard<Kept>,
    full: bool,
    proof: Proof,
) -> Result<redb::Database, redb::DatabaseError> {
    let mut builder = redb::Builder::new();
    builder.set_cache_size(0).set_check_integrity_on_open(full);
    let db = builder.create_with_backend(guard)?;
    proof.opened();
    Ok(db)
}

fn put(db: &redb::Database, n: u64) {
    let txn = db.begin_write().unwrap();
    let mut rows = txn.open_table(ROWS).unwrap();
    for i in 0..200 {
        rows.insert(i, [n as u8; 100].as_slice()).unwrap();
    }
    drop(rows);
    txn.commit().unwrap();
}

/// D138. redb itself on the guard. Whether the next open compares the whole
/// file is the word of the table. The header cannot tell: a fault early in
/// an open leaves it as a clean close did, and one inside redb's repair can
/// leave a third form. Nothing here depends on what redb reads at an open,
/// so not on its debug assertions either.
#[test]
fn a_table_that_no_sound_close_left_is_compared_before_it_is_removed() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Closed,
        NoAccess,
        AtFirstRead,
        AfterCommit,
        InRepair,
    }
    use End::*;
    for end in [Closed, NoAccess, AtFirstRead, AfterCommit, InRepair] {
        let dir = Directory::new();
        let table = dir.0.join("ledger.sums");
        let disk = Kept::default();
        let guard = || Guard::new(disk.clone(), Some(&dir.0), Arc::default());
        let open = || {
            let (guard, full, proof) = guard().unwrap();
            redb_on(guard, full, proof)
        };
        let (new, full, proof) = Guard::new(disk.clone(), None, Arc::default()).unwrap();
        let db = redb_on(new, full, proof).unwrap();
        (0..5).for_each(|n| put(&db, n));
        db.close().unwrap();
        // The first open with a directory checks the file in full.
        open().unwrap().close().unwrap();
        assert_eq!(disk.flags(), 4);
        match end {
            Closed => {}
            NoAccess => guard().unwrap().0.close().unwrap(),
            AtFirstRead => {
                let (guard, full, proof) = guard().unwrap();
                disk.0.reads_fail.store(true, Ordering::Relaxed);
                assert!(redb_on(guard, full, proof).is_err());
                assert_eq!(disk.flags(), 4);
            }
            AfterCommit | InRepair => {
                let db = open().unwrap();
                put(&db, 5);
                disk.0.reads_fail.store(true, Ordering::Relaxed);
                assert!(db.begin_read().is_err());
                assert!(db.close().is_err());
                assert_eq!(disk.flags(), 2);
            }
        }
        disk.heal();
        if end == InRepair {
            // redb has cleared the flag of the recovery, and has not yet
            // made the commit that ends its repair.
            *disk.0.fail_at.lock().unwrap() = Some(0);
            assert!(open().is_err());
            assert_eq!(disk.flags(), 0);
            disk.heal();
        }
        let left = fs::read(&table).unwrap();
        let known: Vec<_> = (1..left.len() / 16 - 1)
            .filter(|b| left[b * 16..][..16] != UNSEEN)
            .collect();
        assert!(known.len() > 5, "{end:?}: {known:?}");
        for block in known {
            disk.flip(block);
            if end == Closed {
                // Trusted: redb meets the block when it reads it.
                assert!(guard().is_ok());
                fs::write(&table, &left).unwrap();
            } else {
                *disk.0.watched.lock().unwrap() = Some((table.clone(), vec![]));
                assert!(
                    matches!(
                        guard(),
                        Err(StoreError::StoreCorrupt("changed ledger block"))
                    ),
                    "{end:?}: block {block}"
                );
                assert_eq!(fs::read(&table).unwrap(), left);
                // A kill during the comparison must not cost the table, so
                // it has its name all the time, not only before and after.
                let (_, reads) = disk.0.watched.lock().unwrap().take().unwrap();
                // The header, then the chunks up to that of the block.
                assert_eq!(reads.len(), 2 + block / CHUNK);
                assert!(reads.iter().all(|named| *named), "{end:?}: {reads:?}");
            }
            disk.flip(block);
        }
        let db = open().unwrap();
        assert!(!table.exists());
        let last = match end {
            AfterCommit | InRepair => 5,
            _ => 4,
        };
        let rows = db.begin_read().unwrap().open_table(ROWS).unwrap();
        assert_eq!(rows.get(7).unwrap().unwrap().value(), [last; 100]);
        drop(rows);
        db.close().unwrap();
        // And that close is trusted again.
        disk.flip(1);
        assert!(guard().is_ok());
    }
}

/// A read that fails at a known block remembers nothing of the others.
#[test]
fn a_mismatch_adds_no_first_sight_of_another_block() {
    let base = BLOCK as u64;
    for partial_write in [false, true] {
        let file = InMemoryBackend::new();
        file.set_len(4 * base).unwrap();
        let disk = Guard::guarded(file, vec![UNSEEN; 4], Arc::default(), None);
        disk.read(2 * base, &mut [0; BLOCK]).unwrap();
        let before = disk.sums.lock().unwrap().clone();
        disk.inner.write(2 * base, &[1]).unwrap();
        let error = if partial_write {
            disk.write(base + 1, &[5; 2 * BLOCK])
        } else {
            disk.read(base, &mut [0; 3 * BLOCK])
        };
        assert!(error.is_err());
        assert_eq!(*disk.sums.lock().unwrap(), before);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Broken {
    Len,
    Read,
    SetLen,
    Write,
    Sync,
}

/// Each call fails that `broken` names. A failed write has written half.
#[derive(Debug)]
struct Failing {
    file: InMemoryBackend,
    broken: Arc<Mutex<Vec<Broken>>>,
}
impl Failing {
    fn check(&self, call: Broken) -> Result<(), BackendError> {
        if self.broken.lock().unwrap().contains(&call) {
            return Err(io::Error::from_raw_os_error(5).into());
        }
        Ok(())
    }
}
impl StorageBackend for Failing {
    fn len(&self) -> Result<u64, BackendError> {
        self.check(Broken::Len)?;
        self.file.len()
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        self.check(Broken::Read)?;
        self.file.read(offset, out)
    }
    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.check(Broken::SetLen)?;
        self.file.set_len(len)
    }
    fn sync_data(&self) -> Result<(), BackendError> {
        self.check(Broken::Sync)?;
        self.file.sync_data()
    }
    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        if self.check(Broken::Write).is_err() {
            self.file.write(offset, &data[..data.len() / 2])?;
        }
        self.check(Broken::Write)?;
        self.file.write(offset, data)
    }
}

/// D138. A failed read or length changes no remembered checksum, so the table
/// is as good as after a mismatch. After a failed write, resize or sync the
/// file may hold the old bytes, the new ones or a part. A table would refuse
/// a commit that is whole, so there is none. Nor is there one if the open had
/// no table and did not finish, or if the ledger cannot be synced.
#[test]
fn a_failed_call_leaves_a_table_only_if_it_changed_no_checksum() {
    use Broken::*;
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Known {
        Nothing,
        Opened,
        Table,
    }
    for known in [Known::Nothing, Known::Opened, Known::Table] {
        for call in [Len, Read, SetLen, Write, Sync] {
            for sync_too in [false, true] {
                let ctx = format!("{known:?}, {call:?}, sync fails too: {sync_too}");
                let dir = Directory::new();
                let table = dir.0.join("ledger.sums");
                let file = InMemoryBackend::new();
                file.set_len(3 * BLOCK as u64).unwrap();
                file.write(12, &GEOMETRY).unwrap();
                let broken = Arc::new(Mutex::new(vec![]));
                let file = Failing {
                    file,
                    broken: broken.clone(),
                };
                let (mut disk, _, proof) = Guard::new(file, Some(&dir.0), Arc::default()).unwrap();
                let base = BLOCK as u64;
                disk.write(base, &[1; BLOCK]).unwrap();
                if known != Known::Nothing {
                    proof.opened();
                }
                if known == Known::Table {
                    disk.close().unwrap();
                    disk = again(disk, &dir.0).unwrap();
                }
                *broken.lock().unwrap() = vec![call];
                let failed = match call {
                    Len => disk.len().map(|_| ()),
                    // Of a partial write, the read of the old bytes fails.
                    Read => disk.write(base, &[2]),
                    SetLen => disk.set_len(base),
                    Write => disk.write(base, &[2; BLOCK]),
                    Sync => disk.sync_data(),
                };
                let error = StoreError::from(redb::Error::from(failed.unwrap_err()));
                assert_eq!(error.class(), ErrorClass::Other, "{ctx}");
                *broken.lock().unwrap() = if sync_too { vec![Sync] } else { vec![] };
                disk.close().unwrap();
                let left = matches!(call, Len | Read) && known != Known::Nothing && !sync_too;
                assert_eq!(table.exists(), left, "{ctx}");
                if left {
                    // The fault has passed, and nothing is refused.
                    let mut out = [0; BLOCK];
                    let disk = again(disk, &dir.0).unwrap();
                    disk.read(base, &mut out).unwrap();
                    assert_eq!(out, [1; BLOCK], "{ctx}");
                }
            }
        }
    }
}

#[test]
fn os_errors_do_not_become_corruption_or_lose_their_errno() {
    for error in [
        io::Error::from_raw_os_error(28),
        io::Error::from(io::ErrorKind::InvalidData),
    ] {
        let kind = error.kind();
        let errno = error.raw_os_error();
        let first = Failure::from(error);
        let store = StoreError::from(redb::Error::from(first.backend()));
        assert_eq!(store.class(), ErrorClass::Other);
        let StoreError::Io(copy) = first.store() else {
            panic!()
        };
        assert_eq!((copy.kind(), copy.raw_os_error()), (kind, errno));
    }
}

#[test]
fn a_failed_table_write_costs_only_the_next_scan() {
    let dir = Directory::new();
    let (disk, full, proof) = open_memory(&dir.0);
    assert!(full);
    proof.opened();
    fs::create_dir(dir.0.join(".ledger.sums.tmp")).unwrap();
    disk.close().unwrap();
    assert!(!dir.0.join("ledger.sums").exists());
    fs::remove_dir(dir.0.join(".ledger.sums.tmp")).unwrap();
    let (disk, full, proof) = open_memory(&dir.0);
    assert!(full);
    proof.opened();
    disk.close().unwrap();
    let (disk, full, _) = open_memory(&dir.0);
    assert!(!full);
    assert!(!dir.0.join("ledger.sums").exists());
    disk.close().unwrap();
}
