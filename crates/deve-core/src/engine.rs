//! The repository's single writer and its product read handle.

use crate::cache::{Loads, ViewWork, Views};
use crate::{CommandAnswer, CommandError, DeviceSigner, Session, command};
#[cfg(feature = "testkit")]
use crate::{Scope, Subscription};
use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{
    Clock, CommandSettlement, CommitInfo, DeliverySlice, DeliverySliceLimits, Prepared, Reader,
    Result, Settlement, Store,
};
#[cfg(feature = "testkit")]
use deve_ledger::store::{CommandCut, FramePlan};
#[cfg(feature = "testkit")]
use deve_model::BranchId;
use deve_model::RepoId;
use deve_model::{
    SignerKey,
    code::Code,
    request::{RequestForm, RequestV1},
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Repository identity, local instance and readable formats.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepoStatus {
    /// Repository pin.
    pub repo: RepoId,
    /// Canonical store directory of this instance.
    pub directory: PathBuf,
    /// Whether at least one operation has been admitted.
    pub initialized: bool,
    /// Supported rules versions in increasing order.
    pub readable_versions: Vec<u16>,
}

type AgentKeys = dyn Fn(SignerKey) -> Option<Box<dyn DeviceSigner>> + Send;

fn held(keys: &AgentKeys, key: SignerKey) -> Option<Box<dyn DeviceSigner>> {
    keys(key).filter(|signer| signer.public_key() == key)
}

/// Owns the only writer and its caches.
pub struct Engine {
    pub(crate) reader: Reader,
    pub(crate) views: Views,
    pub(crate) store: Store,
    pub(crate) folder: Option<crate::folder::Notify>,
    pub(crate) edit_limits: command::EditLimits,
    pub(crate) signer: Box<dyn DeviceSigner + Send>,
    agents: Box<AgentKeys>,
    pub(crate) clock: Box<dyn Fn() -> Option<u64> + Send + Sync>,
    directory: PathBuf,
    #[cfg(feature = "testkit")]
    skip_commit_info: bool,
    #[cfg(feature = "testkit")]
    fail_next_diff_check: bool,
    /// Stream pages that offered a step a commit recorded.
    #[cfg(feature = "testkit")]
    pub(crate) recorded_served: u64,
    #[cfg(feature = "testkit")]
    pub(crate) spoil_record: bool,
}

impl Engine {
    /// Takes ownership of an open store. Supply the same directory that was
    /// used to open it. The view budget is in bytes.
    pub fn new(
        store: Store,
        directory: &Path,
        view_budget: u64,
        signer: Box<dyn DeviceSigner + Send>,
        clock: Box<dyn Fn() -> Option<u64> + Send + Sync>,
    ) -> Result<Self> {
        let directory = directory.canonicalize()?;
        let reader = store.reader();
        let views = Views::new(&reader, view_budget)?;
        Ok(Self {
            folder: None,
            edit_limits: command::EditLimits::default(),
            reader,
            store,
            signer,
            agents: Box::new(|_| None),
            clock,
            views,
            directory,
            #[cfg(feature = "testkit")]
            skip_commit_info: false,
            #[cfg(feature = "testkit")]
            fail_next_diff_check: false,
            #[cfg(feature = "testkit")]
            recorded_served: 0,
            #[cfg(feature = "testkit")]
            spoil_record: false,
        })
    }

    pub(crate) fn after_commit(&mut self, commit: Option<&CommitInfo>) -> Result<()> {
        let Some(commit) = commit else { return Ok(()) };
        #[cfg(feature = "testkit")]
        if std::mem::take(&mut self.skip_commit_info) {
            self.views.miss(commit);
            return Ok(());
        }
        #[cfg(feature = "testkit")]
        let _events = crate::Point::EventsBegin.enter();
        let tip = self.views.tip();
        if let Err(error) = self.update_views(commit) {
            // Covers all reads in Views::update, including the live cut,
            // delivery proofs and placements outside replica updates, and
            // the steps kept from it.
            self.reader.stop_after_commit_error(&error);
            self.views.clear();
            // No view holds the failed commit: the tip stays before it.
            self.views.restore_tip(tip);
            return Err(error);
        }
        Ok(())
    }

    /// Publish only after the entire commit and all recorded steps succeed.
    fn update_views(&mut self, commit: &CommitInfo) -> Result<()> {
        let mut tree = None;
        let update = self.views.update(&self.reader, commit, |changes| {
            tree = self.folder.as_ref().and_then(|f| f.tree_ids(changes));
        })?;
        for record in update.recorded {
            self.keep_step(record)?;
        }
        if let Some(folder) = &self.folder {
            folder.send(commit, update.reset, tree);
        }
        self.views
            .interest
            .publish(commit, update.reset, update.views);
        Ok(())
    }

    /// Testkit: subscribes to future commit boundaries and changes of the given
    /// view. The product pulls them with [`Engine::stream_page`].
    #[cfg(feature = "testkit")]
    pub fn subscribe(&mut self, branch: BranchId, scope: Scope) -> Result<Subscription> {
        self.reader.initialized()?;
        Ok(self.views.subscribe(branch, scope))
    }

    /// Views read from the log since the counters were last taken: what a
    /// caller compares to see that a read had to replay.
    pub fn view_loads(&self) -> u64 {
        self.views.loads()
    }

    /// Returns and resets work counters for the view replicas.
    pub fn take_view_work(&mut self) -> ViewWork {
        self.views.take_work()
    }

    /// The repository pin, instance, initialization state and readable rules.
    pub fn repo_status(&self) -> Result<RepoStatus> {
        Ok(RepoStatus {
            repo: self.reader.repo(),
            directory: self.directory.clone(),
            initialized: self.reader.initialized()?,
            readable_versions: self.store.supported_versions().to_vec(),
        })
    }

    /// Register the writer's single nonblocking rights-change signal.
    /// It also fires on commits without admissions, before stream publication.
    pub fn watch_rights(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        self.store.watch_rights(notify);
    }

    /// Unknown means sync cannot proceed. Local signing still uses admitted rights.
    pub fn waiting_revocations(
        &self,
        grant: deve_model::OpId,
    ) -> Result<Option<Vec<deve_model::OpId>>> {
        self.store.waiting_revocations(grant)
    }

    /// Consume one prefix. Publish views only for actual admissions.
    pub fn deliver_peer_slice(
        &mut self,
        frames: &[deve_ledger::store::PeerFrame<'_>],
        caps: deve_ledger::store::Pending,
        limits: DeliverySliceLimits,
    ) -> Result<deve_ledger::store::PeerSlice> {
        let slice = self
            .store
            .deliver_peer_slice(frames, caps, limits, &*self.clock)?;
        self.after_commit(slice.commit.as_ref())?;
        Ok(slice)
    }

    /// Delivers one product slice on the writer.
    pub fn deliver_product_slice(
        &mut self,
        frames: &[&[u8]],
        limits: DeliverySliceLimits,
        clock: Clock<'_>,
    ) -> Result<DeliverySlice> {
        let slice = self.store.deliver_product_slice(frames, limits, clock)?;
        self.after_commit(slice.commit.as_ref())?;
        Ok(slice)
    }

    /// Enables timing of anchor frontier checks on this engine. Off by default.
    pub fn time_anchor_checks(&mut self, now: fn() -> Instant) {
        self.store.time_anchor_checks(now);
    }

    /// Total check time in the last settlement, including wake-ups and rolled-back
    /// trials. Returns None if timing is disabled or no check ran.
    pub fn anchor_check_time(&self) -> Option<Duration> {
        self.store.anchor_check_time()
    }

    /// Settles a signed entry.
    pub fn settle_entry(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        frames: &[&[u8]],
        clock: Clock<'_>,
    ) -> Result<Settlement> {
        let (settlement, commit) = self
            .store
            .settle_entry_with_commit(key, repo, digest, frames, clock)?;
        self.after_commit(commit.as_ref())?;
        Ok(settlement)
    }

    /// How to open one agent key held by this host. The default holds none.
    /// A lookup must reflect the current device directory, including removals.
    pub fn set_agent_keys(
        &mut self,
        lookup: impl Fn(SignerKey) -> Option<Box<dyn DeviceSigner>> + Send + 'static,
    ) {
        self.agents = Box::new(lookup);
    }

    /// Freeze the author now. The caller has already checked the proof of
    /// possession for a key other than the host's. Such a key can have an
    /// author only if the host also holds it as an agent key (D150).
    pub fn open_session(&self, key: SignerKey) -> Result<Session> {
        let host = self.signer.public_key();
        let agent = key != host && held(&self.agents, key).is_some();
        let author = if agent {
            self.store.agent_author(key)?
        } else {
            self.store.identity_author(key)?.session_author(host, key)
        };
        Ok(Session { key, author, agent })
    }

    /// Whether `doc.edit` accepts a whole text. It follows the diff limits:
    /// true for the signed limits installed by [`Engine::new`]. The host
    /// copies this answer into
    /// the wire layer at start, and [`Engine::command`] refuses a whole text
    /// when it is false whatever the wire layer let through.
    pub fn accepts_whole_text(&self) -> bool {
        self.edit_limits.diff.is_some()
    }

    /// Checks fields before consulting the writer. The injected clock returns
    /// Unix milliseconds, or None if this host has no usable wall clock.
    pub fn command(
        &mut self,
        session: &Session,
        request_id: [u8; 16],
        request: &RequestV1<'_>,
    ) -> std::result::Result<CommandAnswer, CommandError> {
        let RequestForm::Command(method) = &request.form else {
            return Err(CommandError::SignedEntry);
        };
        #[cfg(feature = "testkit")]
        if let deve_model::request::Command::DocEdit { .. } = method.command() {
            command::clear_splices();
        }
        if let Err(error) = method.command().fields(self.edit_limits.diff.is_some()) {
            return Ok(CommandAnswer::FieldError(error));
        }
        let builder = command::Builder::for_method(method.command());
        let now = (self.clock)();
        let key = RequestKey {
            creating_key: session.key,
            request_id,
        };
        let mut defect = None;
        let mut kept = None;
        // The plan borrows its signer until settlement ends. Open an agent
        // key only for a new command, after deduplication and at this cut.
        let mut agent = None;
        let settlement =
            self.store
                .settle_command(key, request.repo, request.digest(), &|| now, |cut| {
                    let signer: &dyn DeviceSigner = if session.agent {
                        if matches!(builder, command::Builder::Alias { .. }) {
                            return Ok(Prepared::Unrecorded(Code::CommandNeedsHostSession));
                        }
                        if session.author.is_none()
                            || cut.agent_author(session.key)? != session.author
                        {
                            return Ok(Prepared::Unrecorded(Code::AuthorNotBound));
                        }
                        let Some(key) = held(&self.agents, session.key) else {
                            return Ok(Prepared::Unrecorded(Code::AuthorNotBound));
                        };
                        &**agent.insert(key)
                    } else {
                        self.signer.as_ref()
                    };
                    let loads = Loads::default();
                    let prepared = builder.prepare(
                        &cut,
                        &self.views,
                        &loads,
                        command::Call {
                            limits: self.edit_limits,
                            #[cfg(feature = "testkit")]
                            fail_next_diff_check: &mut self.fail_next_diff_check,
                            signer,
                            session: *session,
                            author: method.author(),
                            repo: request.repo,
                            now,
                        },
                        &mut defect,
                    );
                    // Only views the cache will keep outlive `prepare`.
                    kept = Some(loads.kept());
                    prepared
                })?;
        if let Some(defect) = defect {
            return Err(CommandError::BuilderDefect(defect.0));
        }
        // Every answer that reaches here changed nothing before this
        // commit, whose update then advances the views kept at its cut.
        if let Some(kept) = kept {
            self.views.keep(kept);
        }
        Ok(CommandAnswer::Settled(self.finish_command(settlement)?))
    }

    /// Settles a command prepared by the caller at the store's writer cut. It
    /// skips every check [`Engine::command`] makes, so only tests may have it.
    #[cfg(feature = "testkit")]
    pub fn settle_command<'a, P: FramePlan>(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        clock: Clock<'_>,
        prepare: impl for<'cut> FnOnce(CommandCut<'cut>) -> Result<Prepared<'a, P>>,
    ) -> Result<CommandSettlement> {
        let settlement = self
            .store
            .settle_command(key, repo, digest, clock, prepare)?;
        self.finish_command(settlement)
    }

    fn finish_command(&mut self, settlement: CommandSettlement) -> Result<CommandSettlement> {
        if let CommandSettlement::Settled { commit, .. } = &settlement {
            self.after_commit(commit.as_ref())?;
        }
        Ok(settlement)
    }

    /// Rebuilds derived tables from the committed ledger.
    pub fn rebuild_derived(&mut self) -> Result<()> {
        self.store.rebuild_derived()?;
        if let Err(error) = self.views.rebuilt(&self.reader) {
            self.reader.stop_after_commit_error(&error);
            return Err(error);
        }
        Ok(())
    }

    /// Use the process-wide allowances. The live MAIN tree remains local.
    pub fn share_caches(
        &mut self,
        views: deve_ledger::store::Share,
        replicas: deve_ledger::store::Share,
    ) {
        self.views.share(views);
        self.store.share_replicas(replicas);
    }

    /// Voluntary eviction on this writer only. This has no effect on a commit.
    pub fn trim_caches(&mut self, views: u64, replicas: u64) {
        self.views.trim(views);
        self.store.trim_replicas(replicas);
    }

    /// Closes the repository after in-flight readers drain.
    pub fn close(self) -> Result<()> {
        self.store.close()
    }
}

#[cfg(feature = "testkit")]
impl Engine {
    /// Replace the device for subsequent commands.
    pub fn test_set_signer(&mut self, signer: Box<dyn DeviceSigner + Send>) {
        self.signer = signer;
    }

    /// Construct an engine with experimental whole-draft thresholds.
    pub fn with_diff_limits(
        store: Store,
        directory: &Path,
        view_budget: u64,
        signer: Box<dyn DeviceSigner + Send>,
        clock: Box<dyn Fn() -> Option<u64> + Send + Sync>,
        limits: crate::diff::DiffLimits,
    ) -> Result<Self> {
        let mut engine = Self::new(store, directory, view_budget, signer, clock)?;
        engine.edit_limits.diff = Some(limits);
        Ok(engine)
    }

    /// Exercise the pre-v1 field refusal without changing product defaults.
    pub fn test_disable_whole_text(&mut self) {
        self.edit_limits.diff = None;
    }

    /// Test seam: make the next whole-text edit to reach the builder's
    /// diff check fail with [`CommandError::BuilderDefect`].
    pub fn test_fail_next_diff_check(&mut self) {
        self.fail_next_diff_check = true;
    }

    /// Lower the encoded body limit for D50 and G9 tests.
    pub fn test_set_chunk_bound(&mut self, bytes: usize) {
        self.edit_limits.body = bytes.min(deve_ledger::MAX_BODY_LEN);
    }

    /// Set this engine's frontier scratch limit and return the old value.
    pub fn test_set_frontier_budget(&mut self, bytes: usize) -> usize {
        self.store.test_set_frontier_budget(bytes)
    }

    /// Lower the coverage probes after which a control walks its base.
    pub fn test_set_probe_bound(&mut self, probes: usize) {
        self.edit_limits.probes = probes;
    }

    /// Take and reset the store's A3 counters. Enable Options::a3_counting at open.
    pub fn test_take_a3_counters(&self) -> deve_ledger::store::Counters {
        self.store.take_a3_counters()
    }

    /// The tree entries the wide pages of this thread have read since last
    /// taken.
    pub fn test_take_tree_entries(&self) -> u64 {
        crate::wide::take_entries()
    }

    /// Snapshot the resident view charges without touching LRU order.
    pub fn test_cache_charges(&self) -> crate::CacheCharges {
        self.views.charges()
    }

    /// Replace the clock for subsequent commands.
    pub fn test_set_clock(&mut self, clock: Box<dyn Fn() -> Option<u64> + Send + Sync>) {
        self.clock = clock;
    }

    /// Interrupt the next settlement at the named writer boundary.
    pub fn fail_settlement_at(&mut self, fault: deve_ledger::store::SettlementFault) {
        self.store.fail_settlement_at(fault);
    }

    /// Test whether this view is resident, and inspect its proof and rope presence.
    pub fn test_cache_state(
        &self,
        branch: BranchId,
        scope: Scope,
    ) -> Option<(
        deve_ledger::store::DeliveryPosition,
        deve_model::Frontier,
        bool,
    )> {
        self.views.cache_state(branch, scope)
    }

    /// Skip applying the next admission commit to simulate missing commit info.
    pub fn test_skip_next_commit_info(&mut self) {
        self.skip_commit_info = true;
    }

    /// Record the splices of later `doc.edit`s on this thread, for
    /// [`Self::test_take_splices`]. Unarmed, edits only count the hook.
    pub fn test_arm_splices(&mut self) {
        crate::command::arm_splices();
    }

    /// Take the splices the last `doc.edit` on this thread reached after the
    /// diff and the slide: index, position, length, last start, text. `None` if
    /// it was refused before them, or if recording is not armed.
    pub fn test_take_splices(&mut self) -> Option<crate::command::Normalized> {
        crate::command::NORMALIZED.take()
    }

    /// Views that commands on this thread loaded and that are still alive
    /// outside the view cache.
    pub fn test_command_views_held() -> usize {
        crate::cache::held()
    }

    /// Index reads made at the writer's cuts so far.
    pub fn test_command_reads(&self) -> deve_ledger::store::CommandReads {
        self.store.command_reads()
    }

    /// Access the underlying store for row-deletion fixtures.
    pub fn test_store(&mut self) -> &mut Store {
        &mut self.store
    }

    /// Remove one admitted history key for a corruption fixture.
    pub fn test_delete_history(&mut self, id: deve_model::OpId) -> Result<()> {
        let (key, _) = self
            .store
            .table_rows("history_order")?
            .into_iter()
            .find(|(key, _)| key[41..] == id.0)
            .expect("history fixture");
        self.store.test_edit_raw_row("history_order", &key, None)
    }

    /// Exposes the store reader for comparison with trusted cold replay.
    pub fn test_reader(&self) -> Reader {
        self.reader.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceSignError;
    use deve_ledger::{Descriptor, public_key, repo_id};

    struct UnusedSigner;
    impl DeviceSigner for UnusedSigner {
        fn public_key(&self) -> SignerKey {
            unreachable!()
        }
        fn sign_op_body(&self, _: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
            unreachable!()
        }
    }

    #[test]
    fn whole_text_requires_diff_limits() {
        let dir = tempfile::tempdir().unwrap();
        let descriptor = Descriptor {
            root_key: public_key(&[1; 32]),
            nonce: [0; 16],
        };
        let repo = repo_id(&descriptor.root_key, &descriptor.nonce);
        let clock = || Some(0);
        let store =
            Store::create(dir.path(), &descriptor, repo, Default::default(), &clock).unwrap();
        let mut engine = Engine::new(
            store,
            dir.path(),
            0,
            Box::new(UnusedSigner),
            Box::new(clock),
        )
        .unwrap();
        assert_eq!(engine.edit_limits.diff, Some(crate::diff::DiffLimits::V1));
        assert!(engine.accepts_whole_text());
        engine.test_disable_whole_text();
        assert!(!engine.accepts_whole_text());
    }
}
