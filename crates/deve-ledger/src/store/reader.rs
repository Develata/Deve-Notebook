//! Committed read snapshots, with a close barrier and the shared stop.

#[cfg(feature = "testkit")]
use super::Point;
use super::disk::{ReadRows, Tab};
mod sync;
use super::lifecycle::Versions;
use super::reach::{FrontierQuery, Index, Query};
use super::stop::Stop;
use super::{AdmittedHeader, Result, Store, StoreError, TextView, TreeView, ViewReplayWork};
use deve_model::{BranchId, DocId, Frontier, Op, OpId, RepoId, Target};
use redb::{Database, ReadableDatabase, ReadableTable};
use std::ops::Deref;
use std::sync::{Arc, Condvar, Mutex, Weak};

#[derive(Default)]
struct Gate {
    #[cfg(feature = "testkit")]
    frontier: Mutex<Option<usize>>,
    #[cfg(feature = "testkit")]
    pre_d78: std::sync::atomic::AtomicBool,
    state: Mutex<Admission>,
    drained: Condvar,
}

#[derive(Default)]
struct Admission {
    closed: bool,
    in_flight: usize,
}

pub(super) struct DatabaseOwner {
    db: Option<Arc<Database>>,
    gate: Arc<Gate>,
}

impl DatabaseOwner {
    pub(super) fn new(db: Database) -> Self {
        Self {
            db: Some(Arc::new(db)),
            gate: Arc::default(),
        }
    }

    pub(super) fn reader(
        &self,
        repo: RepoId,
        stopped: &Arc<Stop>,
        versions: &Versions,
        #[cfg(feature = "testkit")] observer: super::testkit::view::Observer,
        #[cfg(feature = "testkit")] sites: (Point, Point),
    ) -> Reader {
        Reader {
            db: Arc::downgrade(self.db.as_ref().expect("open database")),
            gate: self.gate.clone(),
            stopped: stopped.clone(),
            versions: versions.clone(),
            repo,
            #[cfg(feature = "testkit")]
            sites,
            #[cfg(feature = "testkit")]
            observer,
        }
    }

    pub(super) fn close(mut self) -> Result<()> {
        self.close_inner()
    }

    fn close_inner(&mut self) -> Result<()> {
        if let Some(db) = self.db.take() {
            let mut state = self.gate.state.lock().expect("reader admission");
            state.closed = true;
            #[cfg(feature = "testkit")]
            {
                super::crash::barrier(Point::ReaderCloseClosed);
                #[cfg(feature = "store-metrics")]
                super::crash::barrier(Point::MetricsCloseClosed);
            }
            drop(
                self.gate
                    .drained
                    .wait_while(state, |state| state.in_flight != 0)
                    .expect("readers draining"),
            );
            Arc::into_inner(db).expect("readers drained").close()?;
        }
        Ok(())
    }
}

impl Deref for DatabaseOwner {
    type Target = Database;

    fn deref(&self) -> &Database {
        self.db.as_deref().expect("open database")
    }
}

impl Drop for DatabaseOwner {
    fn drop(&mut self) {
        let _ = self.close_inner();
    }
}

/// Concurrent handle for committed snapshots, sharing the writer's stop.
///
/// Closing or dropping the [`Store`] on the same thread inside a reader
/// callback (including a text update's change sink) deadlocks. Close waits
/// for the callback's read to finish.
#[derive(Clone)]
pub struct Reader {
    db: Weak<Database>,
    gate: Arc<Gate>,
    pub(super) stopped: Arc<Stop>,
    pub(super) versions: Versions,
    pub(super) repo: RepoId,
    #[cfg(feature = "testkit")]
    sites: (Point, Point),
    #[cfg(feature = "testkit")]
    pub(super) observer: super::testkit::view::Observer,
}

struct InFlight<'a> {
    db: Option<Arc<Database>>,
    gate: &'a Gate,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        drop(self.db.take());
        let mut state = self.gate.state.lock().expect("reader admission");
        state.in_flight -= 1;
        if state.in_flight == 0 {
            self.gate.drained.notify_all();
        }
    }
}

#[cfg(feature = "testkit")]
impl Store {
    /// Select the 7a45b8a46 deletion oracle for subsequent fixture transactions.
    pub fn test_pre_d78(&self, enabled: bool) {
        self.db
            .gate
            .pre_d78
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    /// Seed subsequent reads and commands on this store with a test limit.
    pub fn test_set_frontier_budget(&self, bytes: usize) -> usize {
        self.db
            .gate
            .frontier
            .lock()
            .unwrap()
            .replace(bytes)
            .unwrap_or(super::reach::BUDGET)
    }
}

#[cfg(feature = "testkit")]
impl DatabaseOwner {
    pub(super) fn configure(&self, rows: &mut super::disk::WriteRows<'_>) {
        self.gate.configure(rows);
    }
}

#[cfg(feature = "testkit")]
impl Gate {
    fn configure<T>(&self, rows: &mut super::disk::Rows<T>) {
        rows.pre_d78 = self.pre_d78.load(std::sync::atomic::Ordering::Relaxed);
        let pool = &rows.pool;
        if let Some(limit) = *self.frontier.lock().unwrap() {
            pool.set(limit);
        }
    }
}

impl Reader {
    fn admit(&self) -> Result<InFlight<'_>> {
        let mut state = self.gate.state.lock().expect("reader admission");
        if state.closed {
            return Err(StoreError::StoreStopped);
        }
        self.stopped.active()?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(self.sites.0);
        let db = self.db.upgrade().ok_or(StoreError::StoreStopped)?;
        state.in_flight += 1;
        Ok(InFlight {
            db: Some(db),
            gate: &self.gate,
        })
    }

    pub(super) fn read_txn<T>(
        &self,
        read: impl FnOnce(&redb::ReadTransaction) -> Result<T>,
    ) -> Result<T> {
        self.read_txn_with(|| (), |txn, ()| read(txn))
    }

    pub(super) fn read_txn_with<T, M>(
        &self,
        begin: impl FnOnce() -> M,
        read: impl FnOnce(&redb::ReadTransaction, M) -> Result<T>,
    ) -> Result<T> {
        let flight = self.admit()?;
        self.stopped.read_result((|| {
            let marker = begin();
            let txn = flight.db.as_ref().expect("admitted read").begin_read()?;
            #[cfg(feature = "testkit")]
            super::crash::barrier(self.sites.1);
            read(&txn, marker)
        })())
    }

    pub(super) fn read<T>(&self, read: impl FnOnce(&ReadRows) -> Result<T>) -> Result<T> {
        self.read_txn(|txn| {
            let rows = ReadRows::read(txn)?;
            #[cfg(feature = "testkit")]
            let rows = {
                let mut rows = rows;
                self.gate.configure(&mut rows);
                rows
            };
            read(&rows)
        })
    }

    /// Whether any operation has been admitted.
    pub fn initialized(&self) -> Result<bool> {
        self.read_txn(|txn| super::identity::initialized(&Tab::DagLog.open(txn)?))
    }

    /// Stop the writer and all its readers after a committed change could
    /// not be applied. Every error class stops the store here. The caller
    /// retains the original error to return to the failed call.
    pub fn stop_after_commit_error(&self, _error: &StoreError) {
        self.stopped.set_if(true);
    }

    /// The repository pin shared with the writer.
    pub fn repo(&self) -> RepoId {
        self.repo
    }

    /// Compose a page from one committed snapshot. The snapshot cannot
    /// escape the closure, so a caller releases it before sending a page.
    /// Closing or dropping the store inside this closure on the same thread
    /// deadlocks.
    ///
    /// A store error must come back as the closure's error. Whether the store
    /// stops is judged from what the closure returns, so an error that is kept
    /// inside its value stops nothing.
    pub fn at_cut<T>(&self, read: impl for<'cut> FnOnce(ReadCut<'cut>) -> Result<T>) -> Result<T> {
        self.read(|rows| {
            read(ReadCut {
                rows,
                selection: None,
                #[cfg(feature = "testkit")]
                observer: &self.observer,
                versions: &self.versions,
            })
        })
    }
}

/// Queryable facts from a single committed read transaction.
///
/// Closing or dropping the [`Store`] inside this cut's reader closure on the
/// same thread deadlocks because close waits for the closure to return.
pub struct ReadCut<'a> {
    // Only a scoped view selection binds a frontier. Keep ReadCut Sync.
    selection: Option<Mutex<super::ReadFrontier<'a>>>,
    #[cfg(feature = "testkit")]
    observer: &'a super::testkit::view::Observer,
    rows: &'a ReadRows,
    versions: &'a Versions,
}

/// Reusable L membership on a committed snapshot.
pub struct ReadFrontier<'a>(FrontierQuery<'a, super::disk::ReadTable>);

impl ReadFrontier<'_> {
    /// Inclusive membership. An unknown non-member has no admitted state.
    pub fn contains(&mut self, id: OpId) -> Result<Option<bool>> {
        self.0.contains(id)
    }

    /// Fetch counts for this query.
    #[cfg(feature = "testkit")]
    pub fn work(&self) -> super::QueryWork {
        self.0.work()
    }
}

impl ReadCut<'_> {
    /// Whether this snapshot uses the 7a45b8a46 replay oracle.
    #[cfg(feature = "testkit")]
    pub fn test_pre_d78(&self) -> bool {
        self.rows.pre_d78
    }

    /// Change the fixture limit between queries.
    #[cfg(feature = "testkit")]
    pub fn test_set_frontier_budget(&self, bytes: usize) {
        self.rows.pool.set(bytes);
    }

    /// An admitted op's header, if present.
    pub fn header(&self, id: OpId) -> Result<Option<AdmittedHeader>> {
        super::command_cut::admitted_header(self.rows, id)
    }

    /// Local receive time in milliseconds, absent without a usable clock.
    /// Unknown and non-admitted IDs also return `None`, as for [`Self::header`].
    /// Use the header at this cut to distinguish those from a clockless admission.
    pub fn received(&self, id: OpId) -> Result<Option<u64>> {
        Ok(self
            .rows
            .record(&id)?
            .filter(|row| row.state == crate::State::Admitted)
            .and_then(|row| row.received))
    }

    /// An admitted op's body, if present.
    pub fn op(&self, id: OpId) -> Result<Option<Op>> {
        #[cfg(feature = "testkit")]
        super::crash::count_hook(|c| c.read_bodies += 1);
        super::command_cut::admitted_op(self.rows, self.versions, id)
    }

    /// Inclusive L membership, or `None` if either ID is not admitted.
    pub fn covers_l(&self, head: OpId, id: OpId) -> Result<Option<bool>> {
        super::command_cut::checked_covers(self.rows, Index::L, head, id)
    }

    /// Inclusive R membership, or `None` if either ID is not admitted.
    pub fn covers_r(&self, head: OpId, id: OpId) -> Result<Option<bool>> {
        super::command_cut::checked_covers(self.rows, Index::R, head, id)
    }

    /// Reuse one admitted frontier on this snapshot.
    pub fn frontier_l<'a>(&'a self, members: &'a Frontier) -> super::ReadFrontier<'a> {
        ReadFrontier(FrontierQuery::new(self.rows, Index::L, members))
    }

    /// Borrow this snapshot for a view selection whose callback takes
    /// only a shared cut. The selection ends when the returned cut drops.
    pub fn for_frontier_l<'a>(&'a self, members: &'a Frontier) -> ReadCut<'a> {
        ReadCut {
            rows: self.rows,
            versions: self.versions,
            selection: Some(Mutex::new(self.frontier_l(members))),
            #[cfg(feature = "testkit")]
            observer: self.observer,
        }
    }

    /// Probe a view's frontier, sharing work only for the bound input.
    pub fn contains_l(&self, members: &Frontier, id: OpId) -> Result<Option<bool>> {
        self.with_query(members, |q| q.contains(id))
    }

    fn with_query<R>(
        &self,
        members: &Frontier,
        use_query: impl FnOnce(&mut FrontierQuery<'_, super::disk::ReadTable>) -> R,
    ) -> R {
        if let Some(selection) = &self.selection {
            let mut query = selection.lock().expect("frontier selection poisoned");
            if query.0.bound_to(members) {
                return use_query(&mut query.0);
            }
        }
        use_query(&mut self.frontier_l(members).0)
    }

    /// Force the eager path on a fixture for either index.
    #[cfg(feature = "testkit")]
    pub fn test_frontier<'a>(
        &'a self,
        members: &'a Frontier,
        replay: bool,
    ) -> Result<super::ReadFrontier<'a>> {
        let index = if replay { Index::R } else { Index::L };
        let mut q = FrontierQuery::new(self.rows, index, members);
        q.eager()?;
        Ok(ReadFrontier(q))
    }

    /// Exercise the actual strict replay adapter, including its error settlement.
    #[cfg(feature = "testkit")]
    pub fn test_replay(&self, id: OpId, op: &Op, ids: &[OpId]) -> Result<Vec<bool>> {
        use deve_crdt::ReplayPast;
        let mut past = super::replay::IndexedReplayPast::new(self.rows, op);
        let result = ids
            .iter()
            .map(|&candidate| past.contains(id, candidate))
            .collect();
        past.judgment(result, "test replay")
    }

    /// Check the history key of an expected replay parent.
    pub fn require_history(&self, target: Target, id: OpId) -> Result<()> {
        #[cfg(feature = "testkit")]
        super::crash::count_hook(|c| c.parent_heights += 1);
        let height = super::command_cut::height(self.rows, id)?;
        #[cfg(feature = "testkit")]
        super::crash::count_hook(|c| c.parent_keys += 1);
        self.rows.required(
            Tab::HistoryOrder,
            &super::disk::history_key(target, height, id),
        )?;
        Ok(())
    }

    /// L-maximal elements, or `None` if any member is not admitted.
    pub fn maximal_l(&self, set: &Frontier) -> Result<Option<Frontier>> {
        let query = Query::new(self.rows, Index::L);
        super::command_cut::maximal(
            self.rows,
            set,
            Index::L,
            |head, id| query.head_covers(head, id),
            None,
        )
    }

    /// Visible R heads of a text or tree target at this snapshot's tip.
    pub fn heads(&self, target: Target, branch: BranchId) -> Result<Frontier> {
        let query = Query::new(self.rows, Index::R);
        super::command_cut::branch_heads(self.rows, target, branch, |head, id| {
            query.head_covers(head, id)
        })
    }

    /// A text view and replay counts at an explicit Frontier.
    pub fn text_view(
        &self,
        doc: DocId,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<Option<(TextView, ViewReplayWork)>> {
        self.with_query(frontier, |query| {
            super::view_replica::load_text(
                #[cfg(feature = "testkit")]
                self.observer.read_load(),
                self.rows,
                self.versions,
                doc,
                query,
                branch,
            )
        })
    }

    /// A tree view and replay counts at an explicit Frontier.
    pub fn tree_view(
        &self,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<Option<(TreeView, ViewReplayWork)>> {
        self.with_query(frontier, |query| {
            super::view_replica::load_tree(
                #[cfg(feature = "testkit")]
                self.observer.read_load(),
                self.rows,
                self.versions,
                query,
                branch,
            )
        })
    }

    /// Iterate a target's admitted history keys after the supplied exclusive
    /// position, in stable (height, OpId) order. The callback returns false
    /// to end this page. Membership and payload filters can use this same cut.
    pub fn visit_history(
        &self,
        target: Target,
        after: Option<(u64, OpId)>,
        mut visit: impl FnMut(u64, OpId) -> Result<bool>,
    ) -> Result<()> {
        use super::disk::history_key;
        use std::ops::Bound::{Excluded, Included};
        let start = history_key(target, 0, OpId([0; 32]));
        let after = after.map(|(h, id)| history_key(target, h, id));
        let low = after
            .as_ref()
            .map_or(Included(start.as_slice()), |key| Excluded(key.as_slice()));
        let high = history_key(target, u64::MAX, OpId([255; 32]));
        if matches!(low, Excluded(key) if key == high.as_slice()) {
            return Ok(());
        }
        for row in self.rows[Tab::HistoryOrder].range((low, Included(high.as_slice())))? {
            let (key, value) = row?;
            let raw = super::bytes::fixed::<73>(key.value())?;
            if !value.value().is_empty() {
                return Err(StoreError::StoreCorrupt("history index value"));
            }
            let height = u64::from_be_bytes(super::bytes::fixed(&raw[33..41])?);
            let id = OpId(super::bytes::fixed(&raw[41..])?);
            if !visit(height, id)? {
                break;
            }
        }
        Ok(())
    }

    /// Read the alias bindings from this cut in bare UTF-8 key order.
    pub fn visit_aliases(
        &self,
        mut visit: impl FnMut(&str, BranchId) -> Result<bool>,
    ) -> Result<()> {
        for row in self.rows[Tab::Aliases].iter()? {
            let (key, value) = row?;
            let name = std::str::from_utf8(key.value())
                .map_err(|_| StoreError::StoreCorrupt("alias key"))?;
            let branch = BranchId(super::bytes::fixed(super::bytes::payload(value.value())?)?);
            if !visit(name, branch)? {
                break;
            }
        }
        Ok(())
    }
}

impl Store {
    /// Makes a read handle without keeping the database open after close.
    pub fn reader(&self) -> Reader {
        self.db.reader(
            self.repo,
            &self.stopped,
            &self.versions,
            #[cfg(feature = "testkit")]
            self.observations.view_observer(),
            #[cfg(feature = "testkit")]
            (Point::ReaderAdmission, Point::ReaderSnapshot),
        )
    }
}
