//! D119. Serialize the comparison and the I/O with one lock. Before redb
//! opens successfully the disk cannot publish a table. A failed operation
//! disables it for good, including redb's attempts to clean up on drop.
pub(super) mod table;
#[cfg(test)]
mod tests;

use super::{StoreError, stop::Stop};
use redb::{BackendError, StorageBackend};
use sha2::{Digest, Sha256};
use std::io;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub(super) const BLOCK: usize = 4096;
type Sum = [u8; 16];
const UNSEEN: Sum = [0; 16];

// redb 5.0.0, header.rs. Unchecked little-endian sizes fixed at creation
// (page, region header pages, region data pages), with our builder settings.
const GEOMETRY: [u8; 12] = [0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0];

#[derive(Clone, Debug, thiserror::Error)]
pub(super) enum Failure {
    #[error("{0}")]
    Corrupt(&'static str),
    #[error("{0}")]
    File(Arc<io::Error>),
}
use Failure::Corrupt;

impl From<BackendError> for Failure {
    fn from(error: BackendError) -> Self {
        io::Error::from(error).into()
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::File(Arc::new(error))
    }
}

fn copy_error(error: &Arc<io::Error>) -> io::Error {
    match error.raw_os_error() {
        Some(code) => io::Error::from_raw_os_error(code),
        None => io::Error::new(error.kind(), error.clone()),
    }
}

impl Failure {
    pub(super) fn store(&self) -> StoreError {
        match self {
            Self::Corrupt(what) => StoreError::StoreCorrupt(what),
            Self::File(error) => StoreError::Io(copy_error(error)),
        }
    }

    // A typed marker distinguishes damage from the OS's own InvalidData.
    fn backend(&self) -> BackendError {
        match self {
            Self::Corrupt(_) => BackendError::Other(Box::new(self.clone())),
            Self::File(error) => copy_error(error).into(),
        }
    }
}

fn checksum(block: &[u8]) -> Result<Sum, Failure> {
    remembered(Sha256::digest(block)[..16].try_into().unwrap())
}

fn remembered(sum: Sum) -> Result<Sum, Failure> {
    // Never turn a remembered block back into an unchecked one.
    if sum == UNSEEN {
        return Err(Corrupt("reserved block checksum"));
    }
    Ok(sum)
}

fn blocks(len: u64) -> Result<usize, Failure> {
    if !len.is_multiple_of(BLOCK as u64) {
        return Err(Corrupt("ledger length"));
    }
    usize::try_from(len / BLOCK as u64).map_err(|_| Corrupt("ledger too large"))
}

fn resize(sums: &mut Vec<Sum>, n: usize, fill: Sum) -> io::Result<()> {
    if n > sums.len() {
        sums.try_reserve_exact(n - sums.len())
            .map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
    }
    sums.resize(n, fill);
    if n < sums.capacity() {
        sums.shrink_to_fit();
    }
    Ok(())
}

pub(super) struct Guard<B> {
    inner: B,
    sums: Mutex<Vec<Sum>>,
    stop: Arc<Stop>,
    opened: Arc<AtomicBool>,
    directory: Option<PathBuf>,
}

impl<B> std::fmt::Debug for Guard<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Guard")
    }
}

pub(super) struct Proof(Arc<AtomicBool>);

impl Proof {
    pub(super) fn opened(self) {
        self.0.store(true, Ordering::Release);
    }
}

impl<B: StorageBackend> Guard<B> {
    /// The publication lock is held. A temporary database has no directory
    /// here, and must never load or publish a table for the final name.
    pub(super) fn new(
        inner: B,
        directory: Option<&Path>,
        stop: Arc<Stop>,
    ) -> super::Result<(Self, bool, Proof)> {
        let (sums, full) = if let Some(dir) = directory {
            let witness = Self::witness(&inner, dir, table::Damaged::Recheck)?;
            table::remove(dir)?;
            witness
        } else {
            let len = inner.len().map_err(io::Error::from)?;
            if blocks(len).map_err(|e| e.store())? != 0 {
                return Err(StoreError::StoreCorrupt("nonempty temporary ledger"));
            }
            (Vec::new(), false)
        };
        let guard = Self::guarded(inner, sums, stop, directory);
        let proof = Proof(guard.opened.clone());
        Ok((guard, full, proof))
    }

    // Read the witness without consuming it. Only a normal open consumes it.
    fn witness(inner: &B, dir: &Path, damaged: table::Damaged) -> super::Result<(Vec<Sum>, bool)> {
        let len = inner.len().map_err(io::Error::from)?;
        let n = blocks(len).map_err(|e| e.store())?;
        if n == 0 {
            return Err(StoreError::StoreCorrupt("empty ledger"));
        }
        let mut head = [0; BLOCK];
        inner.read(0, &mut head).map_err(io::Error::from)?;
        if head[12..24] != GEOMETRY {
            return Err(StoreError::StoreCorrupt("redb"));
        }
        let header = checksum(&head).map_err(|e| e.store())?;
        let mut sums = Vec::new();
        let full = !table::load(dir, n, &mut sums, header, damaged)?;
        if full {
            resize(&mut sums, n, UNSEEN)?;
            sums.fill(UNSEEN);
            // redb must observe the very same header whose sizes we checked.
            sums[0] = header;
        }
        Ok((sums, full))
    }

    fn guarded(inner: B, sums: Vec<Sum>, stop: Arc<Stop>, directory: Option<&Path>) -> Self {
        Self {
            inner,
            sums: Mutex::new(sums),
            stop,
            opened: Arc::new(AtomicBool::new(false)),
            directory: directory.map(Path::to_owned),
        }
    }

    fn call<T>(
        &self,
        f: impl FnOnce(&mut Vec<Sum>) -> Result<T, Failure>,
    ) -> Result<T, BackendError> {
        let mut lock = self.sums.lock();
        if let Some(first) = self.stop.disk.get() {
            return Err(first.backend());
        }
        let result = match &mut lock {
            Ok(sums) if !std::thread::panicking() => f(sums),
            _ => Err(io::Error::other("unwinding ledger access").into()),
        };
        result.map_err(|failure| self.stop.disk.get_or_init(|| failure).backend())
    }

    fn length(&self, sums: &[Sum]) -> Result<u64, Failure> {
        let len = self.inner.len()?;
        if blocks(len)? != sums.len() {
            return Err(Corrupt("changed ledger length"));
        }
        Ok(len)
    }

    fn range<'a>(
        &self,
        sums: &'a mut [Sum],
        offset: u64,
        len: usize,
    ) -> Result<&'a mut [Sum], Failure> {
        let end = offset
            .checked_add(len as u64)
            .ok_or(Corrupt("ledger offset"))?;
        if end > self.length(sums)? {
            return Err(Corrupt("ledger access past end"));
        }
        let first = (offset / BLOCK as u64) as usize;
        let after = end.div_ceil(BLOCK as u64) as usize;
        Ok(&mut sums[first..after])
    }

    fn read_blocks(
        inner: &B,
        sums: &mut [Sum],
        from: u64,
        bytes: &mut [u8],
    ) -> Result<(), Failure> {
        inner.read(from, bytes)?;
        for (known, block) in sums.iter_mut().zip(bytes.chunks_exact(BLOCK)) {
            let got = checksum(block)?;
            if *known != UNSEEN && *known != got {
                return Err(Corrupt("changed ledger block"));
            }
            *known = got;
        }
        Ok(())
    }

    // Only unaligned accesses (in particular the redb header) need scratch.
    fn around(&self, sums: &mut [Sum], offset: u64) -> Result<(Vec<u8>, usize), Failure> {
        let within = offset % BLOCK as u64;
        let size = sums
            .len()
            .checked_mul(BLOCK)
            .ok_or(Corrupt("ledger access size"))?;
        let mut bytes = vec![0; size];
        Self::read_blocks(&self.inner, sums, offset - within, &mut bytes)?;
        Ok((bytes, within as usize))
    }
}

#[cfg(unix)]
impl Guard<redb::backends::FileBackend> {
    /// The source stays read-only and locked. Move its one checksum vector to
    /// the private copy after filling in unseen blocks during the copy.
    pub(super) fn checked_copy(
        source: &redb::backends::FileBackend,
        directory: &Path,
        mut scratch: std::fs::File,
        stop: Arc<Stop>,
    ) -> super::Result<Self> {
        use std::io::{Seek, Write};
        use std::os::unix::fs::MetadataExt;
        let meta = scratch.metadata()?;
        if !meta.is_file() || meta.nlink() != 0 || meta.len() != 0 {
            return Err(io::Error::other("expected an empty, unlinked scratch file").into());
        }
        scratch.rewind()?;
        let (mut sums, _) = Self::witness(source, directory, table::Damaged::Refuse)?;
        const CHUNK: usize = 16;
        let mut buf = vec![0; CHUNK * BLOCK];
        let mut offset = 0;
        for chunk in sums.chunks_mut(CHUNK) {
            let bytes = &mut buf[..chunk.len() * BLOCK];
            Self::read_blocks(source, chunk, offset, bytes).map_err(|e| e.store())?;
            scratch.write_all(bytes)?;
            offset += bytes.len() as u64;
        }
        if source.len().map_err(io::Error::from)? != offset {
            return Err(StoreError::StoreCorrupt("changed ledger length"));
        }
        // No publication path. Even a successful close can only modify scratch.
        Ok(Self::guarded(
            redb::backends::FileBackend::new(scratch),
            sums,
            stop,
            None,
        ))
    }
}

impl<B: StorageBackend> StorageBackend for Guard<B> {
    fn len(&self) -> Result<u64, BackendError> {
        self.call(|sums| self.length(sums))
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        self.call(|sums| {
            let sums = self.range(sums, offset, out.len())?;
            if offset.is_multiple_of(BLOCK as u64) && out.len().is_multiple_of(BLOCK) {
                return Self::read_blocks(&self.inner, sums, offset, out);
            }
            let (bytes, at) = self.around(sums, offset)?;
            out.copy_from_slice(&bytes[at..at + out.len()]);
            Ok(())
        })
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.call(|sums| {
            self.length(sums)?;
            let n = blocks(len)?;
            resize(sums, n, checksum(&[0; BLOCK])?)?;
            self.inner.set_len(len)?;
            Ok(())
        })
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        self.call(|sums| {
            let sums = self.range(sums, offset, data.len())?;
            let scratch;
            let blocks = if offset.is_multiple_of(BLOCK as u64) && data.len().is_multiple_of(BLOCK)
            {
                data
            } else {
                let (mut bytes, at) = self.around(sums, offset)?;
                bytes[at..at + data.len()].copy_from_slice(data);
                scratch = bytes;
                &scratch[..]
            };
            for (known, block) in sums.iter_mut().zip(blocks.chunks_exact(BLOCK)) {
                *known = checksum(block)?;
            }
            self.inner.write(offset, data)?;
            Ok(())
        })
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        self.call(|sums| {
            self.length(sums)?;
            Ok(self.inner.sync_data()?)
        })
    }

    fn close(&self) -> Result<(), BackendError> {
        // Close releases redb's locks, even after an error. A failed sync of
        // the ledger is fatal. A failed table publication only costs a scan.
        let mut result = Ok(());
        if let Some(dir) = &self.directory
            && self.opened.load(Ordering::Acquire)
            && self.stop.disk.get().is_none()
            && !std::thread::panicking()
        {
            result = self.call(|sums| {
                self.length(sums)?;
                self.inner.sync_data()?;
                let _ = table::leave(dir, sums);
                Ok(())
            });
        }
        result.and(self.inner.close())
    }

    fn try_lock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<bool, BackendError> {
        self.inner.try_lock_range(start, end)
    }
    fn try_lock_shared_range(
        &self,
        start: Bound<u64>,
        end: Bound<u64>,
    ) -> Result<bool, BackendError> {
        self.inner.try_lock_shared_range(start, end)
    }
    fn lock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<(), BackendError> {
        self.inner.lock_range(start, end)
    }
    fn lock_shared_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<(), BackendError> {
        self.inner.lock_shared_range(start, end)
    }
    fn unlock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<(), BackendError> {
        self.inner.unlock_range(start, end)
    }
    fn query_lock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<bool, BackendError> {
        self.inner.query_lock_range(start, end)
    }
}
