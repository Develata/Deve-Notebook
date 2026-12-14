//! Instrumented entries used by the spike 2 harness.

use super::disk::{ReadRows, Tab, heads_prefix};
use super::lifecycle::Versions;
use super::{Clock, Result, Settlement, Store, StoreError, engine, stop::Stop};
use crate::Response;
use deve_crdt::text::{EgWalkerText, TextReplica, VisibleChange, to_string};
use deve_model::{BranchId, DocId, OpId, RepoId, Target};
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Deref;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// Visible changes from one admitted event, after its transaction commits.
#[derive(Debug, PartialEq, Eq)]
pub struct AdmittedChanges {
    /// The observed document.
    pub doc: DocId,
    /// The admitted event.
    pub op: OpId,
    /// Changes in the order they apply to the viewer.
    pub changes: Vec<VisibleChange>,
}

pub(super) struct Observation {
    pub(super) docs: BTreeSet<DocId>,
    pub(super) changes: Vec<AdmittedChanges>,
    pending_scan: Option<Cell<Duration>>,
}

impl Observation {
    fn new(docs: &[DocId]) -> Self {
        Self {
            docs: docs.iter().copied().collect(),
            changes: Vec::new(),
            pending_scan: None,
        }
    }

    pub(super) fn check(&self, rows: &super::disk::WriteRows<'_>) -> Result<Option<DocId>> {
        if self.docs.is_empty() {
            return Ok(None);
        }
        for &doc in &self.docs {
            // Every admitted branch has a head. MAIN's branch ID sorts
            // first, so one range seek skips all of its heads.
            let first = super::disk::head_key(
                &heads_prefix(Target::Doc(doc), BranchId::MAIN),
                OpId([u8::MAX; 32]),
            );
            if let Some(row) = rows[Tab::Heads]
                .range((
                    std::ops::Bound::Excluded(first.as_slice()),
                    std::ops::Bound::Unbounded,
                ))?
                .next()
            {
                let (key, _) = row?;
                if key.value().starts_with(&first[..33]) {
                    return Ok(Some(doc));
                }
            }
        }
        // Each observed call scans all of pending_frames unless it refuses first.
        if let Some(elapsed) = &self.pending_scan {
            let start = Instant::now();
            let result = self.check_pending(rows);
            elapsed.set(start.elapsed());
            result
        } else {
            self.check_pending(rows)
        }
    }

    fn check_pending(&self, rows: &super::disk::WriteRows<'_>) -> Result<Option<DocId>> {
        for row in rows[Tab::Pending].iter()? {
            let (key, _) = row?;
            let id = OpId(super::bytes::fixed(key.value())?);
            let record = rows
                .record(&id)?
                .ok_or(StoreError::StoreCorrupt("pending frame has no op"))?;
            if let Target::Doc(doc) = record.header.target
                && self.docs.contains(&doc)
                && record.header.branch != BranchId::MAIN
            {
                return Ok(Some(doc));
            }
        }
        Ok(None)
    }
}

/// Soft limits for one import transaction after its first frame.
#[derive(Clone, Copy, Debug)]
pub struct Slice {
    /// Maximum total framing bytes.
    pub bytes: usize,
    /// Writer time before taking another frame.
    pub time: Duration,
}

/// Timing boundaries for a nonempty delivery slice.
#[derive(Debug)]
pub struct SliceTiming {
    /// Starts before opening the write transaction and ends after the last frame.
    pub cut: Duration,
    /// Finishing the engine and writing the delivery receipt before commit.
    pub finalize: Duration,
    /// The Immediate commit itself, if the slice changed the store.
    pub commit: Option<(Duration, Instant)>,
}

#[derive(Default)]
pub(super) struct DeliveryTiming {
    pub(super) cut_end: Option<Instant>,
    pub(super) commit_start: Option<Instant>,
    pub(super) commit_end: Option<Instant>,
}

/// A detached judging replica for single-threaded allocation measurements.
pub struct JudgingReplica(engine::Text);

impl JudgingReplica {
    /// Coefficients used for events, inserted scalars, links, and fixed bytes.
    pub const COEFFICIENTS: [u64; 4] = engine::REPLICA_CHARGE;

    /// Events, inserted scalars and own-DAG parent links, in charge order.
    pub fn totals(&self) -> [u64; 3] {
        self.0.metrics_totals().fields()
    }

    /// The same estimated charge used by the judging LRU.
    pub fn charge(&self) -> Option<u64> {
        self.0.charge()
    }
}

impl Store {
    /// Profiles replica work during one measured append using the A3 testkit.
    #[cfg(feature = "testkit")]
    pub fn metrics_profile_append(
        &mut self,
        frame: &[u8],
        clock: super::Clock<'_>,
    ) -> Result<(crate::Response, super::LoadProfile)> {
        let mut answer = None;
        let profile = super::testkit::profile::run(|| {
            answer = Some(self.deliver(frame, clock)?);
            Ok(())
        })?;
        Ok((answer.unwrap(), profile))
    }

    /// Profiles the actual tree load of a fresh Store::open.
    #[cfg(feature = "testkit")]
    pub fn metrics_profile_tree_open(
        path: &std::path::Path,
        pin: deve_model::RepoId,
        options: super::Options<'_>,
        clock: super::Clock<'_>,
    ) -> Result<(Self, super::LoadProfile)> {
        let mut store = None;
        let profile = super::testkit::profile::run(|| {
            store = Some(Self::open(path, pin, options, clock)?);
            Ok(())
        })?;
        Ok((store.unwrap(), profile))
    }

    /// redb cache budget applied when the store is created or opened.
    pub const METRICS_REDB_CACHE_BYTES: usize = super::lifecycle::CACHE_BYTES;

    /// Detaches a cached judging replica. Dropping the result frees its own heap.
    pub fn metrics_take_replica(&mut self, doc: DocId) -> Result<Option<JudgingReplica>> {
        self.active_write()?;
        Ok(self.hot.take(doc).map(JudgingReplica))
    }

    /// Number of pending frames on the current committed cut.
    pub fn metrics_pending(&self) -> Result<u64> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            Ok(Tab::Pending.open(&txn)?.len()?)
        })
    }

    /// Delivers one frame and returns its committed observations, including wake-ups.
    pub fn deliver_observed(
        &mut self,
        frame: &[u8],
        docs: &[DocId],
        clock: Clock<'_>,
    ) -> Result<(Response, Vec<AdmittedChanges>)> {
        let mut observation = Observation::new(docs);
        let answer = self.run_delivery_with(
            clock,
            #[cfg(feature = "testkit")]
            |_| super::CrashContent::Frames { start: 0, end: 1 },
            Some(&mut observation),
            None,
            |engine| engine.deliver(frame, clock),
        )?;
        Ok((answer, observation.changes))
    }

    /// Settles a signed entry and returns observations only for committed admissions.
    pub fn settle_signed_entry_observed(
        &mut self,
        key: super::codec::RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        docs: &[DocId],
        clock: Clock<'_>,
    ) -> Result<(Settlement, Vec<AdmittedChanges>)> {
        let mut observation = Observation::new(docs);
        let answer = self.settle_with(key, repo, digest, frames, clock, Some(&mut observation))?;
        Ok((answer, observation.changes))
    }

    /// Settles an observed entry and measures the pending-frame pre-check.
    pub fn settle_signed_entry_profiled(
        &mut self,
        key: super::codec::RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        docs: &[DocId],
        clock: Clock<'_>,
    ) -> Result<(Settlement, Vec<AdmittedChanges>, Duration)> {
        let mut observation = Observation::new(docs);
        observation.pending_scan = Some(Cell::new(Duration::ZERO));
        let answer = self.settle_with(key, repo, digest, frames, clock, Some(&mut observation))?;
        Ok((
            answer,
            observation.changes,
            observation.pending_scan.expect("profiled").get(),
        ))
    }

    /// Delivers one byte- and time-bounded prefix in one Immediate transaction.
    pub fn deliver_slice(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
    ) -> Result<(Vec<Response>, usize)> {
        self.deliver_slice_with(frames, slice, clock, None, || {
            let start = Instant::now();
            move || start.elapsed()
        })
    }

    /// Delivers the same slice and separates the cut, finalization and commit.
    pub fn deliver_slice_profiled(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
    ) -> Result<(Vec<Response>, Option<SliceTiming>)> {
        let mut start = None;
        let mut timing = DeliveryTiming::default();
        let (responses, _) =
            self.deliver_slice_with(frames, slice, clock, Some(&mut timing), || {
                let now = Instant::now();
                start = Some(now);
                move || now.elapsed()
            })?;
        let timing = start
            .zip(timing.cut_end)
            .map(|(start, cut_end)| SliceTiming {
                cut: cut_end - start,
                finalize: timing.commit_start.map_or(Duration::ZERO, |t| t - cut_end),
                commit: timing
                    .commit_end
                    .zip(timing.commit_start)
                    .map(|(end, begin)| (end - begin, end)),
            });
        Ok((responses, timing))
    }

    #[cfg(feature = "testkit")]
    /// Delivers one slice with a clock started by the same path as the real timer.
    pub fn test_deliver_slice<F: FnMut() -> Duration>(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
        start_clock: impl FnOnce() -> F,
    ) -> Result<(Vec<Response>, usize)> {
        self.deliver_slice_with(frames, slice, clock, None, start_clock)
    }

    fn deliver_slice_with<F: FnMut() -> Duration>(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
        timing: Option<&mut DeliveryTiming>,
        elapsed: impl FnOnce() -> F,
    ) -> Result<(Vec<Response>, usize)> {
        self.active_write()?;
        if frames.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let mut elapsed = elapsed();
        let responses = self.run_delivery_with(
            clock,
            #[cfg(feature = "testkit")]
            |responses| super::CrashContent::Frames {
                start: 0,
                end: Vec::len(responses),
            },
            None,
            timing,
            |engine| engine.deliver_prefix(frames, clock, slice.bytes, || elapsed() >= slice.time),
        )?;
        let consumed = responses.len();
        Ok((responses, consumed))
    }

    /// Returns a reader that shares committed read cuts and the handle's stop.
    pub fn metrics_reader(&self) -> MetricsReader {
        MetricsReader {
            db: Arc::downgrade(self.db.db.as_ref().expect("open database")),
            gate: self.db.gate.clone(),
            stopped: self.stopped.clone(),
            versions: self.versions.clone(),
        }
    }
}

#[derive(Default)]
struct Gate {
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

    pub(super) fn close(mut self) -> Result<()> {
        self.close_inner()
    }

    fn close_inner(&mut self) -> Result<()> {
        if let Some(db) = self.db.take() {
            let mut state = self.gate.state.lock().expect("reader admission");
            state.closed = true;
            #[cfg(feature = "testkit")]
            super::crash::barrier("metrics_close", "closed");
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

/// A concurrent cold reader for the measurement harness.
pub struct MetricsReader {
    db: Weak<Database>,
    gate: Arc<Gate>,
    stopped: Arc<Stop>,
    versions: Versions,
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

impl MetricsReader {
    fn admit(&self) -> Result<InFlight<'_>> {
        let mut state = self.gate.state.lock().expect("reader admission");
        if state.closed {
            return Err(StoreError::StoreStopped);
        }
        self.stopped.active()?;
        #[cfg(feature = "testkit")]
        super::crash::barrier("metrics_read", "admission");
        let db = self.db.upgrade().ok_or(StoreError::StoreStopped)?;
        state.in_flight += 1;
        Ok(InFlight {
            db: Some(db),
            gate: &self.gate,
        })
    }

    /// Loads the document from one committed snapshot without touching the judging cache.
    pub fn text(&self, doc: DocId) -> Result<Option<String>> {
        self.read_text(doc, |text, _| to_string(&text.replica.visible()))
    }

    /// Loads a replica and its event count for a harness-owned read cache.
    pub fn load(&self, doc: DocId) -> Result<Option<(EgWalkerText, u64)>> {
        self.read_text(doc, |text, ops| (text.replica, ops))
    }

    /// Loads a complete cold judging replica, timed from opening its read
    /// transaction through trusted replay and the sequence check.
    pub fn load_judging(&self, doc: DocId) -> Result<Option<(JudgingReplica, Duration, Duration)>> {
        self.read_judging(doc, |text, _, start| {
            let loaded = start.elapsed();
            let visible = text.replica.visible();
            let materialized = start.elapsed();
            std::hint::black_box(&visible);
            (JudgingReplica(text), loaded, materialized)
        })
    }

    fn read_text<T>(
        &self,
        doc: DocId,
        read: impl FnOnce(engine::Text, u64) -> T,
    ) -> Result<Option<T>> {
        self.read_judging(doc, |text, ops, _| read(text, ops))
    }

    fn read_judging<T>(
        &self,
        doc: DocId,
        read: impl FnOnce(engine::Text, u64, Instant) -> T,
    ) -> Result<Option<T>> {
        let flight = self.admit()?;
        self.stopped.read_result((|| {
            let start = Instant::now();
            let txn = flight.db.as_ref().expect("admitted read").begin_read()?;
            let rows = ReadRows::read(&txn)?;
            #[cfg(feature = "testkit")]
            super::crash::barrier("metrics_read", "snapshot");
            let ops = rows.docs(doc)?.next_seq;
            if ops == 0 {
                return Ok(None);
            }
            let text = engine::load_text(&rows, &self.versions, doc)?;
            Ok(Some(read(text, ops, start)))
        })())
    }
}

/// Committed cut for the out-of-process Spike 2 report.
pub struct MetricsSnapshot {
    rows: ReadRows,
    repo: RepoId,
    next: [u64; 2],
}

impl Store {
    /// Opens one read cut for admissions, receipts and reach costs.
    pub fn metrics_snapshot(&self) -> Result<MetricsSnapshot> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            Ok(MetricsSnapshot {
                rows: ReadRows::read(&txn)?,
                repo: self.repo,
                next: [0; 2],
            })
        })
    }

    /// redb cache hits and misses, counted independently of backend bytes.
    pub fn metrics_cache_reads(&self) -> [u64; 2] {
        let stats = self.db.cache_stats();
        [stats.read_hits(), stats.read_misses()]
    }
}

impl MetricsSnapshot {
    /// Exact signed frame retained by this committed read cut.
    pub fn kept_frame(&self, id: OpId) -> Result<Vec<u8>> {
        let record = self
            .rows
            .record(&id)?
            .ok_or(StoreError::StoreCorrupt("measurement frame missing"))?;
        let frame = self.rows.frame(&id, &record)?;
        Ok(super::bytes::payload(frame.value())?.to_vec())
    }

    /// Whether this admitted tree move created a document.
    pub fn is_created_doc(&self, id: OpId) -> Result<bool> {
        Ok(self.rows.record(&id)?.is_some_and(|r| {
            r.state == crate::State::Admitted && r.header.creates == Some(deve_model::NodeKind::Doc)
        }))
    }

    /// State counts, in admitted, parked, rejected, held order.
    pub fn states(&self) -> Result<[u64; 4]> {
        let mut counts = [0; 4];
        for row in self.rows[Tab::Ops].iter()? {
            let (_, value) = row?;
            let record = super::disk::OpRecord::decode(value.value())?;
            counts[match record.state {
                crate::State::Admitted => 0,
                crate::State::Parked => 1,
                crate::State::Rejected(_) => 2,
                crate::State::Held(_) => 3,
            }] += 1;
        }
        Ok(counts)
    }

    /// Total recorded request keys, including waiting or rejected requests.
    pub fn request_count(&self) -> Result<u64> {
        Ok(self.rows[Tab::Requests].len()?)
    }

    /// Reads a terminal receipt and checks the digest against its retained
    /// frames in receipt order. The workload's entries fit inline.
    pub fn signed_receipt(&self, key: super::codec::RequestKey) -> Result<Option<super::Receipt>> {
        use super::codec::{Form, HeaderOutcome};
        let Some(h) = super::requests::lookup(&self.rows[Tab::Requests], key)? else {
            return Ok(None);
        };
        let HeaderOutcome::Terminal(term) = h.outcome else {
            return Ok(None);
        };
        if h.form != Form::SignedEntry {
            return Ok(None);
        }
        let receipt =
            super::requests::receipt(self.repo, key, h.digest, term, &self.rows[Tab::Chunks])?;
        if receipt.state == super::ReceiptState::Committed {
            let frames = receipt
                .inline_ops
                .iter()
                .map(|op| {
                    let row = self
                        .rows
                        .record(&op.id)?
                        .ok_or(StoreError::StoreCorrupt("measurement receipt op"))?;
                    if row.state != crate::State::Admitted {
                        return Err(StoreError::StoreCorrupt("measurement receipt state"));
                    }
                    self.rows.frame(&op.id, &row)
                })
                .collect::<Result<Vec<_>>>()?;
            let refs = frames
                .iter()
                .map(|frame| super::bytes::payload(frame.value()))
                .collect::<Result<Vec<_>>>()?;
            let digest = deve_model::request::RequestV1::signed_entry(self.repo, &refs)
                .map_err(|_| StoreError::StoreCorrupt("measurement request frames"))?
                .digest();
            if refs.len() as u64 != receipt.op_count || digest != receipt.digest {
                return Err(StoreError::StoreCorrupt("measurement receipt digest"));
            }
        }
        Ok(Some(receipt))
    }

    /// The admitted target and L+R costs for the next op in admission order.
    /// Fields per index are new leaves, new branches and full logical bytes.
    pub fn index_op(&mut self, id: OpId) -> Result<(Target, [[u64; 3]; 2])> {
        use super::reach::{Index, measure_index_op};
        let record = self
            .rows
            .record(&id)?
            .ok_or(StoreError::StoreCorrupt("measurement op missing"))?;
        if record.state != crate::State::Admitted {
            return Err(StoreError::StoreCorrupt("measurement op not admitted"));
        }
        Ok((
            record.header.target,
            [
                measure_index_op(&self.rows, Index::L, id, &mut self.next[0])?,
                measure_index_op(&self.rows, Index::R, id, &mut self.next[1])?,
            ],
        ))
    }

    /// For each reach table, row count, logical key/value bytes, and redb's
    /// stored, metadata and fragmented bytes. All nodes must be accounted for.
    pub fn index_tables(&self) -> Result<Vec<(&'static str, [u64; 5])>> {
        if [
            self.rows[Tab::ReachLNode].len()?,
            self.rows[Tab::ReachRNode].len()?,
        ] != self.next
        {
            return Err(StoreError::StoreCorrupt("measurement reach node count"));
        }
        Tab::ALL
            .iter()
            .filter(|t| t.name().starts_with("reach_"))
            .map(|&tab| {
                let table = &self.rows[tab];
                let stats = table.stats()?;
                let logical = table.iter()?.try_fold(0, |sum, row| {
                    let (key, value) = row?;
                    Ok::<_, StoreError>(sum + (key.value().len() + value.value().len()) as u64)
                })?;
                Ok((
                    tab.name(),
                    [
                        table.len()?,
                        logical,
                        stats.stored_bytes(),
                        stats.metadata_bytes(),
                        stats.fragmented_bytes(),
                    ],
                ))
            })
            .collect()
    }
}

impl Store {
    /// Runs one of P2b's anchor checks on an independent read cut.
    /// Modes 0–3 are past, literal antichain, scan and production choice.
    pub fn metrics_anchor(
        &self,
        op: &deve_model::Op,
        frontier: &deve_model::Frontier,
        mode: u8,
    ) -> Result<(bool, super::QueryWork)> {
        use super::reach::{Check, Index, Query};
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            let query = Query::new(&rows, Index::L).measured();
            let answer = match mode {
                0 => {
                    for &id in frontier.iter() {
                        if !query.member(op, id)? {
                            return Ok((false, query.work()));
                        }
                    }
                    true
                }
                1 => query.antichain(frontier, Some(Check::Literal))?,
                2 => query.antichain(frontier, Some(Check::Scan))?,
                3 => query.antichain(frontier, None)?,
                _ => return Err(StoreError::StoreCorrupt("metrics anchor mode")),
            };
            Ok((answer, query.work()))
        })
    }

    /// All reach table statistics from one committed read transaction.
    pub fn metrics_reach_stats(&self) -> Result<Vec<(&'static str, [u64; 7])>> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            Tab::ALL
                .iter()
                .filter(|t| t.name().starts_with("reach_"))
                .map(|&tab| {
                    let table = tab.open(&txn)?;
                    let stats = table.stats()?;
                    Ok((
                        tab.name(),
                        [
                            table.len()?,
                            stats.tree_height().into(),
                            stats.leaf_pages(),
                            stats.branch_pages(),
                            stats.stored_bytes(),
                            stats.metadata_bytes(),
                            stats.fragmented_bytes(),
                        ],
                    ))
                })
                .collect()
        })
    }
}
