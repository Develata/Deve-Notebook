//! Synchronous, scoped test observation of the store's write and load paths.

use super::{Clock, Limits, Result, StoreError};
use crate::store::codec::RequestKey;
use deve_model::Target;
use redb::{RepairSession, WriteTransaction};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The inputs of a single store transaction, once its write set is fixed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(missing_docs)] // Internal test protocol payload.
pub enum CrashContent {
    Meta,
    Frames { start: usize, end: usize },
    Request(RequestKey),
    Record(RequestKey),
    Raise(Limits),
    Folder,
    Rebuild,
}

/// Where a process kill falls relative to the application's commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(missing_docs)] // Internal test protocol payload.
pub enum CrashCut {
    BeforeCommit,
    DuringCommit,
    Published,
}

/// A synchronous observation made on the store's calling thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(missing_docs)] // Internal test protocol payload.
pub enum CrashEvent {
    Begin(u64),
    Content(u64, CrashContent, Option<u64>),
    Committed(u64),
    Ended(u64),
    Barrier {
        site: &'static str,
        phase: &'static str,
        ordinal: usize,
        cut: CrashCut,
    },
}

// Keep strings at the legacy crash protocol boundary. Dense discriminants
// let timing observers assign ordinals without allocating during a run.
macro_rules! points {
    (barriers { $($barrier:ident => $label:expr,)* }
     phases { $($begin:ident => $end:ident,)* }) => {
        /// Writer, view and edit observations. Begin/End delimit work, and
        /// barriers retain the crash protocol's site and phase.
        ///
        /// Receipt, Trial (including judgment), Sign (per frame) and CommitInfo
        /// are command phases. Of the command and publication phases, single-entry
        /// delivery emits only Commit and Events. Lower-level Judgment and
        /// IndexAdmission also cover individual admissions on either path.
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        #[allow(missing_docs)]
        pub enum Point {
            $($barrier,)*
            $($begin, $end,)*
        }

        impl Point {
            const COUNT: usize = [$(Self::$barrier,)* $(Self::$begin, Self::$end,)*].len();

            const BARRIERS: &'static [(&'static str, &'static str)] = &[$($label,)*];

            /// Emit a Begin and its matching End on scope exit, including early returns.
            /// Panics for a point other than a phase start.
            #[must_use = "keep the guard alive for the measured phase"]
            pub fn enter(self) -> impl Drop {
                #[cfg(test)]
                let _check = super::tests::observation::check_allocations();
                let end = match self {
                    $(Self::$begin => Self::$end,)*
                    _ => panic!("expected a phase start"),
                };
                barrier(self);
                Phase(end, std::marker::PhantomData)
            }
        }
    };
}

points! {
    barriers {
        ApplyAfter => ("apply", "after"),
        ClaimOpsAfter => ("claim_ops", "after"),
        ClaimPageAfter => ("claim_page", "after"),
        ClaimPageBefore => ("claim_page", "before"),
        CommandHotPublish => ("command_hot", "publish"),
        CommitAfter => ("commit", "after"),
        CommitBefore => ("commit", "before"),
        CreateDirectorySyncAfter => ("create_directory_sync", "after"),
        DeliveryRowAfter => ("delivery_row", "after"),
        DerivedDropAfter => ("derived_drop", "after"),
        DetailPageAfter => ("detail_page", "after"),
        DetailPageBefore => ("detail_page", "before"),
        FixpointAfter => ("fixpoint", "after"),
        HeaderWithMagicAfter => ("header_with_magic", "after"),
        HeaderWithMagicBefore => ("header_with_magic", "before"),
        HeaderWithoutMagicAfter => ("header_without_magic", "after"),
        HeaderWithoutMagicBefore => ("header_without_magic", "before"),
        JudgeTextInstall => ("judge_text", "install"),
        LinkAfter => ("link", "after"),
        LinkBefore => ("link", "before"),
        LockProbeAfter => ("lock_probe", "after"),
        LockProbeBefore => ("lock_probe", "before"),
        MetricsCloseClosed => ("metrics_close", "closed"),
        MetricsReadAdmission => ("metrics_read", "admission"),
        MetricsReadSnapshot => ("metrics_read", "snapshot"),
        OldClaimOpsAfter => ("old_claim_ops", "after"),
        OldPagesAfter => ("old_pages", "after"),
        OpenDirectorySyncAfter => ("open_directory_sync", "after"),
        OpenDirectorySyncBefore => ("open_directory_sync", "before"),
        OpenTreeInstall => ("open_tree", "install"),
        OpsPageAfter => ("ops_page", "after"),
        OpsPageBefore => ("ops_page", "before"),
        PublicationLockBefore => ("publication_lock", "before"),
        QueuedSliceBetween => ("queued_slice", "between"),
        ReadTextInstall => ("read_text", "install"),
        ReaderAdmission => ("reader", "admission"),
        ReaderCloseClosed => ("reader_close", "closed"),
        ReaderSnapshot => ("reader", "snapshot"),
        RebuildClaimsAfter => ("rebuild_claims", "after"),
        RebuildGenerationAfter => ("rebuild_generation", "after"),
        RebuildTreeInstall => ("rebuild_tree", "install"),
        RecordAfter => ("record", "after"),
        RedbOpenAfter => ("redb_open", "after"),
        RedbOpenBefore => ("redb_open", "before"),
        RejectedSeenAfter => ("rejected_seen", "after"),
        ReplayIndexBefore => ("replay_index", "before"),
        ReprojectAfter => ("reproject", "after"),
        RestoreAfter => ("restore", "after"),
        RestoreBefore => ("restore", "before"),
        RestoreTreeInstall => ("restore_tree", "install"),
        SavepointAfter => ("savepoint", "after"),
        SetLenAfter => ("set_len", "after"),
        SetLenBefore => ("set_len", "before"),
        StoreReadSnapshot => ("store_read", "snapshot"),
        SumsReadAfter => ("sums_read", "after"),
        SumsRemoveAfter => ("sums_remove", "after"),
        SumsRemovalSyncAfter => ("sums_removal_sync", "after"),
        SumsLedgerSyncAfter => ("sums_ledger_sync", "after"),
        SumsCreateAfter => ("sums_create", "after"),
        SumsBodyAfter => ("sums_body", "after"),
        SumsFileSyncAfter => ("sums_file_sync", "after"),
        SumsRenameAfter => ("sums_rename", "after"),
        SumsPublishAfter => ("sums_publish", "after"),
        SyncDataAfter => ("sync_data", "after"),
        SyncDataBefore => ("sync_data", "before"),
        TempCloseAfter => ("temp_close", "after"),
        TempCloseBefore => ("temp_close", "before"),
        TempCreateAfter => ("temp_create", "after"),
        TempCreateBefore => ("temp_create", "before"),
        TerminalLookupAfter => ("terminal_lookup", "after"),
        TextHoldAfter => ("text_hold", "after"),
        TextRowBefore => ("text_row", "before"),
        TreeRowBefore => ("tree_row", "before"),
        TrialApplyAfter => ("trial_apply", "after"),
        UnlinkAfter => ("unlink", "after"),
        WriteAfter => ("write", "after"),
        WriteBefore => ("write", "before"),
    }
    phases {
        CommandPreflightBegin => CommandPreflightEnd,
        TrialBegin => TrialEnd,
        AuthorizationBegin => AuthorizationEnd,
        SignBegin => SignEnd,
        JudgmentBegin => JudgmentEnd,
        IndexAdmissionBegin => IndexAdmissionEnd,
        ReceiptBegin => ReceiptEnd,
        CommitInfoBegin => CommitInfoEnd,
        CommitBegin => CommitEnd,
        EventsBegin => EventsEnd,
        ViewLoadBegin => ViewLoadEnd,
        ViewReplayBegin => ViewReplayEnd,
        DiffTrimBegin => DiffTrimEnd,
        DiffMiddlesBegin => DiffMiddlesEnd,
        DiffSearchBegin => DiffSearchEnd,
        DiffBacktrackBegin => DiffBacktrackEnd,
        DiffSlideBegin => DiffSlideEnd,
        DiffReplayBegin => DiffReplayEnd,
        SinceBegin => SinceEnd,
        SinceNamedBegin => SinceNamedEnd,
    }
}

// A phase must end on the thread that began it.
struct Phase(Point, std::marker::PhantomData<Rc<()>>);

impl Drop for Phase {
    fn drop(&mut self) {
        barrier(self.0);
    }
}

/// Hook invocations on this thread, with or without observers. Nested calls
/// count independently (e.g. profile::decode also checks profile::active).
/// Short-circuited checks do not contribute. Metrics-only fields stay zero
/// without store-metrics.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HookCounts {
    /// Canonical op bodies encoded.
    pub op_encodings: u64,
    /// OpId hashes, including stored rows and replica replay.
    pub op_id_hashes: u64,
    /// Successfully decoded stored grants.
    pub stored_grants: u64,
    /// Request header lookups, including misses.
    pub request_lookups: u64,
    /// Command signatures returned by the device.
    pub signatures: u64,
    /// Calls to verify_op.
    pub verifications: u64,
    /// Signer keys decoded to a curve point (section A.5, check 1), alone
    /// or for a signature.
    pub key_checks: u64,
    /// New nodes written across both reach indexes.
    pub trie_nodes: u64,
    /// Body queries on committed read cuts.
    pub read_bodies: u64,
    /// Replay parent height reads after a running-head miss.
    pub parent_heights: u64,
    /// Replay parent history key reads.
    pub parent_keys: u64,
    /// Reach op row reads by index queries.
    pub reach_rows: u64,
    /// Reach node reads by index queries.
    pub reach_nodes: u64,
    /// Completed inclusive frontier maps.
    pub frontier_builds: u64,
    /// Original crash barrier calls.
    pub barriers: u64,
    /// Begin and End calls, counted separately.
    pub boundaries: u64,
    /// Calls to counting_load.
    pub counting_load: u64,
    /// Calls to counting_judgment.
    pub counting_judgment: u64,
    /// Calls to profile::active.
    pub profile_active: u64,
    /// Calls to crash::configure.
    pub crash_configure: u64,
    /// Calls to crash::armed.
    pub crash_armed: u64,
    /// Calls to crash::begin.
    pub crash_begin: u64,
    /// Calls to crash::content.
    pub crash_content: u64,
    /// Calls to crash::ended.
    pub crash_ended: u64,
    /// Calls to crash::commit, including the FAIL_COMMIT check.
    pub crash_commit: u64,
    /// Successful commits reported to the armed crash observer.
    pub crash_committed: u64,
    /// Calls to crash::primary_written.
    pub crash_primary_written: u64,
    /// Calls to crash::synced.
    pub crash_synced: u64,
    /// Calls to crash::row.
    pub crash_row: u64,
    /// Calls to testkit::check_live_cut_fault.
    pub check_live_cut_fault: u64,
    /// Calls to testkit::check_view_update_fault.
    pub check_view_update_fault: u64,
    /// Calls to testkit::dependency_frame.
    pub dependency_frame: u64,
    /// Calls to testkit::load_frame.
    pub load_frame: u64,
    /// Calls to testkit::kernel_replay.
    pub kernel_replay: u64,
    /// Calls to testkit::stored_row_predicate.
    pub stored_row_predicate: u64,
    /// Calls to testkit::trusted_replay.
    pub trusted_replay: u64,
    /// Calls to testkit::kernel_load_counters.
    pub kernel_load_counters: u64,
    /// Calls to testkit::replay_past_read.
    pub replay_past_read: u64,
    /// Calls to testkit::judgment_kernel.
    pub judgment_kernel: u64,
    /// Calls to testkit::judgment_error.
    pub judgment_error: u64,
    /// Calls to testkit::chunk_access.
    pub chunk_access: u64,
    /// Calls to observations::update.
    pub observations_update: u64,
    /// Calls to observations::without_counts.
    pub observations_without_counts: u64,
    /// Calls to observations::begin_judgment.
    pub observations_begin_judgment: u64,
    /// Calls to observations::load.
    pub observations_load: u64,
    /// Calls to profile::run.
    pub profile_run: u64,
    /// Calls to profile::query.
    pub profile_query: u64,
    /// Calls to profile::decode.
    pub profile_decode: u64,
    /// Calls to profile::materialize.
    pub profile_materialize: u64,
    /// Calls to profile::log_range.
    pub profile_log_range: u64,
    /// Calls to command::forced_parked.
    pub forced_parked: u64,
    /// Calls to backend::observe_header.
    pub observe_header: u64,
    /// Calls to metrics_open::timed.
    pub metrics_open_timed: u64,
    /// Calls to metrics_open::configure.
    pub metrics_open_configure: u64,
    /// Calls to metrics_open::primary_counts.
    pub metrics_open_primary_counts: u64,
    /// Calls to metrics_rebuild::count.
    pub metrics_rebuild_count: u64,
    /// Calls to metrics_rebuild::counting.
    pub metrics_rebuild_counting: u64,
    /// Settlement fault checks, including misses.
    pub fault_check: u64,
    /// Diff invocation counter updates.
    pub diff_calls: u64,
    /// Edit splice hooks, armed or not (`Engine::test_arm_splices`).
    pub splices: u64,
    /// Admission vectors copied into a published commit event.
    pub admission_copies: u64,
    /// Calls of the kernel's `diff_since` on this thread.
    pub diff_since: u64,
    /// Calls of the kernel's `diff_since_named` on this thread.
    pub diff_since_named: u64,
}

impl HookCounts {
    pub(crate) fn record_encoding() {
        count_hook(|c| c.op_encodings += 1);
    }

    pub(crate) fn record_verification() {
        count_hook(|c| c.verifications += 1);
    }

    pub(crate) fn record_key_check() {
        count_hook(|c| c.key_checks += 1);
    }

    pub(crate) fn record_hash(id: deve_model::OpId) {
        HOOKS.with_borrow_mut(|h| {
            h.counts.op_id_hashes += 1;
            if let Some(ids) = &mut h.hashed {
                ids.push(id);
            }
        });
    }

    /// Also capture the actual IDs for a small workload, so hashes of
    /// new bodies can be distinguished from grants and history replay.
    pub fn with_op_ids<T>(run: impl FnOnce() -> T) -> (T, Vec<deve_model::OpId>) {
        scoped(
            |h| &mut h.hashed,
            Some(Vec::new()),
            || (run(), HOOKS.with_borrow_mut(|h| h.hashed.take().unwrap())),
        )
    }

    /// Record the core diff counter at its call site.
    pub fn record_diff() {
        count_hook(|counts| counts.diff_calls += 1);
    }

    /// Record the core edit splice hook at its call site.
    pub fn record_splices() {
        count_hook(|counts| counts.splices += 1);
    }

    /// Record a copy of a commit's admissions into its event.
    pub fn record_admission_copy() {
        count_hook(|counts| counts.admission_copies += 1);
    }
}

struct Points {
    observe: Rc<dyn Fn(Point, usize)>,
    ordinals: [usize; Point::COUNT],
}

type Observer = Rc<dyn Fn(CrashEvent)>;
type Repair = Rc<dyn Fn(&mut RepairSession)>;

thread_local! {
    static FAIL_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Refuses the next application commit reached by this thread in the scope.
pub fn with_commit_failure<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FAIL_COMMIT.set(self.0);
        }
    }
    let _restore = Restore(FAIL_COMMIT.replace(true));
    run()
}

#[derive(Default)]
struct Hooks {
    crash: CrashHooks,
    points: Option<Points>,
    counts: HookCounts,
    hashed: Option<Vec<deve_model::OpId>>,
    kernel_snapshot: (u64, u64),
}

#[derive(Default)]
struct CrashHooks {
    observer: Option<Observer>,
    repair: Option<Repair>,
    quick_repair: bool,
    n: u64,
    commit: Option<Publication>,
    ordinals: BTreeMap<Point, usize>,
}

#[derive(Default)]
struct Publication {
    primary_written: bool,
    synced: bool,
}

thread_local! {
    static HOOKS: RefCell<Hooks> = RefCell::default();
}

// Replace only one slot. Timing can wrap a crash/repair scope or vice versa,
// without resetting the other's ordinals or publication state.
fn scoped<S, T>(slot: fn(&mut Hooks) -> &mut S, value: S, run: impl FnOnce() -> T) -> T {
    struct Restore<S>(fn(&mut Hooks) -> &mut S, Option<S>);
    impl<S> Drop for Restore<S> {
        fn drop(&mut self) {
            HOOKS.with_borrow_mut(|hooks| std::mem::replace(self.0(hooks), self.1.take().unwrap()));
        }
    }
    let old = HOOKS.with_borrow_mut(|hooks| std::mem::replace(slot(hooks), value));
    let _restore = Restore(slot, Some(old));
    run()
}

/// Observe all points with one-based per-point ordinals. This alone never
/// arms crash publication tracking. Callbacks run outside the hooks borrow.
pub fn with_point_observer<T>(
    observe: impl Fn(Point, usize) + 'static,
    run: impl FnOnce() -> T,
) -> T {
    scoped(
        |h| &mut h.points,
        Some(Points {
            observe: Rc::new(observe),
            ordinals: [0; Point::COUNT],
        }),
        run,
    )
}

// Sample the kernel's existing monotone TLS counters at each scope switch
// (including unwind) and take. Inner work never leaks into the restored scope.
fn counts_slot(hooks: &mut Hooks) -> &mut HookCounts {
    use deve_crdt::text::EgWalkerText;
    let now = EgWalkerText::diff_since_calls();
    let previous = std::mem::replace(&mut hooks.kernel_snapshot, now);
    hooks.counts.diff_since += now.0 - previous.0;
    hooks.counts.diff_since_named += now.1 - previous.1;
    &mut hooks.counts
}

/// Count in isolation, restoring the outer counts on return or unwind.
pub fn with_hook_counts<T>(run: impl FnOnce() -> T) -> (T, HookCounts) {
    scoped(counts_slot, HookCounts::default(), || {
        (run(), take_hook_counts())
    })
}

/// Take and zero this scope's counts. Inside a callback the current point
/// is already counted. Taking counts does not reset ordinals.
pub fn take_hook_counts() -> HookCounts {
    HOOKS.with_borrow_mut(|h| std::mem::take(counts_slot(h)))
}

pub(super) fn count_hook(update: impl FnOnce(&mut HookCounts)) {
    #[cfg(test)]
    let _check = super::tests::observation::check_allocations();
    HOOKS.with_borrow_mut(|h| update(&mut h.counts));
}

/// Observe transactions and barriers in a single store workload.
pub fn with_crash_observer<T>(
    observe: impl Fn(CrashEvent) + 'static,
    quick_repair: bool,
    run: impl FnOnce() -> T,
) -> T {
    scoped(
        |h| &mut h.crash,
        CrashHooks {
            observer: Some(Rc::new(observe)),
            quick_repair,
            ..CrashHooks::default()
        },
        run,
    )
}

/// Observe redb's repair sessions while opening a store.
pub fn with_repair_observer<T>(
    observe: impl Fn(&mut RepairSession) + 'static,
    run: impl FnOnce() -> T,
) -> T {
    scoped(
        |h| &mut h.crash,
        CrashHooks {
            repair: Some(Rc::new(observe)),
            ..CrashHooks::default()
        },
        run,
    )
}

pub(super) fn configure(builder: &mut redb::Builder) {
    count_hook(|c| c.crash_configure += 1);
    if let Some(repair) = HOOKS.with_borrow(|hooks| hooks.crash.repair.clone()) {
        builder.set_repair_callback(move |session| repair(session));
    }
}

fn emit(count: impl FnOnce(&mut HookCounts), event: impl FnOnce(&mut CrashHooks) -> CrashEvent) {
    #[cfg(test)]
    let _check = super::tests::observation::check_allocations();
    let event = HOOKS.with_borrow_mut(|hooks| {
        count(&mut hooks.counts);
        let hooks = &mut hooks.crash;
        let observer = hooks.observer.clone()?;
        Some((observer, event(hooks)))
    });
    if let Some((observer, event)) = event {
        observer(event);
    }
}

pub(super) fn armed() -> bool {
    #[cfg(test)]
    let _check = super::tests::observation::check_allocations();
    HOOKS.with_borrow_mut(|hooks| {
        hooks.counts.crash_armed += 1;
        hooks.crash.observer.is_some()
    })
}

pub(super) fn begin() {
    emit(
        |c| c.crash_begin += 1,
        |hooks| {
            hooks.n += 1;
            CrashEvent::Begin(hooks.n)
        },
    );
}

pub(super) fn content(content: CrashContent, clock: Clock<'_>) {
    emit(
        |c| c.crash_content += 1,
        |hooks| CrashEvent::Content(hooks.n, content, clock()),
    );
}

pub(super) fn ended() {
    emit(|c| c.crash_ended += 1, |hooks| CrashEvent::Ended(hooks.n));
}

pub(super) fn commit(mut txn: WriteTransaction) -> Result<()> {
    count_hook(|c| c.crash_commit += 1);
    if FAIL_COMMIT.replace(false) {
        return Err(StoreError::Commit(redb::CommitError::TransactionPoisoned));
    }
    if !armed() {
        return txn.commit().map_err(StoreError::from);
    }
    let quick = HOOKS.with_borrow_mut(|hooks| {
        hooks.crash.commit = Some(Publication::default());
        hooks.crash.quick_repair
    });
    if quick {
        txn.set_quick_repair(true);
    }
    let result = txn.commit().map_err(StoreError::from);
    let publication = HOOKS.with_borrow_mut(|hooks| hooks.crash.commit.take().unwrap());
    if result.is_ok() {
        assert!(
            publication.synced,
            "Immediate commit missed the redb publication flush"
        );
        emit(
            |c| c.crash_committed += 1,
            |hooks| CrashEvent::Committed(hooks.n),
        );
    }
    result
}

pub(super) fn primary_written() {
    #[cfg(test)]
    let _check = super::tests::observation::check_allocations();
    HOOKS.with_borrow_mut(|hooks| {
        hooks.counts.crash_primary_written += 1;
        if let Some(commit) = &mut hooks.crash.commit {
            commit.primary_written = true;
        }
    });
}

pub(super) fn synced() {
    #[cfg(test)]
    let _check = super::tests::observation::check_allocations();
    HOOKS.with_borrow_mut(|hooks| {
        hooks.counts.crash_synced += 1;
        if let Some(commit) = &mut hooks.crash.commit {
            commit.synced |= commit.primary_written;
        }
    });
}

impl CrashHooks {
    fn barrier(&mut self, point: Point) -> Option<(Observer, CrashEvent)> {
        let observer = self.observer.as_ref()?;
        let &(site, phase) = Point::BARRIERS.get(point as usize)?;
        let ordinal = self.ordinals.entry(point).or_default();
        *ordinal += 1;
        let cut = match &self.commit {
            Some(commit) if commit.synced => CrashCut::Published,
            Some(_) => CrashCut::DuringCommit,
            None if point == Point::CommitAfter => CrashCut::Published,
            None => CrashCut::BeforeCommit,
        };
        Some((
            observer.clone(),
            CrashEvent::Barrier {
                site,
                phase,
                ordinal: *ordinal,
                cut,
            },
        ))
    }
}

pub(super) fn barrier(point: Point) {
    #[cfg(test)]
    let _check = super::tests::observation::check_allocations();
    let (timing, crash) = HOOKS.with_borrow_mut(|hooks| {
        if (point as usize) < Point::BARRIERS.len() {
            hooks.counts.barriers += 1;
        } else {
            hooks.counts.boundaries += 1;
        }
        let timing = hooks.points.as_mut().map(|points| {
            let ordinal = &mut points.ordinals[point as usize];
            *ordinal += 1;
            (points.observe.clone(), *ordinal)
        });
        (timing, hooks.crash.barrier(point))
    });
    if let Some((observe, ordinal)) = timing {
        observe(point, ordinal);
    }
    if let Some((observe, event)) = crash {
        observe(event);
    }
}

pub(super) fn row(target: Target) {
    count_hook(|c| c.crash_row += 1);
    barrier(if target == Target::Tree {
        Point::TreeRowBefore
    } else {
        Point::TextRowBefore
    });
}

#[test]
fn point_observer_does_not_arm_crash_or_reset_counts() {
    with_hook_counts(|| {
        with_point_observer(
            |_, _| assert!(!armed()),
            || {
                assert!(!armed());
                barrier(Point::CommitBefore);
                let _phase = Point::CommitBegin.enter();
                assert_eq!(
                    take_hook_counts(),
                    HookCounts {
                        crash_armed: 3,
                        barriers: 1,
                        boundaries: 1,
                        ..HookCounts::default()
                    }
                );
            },
        );
        assert_eq!(take_hook_counts().boundaries, 1);
    });
}

#[test]
fn unarmed_counts_follow_evaluated_checks_and_restore_nested_scopes() {
    use super::testkit;
    let (_, outer) = with_hook_counts(|| {
        barrier(Point::TextRowBefore);
        let (_, inner) = with_hook_counts(|| {
            assert_eq!(take_hook_counts(), HookCounts::default());
            assert!(!testkit::counting_load());
            assert!(!testkit::counting_judgment());
            assert!(!testkit::profile::active());
            drop(Point::TrialBegin.enter());
        });
        assert_eq!(
            inner,
            HookCounts {
                boundaries: 2,
                counting_load: 1,
                counting_judgment: 1,
                profile_active: 1,
                ..HookCounts::default()
            }
        );
        assert_eq!(take_hook_counts().barriers, 1);
    });
    assert_eq!(outer, HookCounts::default());
}

#[test]
fn active_checks_count() {
    use super::testkit::{Observations, counting_judgment, counting_load, profile};
    let observations = Observations::new(true);
    let _judgment = observations
        .begin_judgment(deve_model::OpId([1; 32]), None, false)
        .unwrap();
    observations.load(|| {
        profile::run(|| {
            let (_, counts) = with_hook_counts(|| {
                assert!(counting_load());
                assert!(counting_judgment());
                assert!(profile::active());
            });
            assert_eq!(
                (
                    counts.counting_load,
                    counts.counting_judgment,
                    counts.profile_active
                ),
                (1, 1, 1)
            );
            Ok(())
        })
        .unwrap();
    });
}

#[test]
fn taking_counts_does_not_restart_either_observer() {
    use std::cell::Cell;
    let timing = Cell::new(0);
    let crash = Cell::new(0);
    with_point_observer(
        move |_, n| {
            timing.set(timing.get() + 1);
            assert_eq!(n, timing.get());
        },
        || {
            with_crash_observer(
                move |event| {
                    let CrashEvent::Barrier { ordinal, .. } = event else {
                        panic!()
                    };
                    crash.set(crash.get() + 1);
                    assert_eq!(ordinal, crash.get());
                },
                false,
                || {
                    barrier(Point::TextRowBefore);
                    take_hook_counts();
                    barrier(Point::TextRowBefore);
                },
            )
        },
    );
}

/// All user tables and the configured limits, from one read of a repaired copy.
#[derive(Debug, Eq, PartialEq)]
pub struct StoreInspection {
    /// Limits stored in meta.
    pub limits: Limits,
    /// Sorted key/value rows grouped by table name.
    pub tables: BTreeMap<String, super::reads::TableRows>,
}

/// Run redb's ordinary writable open on a disposable copy. Read one snapshot
/// without constructing a Store or applying a limit raise.
pub fn inspect_store_copy(
    path: &std::path::Path,
    pin: deve_model::RepoId,
) -> Result<StoreInspection> {
    use redb::{ReadableDatabase, ReadableTable, TableHandle};
    let db = redb::Database::builder()
        .set_cache_size(super::lifecycle::CACHE_BYTES)
        .open(path)?;
    let inspection = {
        let txn = db.begin_read()?;
        let (_, limits) = super::lifecycle::binding(&txn, pin)?;
        let mut tables = BTreeMap::new();
        for handle in txn.list_tables()? {
            let name = handle.name();
            let table = txn.open_table(redb::TableDefinition::<&[u8], &[u8]>::new(name))?;
            let rows = table
                .iter()?
                .map(|row| row.map(|(key, value)| (key.value().to_vec(), value.value().to_vec())))
                .collect::<std::result::Result<_, _>>()?;
            tables.insert(name.to_owned(), rows);
        }
        StoreInspection { limits, tables }
    };
    db.close()?;
    Ok(inspection)
}
