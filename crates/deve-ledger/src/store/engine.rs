//! Delivery judgments, fixpoint and replica effects, inside one transaction.

#[cfg(feature = "testkit")]
use super::Point;
use super::bytes;
use super::commits::{Commit, CommitInfo};
use super::disk::{self, Key, OpRecord, Rows, Tab, Value, WriteRows};
use super::hot::{Hot, ReturnedText, WorkingText};
use super::lifecycle::Versions;
use super::probes::{Context, GrantCache, decode_kept, dependencies, kept_body};
use super::replay::IndexedReplayPast;
use super::{Clock, DeliveryBudget, Limits, PeerFrame, Pending, Result, StoreError};
use crate::crypto::AcceptedKeys;
use crate::decode::AdmittedRow;
use crate::rules::{self, kernel_rejection};
use crate::{Decoded, Frame, Hold, Level, Response, State, check_binding, parse_frame, verify_op};
use deve_crdt::text::EgWalkerText;
#[cfg(feature = "testkit")]
use deve_crdt::text::TextReplica;
#[cfg(feature = "testkit")]
use deve_crdt::tree::TreeReplica;
use deve_crdt::tree::{MoveTree, TreeLoad};
use deve_crdt::{LogCorrupt, ReplayError};
use deve_model::{
    DocId, Op, OpId, Payload, RepoId, SignerKey, Target, TextEvent, TextOp, TreeEvent, TreeOp,
};
use redb::{ReadableTable, WriteTransaction};
use std::collections::{BTreeSet, HashMap};

pub(super) fn bounded<F, T>(
    frames: &[F],
    frame_cut: usize,
    byte_cut: usize,
    mut expired: impl FnMut() -> bool,
    size: impl Fn(&F) -> usize,
    mut deliver: impl FnMut(&F) -> Result<T>,
) -> Result<Vec<T>> {
    let mut bytes = 0usize;
    let mut responses = Vec::new();
    for (i, frame) in frames.iter().take(frame_cut.max(1)).enumerate() {
        bytes = bytes.saturating_add(size(frame));
        if i != 0 && (bytes > byte_cut || expired()) {
            break;
        }
        responses.push(deliver(frame)?);
    }
    Ok(responses)
}

pub(super) struct Engine<'a, 'db> {
    pub(super) rows: WriteRows<'db>,
    settings: Settings<'a>,
    tree: &'a mut MoveTree,
    held: &'a mut BTreeSet<DocId>,
    hot: &'a mut Hot,
    docs: HashMap<DocId, WorkingText>,
    text_uses: usize,
    commit: Commit,
    changed: bool,
    pub(super) trial: Option<TrialEffects>,
    #[cfg(feature = "testkit")]
    woken: BTreeSet<OpId>,
}

#[derive(Default)]
pub(super) struct TrialEffects {
    pub(super) tree_applied: bool,
    pub(super) new_holds: Vec<DocId>,
}

pub(super) struct Settings<'a> {
    pub(super) pool: &'a mut super::pool::Pool,
    pub(super) versions: &'a Versions,
    pub(super) repo: RepoId,
    pub(super) root: SignerKey,
    pub(super) limits: Limits,
    pub(super) budget: DeliveryBudget,
    pub(super) stop: &'a super::stop::Stop,
    pub(super) anchor_timer: Option<&'a std::cell::Cell<super::settlement::AnchorTimer>>,
    #[cfg(feature = "testkit")]
    pub(super) observations: &'a super::testkit::Observations,
    #[cfg(feature = "store-metrics")]
    pub(super) visible: Option<&'a mut super::metrics::Observation>,
}

impl<'a, 'db> Engine<'a, 'db> {
    pub(super) fn capture_commit_info(&mut self) {
        self.commit.capture_info();
    }

    pub(super) fn new(
        txn: &'db WriteTransaction,
        settings: Settings<'a>,
        tree: &'a mut MoveTree,
        held: &'a mut BTreeSet<DocId>,
        hot: &'a mut Hot,
    ) -> Result<Self> {
        let commit = Commit::new(settings.budget);
        Ok(Self {
            rows: WriteRows::write(txn)?,
            settings,
            tree,
            held,
            hot,
            docs: HashMap::new(),
            text_uses: 0,
            commit,
            changed: false,
            trial: None,
            #[cfg(feature = "testkit")]
            woken: BTreeSet::new(),
        })
    }

    pub(super) fn deliver(&mut self, wire: &[u8], clock: Clock<'_>) -> Result<Response> {
        let frame = match parse_frame(wire) {
            Ok(f) => f,
            Err(e) => return Ok(Response::CopyRefused(e)),
        };
        self.deliver_framed(wire, frame, clock)
            .map(|(_, answer)| answer)
    }

    pub(super) fn deliver_prefix(
        &mut self,
        frames: &[&[u8]],
        clock: Clock<'_>,
        byte_cut: usize,
        expired: impl FnMut() -> bool,
    ) -> Result<Vec<Response>> {
        bounded(
            frames,
            super::BATCH_FRAMES,
            byte_cut.min(super::BATCH_BYTES),
            expired,
            |frame| frame.len(),
            |frame| self.deliver(frame, clock),
        )
    }

    pub(super) fn peer(&mut self, input: PeerFrame<'_>, caps: Pending) -> Result<Option<Response>> {
        let frame = match parse_frame(input.wire) {
            Ok(f) => f,
            Err(e) => return Ok(Some(Response::CopyRefused(e))),
        };
        self.intake(input.wire, frame, &|| input.received, None, Some(caps))
            .map(|(_, answer)| answer)
    }

    #[cfg(feature = "store-metrics")]
    pub(super) fn check_observation(&self) -> Result<Option<DocId>> {
        match &self.settings.visible {
            Some(observation) => observation.check(&self.rows),
            None => Ok(None),
        }
    }

    // A successful decode supplies the body hash even if stages 4 or 6 fail.
    pub(super) fn deliver_framed(
        &mut self,
        wire: &[u8],
        frame: Frame<'_>,
        clock: Clock<'_>,
    ) -> Result<(Option<OpId>, Response)> {
        self.deliver_with_grant(wire, frame, clock, None)
    }

    pub(super) fn deliver_with_grant(
        &mut self,
        wire: &[u8],
        frame: Frame<'_>,
        clock: Clock<'_>,
        grant: Option<&GrantCache>,
    ) -> Result<(Option<OpId>, Response)> {
        let (id, answer) = self.intake(wire, frame, clock, grant, None)?;
        Ok((id, answer.expect("local intake has no cap")))
    }

    fn intake(
        &mut self,
        wire: &[u8],
        frame: Frame<'_>,
        clock: Clock<'_>,
        grant: Option<&GrantCache>,
        caps: Option<Pending>,
    ) -> Result<(Option<OpId>, Option<Response>)> {
        let Decoded { id, op } = match self.settings.versions.incoming(frame.body) {
            Ok(decoded) => decoded,
            Err(e) if e.is_copy_refused() => return Ok((None, Some(Response::CopyRefused(e)))),
            Err(e) => return Ok((None, Some(Response::Rejected(e)))),
        };
        if let Err(e) = check_binding(&op, &self.settings.repo, &self.settings.root) {
            return Ok((Some(id), Some(Response::Rejected(e))));
        }
        let answer = self.deliver_bound(wire, frame, Decoded { id, op }, clock, grant, caps)?;
        Ok((Some(id), answer))
    }

    fn deliver_bound(
        &mut self,
        wire: &[u8],
        frame: Frame<'_>,
        Decoded { id, op }: Decoded,
        clock: Clock<'_>,
        grant: Option<&GrantCache>,
        caps: Option<Pending>,
    ) -> Result<Option<Response>> {
        if let Some(record) = self.rows.record(&id)? {
            let value = self.rows.frame(&id, &record)?;
            let kept = parse_frame(bytes::payload(value.value())?)
                .map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
            if kept.signature != frame.signature
                && let Err(e) = verify_op(frame.body, &op.signer, frame.signature)
            {
                return Ok(Some(Response::CopyRefused(e)));
            }
            return Ok(Some(Response::Duplicate(record.state)));
        }
        if let Err(e) = verify_op(frame.body, &op.signer, frame.signature) {
            return Ok(Some(Response::CopyRefused(e)));
        }
        #[cfg(feature = "store-metrics")]
        if op.branch != deve_model::BranchId::MAIN
            && let Target::Doc(doc) = op.target
            && self
                .settings
                .visible
                .as_ref()
                .is_some_and(|o| o.docs.contains(&doc))
        {
            return Err(StoreError::ObservationBranch(doc));
        }
        let received = clock();
        let full = caps.is_some_and(|cap| !self.settings.pool.usage.fits(wire.len(), cap));
        let (state, level) = self.judge(id, &op, grant, full)?;
        if full && state != State::Admitted {
            return Ok(None);
        }
        self.changed = true;
        self.settings
            .pool
            .transition(id, &op, self.settings.root, false, state)?;
        self.install_hold(&op, state)?;
        let mut record = OpRecord {
            header: disk::header(&op),
            state,
            seq: None,
            received,
        };
        let stored_frame = bytes::value(wire);
        if state == State::Admitted {
            self.admit(id, &op, &mut record, level, &stored_frame)?;
        } else {
            self.settings.pool.add(wire.len())?;
            self.rows.put(Tab::Pending, &id.0, &stored_frame)?;
            if state.is_pending() {
                register(&mut self.rows, id, &op)?;
            }
        }
        self.rows.put(Tab::Ops, &id.0, &record.encode())?;
        let mut queue = BTreeSet::new();
        self.wake(id, state, &mut queue)?;
        self.settle(queue, grant)?;
        Ok(Some(Response::New(state)))
    }

    fn install_hold(&mut self, op: &Op, state: State) -> Result<()> {
        // DependsOnHeld can cross documents and does not exhaust this one.
        if let (Target::Doc(doc), State::Held(Hold::CapacityExceeded)) = (op.target, state)
            && self.held.insert(doc)
        {
            let mut row = self.rows.docs(doc)?;
            row.held = true;
            row.put(&mut self.rows, doc)?;
            if let Some(trial) = &mut self.trial {
                trial.new_holds.push(doc);
            }
        }
        Ok(())
    }

    fn judge(
        &mut self,
        id: OpId,
        op: &Op,
        grant: Option<&GrantCache>,
        full: bool,
    ) -> Result<(State, Option<Level>)> {
        #[cfg(feature = "testkit")]
        let _phase = Point::JudgmentBegin.enter();
        #[cfg(feature = "testkit")]
        if self.trial.is_some() && super::command::forced_parked(id) {
            return Ok((State::Parked, None));
        }
        #[cfg(feature = "testkit")]
        let observations = self.settings.observations;
        #[cfg(feature = "testkit")]
        let _judgment = if observations.enabled() {
            observations.begin_judgment(
                id,
                op.grant,
                self.rows
                    .record(&id)?
                    .is_some_and(|r| r.state == State::Admitted),
            )
        } else {
            None
        };
        let mut cx = Context::new(&self.rows, self.settings.versions, id, op).with_grant(grant);
        cx.anchor_timer = self.settings.anchor_timer;
        #[cfg(feature = "testkit")]
        let cx = cx.observed(observations);
        let level = match rules::before_apply(&cx, &id, op, &self.settings.root)? {
            Ok(level) => level,
            Err(state) => return Ok((state, None)),
        };
        let applied = match op.target {
            Target::Repository => Ok(()),
            Target::Tree => {
                let event = tree_event(id, op)?;
                let mut past = IndexedReplayPast::new(&self.rows, op);
                #[cfg(feature = "testkit")]
                let before = self.tree.replay_counters();
                #[cfg(feature = "testkit")]
                let applied = if observations.walking_judgment {
                    Ok(self.tree.apply(&event))
                } else {
                    self.tree.apply_checked(&event, &mut past)
                };
                #[cfg(not(feature = "testkit"))]
                let applied = self.tree.apply_checked(&event, &mut past);
                #[cfg(feature = "testkit")]
                super::testkit::judgment_kernel(before, self.tree.replay_counters());
                if applied.is_err() {
                    drop(std::mem::take(self.tree));
                }
                let applied = past.judgment(applied, "tree judgment")?;
                if let Some(trial) = &mut self.trial {
                    trial.tree_applied |= applied.is_ok();
                }
                applied
            }
            Target::Doc(doc) => {
                #[cfg(feature = "store-metrics")]
                let observed = self
                    .settings
                    .visible
                    .as_ref()
                    .is_some_and(|observation| observation.docs.contains(&doc));
                #[cfg(feature = "store-metrics")]
                if observed && op.branch != deve_model::BranchId::MAIN {
                    return Err(StoreError::ObservationBranch(doc));
                }
                if self.held.contains(&doc) {
                    return Ok((State::Held(Hold::CapacityExceeded), None));
                }
                let working = self.docs.entry(doc).or_default();
                let mut position = None;
                if working.text.is_none() {
                    let cached = if self.settings.stop.active().is_ok() {
                        if full {
                            position = self.hot.position(doc);
                        }
                        self.hot.take(doc)
                    } else {
                        None
                    };
                    working.text = Some(if let Some(text) = cached {
                        #[cfg(feature = "testkit")]
                        observations.update(|c| c.hot_hits += 1);
                        text
                    } else {
                        let load = || load_text(&self.rows, self.settings.versions, doc);
                        #[cfg(feature = "testkit")]
                        let load = || self.settings.observations.load(load);
                        let text = load()?;
                        #[cfg(feature = "testkit")]
                        super::crash::barrier(Point::JudgeTextInstall);
                        text
                    });
                }
                let text = working.text.as_mut().expect("loaded text");
                let event = text_event(id, op)?;
                let past = IndexedReplayPast::new(&self.rows, op);
                #[cfg(feature = "store-metrics")]
                let mut changes = observed.then(Vec::new);
                let applied = text.apply_checked(
                    &event,
                    self.settings.limits,
                    full,
                    past,
                    #[cfg(feature = "testkit")]
                    observations.walking_judgment,
                    #[cfg(feature = "store-metrics")]
                    changes.as_mut(),
                )?;
                if full && applied.is_err() {
                    // A hit goes straight back to its old position. A miss
                    // stays in this slice and competes only for free space.
                    if let Some(position) = position {
                        self.hot
                            .restore(doc, position, working.text.take().expect("hit"));
                    }
                } else {
                    self.text_uses += 1;
                    working.last_use = Some(self.text_uses);
                }
                if matches!(applied, Err(ReplayError::CapacityExceeded(_))) {
                    if !full {
                        working.text = None;
                    }
                    return Ok((State::Held(Hold::CapacityExceeded), None));
                }
                if applied.is_ok() {
                    working.applied = true;
                    #[cfg(feature = "store-metrics")]
                    if let Some(changes) = changes {
                        self.settings
                            .visible
                            .as_deref_mut()
                            .expect("observed document")
                            .changes
                            .push(super::metrics::AdmittedChanges {
                                doc,
                                op: id,
                                changes,
                            });
                    }
                }
                applied
            }
        };
        #[cfg(feature = "testkit")]
        if applied.is_ok() && op.target != Target::Repository {
            super::crash::barrier(if self.trial.is_some() {
                Point::TrialApplyAfter
            } else {
                Point::ApplyAfter
            });
        }
        Ok(match applied {
            Ok(()) => (State::Admitted, level),
            Err(
                ReplayError::DuplicateEvent(_)
                | ReplayError::MissingParent { .. }
                | ReplayError::InvalidRevert(_),
            ) => return Err(StoreError::StoreCorrupt("replica disagrees with ops")),
            Err(error) => (State::Rejected(kernel_rejection(error)), None),
        })
    }

    fn admit(
        &mut self,
        id: OpId,
        op: &Op,
        record: &mut OpRecord,
        level: Option<Level>,
        frame: &[u8],
    ) -> Result<()> {
        self.commit.admission(&self.rows, op, id)?;
        let seq = match op.target {
            Target::Doc(doc) => {
                let mut row = self.rows.docs(doc)?;
                let seq = row.next_seq;
                row.next_seq = seq.checked_add(1).ok_or(StoreError::CounterOverflow)?;
                row.put(&mut self.rows, doc)?;
                seq
            }
            target => {
                let start = disk::log_key(target, 0);
                let end = disk::log_key(target, u64::MAX);
                self.rows[Tab::DagLog]
                    .range(start.as_slice()..=end.as_slice())?
                    .next_back()
                    .map(|row| {
                        let (key, _) = row?;
                        let key = bytes::fixed::<41>(key.value())?;
                        u64::from_be_bytes(bytes::fixed(&key[33..])?)
                            .checked_add(1)
                            .ok_or(StoreError::CounterOverflow)
                    })
                    .transpose()?
                    .unwrap_or(0)
            }
        };
        self.rows
            .put(Tab::DagLog, &disk::log_key(op.target, seq), frame)?;
        record.seq = Some(seq);
        project_admission(&mut self.rows, id, op, level)
    }

    fn wake(&mut self, id: OpId, state: State, queue: &mut BTreeSet<OpId>) -> Result<()> {
        for waiter in self.rows.suffixes::<32>(Tab::Waiting, &id.0)? {
            if !state.is_pending() {
                self.rows
                    .remove(Tab::Waiting, &disk::pair(&id.0, &waiter))?;
            }
            queue.insert(OpId(waiter));
            #[cfg(feature = "testkit")]
            if self.settings.observations.enabled() {
                self.woken.insert(OpId(waiter));
            }
        }
        Ok(())
    }

    fn settle(&mut self, mut queue: BTreeSet<OpId>, grant: Option<&GrantCache>) -> Result<()> {
        while let Some(id) = queue.pop_first() {
            #[cfg(feature = "testkit")]
            let woken = self.woken.remove(&id);
            let mut record = self
                .rows
                .record(&id)?
                .ok_or(StoreError::StoreCorrupt("waiter"))?;
            if !record.state.is_pending() {
                continue;
            }
            #[cfg(feature = "testkit")]
            if woken {
                self.settings.observations.update(|c| c.wake_ups += 1);
            }
            let frame = self.rows.frame(&id, &record)?.value().to_vec();
            let decoded = decode_kept(self.settings.versions, &frame)?;
            if decoded.id != id {
                return Err(StoreError::StoreCorrupt("pending OpId"));
            }
            let op = &decoded.op;
            let (state, level) = self.judge(id, op, grant, false)?;
            self.install_hold(op, state)?;
            if state == record.state {
                continue;
            }
            self.settings
                .pool
                .transition(id, op, self.settings.root, true, state)?;
            record.state = state;
            if !state.is_pending() {
                for dep in dependencies(op) {
                    self.rows.remove(Tab::Waiting, &disk::pair(&dep.0, &id.0))?;
                }
            }
            if state == State::Admitted {
                self.admit(id, op, &mut record, level, &frame)?;
                self.settings.pool.remove(bytes::payload(&frame)?.len())?;
                self.rows.remove(Tab::Pending, &id.0)?;
            }
            self.rows.put(Tab::Ops, &id.0, &record.encode())?;
            self.wake(id, state, &mut queue)?;
            #[cfg(feature = "testkit")]
            super::crash::barrier(Point::FixpointAfter);
        }
        Ok(())
    }

    pub(super) fn raise(&mut self) -> Result<()> {
        self.changed = true;
        self.rows
            .put(Tab::Meta, b"limits", &self.settings.limits.encode())?;
        for doc in std::mem::take(self.held) {
            let mut row = self.rows.docs(doc)?;
            row.held = false;
            row.put(&mut self.rows, doc)?;
        }
        let mut queue = BTreeSet::new();
        for row in self.rows[Tab::Pending].iter()? {
            let (key, _) = row?;
            let id = OpId(bytes::fixed(key.value())?);
            let record = self
                .rows
                .record(&id)?
                .ok_or(StoreError::StoreCorrupt("pending frame has no op"))?;
            if matches!(record.state, State::Held(_)) {
                queue.insert(id);
            }
        }
        self.settle(queue, None)
    }

    pub(super) fn finish(
        mut self,
        clock: Clock<'_>,
        retained_bytes: u64,
    ) -> Result<(Option<u64>, ReturnedText, Option<CommitInfo>)> {
        self.settings
            .pool
            .complete(&self.rows, self.settings.versions, self.settings.root)?;
        let committed = self
            .changed
            .then(|| {
                self.commit
                    .write_with_info(&mut self.rows, clock, retained_bytes)
            })
            .transpose()?;
        let (bytes, info) = committed.map_or((None, None), |(bytes, info)| (Some(bytes), info));
        Ok((
            bytes,
            ReturnedText::from_working(self.docs, self.changed),
            info,
        ))
    }

    pub(super) fn finish_settlement(
        mut self,
        clock: Clock<'_>,
        retained_bytes: u64,
    ) -> Result<(u64, ReturnedText, Option<CommitInfo>)> {
        self.settings
            .pool
            .complete(&self.rows, self.settings.versions, self.settings.root)?;
        let (retained, info) =
            self.commit
                .write_with_info(&mut self.rows, clock, retained_bytes)?;
        Ok((retained, ReturnedText::from_working(self.docs, true), info))
    }

    pub(super) fn discard_trial(self) -> ReturnedText {
        #[cfg(feature = "store-metrics")]
        if let Some(observation) = self.settings.visible {
            observation.changes.clear();
        }
        ReturnedText::from_working(self.docs, false)
    }
}

pub(super) fn register(rows: &mut WriteRows<'_>, id: OpId, op: &Op) -> Result<()> {
    for dep in dependencies(op) {
        if !rows
            .record(dep)?
            .is_some_and(|r| r.state == State::Admitted)
        {
            rows.put(Tab::Waiting, &disk::pair(&dep.0, &id.0), &[])?;
        }
    }
    Ok(())
}

pub(super) fn project_admission(
    rows: &mut WriteRows<'_>,
    id: OpId,
    op: &Op,
    level: Option<Level>,
) -> Result<()> {
    let height = dependencies(op).try_fold(0, |height: u64, dep| {
        let value = rows.required(Tab::Heights, &dep.0)?;
        let dependency_height = u64::from_be_bytes(bytes::fixed(bytes::payload(value.value())?)?);
        let next = dependency_height
            .checked_add(1)
            .ok_or(StoreError::CounterOverflow)?;
        Ok::<_, StoreError>(height.max(next))
    })?;
    let mut value = [bytes::VERSION; 9];
    value[1..].copy_from_slice(&height.to_be_bytes());
    rows.put(Tab::Heights, &id.0, &value)?;
    rows.put(
        Tab::HistoryOrder,
        &disk::history_key(op.target, height, id),
        &[],
    )?;
    rows.put(Tab::Intents, &disk::intent_key(op, id), &[])?;

    #[cfg(feature = "testkit")]
    let index_admission = Point::IndexAdmissionBegin.enter();
    super::reach::admit(rows, id, op)?;
    #[cfg(feature = "testkit")]
    drop(index_admission);
    if crate::views::has_view(op.target) {
        let prefix = disk::heads_prefix(op.target, op.branch);
        for parent in op.parents.iter() {
            rows.remove(Tab::Heads, &disk::head_key(&prefix, *parent))?;
        }
        rows.put(Tab::Heads, &disk::head_key(&prefix, id), &[])?;
    }
    match &op.payload {
        Payload::Grant(g) => rows.put(Tab::Grants, &disk::pair(&g.grantee.0, &id.0), &[])?,
        Payload::Revocation(r) => {
            rows.put(Tab::Revocations, &disk::pair(&r.grant.0, &id.0), &[])?
        }
        _ => {}
    }
    if let Some(level) = level {
        let mut w = bytes::writer(34);
        w.bytes(&op.author.0);
        w.u8(match level {
            Level::UndoOwn => 1,
            Level::UndoAny => 2,
        });
        rows.put(Tab::Levels, &id.0, &w.finish())?;
    }
    Ok(())
}

pub(super) struct Text {
    pub(super) replica: EgWalkerText,
    totals: Limits,
}

#[test]
fn two_judging_caches_share_one_entry() {
    use super::Allowance;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let pressure = Arc::new(AtomicBool::new(false));
    let request = pressure.clone();
    let pool = Allowance::new(Text::empty().charge(), move || {
        request.store(true, Ordering::Release)
    });
    let a = deve_model::NodeId([1; 32]);
    let b = deve_model::NodeId([2; 32]);
    let entry = |doc| {
        ReturnedText::from_working(
            [(
                doc,
                WorkingText {
                    text: Some(Text::empty()),
                    last_use: Some(1),
                    applied: false,
                },
            )]
            .into(),
            true,
        )
    };
    let mut first = Hot::shared(pool.share());
    let mut second = Hot::shared(pool.share());
    first.publish(entry(a));
    first.publish(entry(b));
    assert!(first.position(a).is_none() && first.position(b).is_some());
    assert!(!pressure.load(Ordering::Acquire));
    second.publish(entry(b));
    assert!(pressure.load(Ordering::Acquire));
    assert!(second.position(b).is_none());
    first.trim(0);
    second.restore(b, 1, Text::empty());
    assert!(second.position(b).is_some());
    drop(second);
    first.publish(entry(a));
    assert!(first.position(a).is_some());
}

#[test]
fn restore_rechecks_room() {
    let text = Text::empty();
    let mut hot = Hot::new(text.charge() - 1);
    let doc = deve_model::NodeId([1; 32]);
    hot.restore(doc, 1, text);
    assert!(hot.position(doc).is_none());
}

/// The bytes a cached text replica holds, for the judging replicas and the
/// views alike: the value `T` it is kept in and the replica's own heap
/// (D106). It is read when a cache takes the entry, since every applied or
/// refused op can change it.
pub(super) fn text_charge<T>(replica: &EgWalkerText) -> u64 {
    size_of::<T>() as u64 + replica.heap_bytes()
}

impl Text {
    #[cfg(feature = "store-metrics")]
    pub(super) fn metrics_totals(&self) -> Limits {
        self.totals
    }

    fn empty() -> Self {
        Self {
            replica: EgWalkerText::new(),
            totals: Limits::uniform(0),
        }
    }

    #[cfg(feature = "testkit")]
    fn apply(&mut self, event: &TextEvent) -> Result<()> {
        let next = self.next_totals(event)?;
        super::testkit::kernel_replay();
        self.replica
            .apply(event)
            .map_err(|_| StoreError::StoreCorrupt("text replay"))?;
        self.totals = next;
        Ok(())
    }

    /// Takes the text judgment walk counter here, around the kernel dispatch,
    /// for both checked and walking entries.
    fn apply_checked(
        &mut self,
        event: &TextEvent,
        limits: Limits,
        full: bool,
        mut past: IndexedReplayPast<'_, disk::WriteTable<'_>>,
        #[cfg(feature = "testkit")] walking_judgment: bool,
        #[cfg(feature = "store-metrics")] changes: Option<&mut Vec<deve_crdt::text::VisibleChange>>,
    ) -> Result<std::result::Result<(), ReplayError>> {
        let next = self.next_totals(event)?;
        let room = next
            .fields()
            .into_iter()
            .zip(limits.fields())
            .all(|(next, limit)| next < limit);
        // A full pool withholds both rejection and hold. Check capacity
        // first so a successful kernel edit can never be withheld. For a
        // kept frame, validity errors must still win over a capacity hold.
        if full && !room {
            return Ok(Err(ReplayError::CapacityExceeded(event.id)));
        }
        #[cfg(feature = "testkit")]
        let before = self.replica.replay_counters();
        let result = self.dispatch(
            event,
            &mut past,
            #[cfg(feature = "testkit")]
            walking_judgment,
            #[cfg(feature = "store-metrics")]
            changes,
        );
        #[cfg(feature = "testkit")]
        super::testkit::judgment_kernel(before, self.replica.replay_counters());
        let result = past.judgment(result, "text judgment")?;
        if result.is_ok() {
            // A store limit can hold an event after it changed the kernel.
            // The engine drops that replica and ignores any reported changes.
            if !room {
                #[cfg(feature = "testkit")]
                super::crash::barrier(Point::TextHoldAfter);
                return Ok(Err(ReplayError::CapacityExceeded(event.id)));
            }
            self.totals = next;
        }
        Ok(result)
    }

    fn dispatch(
        &mut self,
        event: &TextEvent,
        past: &mut IndexedReplayPast<'_, disk::WriteTable<'_>>,
        #[cfg(feature = "testkit")] walking_judgment: bool,
        #[cfg(feature = "store-metrics")] changes: Option<&mut Vec<deve_crdt::text::VisibleChange>>,
    ) -> std::result::Result<std::result::Result<(), ReplayError>, LogCorrupt> {
        #[cfg(feature = "testkit")]
        if walking_judgment {
            #[cfg(feature = "store-metrics")]
            if let Some(changes) = changes {
                return Ok(self.replica.apply_reporting(event, changes));
            }
            return Ok(self.replica.apply(event));
        }
        #[cfg(feature = "store-metrics")]
        if let Some(changes) = changes {
            return self.replica.apply_reporting_checked(event, past, changes);
        }
        self.replica.apply_checked(event, past)
    }

    pub(super) fn charge(&self) -> u64 {
        text_charge::<Self>(&self.replica)
    }

    #[cfg(feature = "testkit")]
    pub(super) fn same_state(&self, other: &Self) -> bool {
        self.totals == other.totals
            && self.replica.visible() == other.replica.visible()
            && self.replica.undone() == other.replica.undone()
            && self.replica.control() == other.replica.control()
            && self.replica.applied_frontier() == other.replica.applied_frontier()
    }

    /// The document's totals after `event`, for the store's limits.
    fn next_totals(&self, event: &TextEvent) -> Result<Limits> {
        let add = |a: u64, b: u64| a.checked_add(b).ok_or(StoreError::CounterOverflow);
        let chars = match &event.op {
            TextOp::Insert { text, .. } => text.chars().count() as u64,
            _ => 0,
        };
        Ok(Limits {
            events: add(self.totals.events, 1)?,
            chars: add(self.totals.chars, chars)?,
            parent_links: add(self.totals.parent_links, event.text_parents.len() as u64)?,
        })
    }
}

/// The tree kernel's ordinary `apply`, as the store calls it. Under `testkit`
/// it counts as kernel replay while a load is in progress, as `Text::apply`
/// does for text: a load that goes back to these wrappers shows in that
/// counter. A load that called `MoveTree::apply` or `EgWalkerText::apply`
/// directly would not; it shows in `kernel_judgments`. Outside a load (a
/// first admission in `judge`) the count is a no-op.
#[cfg(feature = "testkit")]
fn tree_apply(tree: &mut MoveTree, event: &TreeEvent) -> std::result::Result<(), ReplayError> {
    #[cfg(feature = "testkit")]
    super::testkit::kernel_replay();
    tree.apply(event)
}

pub(super) fn log<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    target: Target,
    replay: impl FnMut(AdmittedRow) -> Result<()>,
) -> Result<()> {
    let scan = || {
        // One log's memory: no other scan sees a key this one accepted.
        let mut signers = AcceptedKeys::default();
        scan_log(
            rows,
            target,
            |value| versions.stored_admitted(kept_body(value)?, |key| signers.accept(key)),
            replay,
        )
    };
    #[cfg(all(feature = "store-metrics", feature = "testkit"))]
    let scan = || super::testkit::profile::log_range(scan);
    scan()
}

fn scan_log<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    target: Target,
    mut decode: impl FnMut(&[u8]) -> Result<AdmittedRow>,
    mut replay: impl FnMut(AdmittedRow) -> Result<()>,
) -> Result<()> {
    let first = disk::log_key(target, 0);
    let last = disk::log_key(target, u64::MAX);
    let mut seq = 0u64;
    for row in rows[Tab::DagLog].range(first.as_slice()..=last.as_slice())? {
        let (key, value) = row?;
        #[cfg(feature = "store-metrics")]
        super::metrics_rebuild::count(5);
        #[cfg(feature = "testkit")]
        super::crash::row(target);
        #[cfg(feature = "testkit")]
        super::testkit::load_frame();
        #[cfg(feature = "testkit")]
        let decoded = super::testkit::profile::decode(|| decode(value.value()))?;
        #[cfg(not(feature = "testkit"))]
        let decoded = decode(value.value())?;
        if key.value() != disk::log_key(target, seq) || decoded.op.target != target {
            return Err(StoreError::StoreCorrupt("DAG replay sequence"));
        }
        #[cfg(feature = "testkit")]
        let undo = matches!(decoded.op.payload, Payload::Undo { .. }).then_some(decoded.id);
        #[cfg(feature = "testkit")]
        super::testkit::profile::materialize(undo, || replay(decoded))?;
        #[cfg(not(feature = "testkit"))]
        replay(decoded)?;
        seq = seq.checked_add(1).ok_or(StoreError::CounterOverflow)?;
    }
    Ok(())
}

pub(super) fn load_tree<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    target: Target,
) -> Result<MoveTree> {
    let mut load = TreeLoad::default();
    let loaded = log(rows, versions, target, |d| {
        let event = tree_event(d.id, &d.op)?;
        let mut past = IndexedReplayPast::new(rows, &d.op);
        #[cfg(feature = "testkit")]
        super::testkit::trusted_replay();
        let applied = load.apply_admitted(&event, &mut past);
        past.finish(applied, "tree replay")
    });
    #[cfg(not(feature = "testkit"))]
    let tree = loaded.map(|()| load.finish());
    // The end of a load counts and takes time too: it finds covers again.
    #[cfg(feature = "testkit")]
    let tree = {
        let fed = load.replay_counters();
        let finish = || load.finish_counted();
        let tree = loaded.map(|()| super::testkit::profile::materialize(None, finish));
        let counters = tree.as_ref().map_or(fed, |(_, counters)| *counters);
        super::testkit::kernel_load_counters(counters);
        tree.map(|(tree, _)| tree)
    };
    tree?.map_err(|_| StoreError::StoreCorrupt("tree replay"))
}

pub(super) fn load_text<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    doc: DocId,
) -> Result<Text> {
    let mut text = Text::empty();
    let loaded = log(rows, versions, Target::Doc(doc), |d| {
        let event = text_event(d.id, &d.op)?;
        let next = text.next_totals(&event)?;
        let mut past = IndexedReplayPast::new(rows, &d.op);
        #[cfg(feature = "testkit")]
        super::testkit::trusted_replay();
        let applied = text.replica.apply_admitted(&event, &mut past);
        past.finish(applied, "text replay")?;
        text.totals = next;
        Ok(())
    });
    #[cfg(feature = "testkit")]
    super::testkit::kernel_load_counters(text.replica.replay_counters());
    loaded?;
    check_docs_sequence(rows, doc, &text)?;
    Ok(text)
}

fn check_docs_sequence<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    doc: DocId,
    text: &Text,
) -> Result<()> {
    if text.totals.events != rows.docs(doc)?.next_seq {
        return Err(StoreError::StoreCorrupt("docs sequence"));
    }
    Ok(())
}

#[cfg(feature = "testkit")]
pub(super) fn profile_load(
    rows: &disk::ReadRows,
    versions: &Versions,
    target: Target,
    trusted: bool,
) -> Result<super::testkit::profile::LoadProfile> {
    use super::testkit::profile;
    let decode = |value: &[u8]| {
        let Decoded { id, op } = decode_kept(versions, value)?;
        Ok(AdmittedRow { id, op })
    };
    match (target, trusted) {
        (Target::Doc(doc), true) => profile::run(|| load_text(rows, versions, doc)),
        (Target::Tree, true) => profile::run(|| load_tree(rows, versions, target)),
        (Target::Doc(doc), false) => profile::run(|| {
            let mut text = Text::empty();
            scan_log(rows, target, decode, |d| {
                text.apply(&text_event(d.id, &d.op)?)
            })?;
            check_docs_sequence(rows, doc, &text)?;
            Ok(text)
        }),
        (Target::Tree, false) => profile::run(|| {
            let mut tree = MoveTree::default();
            scan_log(rows, target, decode, |d| {
                let event = tree_event(d.id, &d.op)?;
                tree_apply(&mut tree, &event).map_err(|_| StoreError::StoreCorrupt("tree replay"))
            })?;
            Ok(tree)
        }),
        (Target::Repository, _) => Err(StoreError::StoreCorrupt("no repository replica")),
    }
}

pub(super) fn text_event(id: OpId, op: &Op) -> Result<TextEvent> {
    let text = match &op.payload {
        Payload::Insert { pos, text } => TextOp::Insert {
            pos: *pos,
            text: text.clone(),
        },
        Payload::Delete { pos, len } => TextOp::Delete {
            pos: *pos,
            len: *len,
        },
        Payload::Undo { target } => TextOp::Undo { target: *target },
        Payload::Revert { targets } => TextOp::Revert {
            targets: targets.clone(),
        },
        _ => return Err(StoreError::StoreCorrupt("text payload")),
    };
    Ok(TextEvent {
        id,
        author: op.author,
        intent: op.intent,
        text_parents: op.parents.clone(),
        auth_deps: op.auth_deps.clone(),
        op: text,
    })
}

pub(super) fn tree_event(id: OpId, op: &Op) -> Result<TreeEvent> {
    let tree = match &op.payload {
        Payload::Move(m) => TreeOp::Move(m.clone()),
        Payload::Undo { target } => TreeOp::Undo { target: *target },
        Payload::Revert { targets } => TreeOp::Revert {
            targets: targets.clone(),
        },
        _ => return Err(StoreError::StoreCorrupt("tree payload")),
    };
    Ok(TreeEvent {
        id,
        author: op.author,
        intent: op.intent,
        parents: op.parents.clone(),
        op: tree,
    })
}
