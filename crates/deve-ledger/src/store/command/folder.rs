//! S1 §§2,5. Reuse the command trial, including its checks, wakeups,
//! signing, replica rollback and delivery, without ever making a request.

use super::{Engine, FramePlan, Settings, Terminal, Trial, TrialEffects, abort};
use crate::store::{
    Clock, CommandCut, Result, Store, StoreError, WriteOutcome,
    folder::{Changes, Outcome, View, Write},
    immediate,
};

impl Store {
    /// Decide and apply one short job. The caller has already finished
    /// all filesystem work. No cut or table handle can escape prepare.
    pub fn write_folder<P: FramePlan, T>(
        &mut self,
        clock: Clock<'_>,
        prepare: impl FnOnce(CommandCut<'_>, &View, &mut Changes) -> Result<Write<P, T>>,
    ) -> Result<Outcome<T>> {
        self.begin_settlement()?;
        let result = self.folder_transaction(clock, prepare);
        self.finish_write(result.map(WriteOutcome::Answer))?
    }

    fn folder_transaction<P: FramePlan, T>(
        &mut self,
        clock: Clock<'_>,
        prepare: impl FnOnce(CommandCut<'_>, &View, &mut Changes) -> Result<Write<P, T>>,
    ) -> Result<Result<Outcome<T>>> {
        use redb::ReadableDatabase;
        #[cfg(feature = "testkit")]
        crate::store::crash::begin();
        let mut txn = immediate(&self.db)?;
        let savepoint = txn.ephemeral_savepoint()?;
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
        #[cfg(feature = "testkit")]
        self.db.configure(&mut engine.rows);
        let cut = CommandCut::new(
            &engine.rows,
            &self.versions,
            &self.command_reads,
            #[cfg(feature = "testkit")]
            &self.observations,
        );
        let mut changes = Changes::default();
        // The writer is exclusive. Both views see the same pre-state.
        // Validate and stage local bytes *before* touching the in-memory
        // replicas. Only this region can return a nonfatal folder error.
        let prepared = (|| {
            let local = View::open(&self.db.begin_read()?)?;
            let decision = prepare(cut, &local, &mut changes)?;
            if let Write::Entry { plan, .. } = &decision {
                if changes.empty() {
                    return Err(StoreError::FolderRefused("entry without folder records"));
                }
                let count = plan.frame_count();
                if count == 0 || u32::try_from(count).is_err() {
                    return Err(StoreError::FolderRefused("invalid folder entry count"));
                }
                if !crate::store::identity::initialized(&engine.rows[super::Tab::DagLog])? {
                    return Err(StoreError::FolderRefused("folder entry without grant"));
                }
            }
            if !matches!(decision, Write::Skip(_)) {
                changes.apply(&txn, local.exists())?;
            }
            Ok(decision)
        })();
        let decision = match prepared {
            Err(error) if error.is_folder_error() => {
                drop(engine);
                abort(txn, savepoint)?;
                return Ok(Err(error));
            }
            result => result?,
        };
        let retained = self.retained_delivery_bytes;
        let (value, retained, replicas, commit) = match decision {
            Write::Skip(value) => {
                drop(engine);
                abort(txn, savepoint)?;
                return Ok(Ok(Outcome::Done(value, None)));
            }
            Write::Rows(value) => {
                drop(engine);
                (value, retained, Default::default(), None)
            }
            Write::Entry {
                mut plan,
                frame_budget,
                value,
            } => {
                let mut trial = Trial::preflight(&engine.rows, &plan)?;
                if trial.frame_bytes > frame_budget {
                    drop(engine);
                    abort(txn, savepoint)?;
                    return Ok(Ok(Outcome::NoSpace));
                }
                engine.trial = Some(TrialEffects::default());
                engine
                    .rows
                    .begin_edit(trial.occurrences.len(), self.cache_bytes);
                engine.capture_commit_info();
                let failure = match trial.run(&mut engine, &mut plan, clock)? {
                    Some(error) => Some(Outcome::SignerFailed(error)),
                    None => match trial.judge(
                        &engine.rows,
                        &self.versions,
                        super::Detail::None.into(),
                    )? {
                        Terminal::Committed { .. } => None,
                        Terminal::Rejected { code, .. } => Some(Outcome::Rejected(code)),
                    },
                };
                if let Some(failure) = failure {
                    let effects = engine.trial.take().expect("folder trial");
                    let replicas = engine.discard_trial();
                    drop(self.restore_trial(&mut txn, &savepoint, effects)?);
                    abort(txn, savepoint)?;
                    self.publish_command_replicas(replicas);
                    return Ok(Ok(failure));
                }
                engine.rows.flush_edit()?;
                let (retained, replicas, commit) = engine.finish_settlement(clock, retained)?;
                (value, retained, replicas, commit)
            }
        };
        drop(savepoint);
        #[cfg(feature = "testkit")]
        {
            self.settlement_fault.before_commit(&self.io)?;
            crate::store::crash::content(crate::store::CrashContent::Folder, clock);
        }
        crate::store::commit(txn)?;
        #[cfg(feature = "testkit")]
        self.settlement_fault
            .check(crate::store::SettlementFault::AfterCommit)?;
        self.publish_pool(pool);
        self.retained_delivery_bytes = retained;
        self.active()?;
        self.publish_command_replicas(replicas);
        Ok(Ok(Outcome::Done(value, commit)))
    }
}
