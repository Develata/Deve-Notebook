//! Fault injection and counters for the persistent settlement tests.

pub(super) mod profile;

use super::{Result, Store, StoreError};
use deve_crdt::testkit::ReplayCounters;
use deve_model::{DocId, OpId, Target};
use redb::ReadableDatabase;
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
};

/// Logical reads and work for one index query.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QueryWork {
    /// Target state reads from the primary table.
    pub primary_states: u64,
    /// Reachability op rows fetched.
    pub op_rows: u64,
    /// Trie nodes fetched.
    pub node_rows: u64,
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

/// A3 observations made on this handle since the last reset.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Counters {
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
}

#[derive(Default)]
struct LoadWork {
    frames: u64,
    ordinary: u64,
    predicates: u64,
    trusted: u64,
    kernel: ReplayCounters,
    index_reads: u64,
}

pub(super) struct Observations {
    pub(super) shadow: bool,
    pub(super) enabled: bool,
    counters: Mutex<Counters>,
}

impl Default for Observations {
    fn default() -> Self {
        Self {
            shadow: true,
            enabled: false,
            counters: Mutex::default(),
        }
    }
}

impl Observations {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub(super) fn update(&self, update: impl FnOnce(&mut Counters)) {
        if self.enabled && !SUSPENDED.get() {
            update(&mut self.counters.lock().expect("A3 counters"));
        }
    }

    pub(super) fn without_counts<T>(&self, f: impl FnOnce() -> T) -> T {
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
        if !self.enabled || SUSPENDED.get() {
            return None;
        }
        self.update(|c| c.stage_reruns += u64::from(admitted));
        let previous = JUDGMENT.replace(Some(JudgmentWork {
            op,
            grant,
            dependency_frames: Vec::new(),
        }));
        Some(JudgmentScope {
            observations: self,
            previous,
        })
    }

    pub(super) fn load<T>(&self, f: impl FnOnce() -> T) -> T {
        if !self.enabled || SUSPENDED.get() {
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
                c.trusted_replay += work.trusted;
                c.replay_past_questions += work.kernel.past_questions;
                c.replay_past_index_reads += work.index_reads;
            });
            result
        })
    }
}

thread_local! {
    static SUSPENDED: Cell<bool> = const { Cell::new(false) };
    static LOAD: RefCell<Option<LoadWork>> = const { RefCell::new(None) };
    static JUDGMENT: RefCell<Option<JudgmentWork>> = const { RefCell::new(None) };
}

pub(super) struct JudgmentScope<'a> {
    observations: &'a Observations,
    previous: Option<JudgmentWork>,
}

impl Drop for JudgmentScope<'_> {
    fn drop(&mut self) {
        let work = JUDGMENT
            .replace(self.previous.take())
            .expect("active judgment");
        self.observations.update(|c| c.judgments.push(work));
    }
}

pub(super) fn dependency_frame(id: OpId) {
    if SUSPENDED.get() || counting_load() {
        return;
    }
    JUDGMENT.with_borrow_mut(|active| {
        if let Some(work) = active
            && id != work.op
        {
            work.dependency_frames.push(id);
        }
    });
}

pub(super) fn load_frame() {
    load_work(|work| work.frames += 1);
}

pub(super) fn kernel_replay() {
    load_work(|work| work.ordinary += 1);
}

pub(crate) fn stored_row_predicate() {
    load_work(|work| work.predicates += 1);
}

pub(super) fn trusted_replay() {
    load_work(|work| work.trusted += 1);
}

pub(super) fn kernel_load_counters(counters: ReplayCounters) {
    load_work(|work| work.kernel = counters);
}

pub(super) fn replay_past_read(query: QueryWork) {
    load_work(|work| work.index_reads += query.op_rows + query.node_rows);
}

pub(super) fn counting_load() -> bool {
    LOAD.with_borrow(Option::is_some)
}

fn load_work(update: impl FnOnce(&mut LoadWork)) {
    LOAD.with_borrow_mut(|load| {
        if let Some(work) = load {
            update(work);
        }
    });
}

/// One-shot error injection during signed-entry settlement.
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
    /// After redb committed, before returning the answer.
    AfterCommit,
}

#[derive(Default)]
pub(super) struct Fault(Option<SettlementFault>);

impl Fault {
    pub(super) fn check(&mut self, point: SettlementFault) -> Result<()> {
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
    CHUNK_ACCESSES.with(|n| n.set(n.get() + 1));
}

impl Store {
    /// Times one cold replica load with phase and membership measurements.
    pub fn test_profile_load(&self, target: Target, trusted: bool) -> Result<profile::LoadProfile> {
        let txn = self.db.begin_read()?;
        let rows = super::disk::ReadRows::read(&txn)?;
        super::engine::profile_load(&rows, &self.versions, target, trusted)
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

    fn test_edit_row(
        &mut self,
        edit: impl FnOnce(&mut super::disk::WriteRows<'_>) -> Result<()>,
    ) -> Result<()> {
        self.active()?;
        let txn = super::immediate(&self.db)?;
        edit(&mut super::disk::WriteRows::write(&txn)?)?;
        txn.commit().map_err(StoreError::Commit)
    }

    /// Loads a document replica for differential tests of its full state.
    pub fn test_load_text(&self, doc: DocId) -> Result<deve_crdt::text::EgWalkerText> {
        let txn = self.db.begin_read()?;
        let rows = super::disk::ReadRows::read(&txn)?;
        self.observations
            .load(|| super::engine::load_text(&rows, &self.versions, doc))
            .map(|text| text.replica)
    }

    /// The tree replica built on open and maintained by the store.
    pub fn test_tree(&self) -> &deve_crdt::tree::MoveTree {
        &self.tree
    }

    /// Replaces one derived table for a corruption and rebuild test.
    pub fn test_replace_derived(&mut self, name: &str, key: &[u8], value: &[u8]) -> Result<()> {
        use super::disk::{Tab, WriteRows};
        self.active()?;
        let tab = Tab::DERIVED
            .iter()
            .copied()
            .find(|tab| tab.name() == name)
            .ok_or(StoreError::StoreCorrupt("unknown derived test table"))?;
        let txn = super::immediate(&self.db)?;
        {
            let mut rows = WriteRows::write(&txn)?;
            rows.clear(tab)?;
            rows.put(tab, key, value)?;
        }
        txn.commit().map_err(StoreError::Commit)
    }

    /// Populates an alias for rebuild tests until the alias command lands.
    pub fn test_put_alias(&mut self, name: &str, branch: deve_model::BranchId) -> Result<()> {
        self.active()?;
        let txn = super::immediate(&self.db)?;
        {
            let mut rows = super::disk::WriteRows::write(&txn)?;
            rows.put(
                super::disk::Tab::Aliases,
                name.as_bytes(),
                &super::bytes::value(&branch.0),
            )?;
        }
        txn.commit().map_err(StoreError::Commit)
    }

    /// Enables or disables exact-walk comparison on this handle.
    pub fn set_shadow_oracle(&mut self, enabled: bool) {
        self.observations.shadow = enabled;
    }

    /// Enables or disables collecting the A3 counters on this handle.
    pub fn set_a3_counting(&mut self, enabled: bool) {
        self.observations.enabled = enabled;
    }

    /// Returns and resets this handle's counters.
    pub fn take_a3_counters(&self) -> Counters {
        std::mem::take(&mut *self.observations.counters.lock().expect("A3 counters"))
    }

    /// Interrupts the next rebuild just before committing.
    pub fn fail_rebuild_before_commit(&mut self) {
        self.rebuild_fault = true;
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
