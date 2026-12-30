//! The command writer. The caller prepares a deterministic plan at the
//! writer's cut. Only this module signs through that plan and runs the trial.

#[cfg(feature = "testkit")]
use super::Point;

mod folder;
use super::codec::{CommandDetail, Detail, Failing, Form, ReceiptOp, RequestKey};
use super::command_cut::{CommandCut, CommandReads};
use super::commits::CommitInfo;
use super::disk::{Tab, WriteRows};
use super::engine::{Engine, Settings, TrialEffects};
use super::lifecycle::Versions;
use super::probes::{GrantCache, decode_kept, dependencies};
use super::settlement::{request_lookup, settlement_answer};
use super::{Clock, Result, Settlement, Store, StoreError, WriteOutcome, immediate, requests};
use crate::encode::encode_reusing;
use crate::frame::frame_reusing;
use crate::{Hold, MAX_BODY_LEN, Response, State, op_id, parse_frame};
use deve_model::{BranchId, Op, OpId, RepoId, code::Code};
use std::collections::HashSet;

/// A device signer failed without providing a signature.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DeviceSignError {
    /// The signer refused the operation.
    #[error("SignRefused")]
    SignRefused,
    /// The device's key could not be used.
    #[error("DeviceKeyUnavailable")]
    DeviceKeyUnavailable,
}

/// Regenerates one command's bodies in build order. Each pass starts at
/// index zero. A plan may borrow its request and signer. It owns no store
/// rows, and successive passes must return the same bodies.
pub trait FramePlan {
    /// Number of occurrences in the plan.
    fn frame_count(&self) -> usize;

    /// Regenerate one body without signing it.
    fn body(&self, index: usize) -> Result<Op>;

    /// Advance a streaming plan with the ID the writer computed for the
    /// preceding body. Called before requesting the next body on either pass.
    fn advance(&self, _id: OpId) {}

    /// Sign the supplied canonical body for this occurrence.
    fn sign(&mut self, index: usize, body: &[u8])
    -> std::result::Result<[u8; 64], DeviceSignError>;
}

/// Prepared alias update. The caller checks CAS and authorization at
/// `CommandCut` before returning it.
pub enum AliasChange {
    /// Set the alias to this branch.
    Put {
        /// Alias name, as its bare UTF-8 key.
        name: String,
        /// Branch to name.
        branch: BranchId,
    },
    /// Remove the alias.
    Remove(String),
}

/// The caller's pre-sign outcome at the writer's cut.
pub enum Prepared<'a, P> {
    /// A session or environment refusal that is judged again on a resend.
    Unrecorded(Code),
    /// A refusal to record after the savepoint is restored.
    Refused {
        /// The stable recorded code.
        code: Code,
        /// The refusal detail, derived at the original cut.
        detail: CommandDetail<'a>,
    },
    /// The authorized command already has its desired effect.
    AlreadyAchieved,
    /// An authorized alias-only command.
    Alias(AliasChange),
    /// A nonempty plan, with all pre-sign checks completed.
    Plan {
        /// Regenerates bodies and signs each body the writer submits.
        plan: P,
        /// The success detail fixed by preparation.
        detail: CommandDetail<'a>,
    },
}

/// Answer to one product command.
#[derive(Debug, Eq, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "One bounded receipt, without an extra allocation"
)]
pub enum CommandSettlement {
    /// The writer's final answer.
    Settled {
        /// Recorded receipt, or an unrecorded outcome of the repository
        /// check, the request lookup or the bootstrap rule.
        settlement: Settlement,
        /// First admissions, present only for a new admission commit.
        commit: Option<CommitInfo>,
    },
    /// An unrecorded and retryable signer failure after trial restore.
    SignerFailed(DeviceSignError),
    /// A session or environment refusal from preparation: the transaction
    /// is aborted, nothing is written, and a resend is judged afresh.
    Unrecorded(Code),
}

impl CommandSettlement {
    fn answer(settlement: Settlement) -> Self {
        Self::Settled {
            settlement,
            commit: None,
        }
    }
}

impl Store {
    /// Cumulative work requested by command preparation, apart from B5
    /// judgment and judging replica counters.
    pub fn command_reads(&self) -> CommandReads {
        self.command_reads.snapshot()
    }

    /// Settle one command on this store's writer. The higher-ranked cut
    /// lifetime permits preparation to borrow the transaction without
    /// allowing the returned plan or detail to borrow it.
    pub fn settle_command<'a, P: FramePlan>(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        clock: Clock<'_>,
        prepare: impl for<'cut> FnOnce(CommandCut<'cut>) -> Result<Prepared<'a, P>>,
    ) -> Result<CommandSettlement> {
        self.begin_settlement()?;
        if repo != self.repo {
            return Ok(CommandSettlement::answer(Settlement::RepositoryMismatch));
        }
        let result = self.command_transaction(key, digest, clock, prepare);
        self.finish_write(result.map(WriteOutcome::Answer))
    }

    fn command_transaction<'a, P: FramePlan>(
        &mut self,
        key: RequestKey,
        digest: [u8; 32],
        clock: Clock<'_>,
        prepare: impl for<'cut> FnOnce(CommandCut<'cut>) -> Result<Prepared<'a, P>>,
    ) -> Result<CommandSettlement> {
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
            anchor_timer: self.anchor_timer.as_mut().map(std::cell::Cell::from_mut),
            #[cfg(feature = "testkit")]
            observations: &self.observations,
            #[cfg(feature = "store-metrics")]
            visible: None,
        };
        let mut engine = Engine::new(
            &txn,
            settings,
            &mut self.tree,
            &mut self.held,
            &mut self.hot,
        )?;
        let early = request_lookup(self.repo, key, digest, &engine.rows, Form::Command)?;
        let early = match early {
            Some(answer) => Some(answer),
            None if !super::identity::initialized(&engine.rows[Tab::DagLog])? => {
                Some(Settlement::NotInitialized)
            }
            None => None,
        };
        if let Some(answer) = early {
            drop(engine);
            abort(txn, savepoint)?;
            return Ok(CommandSettlement::answer(answer));
        }

        engine.trial = Some(TrialEffects::default());
        engine.capture_commit_info();
        #[cfg(feature = "testkit")]
        self.db.configure(&mut engine.rows);
        let cut = CommandCut::new(
            &engine.rows,
            &self.versions,
            &self.command_reads,
            #[cfg(feature = "testkit")]
            &self.observations,
        );
        let result = prepare(cut)
            .and_then(|prepared| run_prepared(&mut engine, &self.versions, clock, prepared));
        if let Ok(Judgment::Unrecorded(code)) = result {
            drop(engine);
            abort(txn, savepoint)?;
            return Ok(CommandSettlement::Unrecorded(code));
        }

        let retained = self.retained_delivery_bytes;
        let (answer, retained, replicas, info) = match result {
            Ok(Judgment::Record(outcome @ Terminal::Committed { .. })) => {
                let answer = write_command(
                    &mut engine.rows,
                    self.repo,
                    key,
                    digest,
                    &outcome,
                    clock,
                    #[cfg(feature = "testkit")]
                    &mut self.settlement_fault,
                )?;
                #[cfg(feature = "testkit")]
                let _info = Point::CommitInfoBegin.enter();
                let (retained, replicas, info) = engine.finish_settlement(clock, retained)?;
                (answer, retained, replicas, info)
            }
            other => {
                let effects = engine.trial.take().expect("command trial");
                let replicas = engine.discard_trial();
                pool = self.pool.clone();
                let restored = self.restore_trial(&mut txn, &savepoint, effects);
                // A storage error is the cause that stops the host: the store
                // is cleaned up as far as it can be, and a failure of that
                // does not replace it.
                let judgment = other?;
                let mut rows = restored?;
                match judgment {
                    Judgment::SignerFailed(error) => {
                        drop(rows);
                        abort(txn, savepoint)?;
                        return Ok(CommandSettlement::SignerFailed(error));
                    }
                    Judgment::Record(outcome) => {
                        let answer = write_command(
                            &mut rows,
                            self.repo,
                            key,
                            digest,
                            &outcome,
                            clock,
                            #[cfg(feature = "testkit")]
                            &mut self.settlement_fault,
                        )?;
                        (answer, retained, replicas, None)
                    }
                    Judgment::Unrecorded(_) => unreachable!("returned before restore"),
                }
            }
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
        self.active()?;
        self.publish_command_replicas(replicas);
        Ok(CommandSettlement::Settled {
            settlement: answer,
            commit: info,
        })
    }

    fn publish_command_replicas(&mut self, replicas: super::hot::ReturnedText) {
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::CommandHotPublish);
        self.hot.publish(replicas);
    }
}

#[cfg(feature = "testkit")]
thread_local! {
    static FORCE_PARKED: Cell<Option<OpId>> = const { Cell::new(None) };
}

#[cfg(feature = "testkit")]
use std::cell::Cell;

#[cfg(feature = "testkit")]
/// Inject a parked decision for one operation during a command trial.
pub fn with_command_parked<T>(id: OpId, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<OpId>);
    impl Drop for Reset {
        fn drop(&mut self) {
            FORCE_PARKED.set(self.0);
        }
    }
    let _reset = Reset(FORCE_PARKED.replace(Some(id)));
    run()
}

#[cfg(feature = "testkit")]
pub(super) fn forced_parked(id: OpId) -> bool {
    crate::store::crash::count_hook(|c| c.forced_parked += 1);
    FORCE_PARKED.get() == Some(id)
}

fn abort(txn: redb::WriteTransaction, savepoint: redb::Savepoint) -> Result<()> {
    drop(savepoint);
    txn.abort()?;
    #[cfg(feature = "testkit")]
    super::crash::ended();
    Ok(())
}

fn write_command(
    rows: &mut WriteRows<'_>,
    repo: RepoId,
    key: RequestKey,
    digest: [u8; 32],
    outcome: &Terminal<'_>,
    clock: Clock<'_>,
    #[cfg(feature = "testkit")] fault: &mut super::testkit::Fault,
) -> Result<Settlement> {
    use requests::{StreamedCommand, StreamedState};
    #[cfg(feature = "testkit")]
    let _phase = Point::ReceiptBegin.enter();
    let header = match outcome {
        Terminal::Committed {
            occurrences,
            detail,
        } => requests::write_streamed_command(
            rows,
            key,
            StreamedCommand {
                digest,
                received: clock(),
                form: Form::Command,
                state: StreamedState::Committed,
                detail,
            },
            occurrences.iter().map(|&(id, tag)| ReceiptOp {
                id,
                new: matches!(tag, Tag::New),
            }),
            #[cfg(feature = "testkit")]
            fault,
        )?,
        Terminal::Rejected {
            code,
            failing,
            detail,
        } => requests::write_streamed_command(
            rows,
            key,
            StreamedCommand {
                digest,
                received: clock(),
                form: Form::Command,
                state: StreamedState::Rejected {
                    code,
                    failing: *failing,
                },
                detail,
            },
            std::iter::empty(),
            #[cfg(feature = "testkit")]
            fault,
        )?,
    };
    settlement_answer(repo, key, header, None, rows)
}

#[allow(
    clippy::large_enum_variant,
    reason = "Single judgment with an owned detail and no extra heap allocation"
)]
enum Judgment<'a> {
    Record(Terminal<'a>),
    Unrecorded(Code),
    SignerFailed(DeviceSignError),
}

enum Terminal<'a> {
    Committed {
        occurrences: Vec<(OpId, Tag)>,
        detail: CommandDetail<'a>,
    },
    Rejected {
        code: String,
        failing: Option<Failing>,
        detail: CommandDetail<'a>,
    },
}

fn run_prepared<'a, P: FramePlan>(
    engine: &mut Engine<'_, '_>,
    versions: &Versions,
    clock: Clock<'_>,
    prepared: Prepared<'a, P>,
) -> Result<Judgment<'a>> {
    let outcome = match prepared {
        Prepared::Unrecorded(code) => {
            // S2 §1.5 rows 5 and 8a. Rows 3a, 4b and 4c are the writer's own
            // outcomes, and the other unrecorded codes are protocol or read
            // errors, never a command's.
            if !matches!(
                code,
                Code::CommandNeedsHostSession | Code::AuthorNotBound | Code::ClockUnavailable
            ) {
                return Err(StoreError::StoreCorrupt(
                    "code outside command environment refusals",
                ));
            }
            return Ok(Judgment::Unrecorded(code));
        }
        Prepared::Refused { code, detail } => {
            if !code.is_recorded() {
                return Err(StoreError::StoreCorrupt(
                    "unrecorded code as command refusal",
                ));
            }
            Terminal::Rejected {
                code: code.name().into(),
                failing: None,
                detail,
            }
        }
        Prepared::AlreadyAchieved => Terminal::Committed {
            occurrences: Vec::new(),
            detail: Detail::AlreadyAchieved.into(),
        },
        Prepared::Alias(change) => {
            match change {
                AliasChange::Put { name, branch } => {
                    engine.rows.put(
                        Tab::Aliases,
                        name.as_bytes(),
                        &super::bytes::value(&branch.0),
                    )?;
                }
                AliasChange::Remove(name) => engine.rows.remove(Tab::Aliases, name.as_bytes())?,
            }
            Terminal::Committed {
                occurrences: Vec::new(),
                detail: Detail::None.into(),
            }
        }
        Prepared::Plan { mut plan, detail } => {
            let mut trial = Trial::preflight(&engine.rows, &plan)?;
            #[cfg(feature = "testkit")]
            let _phase = Point::TrialBegin.enter();
            if let Some(error) = trial.run(engine, &mut plan, clock)? {
                return Ok(Judgment::SignerFailed(error));
            }
            trial.judge(&engine.rows, versions, detail)?
        }
    };
    Ok(Judgment::Record(outcome))
}

#[derive(Clone, Copy)]
enum Tag {
    Planned,
    New,
    Duplicate,
    Rejected,
    CopyRefused,
    Held(bool),
    Parked(bool),
}

struct Failure {
    index: usize,
    code: String,
}

struct Trial {
    grant: GrantCache,
    frame_bytes: u64,
    occurrences: Vec<(OpId, Tag)>,
    rejection: Option<Failure>,
}

impl Trial {
    fn preflight(rows: &WriteRows<'_>, plan: &impl FramePlan) -> Result<Self> {
        #[cfg(feature = "testkit")]
        let _phase = Point::CommandPreflightBegin.enter();
        let count = plan.frame_count();
        if count == 0 || u32::try_from(count).is_err() {
            return Err(StoreError::StoreCorrupt("command plan frame count"));
        }
        let mut frame_bytes = 0;
        let mut earlier = HashSet::with_capacity(count);
        let mut occurrences = Vec::with_capacity(count);
        let mut body = Vec::new();
        for index in 0..count {
            let op = plan.body(index)?;
            for dep in dependencies(&op) {
                if !earlier.contains(dep) && !rows.is_admitted(dep)? {
                    return Err(StoreError::StoreCorrupt("command plan dependency"));
                }
            }
            body = encode_reusing(&op, body);
            if body.len() > MAX_BODY_LEN {
                return Err(StoreError::StoreCorrupt("command plan body length"));
            }
            // At most u32::MAX bodies, each bounded by MAX_BODY_LEN.
            frame_bytes += (4 + body.len() + crate::SIGNATURE_LEN) as u64;
            let id = op_id(&body);
            plan.advance(id);
            earlier.insert(id);
            occurrences.push((id, Tag::Planned));
        }
        Ok(Self {
            grant: GrantCache::new(),
            frame_bytes,
            occurrences,
            rejection: None,
        })
    }

    fn run(
        &mut self,
        engine: &mut Engine<'_, '_>,
        plan: &mut impl FramePlan,
        clock: Clock<'_>,
    ) -> Result<Option<DeviceSignError>> {
        // Retain space for one body and frame across the pass. Regenerate
        // and check each body against preflight before asking for a signature.
        let mut body = Vec::new();
        let mut wire = Vec::new();
        for (index, (id, tag)) in self.occurrences.iter_mut().enumerate() {
            body = encode_reusing(&plan.body(index)?, body);
            if op_id(&body) != *id {
                return Err(StoreError::StoreCorrupt("command plan changed body"));
            }
            plan.advance(*id);
            #[cfg(feature = "testkit")]
            let sign = Point::SignBegin.enter();
            let signature = match plan.sign(index, &body) {
                Ok(signature) => signature,
                Err(error) => return Ok(Some(error)),
            };
            #[cfg(feature = "testkit")]
            super::crash::count_hook(|c| c.signatures += 1);
            #[cfg(feature = "testkit")]
            drop(sign);
            wire = frame_reusing(&body, &signature, wire);
            let parsed =
                parse_frame(&wire).map_err(|_| StoreError::StoreCorrupt("command frame"))?;
            let (_, response) =
                engine.deliver_with_grant(&wire, parsed, clock, Some(&self.grant))?;
            *tag = match response {
                Response::New(State::Admitted) => Tag::New,
                Response::Duplicate(State::Admitted) => Tag::Duplicate,
                Response::New(State::Held(_)) => Tag::Held(true),
                Response::Duplicate(State::Held(_)) => Tag::Held(false),
                Response::New(State::Parked) => Tag::Parked(true),
                Response::Duplicate(State::Parked) => Tag::Parked(false),
                Response::New(State::Rejected(reason))
                | Response::Duplicate(State::Rejected(reason)) => {
                    self.rejection.get_or_insert_with(|| Failure {
                        index,
                        code: reason.name().into(),
                    });
                    Tag::Rejected
                }
                Response::Rejected(error) | Response::CopyRefused(error) => {
                    self.rejection.get_or_insert_with(|| Failure {
                        index,
                        code: error.to_string(),
                    });
                    if matches!(response, Response::CopyRefused(_)) {
                        Tag::CopyRefused
                    } else {
                        Tag::Rejected
                    }
                }
            };
        }
        Ok(None)
    }

    fn judge<'a>(
        mut self,
        rows: &WriteRows<'_>,
        versions: &Versions,
        detail: CommandDetail<'a>,
    ) -> Result<Terminal<'a>> {
        let mut hold = None;
        let mut parked = Vec::new();
        for (index, (id, tag)) in self.occurrences.iter_mut().enumerate() {
            let (Tag::Held(new) | Tag::Parked(new)) = *tag else {
                continue;
            };
            let record = rows
                .record(id)?
                .ok_or(StoreError::StoreCorrupt("command trial op"))?;
            match record.state {
                State::Admitted => *tag = if new { Tag::New } else { Tag::Duplicate },
                State::Rejected(reason) => {
                    if self.rejection.as_ref().is_none_or(|f| index < f.index) {
                        self.rejection = Some(Failure {
                            index,
                            code: reason.name().into(),
                        });
                    }
                    *tag = Tag::Rejected;
                }
                State::Held(reason) => {
                    hold.get_or_insert((index, reason));
                    *tag = Tag::Held(new);
                }
                State::Parked => {
                    parked.push(*id);
                    *tag = Tag::Parked(new);
                }
            }
        }
        if !parked.is_empty() {
            self.check_parking(rows, versions, parked)?;
        }
        let failure = self.rejection.or_else(|| {
            hold.map(|(index, reason)| Failure {
                index,
                code: Hold::name(reason).into(),
            })
        });
        if let Some(Failure { index, code }) = failure {
            return Ok(Terminal::Rejected {
                code,
                failing: Some(Failing {
                    index: index as u32,
                    op: Some(self.occurrences[index].0),
                }),
                detail: Detail::None.into(),
            });
        }
        if self
            .occurrences
            .iter()
            .any(|(_, tag)| !matches!(tag, Tag::New | Tag::Duplicate))
        {
            return Err(StoreError::StoreCorrupt("command did not settle"));
        }
        Ok(Terminal::Committed {
            occurrences: self.occurrences,
            detail,
        })
    }

    fn check_parking(
        &self,
        rows: &WriteRows<'_>,
        versions: &Versions,
        parked: Vec<OpId>,
    ) -> Result<()> {
        let failed: HashSet<_> = self
            .occurrences
            .iter()
            .filter(|(_, tag)| matches!(tag, Tag::Rejected | Tag::CopyRefused))
            .map(|(id, _)| *id)
            .collect();
        let mut explained = HashSet::new();
        for id in parked {
            if explained.contains(&id) {
                continue;
            }
            let record = rows
                .record(&id)?
                .ok_or(StoreError::StoreCorrupt("parked command op"))?;
            let frame = rows.frame(&id, &record)?;
            let decoded = decode_kept(versions, frame.value())?;
            if decoded.id != id {
                return Err(StoreError::StoreCorrupt("parked command OpId"));
            }
            let mut unsatisfied = false;
            for dep in dependencies(&decoded.op) {
                match rows.record(dep)?.map(|row| row.state) {
                    Some(State::Admitted) => {}
                    Some(State::Held(_) | State::Rejected(_)) => {
                        return Err(StoreError::StoreCorrupt(
                            "command parked behind terminal judgment",
                        ));
                    }
                    Some(State::Parked) | None => {
                        unsatisfied = true;
                        if !failed.contains(dep) && !explained.contains(dep) {
                            // Preflight makes every unsatisfied dependency an earlier
                            // built op. An absent one was rejected or copy-refused,
                            // and build order already checked every parked one.
                            return Err(StoreError::StoreCorrupt("unexplained command parking"));
                        }
                    }
                }
            }
            if !unsatisfied {
                return Err(StoreError::StoreCorrupt(
                    "command parked with admitted dependencies",
                ));
            }
            explained.insert(id);
        }
        Ok(())
    }
}
