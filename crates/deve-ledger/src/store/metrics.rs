//! Instrumented entries used by the spike 2 harness.

use super::disk::{ReadRows, Tab, heads_prefix};
use super::lifecycle::Versions;
use super::{Clock, Result, Settlement, Store, StoreError, engine, stop::Stop};
use crate::Response;
use deve_crdt::text::{TextReplica, VisibleChange, to_string};
use deve_model::{BranchId, DocId, OpId, RepoId, Target};
use redb::{Database, ReadableDatabase, ReadableTable};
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
}

impl Observation {
    fn new(docs: &[DocId]) -> Self {
        Self {
            docs: docs.iter().copied().collect(),
            changes: Vec::new(),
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

impl Store {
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

    /// Delivers one byte- and time-bounded prefix in one Immediate transaction.
    pub fn deliver_slice(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
    ) -> Result<(Vec<Response>, usize)> {
        self.deliver_slice_with(frames, slice, clock, || {
            let start = Instant::now();
            move || start.elapsed()
        })
    }

    #[cfg(feature = "testkit")]
    /// Delivers one slice with a deterministic elapsed-time source.
    pub fn test_deliver_slice(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
        elapsed: impl FnMut() -> Duration,
    ) -> Result<(Vec<Response>, usize)> {
        self.deliver_slice_with(frames, slice, clock, || elapsed)
    }

    fn deliver_slice_with<F: FnMut() -> Duration>(
        &mut self,
        frames: &[&[u8]],
        slice: Slice,
        clock: Clock<'_>,
        elapsed: impl FnOnce() -> F,
    ) -> Result<(Vec<Response>, usize)> {
        self.active_write()?;
        if frames.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let responses = self.run_delivery(
            clock,
            #[cfg(feature = "testkit")]
            |responses| super::CrashContent::Frames {
                start: 0,
                end: Vec::len(responses),
            },
            |engine| {
                let mut elapsed = elapsed();
                engine.deliver_prefix(frames, clock, slice.bytes, || elapsed() >= slice.time)
            },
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
        let flight = self.admit()?;
        self.stopped.read_result((|| {
            let txn = flight.db.as_ref().expect("admitted read").begin_read()?;
            let rows = ReadRows::read(&txn)?;
            #[cfg(feature = "testkit")]
            super::crash::barrier("metrics_read", "snapshot");
            if rows.docs(doc)?.next_seq == 0 {
                return Ok(None);
            }
            let text = engine::load_text(&rows, &self.versions, doc)?;
            Ok(Some(to_string(&text.replica.visible())))
        })())
    }
}
