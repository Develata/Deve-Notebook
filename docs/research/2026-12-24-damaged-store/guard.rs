//! Experiment: a disk that remembers. A block is what this process wrote there last, or
//! what it read there first, or an error. The table of checksums outlives a clean close in
//! a file of its own; without one, the open checks the whole file.
//!
//! The disk starts unproven, is sound once the open has succeeded, and is off for good
//! after the first error, or when a thread that unwinds calls it. Off, it writes nothing
//! and answers each call with that first error. Only a sound disk leaves a table.
use redb::{BackendError, StorageBackend};
use sha2::{Digest as _, Sha256};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write as _};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};

const BLOCK: usize = 4096;
type Sum = [u8; 16];
/// Not seen yet.
const NONE: Sum = [0; 16];

fn sum(bytes: &[u8]) -> Sum {
    Sha256::digest(bytes)[..16].try_into().unwrap()
}

fn bad(what: &'static str) -> BackendError {
    io::Error::new(io::ErrorKind::InvalidData, what).into()
}

/// The checksum of each block. Their number is the length of the file.
struct Seen {
    sums: Vec<Sum>,
    zero: Sum,
    /// The error that switched the disk off.
    first: Option<(io::ErrorKind, String)>,
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum State {
    Unproven,
    Sound,
    Off,
}

pub(super) struct Guard<B> {
    inner: B,
    seen: Mutex<Seen>,
    state: Arc<AtomicU8>,
    /// None for a store that is being made: it leaves no table.
    table: Option<PathBuf>,
}

impl<B> std::fmt::Debug for Guard<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Guard")
    }
}

/// Says that the open has succeeded.
pub(super) struct Proof(Arc<AtomicU8>);

impl Proof {
    pub(super) fn opened(self) {
        let (from, to) = (State::Unproven as u8, State::Sound as u8);
        let _ = self.0.compare_exchange(from, to, SeqCst, SeqCst);
    }
}

/// Bytes 12 to 24 of redb's header: the page size and the two sizes of a region. redb never
/// changes them and no checksum covers them.
const GEOMETRY: [u8; 12] = [0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0];

/// A table that is whole. One that is not, or cannot be read, is none.
fn load(path: &Path) -> Option<Vec<Sum>> {
    let bytes = fs::read(path).ok()?;
    let (body, end) = bytes.split_last_chunk::<16>()?;
    let (sums, rest) = body.as_chunks::<16>();
    (sum(body) == *end && rest.is_empty()).then(|| sums.to_vec())
}

fn sync(directory: &Path) -> io::Result<()> {
    File::open(directory)?.sync_all()
}

impl<B: StorageBackend> Guard<B> {
    /// The disk, and whether the whole file must be checked now. The caller holds the
    /// store's lock.
    pub(super) fn new(
        inner: B,
        directory: Option<&Path>,
    ) -> Result<(Self, bool, Proof), BackendError> {
        let len = inner.len()?;
        if len % BLOCK as u64 != 0 {
            return Err(bad("the length of the file"));
        }
        let blocks = (len / BLOCK as u64) as usize;
        let mut head = vec![0; BLOCK];
        if blocks > 0 {
            inner.read(0, &mut head)?;
            if head[12..24] != GEOMETRY {
                return Err(bad("the sizes in the header"));
            }
        }
        let table = directory.map(|d| d.join("ledger.sums"));
        let mut known = None;
        if let Some(path) = &table {
            known = load(path);
            if let Some(sums) = &known
                && (sums.len() != blocks || sums.first() != Some(&sum(&head)))
            {
                // Two whole files that do not belong together. The table stays, so the
                // next open says the same.
                return Err(bad("the file is not the one that was closed here"));
            }
            // From here on a crash must not find a table.
            for path in [path, &path.with_extension("sums.tmp")] {
                match fs::remove_file(path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
            sync(path.parent().unwrap())?;
        }
        let check = known.is_none() && blocks > 0;
        let state = Arc::new(AtomicU8::new(State::Unproven as u8));
        let mut seen = Seen {
            sums: known.unwrap_or_else(|| vec![NONE; blocks]),
            zero: sum(&[0; BLOCK]),
            first: None,
        };
        if let Some(first) = seen.sums.first_mut() {
            // The header that was looked at is the one that redb gets.
            *first = sum(&head);
        }
        let guard = Self {
            inner,
            seen: Mutex::new(seen),
            state: state.clone(),
            table,
        };
        Ok((guard, check, Proof(state)))
    }

    /// Runs one call, unless the disk is off. Its error switches the disk off.
    fn call<T>(
        &self,
        run: impl FnOnce(&mut Seen) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if std::thread::panicking() {
            self.state.store(State::Off as u8, SeqCst);
        }
        if self.state.load(SeqCst) == State::Off as u8 {
            return Err(match &seen.first {
                Some((kind, text)) => io::Error::new(*kind, text.clone()).into(),
                None => bad("a thread panicked"),
            });
        }
        let result = run(&mut seen).map_err(io::Error::from);
        if let Err(e) = &result {
            seen.first = Some((e.kind(), e.to_string()));
            self.state.store(State::Off as u8, SeqCst);
        }
        Ok(result?)
    }

    /// Compares whole blocks that were just read with what is known of them.
    fn compare(seen: &mut Seen, first: usize, bytes: &[u8]) -> Result<(), BackendError> {
        for (known, block) in seen.sums[first..].iter_mut().zip(bytes.chunks(BLOCK)) {
            let found = sum(block);
            if *known == NONE {
                *known = found;
            } else if *known != found {
                return Err(bad("the disk returned something else"));
            }
        }
        Ok(())
    }

    /// The blocks around a range, compared: the offset of the first, and their bytes.
    fn around(
        &self,
        seen: &mut Seen,
        offset: u64,
        len: usize,
    ) -> Result<(u64, Vec<u8>), BackendError> {
        let first = offset as usize / BLOCK;
        let end = (offset as usize + len).div_ceil(BLOCK);
        let mut bytes = vec![0; (end - first) * BLOCK];
        let from = (first * BLOCK) as u64;
        self.inner.read(from, &mut bytes)?;
        Self::compare(seen, first, &bytes)?;
        Ok((from, bytes))
    }

    /// Writes the table beside the file.
    fn leave(seen: &Seen, path: &Path) -> io::Result<()> {
        let temp = path.with_extension("sums.tmp");
        let mut out = BufWriter::new(File::create(&temp)?);
        let mut end = Sha256::new();
        for chunk in seen.sums.chunks(4096) {
            end.update(chunk.as_flattened());
            out.write_all(chunk.as_flattened())?;
        }
        out.write_all(&end.finalize()[..16])?;
        out.into_inner()?.sync_all()?;
        fs::rename(&temp, path)?;
        sync(path.parent().unwrap())
    }
}

fn whole(offset: u64, len: usize) -> bool {
    offset.is_multiple_of(BLOCK as u64) && len.is_multiple_of(BLOCK)
}

impl<B: StorageBackend> StorageBackend for Guard<B> {
    fn len(&self) -> Result<u64, BackendError> {
        self.call(|seen| {
            let len = (seen.sums.len() * BLOCK) as u64;
            if self.inner.len()? != len {
                return Err(bad("the length of the file"));
            }
            Ok(len)
        })
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        self.call(|seen| {
            if offset + out.len() as u64 > (seen.sums.len() * BLOCK) as u64 {
                return Err(bad("a read past the end"));
            }
            if whole(offset, out.len()) {
                self.inner.read(offset, out)?;
                return Self::compare(seen, offset as usize / BLOCK, out);
            }
            let (from, bytes) = self.around(seen, offset, out.len())?;
            let at = (offset - from) as usize;
            out.copy_from_slice(&bytes[at..at + out.len()]);
            Ok(())
        })
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.call(|seen| {
            if len % BLOCK as u64 != 0 {
                return Err(bad("the length of the file"));
            }
            self.inner.set_len(len)?;
            // What is new reads as zeros.
            seen.sums.resize((len / BLOCK as u64) as usize, seen.zero);
            Ok(())
        })
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        self.call(|_| self.inner.sync_data())
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        self.call(|seen| {
            if offset + data.len() as u64 > (seen.sums.len() * BLOCK) as u64 {
                return Err(bad("a write past the end"));
            }
            let around;
            let (from, bytes) = if whole(offset, data.len()) {
                (offset, data)
            } else {
                let (from, mut bytes) = self.around(seen, offset, data.len())?;
                let at = (offset - from) as usize;
                bytes[at..at + data.len()].copy_from_slice(data);
                around = bytes;
                (from, &around[..])
            };
            self.inner.write(offset, data)?;
            let first = from as usize / BLOCK;
            for (known, block) in seen.sums[first..].iter_mut().zip(bytes.chunks(BLOCK)) {
                *known = sum(block);
            }
            Ok(())
        })
    }

    fn close(&self) -> Result<(), BackendError> {
        if self.state.load(SeqCst) == State::Sound as u8
            && let Some(path) = &self.table
        {
            // Without a table the next open checks the file: a failure here costs only that.
            // The file is made durable first: a table must not outlive a change of the file
            // that was lost.
            let _ = self.call(|seen| {
                self.inner.sync_data()?;
                Ok(Self::leave(seen, path)?)
            });
        }
        // redb asks for one close, whatever went before.
        self.inner.close()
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

#[cfg(test)]
mod tests {
    use super::*;
    use redb::backends::InMemoryBackend;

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
    fn a_full_disk_stays_the_cause() {
        let (disk, _, _) = Guard::new(Full(InMemoryBackend::new()), None).unwrap();
        disk.set_len(8192).unwrap();
        let mut page = [1; BLOCK];
        disk.read(4096, &mut page).unwrap();
        assert_eq!(page, [0; BLOCK]);
        for result in [
            disk.write(0, &page),
            disk.read(4096, &mut page),
            disk.sync_data(),
        ] {
            assert_eq!(io::Error::from(result.unwrap_err()).kind(), io::ErrorKind::StorageFull);
        }
    }
}
