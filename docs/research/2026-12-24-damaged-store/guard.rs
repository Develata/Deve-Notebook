//! Experiment: a disk that remembers. A block is what this process wrote there last, or
//! what it read there first, or an error. The table outlives a clean close in a file of
//! its own; without one, the open checks the whole file.
use redb::{BackendError, StorageBackend};
use std::collections::HashMap;
use std::io::{self, Write};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const BLOCK: u64 = 4096;
type Sum = [u8; 16];

fn sum(bytes: &[u8]) -> Sum {
    <sha2::Sha256 as sha2::Digest>::digest(bytes)[..16].try_into().unwrap()
}

fn bad(what: &'static str) -> BackendError {
    io::Error::new(io::ErrorKind::InvalidData, what).into()
}

#[derive(Debug)]
pub(super) struct Guard<B> {
    inner: B,
    sums: Mutex<HashMap<u64, Sum>>,
    table: PathBuf,
}

/// Blocks compared, and blocks seen for the first time.
pub static COMPARED: AtomicU64 = AtomicU64::new(0);
pub static LEARNT: AtomicU64 = AtomicU64::new(0);

fn table(directory: &Path) -> PathBuf {
    directory.join("ledger.sums")
}

fn load(path: &Path) -> io::Result<Option<HashMap<u64, Sum>>> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    // From here on a crash must not find it.
    std::fs::remove_file(path)?;
    std::fs::File::open(path.parent().unwrap())?.sync_all()?;
    let Some((body, end)) = bytes.split_last_chunk::<16>() else {
        return Ok(None);
    };
    if sum(body) != *end || body.len() % 24 != 0 {
        return Ok(None);
    }
    let row = |r: &[u8]| {
        (
            u64::from_be_bytes(r[..8].try_into().unwrap()),
            r[8..].try_into().unwrap(),
        )
    };
    Ok(Some(body.chunks(24).map(row).collect()))
}

impl<B: StorageBackend> Guard<B> {
    /// The disk, and whether the whole file must be checked now.
    pub(super) fn new(inner: B, directory: &Path) -> Result<(Self, bool), BackendError> {
        let table = table(directory);
        let mut sums = load(&table)?;
        let len = inner.len()?;
        if let Some(known) = &sums {
            // A table of another file, or of another moment of this one, is no table.
            let mut head = vec![0; BLOCK as usize];
            let same = len >= BLOCK
                && inner.read(0, &mut head).is_ok()
                && known.get(&0) == Some(&sum(&head));
            if !same {
                sums = None;
            }
        }
        let check = sums.is_none() && len > 0;
        Ok((
            Self {
                inner,
                sums: Mutex::new(sums.unwrap_or_default()),
                table,
            },
            check,
        ))
    }

    /// The blocks that `offset..offset + len` touches, read and compared.
    fn blocks(
        &self,
        sums: &mut HashMap<u64, Sum>,
        offset: u64,
        len: u64,
    ) -> Result<(u64, Vec<u8>), BackendError> {
        let from = offset / BLOCK * BLOCK;
        let to = (offset + len).div_ceil(BLOCK) * BLOCK;
        let mut bytes = vec![0; (to - from) as usize];
        let there = self.inner.len()?.saturating_sub(from).min(to - from) as usize;
        self.inner.read(from, &mut bytes[..there])?;
        for (i, block) in bytes.chunks(BLOCK as usize).enumerate() {
            let found = sum(block);
            match sums.entry(from / BLOCK + i as u64) {
                std::collections::hash_map::Entry::Occupied(known) => {
                    COMPARED.fetch_add(1, Relaxed);
                    if *known.get() != found {
                        return Err(bad("the disk returned something else"));
                    }
                }
                std::collections::hash_map::Entry::Vacant(new) => {
                    LEARNT.fetch_add(1, Relaxed);
                    new.insert(found);
                }
            }
        }
        Ok((from, bytes))
    }
}

impl<B: StorageBackend> StorageBackend for Guard<B> {
    fn len(&self) -> Result<u64, BackendError> {
        self.inner.len()
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        if offset + out.len() as u64 > self.inner.len()? {
            return self.inner.read(offset, out);
        }
        let mut sums = self.sums.lock().unwrap();
        let (from, bytes) = self.blocks(&mut sums, offset, out.len() as u64)?;
        let at = (offset - from) as usize;
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Ok(())
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        let mut sums = self.sums.lock().unwrap();
        let old = self.inner.len()?;
        self.inner.set_len(len)?;
        let cut = len.min(old);
        sums.retain(|&i, _| (i + 1) * BLOCK <= cut);
        Ok(())
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        self.inner.sync_data()
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        let mut sums = self.sums.lock().unwrap();
        let whole = offset % BLOCK == 0 && data.len() as u64 % BLOCK == 0;
        let (from, bytes) = if whole {
            (offset, data.to_vec())
        } else {
            let (from, mut bytes) = self.blocks(&mut sums, offset, data.len() as u64)?;
            let at = (offset - from) as usize;
            bytes[at..at + data.len()].copy_from_slice(data);
            (from, bytes)
        };
        self.inner.write(offset, data)?;
        for (i, block) in bytes.chunks(BLOCK as usize).enumerate() {
            sums.insert(from / BLOCK + i as u64, sum(block));
        }
        Ok(())
    }

    fn close(&self) -> Result<(), BackendError> {
        // redb closes after an error too: then the table is not to be trusted with a file
        // that was not closed in order. The header says so.
        let mut head = [0; 64];
        let clean = self.inner.len()? >= BLOCK && {
            self.inner.read(0, &mut head)?;
            head[9] & 2 == 0
        };
        if clean {
            let sums = self.sums.lock().unwrap();
            let mut out = Vec::with_capacity(sums.len() * 24 + 16);
            for (i, s) in sums.iter() {
                out.extend(i.to_be_bytes());
                out.extend(s);
            }
            let end = sum(&out);
            out.extend(end);
            let temp = self.table.with_extension("tmp");
            let mut file = std::fs::File::create(&temp)?;
            file.write_all(&out)?;
            file.sync_all()?;
            std::fs::rename(&temp, &self.table)?;
            std::fs::File::open(self.table.parent().unwrap())?.sync_all()?;
        }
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
