//! The S1 redb ledger (P2a). The store owns its replicas and scheduling;
//! B5's stage decisions use the same rules as the in-memory ledger.
//!
//! Peer delivery counts every pending original, including held and rejected
//! rows, without S1's value prefix. The caller supplies caps (provisionally
//! 1,024 rows and 32 MiB). They constrain only new non-admissions. Even
//! above either cap, admissions run to a fixpoint before the next slot.
//! A withheld slot consumes writer budget and leaves no record, signature,
//! hold or event. Reoffer it as new. Its index is present in [PeerSlice::slots]
//! with value None. An unreached slot is outside [PeerSlice::consumed].
//! The first recorded peer timestamp survives promotion. Local writers
//! ignore these quotas and still update occupancy with their commits.

mod allowance;
#[cfg(any(feature = "testkit", feature = "store-metrics"))]
mod backend;
mod bytes;
pub mod codec;
mod command;
mod command_cut;
mod commits;
#[cfg(feature = "testkit")]
mod crash;
#[cfg(feature = "testkit")]
pub mod damage;
mod disk;
mod engine;
mod export;
pub use export::ExportLine;
pub mod folder;
mod guard;
pub use allowance::{Allowance, Share};
mod hot;
pub mod identity;
mod lifecycle;
#[cfg(feature = "store-metrics")]
mod metrics;
#[cfg(feature = "store-metrics")]
mod metrics_open;
#[cfg(feature = "store-metrics")]
mod metrics_rebuild;
mod peer;
pub use peer::{PeerFrame, PeerSlice};
mod pool;
#[cfg(feature = "testkit")]
mod pre_d78;
pub use pool::Pending;
mod probes;
mod reach;
mod reader;
mod reads;
mod rebuild;
mod replay;
mod requests;
mod settlement;
mod stop;
#[cfg(feature = "testkit")]
mod testkit;
#[cfg(test)]
mod tests;
mod view_replica;

#[cfg(any(feature = "testkit", feature = "store-metrics"))]
pub use backend::StorageIo;
#[cfg(feature = "store-metrics")]
pub use backend::WriteTrace;
pub use codec::ReceiptState;
#[cfg(feature = "testkit")]
pub use command::with_command_parked;
pub use command::{AliasChange, CommandSettlement, DeviceSignError, FramePlan, Prepared};
pub use command_cut::CommandFrontier;
pub use command_cut::{AdmittedHeader, AdmittedKind, CommandCut, CommandReads};
pub use commits::{
    Admission, CommitInfo, DeliveryHeads, DeliveryPosition, DeliveryStep, LiveCut, LiveCutInvalid,
    frontier_heap_bytes,
};
#[cfg(feature = "testkit")]
pub use crash::{
    CrashContent, CrashCut, CrashEvent, HookCounts, Point, StoreInspection, inspect_store_copy,
    take_hook_counts, with_commit_failure, with_crash_observer, with_hook_counts,
    with_point_observer, with_repair_observer,
};
pub use deve_crdt::ReplayError;
pub use deve_crdt::text::{ChangeSink, DiffRun};
pub use deve_crdt::tree::TreeEntry;
#[cfg(feature = "store-metrics")]
pub use metrics::{
    AdmittedChanges, JudgingReplica, MetricsReader, MetricsSnapshot, Slice, SliceTiming,
};
#[cfg(feature = "store-metrics")]
pub use metrics_open::OpenProfile;
#[cfg(feature = "store-metrics")]
pub use metrics_rebuild::{AnswerDigest, MembershipSample, ReachAllocation};

#[cfg(feature = "store-metrics")]
pub use reach::measurement::MemoryIndex;
pub use reader::ReadFrontier;
pub use reader::{ReadCut, Reader};
#[cfg(feature = "testkit")]
pub use reads::ReadView;
pub use requests::{PageAnswer, Receipt, RequestStatus};
pub use settlement::Settlement;
#[cfg(feature = "testkit")]
pub use testkit::profile::{LoadProfile, UndoReplay};
#[cfg(feature = "testkit")]
pub(crate) use testkit::stored_row_predicate;
#[cfg(feature = "testkit")]
pub use testkit::view::{ViewBatchCounts, ViewReplay};
#[cfg(feature = "testkit")]
pub use testkit::{
    Counters, JudgmentWork, KernelQuestion, LockFault, QueryKind, QueryObservation,
    SettlementFault, ViewUpdateFault, ViewUpdatePoint, with_view_update_fault,
};
pub use view_replica::{TextView, TreeBefore, TreeView, ViewReplayWork};

#[cfg(any(feature = "testkit", feature = "store-metrics"))]
/// Logical reads and work for one index query.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QueryWork {
    /// Target and probed member state reads from the primary table.
    pub primary_states: u64,
    /// Reachability op rows fetched.
    pub op_rows: u64,
    /// Trie nodes fetched.
    pub node_rows: u64,
    /// Member reach rows fetched for a frontier build (included in op_rows).
    #[cfg(feature = "testkit")]
    pub map_op_rows: u64,
    /// Distinct trie nodes fetched for a frontier build (included in node_rows).
    #[cfg(feature = "testkit")]
    pub map_node_rows: u64,
    /// Root fetches for the lazy threshold (included in node_rows).
    #[cfg(feature = "testkit")]
    pub size_rows: u64,
    /// Revocation range rows fetched.
    pub revocation_rows: u64,
    /// Dependency lookups (direct-ID shortcuts do not count).
    pub probes: u64,
    /// Ordered pairs tested by the literal antichain check.
    pub literal_lookups: u64,
    /// Entries visited by the antichain scan.
    pub scan_entries: u64,
    /// Which antichain check ran, if any (true for the scan).
    pub scan: Option<bool>,
}

use crate::{Descriptor, LedgerError, Response};
use deve_crdt::tree::MoveTree;
use deve_model::{DocId, RepoId, SignerKey};
use redb::{Database, Durability, WriteTransaction};
use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BATCH_FRAMES: usize = 256;
const BATCH_BYTES: usize = 4 * 1024 * 1024;
const WRITER_SLICE: Duration = Duration::from_millis(4);

/// Limits for a product delivery slice. The first frame and its whole
/// fixpoint always run, including when they exceed a limit.
#[derive(Clone, Copy, Debug)]
pub struct DeliverySliceLimits {
    /// Maximum number of frames.
    pub frames: usize,
    /// Maximum combined framing bytes.
    pub bytes: usize,
    /// Soft elapsed time checked between frames.
    pub time: Duration,
}

impl Default for DeliverySliceLimits {
    fn default() -> Self {
        Self {
            frames: BATCH_FRAMES,
            bytes: BATCH_BYTES,
            time: WRITER_SLICE,
        }
    }
}

/// The completed prefix of a delivery call.
#[derive(Debug, Eq, PartialEq)]
pub struct DeliverySlice {
    /// Number of input frames consumed.
    pub consumed: usize,
    /// Responses in input order, each after that frame's fixpoint.
    pub responses: Vec<Response>,
    /// First admissions if this slice made an admission commit.
    pub commit: Option<CommitInfo>,
}

enum WriteOutcome<T> {
    Answer(T),
    #[cfg(feature = "store-metrics")]
    ObservationRefused(DocId),
}

/// A store failure is separate from a frame's B5 response.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// No store has been published at this directory.
    #[error("StoreMissing")]
    StoreMissing,
    /// Another open store owns the data-file lock.
    #[error("StoreLocked")]
    StoreLocked,
    /// The lock operation did not complete safely.
    #[error("LocksUnsupported: {0}")]
    LocksUnsupported(#[source] io::Error),
    /// Persisted bytes violate the store format or its invariants.
    #[error("StoreCorrupt: {0}")]
    StoreCorrupt(&'static str),
    /// A folder record is invalid. The underlying store remains usable.
    #[error("FolderCorrupt: {0}")]
    FolderCorrupt(&'static str),
    /// Another build has written local folder records in a newer format.
    #[error("FolderVersionUnsupported: {0} (use a newer program)")]
    FolderVersionUnsupported(u8),
    /// A caller proposed invalid folder data. No write took place.
    #[error("FolderRefused: {0}")]
    FolderRefused(&'static str),
    /// An admission projection is absent or its count differs from the log.
    #[error("DerivedMissing")]
    DerivedMissing,
    /// The stored schema version is unknown to this build.
    #[error("SchemaUnsupported: {0}")]
    SchemaUnsupported(u32),
    /// The stored repository disagrees with the external pin.
    #[error("PinMismatch")]
    PinMismatch,
    /// At least one configured capacity is below its stored value.
    #[error("LimitsLowered")]
    LimitsLowered,
    /// This build has no decoder for the requested rules version.
    #[error("no decoder for rules version {0}")]
    NoDecoder(u16),
    /// A persistent counter cannot advance.
    #[error("CounterOverflow")]
    CounterOverflow,
    /// A write failure stopped this handle.
    #[error("StoreStopped")]
    StoreStopped,
    /// The caller's explicit batch exceeds the frame or byte bound.
    #[error("BatchTooLarge")]
    BatchTooLarge,
    /// An observed replica would contain edits outside MAIN.
    #[cfg(feature = "store-metrics")]
    #[error("observation requires MAIN-only history: {0:?}")]
    ObservationBranch(DocId),
    /// A test fault interrupted settlement.
    #[cfg(feature = "testkit")]
    #[error("injected settlement fault: {0:?}")]
    InjectedSettlementFault(SettlementFault),
    /// A test fault interrupted a rebuild before commit.
    #[cfg(feature = "testkit")]
    #[error("injected rebuild fault before commit")]
    InjectedRebuildFault,
    /// The initial descriptor could not bind a valid repository.
    #[error(transparent)]
    Descriptor(#[from] LedgerError),
    /// File publication or operating system I/O failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// redb could not complete an operation.
    #[error("redb: {0}")]
    Redb(#[source] redb::Error),
    /// The attempted commit failed and the handle stopped.
    #[error("redb commit: {0}")]
    Commit(#[source] redb::CommitError),
}

/// What a [StoreError] says of the store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorClass {
    /// Stored data is wrong, whether this crate or redb found it.
    Corrupt,
    /// A persistent counter cannot advance.
    CounterOverflow,
    /// Anything else, a failure of the storage included.
    Other,
}

impl StoreError {
    /// Only logical errors of intact local rows stay with the folder.
    pub fn is_folder_error(&self) -> bool {
        matches!(
            self,
            Self::FolderCorrupt(_) | Self::FolderVersionUnsupported(_) | Self::FolderRefused(_)
        )
    }

    /// The one sorting of store errors: whoever has to tell corruption from
    /// another failure asks here. The error keeps what was found.
    pub fn class(&self) -> ErrorClass {
        let corrupt = match self {
            Self::CounterOverflow => return ErrorClass::CounterOverflow,
            Self::StoreCorrupt(_) => true,
            // Every table definition is fixed in this crate, so a stored one
            // that differs is damage too.
            Self::Redb(
                redb::Error::Corrupted(_)
                | redb::Error::TableTypeMismatch(_)
                | redb::Error::TableIsMultimap(_)
                | redb::Error::TypeDefinitionChanged(_),
            ) => true,
            Self::Commit(redb::CommitError::Storage(redb::StorageError::Corrupted(_))) => true,
            _ => false,
        };
        if corrupt {
            ErrorClass::Corrupt
        } else {
            ErrorClass::Other
        }
    }
}

impl From<redb::Error> for StoreError {
    fn from(e: redb::Error) -> Self {
        if let redb::Error::Backend(error) = &e
            && let Some(first) = error.downcast_ref::<guard::Failure>()
        {
            return first.store();
        }
        Self::Redb(e)
    }
}

impl From<redb::CommitError> for StoreError {
    fn from(e: redb::CommitError) -> Self {
        if let redb::CommitError::Storage(redb::StorageError::Backend(error)) = &e
            && let Some(first) = error.downcast_ref::<guard::Failure>()
        {
            return first.store();
        }
        Self::Commit(e)
    }
}

macro_rules! redb_errors {
    ($($ty:ty),* $(,)?) => {$(
        impl From<$ty> for StoreError {
            fn from(e: $ty) -> Self { redb::Error::from(e).into() }
        }
    )*};
}

redb_errors!(
    redb::StorageError,
    redb::SavepointError,
    redb::DatabaseError,
    redb::TableError,
    redb::TransactionError,
    redb::SetDurabilityError
);

/// Result of a store or record codec operation.
pub type Result<T> = std::result::Result<T, StoreError>;

/// First illegal total of each per-document counter (S1 §3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// Number of text and control events.
    pub events: u64,
    /// Number of inserted Unicode scalars, including hidden ones.
    pub chars: u64,
    /// Number of own-DAG parent links.
    pub parent_links: u64,
}

impl Limits {
    /// Uses the same first illegal total for each counter.
    pub const fn uniform(first_illegal: u64) -> Self {
        Self {
            events: first_illegal,
            chars: first_illegal,
            parent_links: first_illegal,
        }
    }

    fn fields(self) -> [u64; 3] {
        [self.events, self.chars, self.parent_links]
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::uniform(u32::MAX.into())
    }
}

/// Limits for the delivery cache. Byte limits count value bytes.
#[derive(Clone, Copy, Debug)]
pub struct DeliveryBudget {
    /// Full values larger than this are abbreviated.
    pub row_bytes: usize,
    /// Oldest values are evicted to stay within this budget.
    pub total_bytes: u64,
    /// Maximum age from the recorded commit time, when both times exist.
    pub max_age_ms: Option<u64>,
}

impl Default for DeliveryBudget {
    fn default() -> Self {
        Self {
            row_bytes: 1024 * 1024,
            total_bytes: 32 * 1024 * 1024,
            max_age_ms: None,
        }
    }
}

/// Options supplied on each create and open.
#[derive(Clone, Copy)]
pub struct Options<'a> {
    /// Per-document replica limits.
    pub limits: Limits,
    /// Ordinary rules versions to accept for delivery.
    pub supported: &'a [u16],
    /// Test-only versions using the rules-1 grammar.
    #[cfg(feature = "testkit")]
    pub simulated: &'a [u16],
    /// Counts A3 work from the initial load on this handle.
    #[cfg(feature = "testkit")]
    pub a3_counting: bool,
    /// Simulates a file that fails the lock probe on create, open or recovery.
    #[cfg(feature = "testkit")]
    pub lock_fault: Option<LockFault>,
    /// Retention policy for the local delivery history.
    pub delivery: DeliveryBudget,
    /// Estimated byte budget for resident judging replicas. Zero disables caching.
    pub replica_budget: u64,
    /// redb page cache budget in bytes, local to this handle (default 64 MiB).
    pub cache_bytes: usize,
    /// Fills the buffer with OS entropy for publishing and for a new
    /// delivery generation. The default reads the Unix entropy device.
    pub entropy: fn(&mut [u8]) -> io::Result<()>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            supported: &[1],
            #[cfg(feature = "testkit")]
            simulated: &[],
            #[cfg(feature = "testkit")]
            a3_counting: false,
            #[cfg(feature = "testkit")]
            lock_fault: None,
            delivery: DeliveryBudget::default(),
            replica_budget: 0,
            cache_bytes: lifecycle::CACHE_BYTES,
            entropy: lifecycle::os_entropy,
        }
    }
}

/// Host-provided Unix milliseconds. Returns None when time is unusable.
pub type Clock<'a> = &'a dyn Fn() -> Option<u64>;

/// One open store, bound to a pinned repository.
pub struct Store {
    db: reader::DatabaseOwner,
    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    io: std::sync::Arc<backend::Counts>,
    repo: RepoId,
    root_key: SignerKey,
    versions: lifecycle::Versions,
    limits: Limits,
    budget: DeliveryBudget,
    cache_bytes: usize,
    retained_delivery_bytes: u64,
    entropy: fn(&mut [u8]) -> io::Result<()>,
    pool: pool::Pool,
    rights: Option<Box<dyn Fn() + Send + Sync>>,
    tree: MoveTree,
    held: BTreeSet<DocId>,
    stopped: Arc<stop::Stop>,
    hot: hot::Hot,
    command_reads: command_cut::ReadCounters,
    anchor_timer: Option<settlement::AnchorTimer>,
    #[cfg(feature = "testkit")]
    settlement_fault: testkit::Fault,
    #[cfg(feature = "testkit")]
    observations: testkit::Observations,
    #[cfg(feature = "testkit")]
    rebuild_fault: Option<testkit::RebuildFault>,
}

impl Store {
    /// Creates the store in an existing directory, or opens the already
    /// published store under the same pin.
    pub fn create(
        directory: &Path,
        descriptor: &Descriptor,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<Self> {
        lifecycle::create(directory, descriptor, pin, options, clock)
    }

    /// Opens an existing store and applies any configured limit raise.
    pub fn open(
        directory: &Path,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<Self> {
        lifecycle::open(directory, pin, options, clock, false).map(|(store, _)| store)
    }

    /// Opens an existing store, reporting any admissions from a limit raise.
    pub fn open_with_commit(
        directory: &Path,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<(Self, Option<CommitInfo>)> {
        lifecycle::open(directory, pin, options, clock, true)
    }

    /// Restores all derived tables from primary data in one transaction.
    /// Uses the supplied rules versions and generation entropy. Open the
    /// store afterwards to apply the configured limits.
    pub fn recover_derived(directory: &Path, pin: RepoId, options: Options<'_>) -> Result<()> {
        lifecycle::recover(directory, pin, options)
    }

    /// Check a stopped store without writing to it. Verify the recorded
    /// checksums, redb's committed pages and the repository binding, schema
    /// and counts. A pass cannot establish freshness or logical consistency.
    ///
    /// After locking, ask for a private, empty, unlinked read/write file
    /// outside the given canonical store. The caller must keep no alias.
    #[cfg(unix)]
    pub fn check(
        directory: &Path,
        pin: RepoId,
        scratch: impl FnOnce(&Path) -> io::Result<std::fs::File>,
    ) -> Result<()> {
        Self::with_checked_reader(directory, pin, scratch, |_| Ok(()))
    }

    /// As [Self::check], lending the checked scratch copy for offline reads.
    /// The shared source lock lasts through the callback. A cloned reader
    /// stops working when it returns. No limit raise or recovery of the
    /// original store takes place.
    #[cfg(unix)]
    pub fn with_checked_reader<T>(
        directory: &Path,
        pin: RepoId,
        scratch: impl FnOnce(&Path) -> io::Result<std::fs::File>,
        read: impl FnOnce(&Reader) -> Result<T>,
    ) -> Result<T> {
        lifecycle::check::store(directory, pin, scratch, read)
    }

    /// The caller's validated repository pin.
    pub fn repo(&self) -> RepoId {
        self.repo
    }
    /// The root key of the bound descriptor.
    pub fn root_key(&self) -> SignerKey {
        self.root_key
    }
    /// Versions accepted by this handle, in ascending order.
    pub fn supported_versions(&self) -> &[u16] {
        &self.versions.supported
    }

    /// Delivers one frame, including its fixpoint, before returning.
    pub fn deliver(&mut self, frame: &[u8], clock: Clock<'_>) -> Result<Response> {
        self.run_delivery(
            clock,
            #[cfg(feature = "testkit")]
            |_| CrashContent::Frames { start: 0, end: 1 },
            |engine| engine.deliver(frame, clock),
        )
    }

    /// Delivers frames in order in one Immediate transaction. Each response
    /// describes its frame at the end of that frame's fixpoint. A caller
    /// chooses this batch's boundary within 256 frames and 4 MiB.
    pub fn deliver_batch(&mut self, frames: &[&[u8]], clock: Clock<'_>) -> Result<Vec<Response>> {
        if frames.len() > BATCH_FRAMES
            || frames
                .iter()
                .fold(0usize, |sum, frame| sum.saturating_add(frame.len()))
                > BATCH_BYTES
        {
            self.write_exit(false);
            return Err(StoreError::BatchTooLarge);
        }
        self.run_delivery(
            clock,
            #[cfg(feature = "testkit")]
            |_| CrashContent::Frames {
                start: 0,
                end: frames.len(),
            },
            |engine| {
                frames
                    .iter()
                    .map(|frame| engine.deliver(frame, clock))
                    .collect()
            },
        )
    }

    /// Drains queued frames in Immediate transactions. Each transaction is
    /// bounded by 256 frames, 4 MiB and a soft 4 ms writer slice. The
    /// current frame's fixpoint runs to completion before a cut.
    ///
    /// An oversized individual frame is judged alone and gets its B5
    /// framing refusal. Earlier transactions remain durable on error.
    pub fn deliver_queued(&mut self, frames: &[&[u8]], clock: Clock<'_>) -> Result<Vec<Response>> {
        self.active_write()?;
        let mut responses = Vec::with_capacity(frames.len());
        while responses.len() < frames.len() {
            let first = responses.len();
            let slice = self.run_delivery(
                clock,
                #[cfg(feature = "testkit")]
                |slice| CrashContent::Frames {
                    start: first,
                    end: first + Vec::len(slice),
                },
                |engine| {
                    let start = Instant::now();
                    engine.deliver_prefix(&frames[first..], clock, BATCH_BYTES, || {
                        start.elapsed() >= WRITER_SLICE
                    })
                },
            )?;
            responses.extend(slice);
            #[cfg(feature = "testkit")]
            if responses.len() < frames.len() {
                crash::barrier(Point::QueuedSliceBetween);
            }
        }
        Ok(responses)
    }

    /// Delivers the bounded prefix of an ordered input in one transaction.
    pub fn deliver_product_slice(
        &mut self,
        frames: &[&[u8]],
        limits: DeliverySliceLimits,
        clock: Clock<'_>,
    ) -> Result<DeliverySlice> {
        let (responses, commit) = self.product_prefix(
            frames,
            limits,
            clock,
            |f| f.len(),
            |engine, f| engine.deliver(f, clock),
        )?;
        Ok(DeliverySlice {
            consumed: responses.len(),
            responses,
            commit,
        })
    }

    fn product_prefix<F, T>(
        &mut self,
        frames: &[F],
        limits: DeliverySliceLimits,
        clock: Clock<'_>,
        size: impl Fn(&F) -> usize,
        mut deliver: impl FnMut(&mut engine::Engine<'_, '_>, &F) -> Result<T>,
    ) -> Result<(Vec<T>, Option<CommitInfo>)> {
        self.active_write()?;
        if frames.is_empty() {
            return Ok((Vec::new(), None));
        }
        let result = self.run_delivery_with(
            clock,
            #[cfg(feature = "testkit")]
            |responses| CrashContent::Frames {
                start: 0,
                end: Vec::len(responses),
            },
            #[cfg(feature = "store-metrics")]
            None,
            #[cfg(feature = "store-metrics")]
            None,
            |engine| {
                engine.capture_commit_info();
                let start = Instant::now();
                engine::bounded(
                    frames,
                    limits.frames,
                    limits.bytes,
                    || start.elapsed() >= limits.time,
                    size,
                    |f| deliver(engine, f),
                )
            },
        )?;
        self.active()?;
        Ok(result)
    }

    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    /// Backend I/O calls since this handle opened.
    pub fn storage_io(&self) -> StorageIo {
        self.io.snapshot()
    }

    /// Start an empty judging cache under the caller's shared allowance.
    pub fn share_replicas(&mut self, share: Share) {
        self.hot = hot::Hot::shared(share);
    }

    /// Give up the oldest judging replicas under pressure from other stores.
    pub fn trim_replicas(&mut self, bytes: u64) {
        self.hot.trim(bytes);
    }

    /// Closes redb and releases its lock.
    pub fn close(mut self) -> Result<()> {
        self.hot.clear();
        self.stopped.checked(self.db.close())
    }

    fn active(&self) -> Result<()> {
        self.stopped.active()
    }

    fn active_write(&mut self) -> Result<()> {
        self.write_exit(false);
        self.active()
    }

    fn write_exit(&mut self, stop: bool) {
        self.stopped.set_if(stop);
        if self.active().is_err() {
            self.hot.clear();
        }
    }

    fn finish_write<T>(&mut self, result: Result<WriteOutcome<T>>) -> Result<T> {
        let result = self.stopped.checked(result);
        // After judgment starts, the resident tree and holds may be ahead of durable state.
        self.write_exit(result.is_err());
        match result? {
            WriteOutcome::Answer(answer) => Ok(answer),
            #[cfg(feature = "store-metrics")]
            WriteOutcome::ObservationRefused(doc) => Err(StoreError::ObservationBranch(doc)),
        }
    }

    fn run_read<T>(&self, run: impl FnOnce() -> Result<T>) -> Result<T> {
        self.active()?;
        self.stopped.read_result(run())
    }

    fn run_delivery<T>(
        &mut self,
        clock: Clock<'_>,
        #[cfg(feature = "testkit")] describe: impl FnOnce(&T) -> CrashContent,
        run: impl FnOnce(&mut engine::Engine<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        self.run_delivery_with(
            clock,
            #[cfg(feature = "testkit")]
            describe,
            #[cfg(feature = "store-metrics")]
            None,
            #[cfg(feature = "store-metrics")]
            None,
            run,
        )
        .map(|(output, _)| output)
    }

    fn run_delivery_with<T>(
        &mut self,
        clock: Clock<'_>,
        #[cfg(feature = "testkit")] describe: impl FnOnce(&T) -> CrashContent,
        #[cfg(feature = "store-metrics")] visible: Option<&mut metrics::Observation>,
        #[cfg(feature = "store-metrics")] mut timing: Option<&mut metrics::DeliveryTiming>,
        run: impl FnOnce(&mut engine::Engine<'_, '_>) -> Result<T>,
    ) -> Result<(T, Option<CommitInfo>)> {
        self.active_write()?;
        let result = (|| {
            #[cfg(feature = "testkit")]
            crash::begin();
            let txn = immediate(&self.db)?;
            let mut pool = self.pool.clone();
            let settings = engine::Settings {
                pool: &mut pool,
                versions: &self.versions,
                repo: self.repo,
                root: self.root_key,
                limits: self.limits,
                budget: self.budget,
                stop: &self.stopped,
                anchor_timer: None,
                #[cfg(feature = "testkit")]
                observations: &self.observations,
                #[cfg(feature = "store-metrics")]
                visible,
            };
            let mut engine = engine::Engine::new(
                &txn,
                settings,
                &mut self.tree,
                &mut self.held,
                &mut self.hot,
            )?;
            #[cfg(feature = "store-metrics")]
            if let Some(doc) = engine.check_observation()? {
                drop(engine);
                txn.abort()?;
                #[cfg(feature = "testkit")]
                crash::ended();
                return Ok(WriteOutcome::ObservationRefused(doc));
            }
            let output = run(&mut engine)?;
            #[cfg(feature = "store-metrics")]
            if let Some(timing) = timing.as_mut() {
                timing.cut_end = Some(std::time::Instant::now());
            }
            let (retained_bytes, replicas, info) =
                engine.finish(clock, self.retained_delivery_bytes)?;
            if let Some(retained_bytes) = retained_bytes {
                #[cfg(feature = "testkit")]
                crash::content(describe(&output), clock);
                #[cfg(feature = "store-metrics")]
                if let Some(timing) = timing.as_mut() {
                    timing.commit_start = Some(std::time::Instant::now());
                }
                commit(txn)?;
                #[cfg(feature = "store-metrics")]
                if let Some(timing) = timing {
                    timing.commit_end = Some(std::time::Instant::now());
                }
                self.publish_pool(pool);
                self.retained_delivery_bytes = retained_bytes;
            } else {
                drop(txn);
                #[cfg(feature = "testkit")]
                crash::ended();
            }
            if self.active().is_ok() {
                self.hot.publish(replicas);
            }
            Ok(WriteOutcome::Answer((output, info)))
        })();
        self.finish_write(result)
    }
}

fn commit(txn: WriteTransaction) -> Result<()> {
    #[cfg(feature = "testkit")]
    {
        let _commit = Point::CommitBegin.enter();
        crash::barrier(Point::CommitBefore);
        crash::commit(txn)?;
        crash::barrier(Point::CommitAfter);
        Ok(())
    }
    #[cfg(not(feature = "testkit"))]
    txn.commit().map_err(StoreError::from)
}

fn immediate(db: &Database) -> Result<WriteTransaction> {
    let mut txn = db.begin_write()?;
    txn.set_durability(Durability::Immediate)?;
    Ok(txn)
}
