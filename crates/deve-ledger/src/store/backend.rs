//! Count I/O and observe physical barriers without changing the probed file.

#[cfg(feature = "testkit")]
use super::Point;
#[cfg(feature = "store-metrics")]
use redb::ReadableDatabase;
use redb::{BackendError, StorageBackend, backends::FileBackend};
use std::ops::Bound;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[cfg(feature = "store-metrics")]
use std::sync::{Mutex, atomic::AtomicBool};

/// Calls passed through to redb's file backend and their byte counts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StorageIo {
    /// Read calls.
    pub reads: u64,
    /// Bytes requested by reads.
    pub read_bytes: u64,
    /// Write calls.
    pub writes: u64,
    /// Bytes passed to writes.
    pub written_bytes: u64,
    /// Data synchronization calls.
    pub syncs: u64,
    /// File resize calls.
    pub resizes: u64,
}

#[derive(Debug, Default)]
pub(super) struct Counts {
    reads: AtomicU64,
    read_bytes: AtomicU64,
    writes: AtomicU64,
    written_bytes: AtomicU64,
    syncs: AtomicU64,
    resizes: AtomicU64,
    #[cfg(feature = "testkit")]
    publication: std::sync::Mutex<PublicationFault>,
    #[cfg(feature = "store-metrics")]
    trace_enabled: AtomicBool,
    #[cfg(feature = "store-metrics")]
    trace: Mutex<WriteTrace>,
    #[cfg(feature = "store-metrics")]
    sampled_write_stack: AtomicBool,
}

/// Successful backend operations observed in one explicitly measured window.
#[cfg(feature = "store-metrics")]
#[derive(Debug, Default)]
pub struct WriteTrace {
    /// Write offsets and lengths, in backend call order.
    pub writes: Vec<(u64, u64)>,
    /// Successful synchronizations, each marked with the number of preceding writes.
    pub sync_after_writes: Vec<usize>,
    /// One stack per handle, sampled on a first write outside header stripe zero.
    pub early_write_stack: Option<String>,
}

#[cfg(feature = "store-metrics")]
impl super::Store {
    /// Enables detailed backend writes for an isolated diagnostic handle.
    pub fn metrics_trace_writes(&self) {
        self.io.trace_enabled.store(true, Relaxed);
    }

    /// Drains writes accumulated since the last drain.
    pub fn metrics_take_writes(&self) -> WriteTrace {
        std::mem::take(&mut *self.io.trace.lock().unwrap())
    }

    /// redb's combined read-cache eviction and early-writeback count.
    pub fn metrics_cache_evictions(&self) -> u64 {
        self.db.cache_stats().evictions()
    }
}

// Per backend, independent of the crash observer on the calling thread.
#[cfg(feature = "testkit")]
#[derive(Debug, Default, PartialEq)]
enum PublicationFault {
    #[default]
    Off,
    Armed,
    PrimaryWritten,
}

impl Counts {
    #[cfg(feature = "testkit")]
    pub(super) fn fail_publication(&self) {
        *self.publication.lock().unwrap() = PublicationFault::Armed;
    }

    pub(super) fn snapshot(&self) -> StorageIo {
        StorageIo {
            reads: self.reads.load(Relaxed),
            read_bytes: self.read_bytes.load(Relaxed),
            writes: self.writes.load(Relaxed),
            written_bytes: self.written_bytes.load(Relaxed),
            syncs: self.syncs.load(Relaxed),
            resizes: self.resizes.load(Relaxed),
        }
    }
}

#[derive(Debug)]
pub(super) struct ObservedFile {
    inner: FileBackend,
    counts: Arc<Counts>,
    #[cfg(feature = "testkit")]
    primary: std::sync::Mutex<Option<u8>>,
}

impl ObservedFile {
    pub(super) fn new(inner: FileBackend, counts: Arc<Counts>) -> Self {
        Self {
            inner,
            counts,
            #[cfg(feature = "testkit")]
            primary: Default::default(),
        }
    }

    #[cfg(feature = "testkit")]
    fn observe_header(&self, offset: u64, bytes: &[u8], write: bool) {
        crate::store::crash::count_hook(|c| c.observe_header += 1);
        // redb 5.0.0, tree_store/page_store/header.rs:46–61, 489–501.
        // A scoped observer can arm after open or on a different writer
        // thread. Track the primary even before arming so its first commit
        // can recognize the flip. This adds no backend I/O.
        if offset == 0 && bytes.len() >= 10 && bytes.starts_with(b"redb\x1a\x0a\xa9\x0d\x0a") {
            let bit = bytes[9] & 1;
            if self
                .primary
                .lock()
                .unwrap()
                .replace(bit)
                .is_some_and(|old| write && old != bit)
            {
                let mut fault = self.counts.publication.lock().unwrap();
                if *fault == PublicationFault::Armed {
                    *fault = PublicationFault::PrimaryWritten;
                }
                super::crash::primary_written();
            }
        }
    }
}

impl StorageBackend for ObservedFile {
    fn len(&self) -> Result<u64, BackendError> {
        self.inner.len()
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        self.counts.reads.fetch_add(1, Relaxed);
        self.counts.read_bytes.fetch_add(out.len() as u64, Relaxed);
        let result = self.inner.read(offset, out);
        #[cfg(feature = "testkit")]
        if result.is_ok() {
            super::damage::read(offset, out.len());
            self.observe_header(offset, out, false);
        }
        result
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::SetLenBefore);
        self.counts.resizes.fetch_add(1, Relaxed);
        let result = self.inner.set_len(len);
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::SetLenAfter);
        result
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        #[cfg(feature = "testkit")]
        let (before, after) = if offset != 0 {
            (Point::WriteBefore, Point::WriteAfter)
        } else if data.starts_with(&[0; 9]) {
            (
                Point::HeaderWithoutMagicBefore,
                Point::HeaderWithoutMagicAfter,
            )
        } else {
            (Point::HeaderWithMagicBefore, Point::HeaderWithMagicAfter)
        };
        #[cfg(feature = "testkit")]
        super::crash::barrier(before);
        self.counts.writes.fetch_add(1, Relaxed);
        self.counts
            .written_bytes
            .fetch_add(data.len() as u64, Relaxed);
        #[cfg(feature = "testkit")]
        let result = super::damage::write(&self.inner, offset, data);
        #[cfg(not(feature = "testkit"))]
        let result = self.inner.write(offset, data);
        #[cfg(feature = "store-metrics")]
        if result.is_ok() && self.counts.trace_enabled.load(Relaxed) {
            let mut trace = self.counts.trace.lock().unwrap();
            // redb 5.0.0 cached_file.rs:578,612. The single-phase
            // commit drain starts with stripe zero, which includes its header.
            if trace.writes.is_empty()
                && !offset.is_multiple_of(131)
                && !self.counts.sampled_write_stack.swap(true, Relaxed)
            {
                trace.early_write_stack =
                    Some(std::backtrace::Backtrace::force_capture().to_string());
            }
            trace.writes.push((offset, data.len() as u64));
        }
        #[cfg(feature = "testkit")]
        {
            if result.is_ok() {
                self.observe_header(offset, data, true);
            }
            super::crash::barrier(after);
        }
        result
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::SyncDataBefore);
        self.counts.syncs.fetch_add(1, Relaxed);
        let result = self.inner.sync_data();
        #[cfg(feature = "store-metrics")]
        if result.is_ok() && self.counts.trace_enabled.load(Relaxed) {
            let mut trace = self.counts.trace.lock().unwrap();
            let writes = trace.writes.len();
            trace.sync_after_writes.push(writes);
        }
        #[cfg(feature = "testkit")]
        {
            // redb 5.0.0, tree_store/page_store/page_manager.rs:1855
            // swaps the primary, :1867 writes the header, :1869 flushes it.
            // cached_file.rs:724–727 drains writes then calls sync_data.
            // The two-phase preliminary flush (:1850) and growth syncs
            // have not switched the primary. The shrink (:1884) and any
            // later I/O are already published.
            if result.is_ok() {
                super::damage::synced();
                super::crash::synced();
            }
            super::crash::barrier(Point::SyncDataAfter);
            if result.is_ok() {
                let mut fault = self.counts.publication.lock().unwrap();
                if *fault == PublicationFault::PrimaryWritten {
                    *fault = PublicationFault::Off;
                    return Err(std::io::Error::other("injected published commit error").into());
                }
            }
        }
        result
    }

    fn close(&self) -> Result<(), BackendError> {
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

#[cfg(all(test, feature = "testkit"))]
#[test]
fn armed_fault_skips_growth_and_unchanged_primary_syncs() {
    let dir = super::tests::Directory::new();
    let file = std::fs::File::create_new(dir.0.join("ledger.redb")).unwrap();
    let counts = Arc::new(Counts::default());
    let backend = ObservedFile::new(FileBackend::new(file), counts.clone());
    // redb magic followed by the byte containing the primary bit.
    let mut header = *b"redb\x1a\x0a\xa9\x0d\x0a\x00";
    backend.write(0, &header).unwrap();
    backend.sync_data().unwrap();

    counts.fail_publication();
    backend.set_len(1 << 20).unwrap();
    backend.sync_data().expect("growth sync");
    backend.write(0, &header).unwrap();
    backend.sync_data().expect("unchanged primary sync");
    header[9] ^= 1;
    backend.write(0, &header).unwrap();
    backend.sync_data().expect_err("publication sync must fail");
    backend.sync_data().expect("fault must fire only once");
}
