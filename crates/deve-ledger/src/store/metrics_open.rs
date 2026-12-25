//! Scoped timings on the ordinary Store::open path.

use super::{Clock, Options, Result, Store, immediate};
use deve_model::RepoId;
use redb::ReadableTable;
use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

/// Open phases in execution order. The remainder covers checks and handle
/// construction outside the explicit phase boundaries.
#[derive(Default)]
pub struct OpenProfile {
    /// Total time through the ordinary open call.
    pub total: Duration,
    /// Publication lock and the preliminary database lock probe.
    pub lock: Duration,
    /// redb builder open and allocator load or repair.
    pub redb: Duration,
    /// Store binding, tables, limits and primary frame-count check.
    pub primary: Duration,
    /// The I4 frame-count check, included in primary.
    pub frame_count: Duration,
    /// I4's operation, DAG log and pending row counts.
    pub primary_counts: [u64; 3],
    /// Trusted replay of the tree.
    pub tree: Duration,
    /// Holds and retained delivery scan.
    pub scans: Duration,
    /// Full-repair callback invocations.
    pub repair_callbacks: u64,
}

thread_local! {
    static PROFILE: RefCell<Option<OpenProfile>> = const { RefCell::new(None) };
}

pub(super) fn timed<T>(phase: fn(&mut OpenProfile) -> &mut Duration, run: impl FnOnce() -> T) -> T {
    #[cfg(feature = "testkit")]
    crate::store::crash::count_hook(|c| c.metrics_open_timed += 1);
    if PROFILE.with_borrow(Option::is_none) {
        return run();
    }
    let start = Instant::now();
    let result = run();
    PROFILE.with_borrow_mut(|profile| *phase(profile.as_mut().unwrap()) += start.elapsed());
    result
}

pub(super) fn configure(builder: &mut redb::Builder) {
    #[cfg(feature = "testkit")]
    crate::store::crash::count_hook(|c| c.metrics_open_configure += 1);
    if PROFILE.with_borrow(Option::is_some) {
        builder.set_repair_callback(|_| {
            PROFILE.with_borrow_mut(|o| o.as_mut().unwrap().repair_callbacks += 1)
        });
    }
}

pub(super) fn primary_counts(ops: u64, dag_log: u64, pending: u64) {
    #[cfg(feature = "testkit")]
    crate::store::crash::count_hook(|c| c.metrics_open_primary_counts += 1);
    PROFILE.with_borrow_mut(|profile| {
        if let Some(p) = profile {
            p.primary_counts = [ops, dag_log, pending];
        }
    });
}

impl Store {
    /// Opens through the ordinary production path and returns its phase timings.
    pub fn metrics_open(
        path: &Path,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<(Self, OpenProfile)> {
        struct Restore(Option<OpenProfile>);
        impl Drop for Restore {
            fn drop(&mut self) {
                PROFILE.replace(self.0.take());
            }
        }
        let _restore = Restore(PROFILE.replace(Some(OpenProfile::default())));
        let start = Instant::now();
        let store = Self::open(path, pin, options, clock)?;
        let mut profile = PROFILE.take().unwrap();
        profile.total = start.elapsed();
        Ok((store, profile))
    }

    /// Prepares a committed allocator checkpoint in a disposable store for K6.
    /// Re-inserts the identical schema value to ensure both modes commit work.
    pub fn metrics_checkpoint(&mut self, quick: bool) -> Result<()> {
        let mut txn = immediate(&self.db)?;
        txn.set_quick_repair(quick);
        {
            let mut table = txn.open_table(super::disk::Tab::Meta.definition())?;
            let value = table
                .get(b"schema".as_slice())?
                .ok_or(super::StoreError::StoreCorrupt("meta.schema"))?
                .value()
                .to_vec();
            table.insert(b"schema".as_slice(), value.as_slice())?;
        }
        self.stopped
            .checked(txn.commit().map_err(super::StoreError::from))
    }
}
