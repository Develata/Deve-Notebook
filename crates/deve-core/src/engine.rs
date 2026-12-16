//! The repository's single writer and its product read handle.

use crate::cache::{ViewWork, Views};
use crate::{Scope, Subscription};
use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{
    Clock, CommandCut, CommandSettlement, CommitInfo, DeliverySlice, DeliverySliceLimits,
    FramePlan, Prepared, Reader, Result, Settlement, Store, StoreError,
};
use deve_model::{BranchId, RepoId};
use std::path::{Path, PathBuf};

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

/// Owns the only writer and its caches.
pub struct Engine {
    pub(crate) reader: Reader,
    pub(crate) views: Views,
    store: Store,
    directory: PathBuf,
    post_commit_failed: bool,
    #[cfg(feature = "testkit")]
    skip_commit_info: bool,
}

impl Engine {
    /// Takes ownership of an open store. Supply the same directory that was
    /// used to open it. The view budget is in bytes.
    pub fn new(store: Store, directory: &Path, view_budget: u64) -> Result<Self> {
        let directory = directory.canonicalize()?;
        let reader = store.reader();
        let views = Views::new(&reader, view_budget)?;
        Ok(Self {
            reader,
            store,
            views,
            directory,
            post_commit_failed: false,
            #[cfg(feature = "testkit")]
            skip_commit_info: false,
        })
    }

    pub(crate) fn active(&self) -> Result<()> {
        if self.post_commit_failed {
            return Err(StoreError::StoreStopped);
        }
        Ok(())
    }

    fn after_commit(&mut self, commit: Option<&CommitInfo>) -> Result<()> {
        let Some(commit) = commit else { return Ok(()) };
        #[cfg(feature = "testkit")]
        if std::mem::take(&mut self.skip_commit_info) {
            self.views.miss(commit);
            return Ok(());
        }
        let events = match self.views.update(&self.reader, commit) {
            Ok(events) => events,
            Err(error) => {
                self.post_commit_failed = true;
                self.views.clear();
                return Err(error);
            }
        };
        self.views.interest.publish(events);
        Ok(())
    }

    /// Subscribes to future commit boundaries and changes of the given view.
    pub fn subscribe(&mut self, branch: BranchId, scope: Scope) -> Result<Subscription> {
        self.active()?;
        self.reader.initialized()?;
        Ok(self.views.subscribe(branch, scope))
    }

    /// Returns and resets work counters for the view replicas.
    pub fn take_view_work(&mut self) -> ViewWork {
        self.views.take_work()
    }

    /// The repository pin, instance, initialization state and readable rules.
    pub fn repo_status(&self) -> Result<RepoStatus> {
        self.active()?;
        Ok(RepoStatus {
            repo: self.reader.repo(),
            directory: self.directory.clone(),
            initialized: self.reader.initialized()?,
            readable_versions: self.store.supported_versions().to_vec(),
        })
    }

    /// Delivers one product slice on the writer.
    pub fn deliver_product_slice(
        &mut self,
        frames: &[&[u8]],
        limits: DeliverySliceLimits,
        clock: Clock<'_>,
    ) -> Result<DeliverySlice> {
        self.active()?;
        let slice = self.store.deliver_product_slice(frames, limits, clock)?;
        self.after_commit(slice.commit.as_ref())?;
        Ok(slice)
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
        self.active()?;
        let (settlement, commit) = self
            .store
            .settle_entry_with_commit(key, repo, digest, frames, clock)?;
        self.after_commit(commit.as_ref())?;
        Ok(settlement)
    }

    /// Settles a command prepared at the store's writer cut.
    pub fn settle_command<'a, P: FramePlan>(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        digest: [u8; 32],
        clock: Clock<'_>,
        prepare: impl for<'cut> FnOnce(CommandCut<'cut>) -> Result<Prepared<'a, P>>,
    ) -> Result<CommandSettlement> {
        self.active()?;
        let settlement = self
            .store
            .settle_command(key, repo, digest, clock, prepare)?;
        if let CommandSettlement::Settled { commit, .. } = &settlement {
            self.after_commit(commit.as_ref())?;
        }
        Ok(settlement)
    }

    /// Rebuilds derived tables from the committed ledger.
    pub fn rebuild_derived(&mut self) -> Result<()> {
        self.active()?;
        self.store.rebuild_derived()?;
        let result = self.views.rebuilt(&self.reader);
        self.post_commit_failed = result.is_err();
        result
    }

    /// Closes the repository after in-flight readers drain.
    pub fn close(self) -> Result<()> {
        self.store.close()
    }
}

#[cfg(feature = "testkit")]
impl Engine {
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

    /// Exposes the store reader for comparison with trusted cold replay.
    pub fn test_reader(&self) -> Reader {
        self.reader.clone()
    }
}
