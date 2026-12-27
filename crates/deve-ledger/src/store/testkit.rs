//! Fault injection and counters for the persistent settlement tests.

pub(super) mod profile;
pub(super) mod view;

use super::{Result, Store, StoreError};
use deve_crdt::testkit::ReplayCounters;
use deve_model::{DocId, OpId, Target};
use redb::ReadableDatabase;
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use super::QueryWork;

/// Failure injected during committed view maintenance.
#[derive(Clone, Copy, Debug)]
pub enum ViewUpdateFault {
    /// Ordinary storage I/O failure.
    Io,
    /// Corruption discovered while reading the admitted log.
    Corrupt,
    /// The same, found by redb.
    RedbCorrupt,
}

/// Where a one-shot view fault fires on the writer thread.
#[derive(Clone, Copy, Debug)]
pub enum ViewUpdatePoint {
    /// Before applying the Nth entry, counted from one.
    Entry(usize),
    /// Inside the next Reader::live_cut transaction.
    LiveCut,
}

impl From<usize> for ViewUpdatePoint {
    fn from(nth: usize) -> Self {
        Self::Entry(nth)
    }
}

thread_local! {
    static VIEW_UPDATE_FAULT: Cell<Option<(ViewUpdatePoint, ViewUpdateFault)>> = const { Cell::new(None) };
}

/// Inject a one-shot failure. An integer selects the Nth view entry update.
/// The scope restores any previous hook, including on unwind.
pub fn with_view_update_fault<T>(
    point: impl Into<ViewUpdatePoint>,
    fault: ViewUpdateFault,
    run: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<(ViewUpdatePoint, ViewUpdateFault)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            VIEW_UPDATE_FAULT.set(self.0);
        }
    }
    let point = point.into();
    assert!(!matches!(point, ViewUpdatePoint::Entry(0)));
    let _restore = Restore(VIEW_UPDATE_FAULT.replace(Some((point, fault))));
    run()
}

fn fire_view_fault(fault: ViewUpdateFault) -> Result<()> {
    VIEW_UPDATE_FAULT.set(None);
    match fault {
        ViewUpdateFault::Io => Err(std::io::Error::other("view update test fault").into()),
        ViewUpdateFault::Corrupt => Err(StoreError::StoreCorrupt("view update test fault")),
        ViewUpdateFault::RedbCorrupt => Err(redb_corrupt()),
    }
}

pub(super) fn check_live_cut_fault() -> Result<()> {
    crate::store::crash::count_hook(|c| c.check_live_cut_fault += 1);
    if let Some((ViewUpdatePoint::LiveCut, fault)) = VIEW_UPDATE_FAULT.get() {
        return fire_view_fault(fault);
    }
    Ok(())
}

pub(super) fn check_view_update_fault() -> Result<()> {
    crate::store::crash::count_hook(|c| c.check_view_update_fault += 1);
    if let Some((ViewUpdatePoint::Entry(n), fault)) = VIEW_UPDATE_FAULT.get() {
        if n == 1 {
            return fire_view_fault(fault);
        }
        VIEW_UPDATE_FAULT.set(Some((ViewUpdatePoint::Entry(n - 1), fault)));
    }
    Ok(())
}

/// The rule that requested an index query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueryKind {
    /// Named grant membership.
    Grant,
    /// Creating move of a document.
    CreatingMove,
    /// Another ledger-past query.
    LedgerPast,
    /// Replay membership, including Revert targets.
    ReplayPast,
    /// Child or new parent of a tree move.
    TreeMove,
    /// Revocation query.
    Revocation,
    /// Anchor frontier membership.
    AnchorPast,
    /// Frontier antichain check.
    Antichain,
}

/// One observed index query and its input IDs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryObservation {
    /// The op under judgment or read.
    pub op: OpId,
    /// The query target, when the query takes one.
    pub target: Option<OpId>,
    /// The calling rule.
    pub kind: QueryKind,
    /// Number of dependencies from the op's frame in this index.
    pub dependencies: u64,
    /// The query's logical reads and work.
    pub work: QueryWork,
}

/// Dependency frame reads for one judgment, including repeated reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JudgmentWork {
    /// Op judged.
    pub op: OpId,
    /// Grant named by the op.
    pub grant: Option<OpId>,
    /// Dependency frames read, in order.
    pub dependency_frames: Vec<OpId>,
}

/// Membership question sent by a kernel to R and its logical reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelQuestion {
    /// Event asking the question.
    pub event: OpId,
    /// Candidate registered in that replica.
    pub candidate: OpId,
    /// Primary and R-index reads used by the question.
    pub work: QueryWork,
}

/// A3 observations made on this handle since the last reset.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Counters {
    /// Historical view work, separate from the judging replica.
    pub view_replay: view::ViewReplay,
    /// Judgments of previously admitted operations.
    pub stage_reruns: u64,
    /// Visits of past walks outside the shadow oracle.
    pub walk_visits: u64,
    /// Judgments of pending ops triggered by dependency changes.
    pub wake_ups: u64,
    /// Per-judgment dependency frame trace.
    pub judgments: Vec<JudgmentWork>,
    /// Per-query logical reads, including anchor work.
    pub queries: Vec<QueryObservation>,
    /// Frames read to load a replica.
    pub replica_load_frames: u64,
    /// Ordinary kernel applications when loading a replica.
    pub kernel_replay: u64,
    /// Stage 3 predicate calls while loading a replica.
    pub stored_row_predicates: u64,
    /// Kernel judgments while loading replicas.
    pub kernel_judgments: u64,
    /// Kernel exact past-walk visits while loading replicas.
    pub kernel_past_walk_steps: u64,
    /// Events the kernel visited to find covers of stored undos again
    /// (D114), while loading replicas. Recorded, not held to zero: no op is
    /// validated by them.
    pub kernel_stored_cover_steps: u64,
    /// Trusted kernel applications attempted when loading a replica: counted
    /// by the load before it calls `apply_admitted`, so on its own it equals
    /// the rows that reached the kernel. A load that went back to the store's
    /// `apply` wrappers (`Text::apply`, `tree_apply`) shows in `kernel_replay`;
    /// one that called a kernel's `apply` directly shows in `kernel_judgments`.
    pub trusted_replay: u64,
    /// Membership questions from the kernels during loads.
    pub replay_past_questions: u64,
    /// R-index op and node row reads for those questions.
    pub replay_past_index_reads: u64,
    /// Exact past-walk steps across all judgment dispatches.
    pub judgment_kernel_walk_steps: u64,
    /// Walk steps from the debug cross-check during first judgment.
    pub judgment_kernel_oracle_steps: u64,
    /// As [`Counters::kernel_stored_cover_steps`], in judgment dispatches:
    /// what a judged `Revert` needs after its own checks.
    pub judgment_kernel_stored_cover_steps: u64,
    /// Membership calls made by judgment kernels.
    pub judgment_kernel_questions: u64,
    /// R-index op and node reads for judgment kernels.
    pub judgment_kernel_index_reads: u64,
    /// How many documents were checked out of the resident cache.
    pub hot_hits: u64,
    /// The kernel's error before the public reason is mapped.
    pub judgment_errors: Vec<deve_crdt::LogCorrupt>,
    /// Indexed membership questions during load or judgment.
    pub kernel_questions: Vec<KernelQuestion>,
}

#[derive(Default)]
struct LoadWork {
    frames: u64,
    ordinary: u64,
    predicates: u64,
    trusted: u64,
    kernel: ReplayCounters,
    index_reads: u64,
    questions: Vec<KernelQuestion>,
}

#[derive(Default)]
struct Shared {
    enabled: AtomicBool,
    counters: Mutex<Counters>,
}

pub(super) struct Observations {
    pub(super) shadow: bool,
    pub(super) walking_judgment: bool,
    shared: Arc<Shared>,
}

impl Default for Observations {
    fn default() -> Self {
        Self {
            shadow: true,
            walking_judgment: false,
            shared: Arc::default(),
        }
    }
}

impl Observations {
    pub(super) fn new(enabled: bool) -> Self {
        let observations = Self::default();
        observations
            .shared
            .enabled
            .store(enabled, Ordering::Relaxed);
        observations
    }

    pub(super) fn enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Relaxed)
    }

    pub(super) fn update(&self, update: impl FnOnce(&mut Counters)) {
        crate::store::crash::count_hook(|c| c.observations_update += 1);
        if self.enabled() && !SUSPENDED.get() {
            update(&mut self.shared.counters.lock().expect("A3 counters"));
        }
    }

    pub(super) fn without_counts<T>(&self, f: impl FnOnce() -> T) -> T {
        crate::store::crash::count_hook(|c| c.observations_without_counts += 1);
        struct Restore<'a>(&'a Cell<bool>, bool);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        SUSPENDED.with(|suspended| {
            let _restore = Restore(suspended, suspended.replace(true));
            f()
        })
    }

    pub(super) fn begin_judgment(
        &self,
        op: OpId,
        grant: Option<OpId>,
        admitted: bool,
    ) -> Option<JudgmentScope<'_>> {
        crate::store::crash::count_hook(|c| c.observations_begin_judgment += 1);
        if !self.enabled() || SUSPENDED.get() {
            return None;
        }
        self.update(|c| c.stage_reruns += u64::from(admitted));
        let previous = JUDGMENT.replace(Some(DispatchWork::new(op, grant)));
        Some(JudgmentScope {
            observations: self,
            previous,
        })
    }

    pub(super) fn load<T>(&self, f: impl FnOnce() -> T) -> T {
        crate::store::crash::count_hook(|c| c.observations_load += 1);
        if !self.enabled() || SUSPENDED.get() {
            return f();
        }
        LOAD.with(|load| {
            struct Restore<'a>(&'a RefCell<Option<LoadWork>>, Option<LoadWork>);
            impl Drop for Restore<'_> {
                fn drop(&mut self) {
                    self.0.replace(self.1.take());
                }
            }
            let _restore = Restore(load, load.replace(Some(LoadWork::default())));
            let result = f();
            let work = load.take().expect("active load");
            self.update(|c| {
                c.replica_load_frames += work.frames;
                c.kernel_replay += work.ordinary;
                c.stored_row_predicates += work.predicates;
                c.kernel_judgments += work.kernel.judgments;
                c.kernel_past_walk_steps += work.kernel.past_walk_steps.total();
                c.kernel_stored_cover_steps += work.kernel.stored_cover_steps;
                c.trusted_replay += work.trusted;
                c.replay_past_questions += work.kernel.past_questions;
                c.replay_past_index_reads += work.index_reads;
                c.kernel_questions.extend(work.questions);
            });
            result
        })
    }
}

struct DispatchWork {
    judgment: JudgmentWork,
    walks: u64,
    oracle_steps: u64,
    stored_cover_steps: u64,
    questions: u64,
    reads: u64,
    errors: Vec<deve_crdt::LogCorrupt>,
    trace: Vec<KernelQuestion>,
}

impl DispatchWork {
    fn new(op: OpId, grant: Option<OpId>) -> Self {
        Self {
            judgment: JudgmentWork {
                op,
                grant,
                dependency_frames: Vec::new(),
            },
            walks: 0,
            oracle_steps: 0,
            stored_cover_steps: 0,
            questions: 0,
            reads: 0,
            errors: Vec::new(),
            trace: Vec::new(),
        }
    }
}

thread_local! {
    static SUSPENDED: Cell<bool> = const { Cell::new(false) };
    static LOAD: RefCell<Option<LoadWork>> = const { RefCell::new(None) };
    static JUDGMENT: RefCell<Option<DispatchWork>> = const { RefCell::new(None) };
}

pub(super) struct JudgmentScope<'a> {
    observations: &'a Observations,
    previous: Option<DispatchWork>,
}

impl Drop for JudgmentScope<'_> {
    fn drop(&mut self) {
        let work = JUDGMENT
            .replace(self.previous.take())
            .expect("active judgment");
        self.observations.update(|c| {
            c.judgments.push(work.judgment);
            c.judgment_kernel_walk_steps += work.walks;
            c.judgment_kernel_oracle_steps += work.oracle_steps;
            c.judgment_kernel_stored_cover_steps += work.stored_cover_steps;
            c.judgment_kernel_questions += work.questions;
            c.judgment_kernel_index_reads += work.reads;
            c.judgment_errors.extend(work.errors);
            c.kernel_questions.extend(work.trace);
        });
    }
}

pub(super) fn dependency_frame(id: OpId) {
    crate::store::crash::count_hook(|c| c.dependency_frame += 1);
    if SUSPENDED.get() || counting_load() {
        return;
    }
    JUDGMENT.with_borrow_mut(|active| {
        if let Some(work) = active
            && id != work.judgment.op
        {
            work.judgment.dependency_frames.push(id);
        }
    });
}

pub(super) fn load_frame() {
    crate::store::crash::count_hook(|c| c.load_frame += 1);
    load_work(|work| work.frames += 1);
}

pub(super) fn kernel_replay() {
    crate::store::crash::count_hook(|c| c.kernel_replay += 1);
    load_work(|work| work.ordinary += 1);
}

pub(crate) fn stored_row_predicate() {
    crate::store::crash::count_hook(|c| c.stored_row_predicate += 1);
    view::predicate();
    load_work(|work| work.predicates += 1);
}

pub(super) fn trusted_replay() {
    crate::store::crash::count_hook(|c| c.trusted_replay += 1);
    load_work(|work| work.trusted += 1);
}

pub(super) fn kernel_load_counters(counters: ReplayCounters) {
    crate::store::crash::count_hook(|c| c.kernel_load_counters += 1);
    load_work(|work| work.kernel = counters);
}

pub(super) fn replay_past_read(event: OpId, candidate: OpId, query: QueryWork) {
    crate::store::crash::count_hook(|c| c.replay_past_read += 1);
    let reads = query.op_rows + query.node_rows;
    let question = KernelQuestion {
        event,
        candidate,
        work: query,
    };
    if counting_load() {
        load_work(|work| {
            work.index_reads += reads;
            work.questions.push(question);
        });
    } else {
        dispatch_work(|work| {
            work.reads += reads;
            work.trace.push(question);
        });
    }
}

pub(super) fn counting_judgment() -> bool {
    crate::store::crash::count_hook(|counts| counts.counting_judgment += 1);
    JUDGMENT.with_borrow(Option::is_some)
}

fn dispatch_work(update: impl FnOnce(&mut DispatchWork)) {
    JUDGMENT.with_borrow_mut(|current| {
        if let Some(work) = current {
            update(work);
        }
    });
}

pub(super) fn judgment_kernel(before: ReplayCounters, after: ReplayCounters) {
    crate::store::crash::count_hook(|c| c.judgment_kernel += 1);
    let steps = walk_delta(before, after);
    dispatch_work(|work| {
        work.walks += steps.total();
        work.oracle_steps += steps.oracle;
        work.stored_cover_steps += after.stored_cover_steps - before.stored_cover_steps;
        work.questions += after.past_questions - before.past_questions;
    });
}

fn walk_delta(before: ReplayCounters, after: ReplayCounters) -> deve_crdt::testkit::PastWalkSteps {
    // Difference each source before summing, so a saturated aggregate does
    // not hide walks in a different source.
    use deve_crdt::testkit::PastWalkSteps;
    let a = before.past_walk_steps;
    let b = after.past_walk_steps;
    PastWalkSteps {
        cover: b.cover - a.cover,
        revert: b.revert - a.revert,
        v4: b.v4 - a.v4,
        oracle: b.oracle - a.oracle,
    }
}

pub(super) fn judgment_error(error: &deve_crdt::LogCorrupt) {
    crate::store::crash::count_hook(|c| c.judgment_error += 1);
    dispatch_work(|work| work.errors.push(*error));
}

pub(super) fn counting_load() -> bool {
    crate::store::crash::count_hook(|counts| counts.counting_load += 1);
    LOAD.with_borrow(Option::is_some)
}

fn load_work(update: impl FnOnce(&mut LoadWork)) {
    LOAD.with_borrow_mut(|load| {
        if let Some(work) = load {
            update(work);
        }
    });
}

/// Fail the whole-file lock probe before redb opens the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LockFault {
    /// Replace the lock attempt with an error.
    Lock,
    /// Report an error after releasing the lock.
    Unlock,
}

#[derive(Clone, Copy)]
pub(super) enum RebuildFault {
    BeforeCommit,
    RedbCorrupt,
}

impl RebuildFault {
    pub(super) fn error(self) -> StoreError {
        match self {
            Self::BeforeCommit => StoreError::InjectedRebuildFault,
            Self::RedbCorrupt => redb_corrupt(),
        }
    }
}

/// What redb returns for a page it finds wrong, in an operation other than a
/// commit.
fn redb_corrupt() -> StoreError {
    redb::StorageError::Corrupted("injected".into()).into()
}

/// One-shot error injection during settlement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettlementFault {
    /// The shared writer's insert into requests.
    RequestsInsert,
    /// Immediately before restoring the savepoint.
    BeforeRestore,
    /// Immediately after restoring the savepoint.
    AfterRestore,
    /// After staging all writes and before committing.
    BeforeCommit,
    /// Report an I/O error after the sync that publishes the transaction.
    PublishedCommit,
    /// After redb committed, before returning the answer.
    AfterCommit,
    /// The commit fails as when redb finds a page wrong. Nothing is committed.
    CorruptCommit,
}

#[derive(Default)]
pub(super) struct Fault(Option<SettlementFault>);

impl Fault {
    pub(super) fn before_commit(&mut self, io: &super::backend::Counts) -> Result<()> {
        self.check(SettlementFault::BeforeCommit)?;
        if self.0 == Some(SettlementFault::CorruptCommit) {
            self.0 = None;
            let found = redb::StorageError::Corrupted("injected".into());
            return Err(StoreError::Commit(redb::CommitError::Storage(found)));
        }
        if self.0 == Some(SettlementFault::PublishedCommit) {
            self.0 = None;
            io.fail_publication();
        }
        Ok(())
    }

    pub(super) fn check(&mut self, point: SettlementFault) -> Result<()> {
        crate::store::crash::count_hook(|c| c.fault_check += 1);
        if self.0 == Some(point) {
            self.0 = None;
            return Err(StoreError::InjectedSettlementFault(point));
        }
        Ok(())
    }
}

thread_local! {
    static CHUNK_ACCESSES: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn chunk_access() {
    crate::store::crash::count_hook(|c| c.chunk_access += 1);
    CHUNK_ACCESSES.with(|n| n.set(n.get() + 1));
}

impl Store {
    /// Uses the walking kernel entries for first judgments on this handle.
    /// Disabled by default. Intended for controls on sound test histories.
    pub fn test_set_walking_judgment(&mut self, enabled: bool) {
        self.observations.walking_judgment = enabled;
    }

    /// Times one cold replica load with phase and membership measurements.
    pub fn test_profile_load(&self, target: Target, trusted: bool) -> Result<profile::LoadProfile> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = super::disk::ReadRows::read(&txn)?;
            super::engine::profile_load(&rows, &self.versions, target, trusted)
        })
    }

    /// Admits a test history in one transaction through the ordinary engine.
    /// Setup for cold-load measurements can share the transaction's replicas.
    pub fn test_ingest_history(&mut self, frames: &[&[u8]]) -> Result<Vec<crate::Response>> {
        let clock = &|| None;
        self.run_delivery(
            clock,
            |_| super::CrashContent::Frames {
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

    /// Writes a single fixture frame into dag_log, without touching other tables.
    pub fn test_write_log(&mut self, target: Target, seq: u64, frame: &[u8]) -> Result<()> {
        self.test_edit_row(|rows| {
            rows.put(
                super::disk::Tab::DagLog,
                &super::disk::log_key(target, seq),
                &super::bytes::value(frame),
            )
        })
    }

    /// Removes one fixture row from dag_log.
    pub fn test_remove_log(&mut self, target: Target, seq: u64) -> Result<()> {
        self.test_edit_row(|rows| {
            rows.remove(super::disk::Tab::DagLog, &super::disk::log_key(target, seq))
        })
    }

    /// Removes a single R-index row, leaving the admitted frame in place.
    pub fn test_remove_replay_row(&mut self, id: OpId) -> Result<()> {
        self.test_edit_row(|rows| rows.remove(super::disk::Tab::ReachROp, &id.0))
    }

    /// Gives `id` the R-index row of `other`: a row that reads well and is
    /// wrong.
    pub fn test_swap_replay_row(&mut self, id: OpId, other: OpId) -> Result<()> {
        self.test_edit_row(|rows| {
            let tab = super::disk::Tab::ReachROp;
            let row = rows.required(tab, &other.0)?.value().to_vec();
            rows.put(tab, &id.0, &row)
        })
    }

    /// Loads the tree replica again, as an open does.
    pub fn test_load_tree(&self) -> Result<deve_crdt::tree::MoveTree> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = super::disk::ReadRows::read(&txn)?;
            self.observations
                .load(|| super::engine::load_tree(&rows, &self.versions, Target::Tree))
        })
    }

    fn test_edit_row(
        &mut self,
        edit: impl FnOnce(&mut super::disk::WriteRows<'_>) -> Result<()>,
    ) -> Result<()> {
        self.active_write()?;
        let result = (|| {
            let txn = super::immediate(&self.db)?;
            edit(&mut super::disk::WriteRows::write(&txn)?)?;
            txn.commit().map_err(StoreError::from)
        })();
        self.write_exit(result.is_err());
        result
    }

    /// Loads a document replica for differential tests of its full state.
    pub fn test_load_text(&self, doc: DocId) -> Result<deve_crdt::text::EgWalkerText> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = super::disk::ReadRows::read(&txn)?;
            self.observations
                .load(|| super::engine::load_text(&rows, &self.versions, doc))
                .map(|text| text.replica)
        })
    }

    /// The tree replica built on open and maintained by the store.
    pub fn test_tree(&self) -> &deve_crdt::tree::MoveTree {
        &self.tree
    }

    /// Replaces one derived table for a corruption and rebuild test.
    pub fn test_replace_derived(&mut self, name: &str, key: &[u8], value: &[u8]) -> Result<()> {
        use super::disk::Tab;
        self.test_edit_row(|rows| {
            let tab = Tab::DERIVED
                .iter()
                .copied()
                .find(|tab| tab.name() == name)
                .ok_or(StoreError::StoreCorrupt("unknown derived test table"))?;
            rows.clear(tab)?;
            rows.put(tab, key, value)
        })
    }

    /// Populates an alias for rebuild tests until the alias command lands.
    pub fn test_put_alias(&mut self, name: &str, branch: deve_model::BranchId) -> Result<()> {
        self.test_edit_row(|rows| {
            rows.put(
                super::disk::Tab::Aliases,
                name.as_bytes(),
                &super::bytes::value(&branch.0),
            )
        })
    }

    /// Replace or remove one test fixture's raw table row.
    pub fn test_edit_raw_row(
        &mut self,
        name: &str,
        key: &[u8],
        value: Option<&[u8]>,
    ) -> Result<()> {
        use super::disk::Tab;
        if super::folder::TABLES.contains(&name) {
            let txn = super::immediate(&self.db)?;
            super::folder::raw_change(&txn, name, key, value)?;
            return super::commit(txn);
        }
        self.test_edit_row(|rows| {
            let tab = Tab::ALL
                .iter()
                .copied()
                .find(|tab| tab.name() == name)
                .ok_or(StoreError::StoreCorrupt("unknown test table"))?;
            match value {
                Some(value) => rows.put(tab, key, value),
                None => rows.remove(tab, key),
            }
        })
    }

    /// Omit just one folder table on intact pages, retaining the store's
    /// real checksum and publication paths.
    pub fn test_drop_folder_table(&mut self, name: &str) -> Result<()> {
        assert!(super::folder::TABLES.contains(&name));
        let txn = super::immediate(&self.db)?;
        assert!(txn.delete_table(redb::TableDefinition::<&[u8], &[u8]>::new(name))?);
        super::commit(txn)
    }

    /// Replaces a table by one of other types, which redb then refuses to
    /// open as this crate's.
    pub fn test_retype_table(&mut self, name: &str) -> Result<()> {
        let txn = super::immediate(&self.db)?;
        txn.delete_table(redb::TableDefinition::<&[u8], &[u8]>::new(name))?;
        txn.open_table(redb::TableDefinition::<u64, u64>::new(name))?;
        txn.commit().map_err(StoreError::from)
    }

    /// Rewrites the state of an existing primary record for a fixture.
    pub fn test_set_op_state(&mut self, id: OpId, state: crate::State) -> Result<()> {
        self.test_edit_row(|rows| {
            let mut record = rows
                .record(&id)?
                .ok_or(StoreError::StoreCorrupt("ops record"))?;
            record.state = state;
            if state != crate::State::Admitted {
                record.seq = None;
            }
            rows.put(super::disk::Tab::Ops, &id.0, &record.encode())
        })
    }

    /// Runs the opt-in frame and primary record audit in one committed cut.
    pub fn test_audit_primary(&self) -> Result<()> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = super::disk::ReadRows::read(&txn)?;
            super::folder::View::open(&txn)?.check()?;
            super::rebuild::audit(&rows, &self.versions)
        })
    }

    /// The configured [`Options::replica_budget`](super::Options).
    pub fn test_replica_budget(&self) -> u64 {
        self.hot.budget()
    }

    /// Lists resident judging replicas in most-recent-first order.
    pub fn test_hot(&self) -> Vec<(DocId, u64)> {
        self.hot
            .entries()
            .map(|(doc, charge, _)| (*doc, *charge))
            .collect()
    }

    /// Checks each live replica, the tree, holds and delivery accounting against disk.
    pub fn test_check_hot(&self) -> Result<()> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = super::disk::ReadRows::read(&txn)?;
            assert!(self.hot.within_budget());
            for (doc, charge, text) in self.hot.entries() {
                assert_eq!(text.charge(), *charge);
                assert!(
                    text.same_state(&super::engine::load_text(&rows, &self.versions, *doc)?),
                    "hot replica disagrees for {doc:?}"
                );
            }
            assert_eq!(
                self.tree,
                super::engine::load_tree(&rows, &self.versions, Target::Tree)?
            );
            assert_eq!(self.held, super::reads::held_docs(&rows)?);
            assert_eq!(
                self.retained_delivery_bytes,
                super::commits::retained_bytes(&rows)?
            );
            Ok(())
        })
    }

    /// Enables or disables exact-walk comparison on this handle.
    pub fn set_shadow_oracle(&mut self, enabled: bool) {
        self.observations.shadow = enabled;
    }

    /// Enables or disables collecting the A3 counters on this handle.
    /// Quiesce its readers before toggling or draining. A view samples the
    /// switch at batch entry and contributes all its work at batch exit.
    pub fn set_a3_counting(&mut self, enabled: bool) {
        self.observations
            .shared
            .enabled
            .store(enabled, Ordering::Relaxed);
    }

    /// Returns and resets this handle's counters.
    pub fn take_a3_counters(&self) -> Counters {
        std::mem::take(
            &mut *self
                .observations
                .shared
                .counters
                .lock()
                .expect("A3 counters"),
        )
    }

    /// Interrupts the next rebuild just before committing.
    pub fn fail_rebuild_before_commit(&mut self) {
        self.rebuild_fault = Some(RebuildFault::BeforeCommit);
    }

    /// Ends the next rebuild there with the corruption redb would report.
    pub fn fail_rebuild_with_redb_corruption(&mut self) {
        self.rebuild_fault = Some(RebuildFault::RedbCorrupt);
    }

    /// Schedules one error the next time this handle reaches the point.
    pub fn fail_settlement_at(&mut self, point: SettlementFault) {
        self.settlement_fault.0 = Some(point);
    }

    /// Returns and resets this thread's logical request-chunk access count.
    pub fn take_chunk_accesses() -> usize {
        CHUNK_ACCESSES.with(|n| n.replace(0))
    }

    /// Cached number of retained delivery value bytes.
    pub fn test_retained_delivery_bytes(&self) -> Result<u64> {
        self.active()?;
        Ok(self.retained_delivery_bytes)
    }
}
