//! One signed entry, its delivery trial, and its durable judgment.

#[cfg(feature = "testkit")]
use super::Point;
use super::codec::{
    self, Detail, Failing, Form, HeaderOutcome, Outcome, ReceiptOp, RequestKey, RequestRecord,
};
use super::disk::{Tab, WriteRows};
use super::engine::{self, Engine, Settings, TrialEffects};
use super::lifecycle::Versions;
use super::probes::{decode_kept, dependencies};
use super::requests;
use super::{Clock, CommitInfo, Receipt, Result, Store, StoreError, WriteOutcome, immediate};
use crate::{Error, Hold, Response, State, decode_body, op_id, parse_frame, verify_op};
use deve_model::{OpId, Payload, RepoId, SignerKey, Target};
use redb::ReadableTable;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct AnchorTimer {
    now: fn() -> Instant,
    total: Option<Duration>,
}

impl AnchorTimer {
    pub(super) fn run<T>(timer: &Cell<Self>, check: impl FnOnce() -> T) -> T {
        let mut state = timer.get();
        let start = (state.now)();
        let result = check();
        let elapsed = (state.now)().duration_since(start);
        state.total = Some(state.total.unwrap_or_default().saturating_add(elapsed));
        timer.set(state);
        result
    }
}

/// Answer from the request writer.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "One reply at a time, with no extra receipt allocation"
)]
pub enum Settlement {
    /// The entry named a different repository.
    RepositoryMismatch,
    /// The entry contained no frames.
    EmptySignedEntry,
    /// The request key holds a record with a different digest.
    RequestConflict,
    /// The store has admitted no op and the request cannot bootstrap it.
    NotInitialized,
    /// A genesis grant was submitted after the store was initialized.
    InitLedgerNotEmpty,
    /// The recorded terminal receipt, including on a resend.
    Receipt(Receipt),
    /// The entry claimed its ID while waiting on these dependencies.
    Waiting {
        /// All missing external dependencies, sorted and deduplicated.
        missing: Vec<OpId>,
    },
}

impl Store {
    /// Enable timing of anchor frontier checks on this handle. Off by default.
    pub fn time_anchor_checks(&mut self, now: fn() -> Instant) {
        self.anchor_timer = Some(AnchorTimer { now, total: None });
    }

    /// Total for the last settlement, including rolled-back checks. None
    /// when timing is disabled or the settlement ran no anchor check.
    pub fn anchor_check_time(&self) -> Option<Duration> {
        self.anchor_timer.and_then(|timer| timer.total)
    }

    pub(super) fn begin_settlement(&mut self) -> Result<()> {
        if let Some(timer) = &mut self.anchor_timer {
            timer.total = None;
        }
        self.active_write()
    }

    /// Settle a product signed entry, applying the bootstrap rule after the
    /// request lookup and before the trial.
    pub fn settle_entry(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        clock: Clock<'_>,
    ) -> Result<Settlement> {
        self.settle_entry_with_commit(key, repo, digest, frames, clock)
            .map(|(answer, _)| answer)
    }

    /// Settle a product signed entry and return its first admissions on commit.
    pub fn settle_entry_with_commit(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        clock: Clock<'_>,
    ) -> Result<(Settlement, Option<CommitInfo>)> {
        self.begin_settlement()?;
        if repo != self.repo {
            return Ok((Settlement::RepositoryMismatch, None));
        }
        let result = self.settle_transaction(
            key,
            digest,
            frames,
            clock,
            true,
            #[cfg(feature = "store-metrics")]
            None,
        );
        let answer = self.finish_write(result)?;
        self.active()?;
        Ok(answer)
    }

    /// Settles a signed entry in one Immediate transaction. The caller supplies
    /// a verified namespace and digest. Frames are judged in supplied order.
    pub fn settle_signed_entry(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        clock: Clock<'_>,
    ) -> Result<Settlement> {
        self.settle_with(
            key,
            repo,
            digest,
            frames,
            clock,
            #[cfg(feature = "store-metrics")]
            None,
        )
    }

    pub(super) fn settle_with(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        clock: Clock<'_>,
        #[cfg(feature = "store-metrics")] visible: Option<&mut super::metrics::Observation>,
    ) -> Result<Settlement> {
        self.begin_settlement()?;
        if repo != self.repo {
            return Ok(Settlement::RepositoryMismatch);
        }
        if frames.is_empty() {
            return Ok(Settlement::EmptySignedEntry);
        }

        let result = self.settle_transaction(
            key,
            digest,
            frames,
            clock,
            false,
            #[cfg(feature = "store-metrics")]
            visible,
        );
        self.finish_write(result).map(|(answer, _)| answer)
    }

    fn settle_transaction(
        &mut self,
        key: RequestKey,
        digest: [u8; 32],
        frames: &[&[u8]],
        clock: Clock<'_>,
        bootstrap: bool,
        #[cfg(feature = "store-metrics")] visible: Option<&mut super::metrics::Observation>,
    ) -> Result<WriteOutcome<(Settlement, Option<CommitInfo>)>> {
        #[cfg(feature = "testkit")]
        super::crash::begin();
        let mut txn = immediate(&self.db)?;
        let savepoint = txn.ephemeral_savepoint()?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::SavepointAfter);
        let mut pool = self.pool.clone();
        let settings = Settings {
            pool: &mut pool,
            versions: &self.versions,
            repo: self.repo,
            root: self.root_key,
            limits: self.limits,
            budget: self.budget,
            stop: &self.stopped,
            anchor_timer: self.anchor_timer.as_mut().map(Cell::from_mut),
            #[cfg(feature = "testkit")]
            observations: &self.observations,
            #[cfg(feature = "store-metrics")]
            visible,
        };
        let mut engine = Engine::new(
            &txn,
            settings,
            &mut self.tree,
            &mut self.held,
            &mut self.hot,
        )?;
        if let Some(answer) =
            request_lookup(self.repo, key, digest, &engine.rows, Form::SignedEntry)?
        {
            drop(engine);
            drop(savepoint);
            txn.abort()?;
            #[cfg(feature = "testkit")]
            super::crash::ended();
            return Ok(WriteOutcome::Answer((answer, None)));
        }

        if bootstrap && let Some(answer) = bootstrap_answer(&engine.rows, self.root_key, frames)? {
            drop(engine);
            drop(savepoint);
            txn.abort()?;
            #[cfg(feature = "testkit")]
            super::crash::ended();
            return Ok(WriteOutcome::Answer((answer, None)));
        }

        #[cfg(feature = "store-metrics")]
        if let Some(doc) = engine.check_observation()? {
            drop(engine);
            drop(savepoint);
            txn.abort()?;
            #[cfg(feature = "testkit")]
            super::crash::ended();
            return Ok(WriteOutcome::ObservationRefused(doc));
        }
        if bootstrap {
            engine.capture_commit_info();
        }
        engine.trial = Some(TrialEffects::default());
        let trial = Trial::run(&mut engine, frames, clock)?;
        let (outcome, missing) = trial.judge(&engine.rows, &self.versions, key)?;
        let retained = self.retained_delivery_bytes;
        let (answer, retained, replicas, info) = if matches!(&outcome, Outcome::Committed { .. }) {
            drop(trial);
            let record = signed_record(digest, outcome, clock);
            let encoded = codec::encode(&record)?;
            let header = requests::write_record(
                &mut engine.rows,
                key,
                &encoded,
                #[cfg(feature = "testkit")]
                &mut self.settlement_fault,
            )?;
            let answer = settlement_answer(self.repo, key, header, None, &engine.rows)?;
            let (retained, replicas, info) = engine.finish_settlement(clock, retained)?;
            (answer, retained, replicas, info)
        } else {
            let effects = engine.trial.take().expect("settlement trial");
            let replicas = engine.discard_trial();
            pool = self.pool.clone();
            let mut rows = self.restore_trial(&mut txn, &savepoint, effects)?;
            let record = signed_record(digest, outcome, clock);
            let encoded = codec::encode(&record)?;
            let header = requests::write_record(
                &mut rows,
                key,
                &encoded,
                #[cfg(feature = "testkit")]
                &mut self.settlement_fault,
            )?;
            if matches!(record.outcome, Outcome::Rejected { .. }) {
                trial.write_rejected_seen(&mut rows, key)?;
                #[cfg(feature = "testkit")]
                super::crash::barrier(Point::RejectedSeenAfter);
            }
            let answer = settlement_answer(self.repo, key, header, missing, &rows)?;
            (answer, retained, replicas, None)
        };

        drop(savepoint);
        #[cfg(feature = "testkit")]
        self.settlement_fault.before_commit(&self.io)?;
        #[cfg(feature = "testkit")]
        super::crash::content(super::CrashContent::Request(key), clock);
        super::commit(txn)?;
        #[cfg(feature = "testkit")]
        self.settlement_fault
            .check(super::SettlementFault::AfterCommit)?;
        self.publish_pool(pool);
        self.retained_delivery_bytes = retained;
        if self.active().is_ok() {
            self.hot.publish(replicas);
        }
        Ok(WriteOutcome::Answer((answer, info)))
    }

    pub(super) fn restore_trial<'txn>(
        &mut self,
        txn: &'txn mut redb::WriteTransaction,
        savepoint: &redb::Savepoint,
        effects: TrialEffects,
    ) -> Result<WriteRows<'txn>> {
        #[cfg(feature = "testkit")]
        self.settlement_fault
            .check(super::SettlementFault::BeforeRestore)?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::RestoreBefore);
        txn.restore_savepoint(savepoint)?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::RestoreAfter);
        #[cfg(feature = "testkit")]
        self.settlement_fault
            .check(super::SettlementFault::AfterRestore)?;

        let rows = WriteRows::write(txn)?;
        if effects.tree_applied {
            drop(std::mem::take(&mut self.tree));
            let load = || engine::load_tree(&rows, &self.versions, Target::Tree);
            #[cfg(feature = "testkit")]
            let load = || self.observations.load(load);
            let tree = load()?;
            #[cfg(feature = "testkit")]
            super::crash::barrier(Point::RestoreTreeInstall);
            self.tree = tree;
        }
        for doc in effects.new_holds {
            self.held.remove(&doc);
        }
        Ok(rows)
    }
}

pub(super) fn request_lookup(
    repo: RepoId,
    key: RequestKey,
    digest: [u8; 32],
    rows: &WriteRows<'_>,
    form: Form,
) -> Result<Option<Settlement>> {
    let header = requests::lookup(&rows[Tab::Requests], key)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::TerminalLookupAfter);
    let Some(header) = header else {
        return Ok(None);
    };
    if header.digest != digest {
        return Ok(Some(Settlement::RequestConflict));
    }
    match header.outcome {
        HeaderOutcome::Terminal(terminal) => Ok(Some(Settlement::Receipt(requests::receipt(
            repo,
            key,
            digest,
            terminal,
            &rows[Tab::Chunks],
        )?))),
        HeaderOutcome::Waiting { .. } if form == Form::Command => {
            Ok(Some(Settlement::RequestConflict))
        }
        HeaderOutcome::Waiting { .. } => Ok(None),
    }
}

fn bootstrap_answer(
    rows: &WriteRows<'_>,
    root: SignerKey,
    frames: &[&[u8]],
) -> Result<Option<Settlement>> {
    if !super::identity::initialized(&rows[Tab::DagLog])? {
        return Ok(
            (frames.is_empty() || !frames.iter().all(|wire| is_genesis(wire, root)))
                .then_some(Settlement::NotInitialized),
        );
    }
    if frames.iter().any(|wire| is_genesis(wire, root)) {
        Ok(Some(Settlement::InitLedgerNotEmpty))
    } else {
        Ok(frames.is_empty().then_some(Settlement::EmptySignedEntry))
    }
}

fn is_genesis(wire: &[u8], root: SignerKey) -> bool {
    let Ok(frame) = parse_frame(wire) else {
        return false;
    };
    // This is a membership test before the trial. Only the trial
    // decides what to do with a non-genesis frame.
    if !crate::decode::could_be_grant(frame.body) {
        return false;
    }
    let Ok(decoded) = decode_body(frame.body) else {
        return false;
    };
    let op = decoded.op;
    op.signer == root
        && op.parents.is_empty()
        && op.auth_deps.is_empty()
        && matches!(op.payload, Payload::Grant(_))
        && verify_op(frame.body, &root, frame.signature).is_ok()
}

fn signed_record(digest: [u8; 32], outcome: Outcome, clock: Clock<'_>) -> RequestRecord {
    RequestRecord {
        digest,
        form: Form::SignedEntry,
        outcome,
        received: clock(),
    }
}

pub(super) fn settlement_answer(
    repo: RepoId,
    key: RequestKey,
    header: codec::Header,
    missing: Option<Vec<OpId>>,
    rows: &WriteRows<'_>,
) -> Result<Settlement> {
    match header.outcome {
        HeaderOutcome::Terminal(terminal) => Ok(Settlement::Receipt(requests::receipt(
            repo,
            key,
            header.digest,
            terminal,
            &rows[Tab::Chunks],
        )?)),
        HeaderOutcome::Waiting { .. } => Ok(Settlement::Waiting {
            missing: missing.expect("waiting judgment has a missing list"),
        }),
    }
}

struct Trial {
    occurrences: Vec<(usize, OpId, Response)>,
    first_unframed: Option<(usize, Error)>,
    ids: BTreeSet<OpId>,
}

impl Trial {
    fn run(engine: &mut Engine<'_, '_>, frames: &[&[u8]], clock: Clock<'_>) -> Result<Self> {
        // A request can contain millions of empty frames. Only frames that
        // pass framing need per-occurrence storage (at least 70 wire bytes).
        let count = frames
            .iter()
            .filter(|wire| parse_frame(wire).is_ok())
            .count();
        let mut occurrences = Vec::with_capacity(count);
        let mut first_unframed = None;
        let mut ids = BTreeSet::new();
        for (index, wire) in frames.iter().enumerate() {
            let frame = match parse_frame(wire) {
                Ok(frame) => frame,
                Err(error) => {
                    first_unframed.get_or_insert((index, error));
                    // Later ops can wake earlier ones and enter rejected_seen.
                    continue;
                }
            };
            let (id, response) = engine.deliver_framed(wire, frame, clock)?;
            let id = id.unwrap_or_else(|| op_id(frame.body));
            ids.insert(id);
            occurrences.push((index, id, response));
        }
        Ok(Self {
            occurrences,
            first_unframed,
            ids,
        })
    }

    fn judge(
        &self,
        rows: &WriteRows<'_>,
        versions: &Versions,
        key: RequestKey,
    ) -> Result<(Outcome, Option<Vec<OpId>>)> {
        let mut hold = None;
        let mut waiting = false;
        let mut missing = BTreeSet::new();
        let mut pending = BTreeMap::new();
        for &(index, id, response) in &self.occurrences {
            // Do not read pending rows beyond the first framing failure.
            if self.first_unframed.is_some_and(|(bad, _)| index >= bad) {
                break;
            }
            let state = match response {
                Response::CopyRefused(error) | Response::Rejected(error) => {
                    return Ok((rejected(index, Some(id), error.to_string())?, None));
                }
                Response::New(state) | Response::Duplicate(state) => state,
            };
            // Terminal per-frame states are also final. Re-read pending ops
            // after the full trial, once per distinct ID, including their deps.
            let (state, rejected_dependency) = if state.is_pending() {
                match pending.entry(id) {
                    std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        *entry.insert(self.pending_state(rows, versions, key, id, &mut missing)?)
                    }
                }
            } else {
                (state, false)
            };
            if let State::Rejected(reason) = state {
                return Ok((rejected(index, Some(id), reason.name().into())?, None));
            }
            if rejected_dependency {
                return Ok((
                    rejected(index, Some(id), "DependsOnRejectedRequest".into())?,
                    None,
                ));
            }
            match state {
                State::Held(reason) => {
                    hold.get_or_insert((index, id, reason));
                }
                State::Parked => waiting = true,
                _ => {}
            }
        }

        if let Some((index, error)) = self.first_unframed {
            return Ok((rejected(index, None, error.to_string())?, None));
        }
        if let Some((index, id, reason)) = hold {
            return Ok((rejected(index, Some(id), Hold::name(reason).into())?, None));
        }
        if waiting {
            let outcome = Outcome::Waiting {
                ops: self.ids.iter().copied().collect(),
            };
            return Ok((outcome, Some(missing.into_iter().collect())));
        }

        let ops = self
            .occurrences
            .iter()
            .map(|&(_, id, response)| ReceiptOp {
                id,
                new: matches!(response, Response::New(_)),
            })
            .collect();
        Ok((
            Outcome::Committed {
                ops,
                detail: Detail::None,
            },
            None,
        ))
    }

    fn pending_state(
        &self,
        rows: &WriteRows<'_>,
        versions: &Versions,
        key: RequestKey,
        id: OpId,
        missing: &mut BTreeSet<OpId>,
    ) -> Result<(State, bool)> {
        let record = rows
            .record(&id)?
            .ok_or(StoreError::StoreCorrupt("trial op"))?;
        if record.state.is_pending() {
            let value = rows.frame(&id, &record)?;
            let decoded = decode_kept(versions, value.value())?;
            if decoded.id != id {
                return Err(StoreError::StoreCorrupt("trial OpId"));
            }
            for dep in dependencies(&decoded.op).filter(|dep| !self.ids.contains(dep)) {
                let stored = rows.record(dep)?;
                if stored.is_none()
                    && rows[Tab::RejectedSeen]
                        .get(key.rejected_seen_key(*dep).as_slice())?
                        .is_some()
                    && !requests::claimed(rows, key, *dep)?
                {
                    return Ok((record.state, true));
                }
                if record.state == State::Parked
                    && !stored.is_some_and(|r| r.state == State::Admitted)
                {
                    missing.insert(*dep);
                }
            }
        }
        Ok((record.state, false))
    }

    fn write_rejected_seen(&self, rows: &mut WriteRows<'_>, key: RequestKey) -> Result<()> {
        for &id in &self.ids {
            let row = key.rejected_seen_key(id);
            if !rows
                .record(&id)?
                .is_some_and(|r| r.state == State::Admitted)
                && rows[Tab::RejectedSeen].get(row.as_slice())?.is_none()
            {
                rows.put(Tab::RejectedSeen, &row, &key.rejected_seen_value())?;
            }
        }
        Ok(())
    }
}

fn rejected(index: usize, op: Option<OpId>, code: String) -> Result<Outcome> {
    let index = u32::try_from(index).map_err(|_| StoreError::CounterOverflow)?;
    Ok(Outcome::Rejected {
        code,
        failing: Some(Failing { index, op }),
        detail: Detail::None,
    })
}
