//! Synchronous, scoped test observation of the store's write and load paths.

use super::{Clock, Limits, Result, StoreError};
use crate::store::codec::RequestKey;
use deve_model::Target;
use redb::{RepairSession, WriteTransaction};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The inputs of a single store transaction, once its write set is fixed.
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs)] // Internal test protocol payload.
pub enum CrashContent {
    Meta,
    Frames { start: usize, end: usize },
    Request(RequestKey),
    Record(RequestKey),
    Raise(Limits),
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
#[derive(Clone, Copy, Debug)]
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
        OrderInSlotBegin => OrderInSlotEnd,
    }
}

// A phase must end on the thread that began it.
struct Phase(Point, std::marker::PhantomData<Rc<()>>);

impl Drop for Phase {
    fn drop(&mut self) {
        barrier(self.0);
    }
}

/// Calls on this thread, with or without observers. Short-circuited
/// counting checks do not contribute.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HookCounts {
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

/// Count in isolation, restoring the outer counts on return or unwind.
pub fn with_hook_counts<T>(run: impl FnOnce() -> T) -> (T, HookCounts) {
    scoped(
        |h| &mut h.counts,
        HookCounts::default(),
        || (run(), take_hook_counts()),
    )
}

/// Take and zero this scope's counts. Inside a callback the current point
/// is already counted. Taking counts does not reset ordinals.
pub fn take_hook_counts() -> HookCounts {
    HOOKS.with_borrow_mut(|h| std::mem::take(&mut h.counts))
}

pub(super) fn count_check(update: impl FnOnce(&mut HookCounts)) {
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
    if let Some(repair) = HOOKS.with_borrow(|hooks| hooks.crash.repair.clone()) {
        builder.set_repair_callback(move |session| repair(session));
    }
}

fn emit(event: impl FnOnce(&mut CrashHooks) -> CrashEvent) {
    let event = HOOKS.with_borrow_mut(|hooks| {
        let hooks = &mut hooks.crash;
        let observer = hooks.observer.clone()?;
        Some((observer, event(hooks)))
    });
    if let Some((observer, event)) = event {
        observer(event);
    }
}

pub(super) fn armed() -> bool {
    HOOKS.with_borrow(|hooks| hooks.crash.observer.is_some())
}

pub(super) fn begin() {
    emit(|hooks| {
        hooks.n += 1;
        CrashEvent::Begin(hooks.n)
    });
}

pub(super) fn content(content: CrashContent, clock: Clock<'_>) {
    emit(|hooks| CrashEvent::Content(hooks.n, content, clock()));
}

pub(super) fn ended() {
    emit(|hooks| CrashEvent::Ended(hooks.n));
}

pub(super) fn commit(mut txn: WriteTransaction) -> Result<()> {
    if FAIL_COMMIT.replace(false) {
        return Err(StoreError::Commit(redb::CommitError::TransactionPoisoned));
    }
    if !armed() {
        return txn.commit().map_err(StoreError::Commit);
    }
    let quick = HOOKS.with_borrow_mut(|hooks| {
        hooks.crash.commit = Some(Publication::default());
        hooks.crash.quick_repair
    });
    if quick {
        txn.set_quick_repair(true);
    }
    let result = txn.commit().map_err(StoreError::Commit);
    let publication = HOOKS.with_borrow_mut(|hooks| hooks.crash.commit.take().unwrap());
    if result.is_ok() {
        assert!(
            publication.synced,
            "Immediate commit missed the redb publication flush"
        );
        emit(|hooks| CrashEvent::Committed(hooks.n));
    }
    result
}

pub(super) fn primary_written() {
    HOOKS.with_borrow_mut(|hooks| {
        if let Some(commit) = &mut hooks.crash.commit {
            commit.primary_written = true;
        }
    });
}

pub(super) fn synced() {
    HOOKS.with_borrow_mut(|hooks| {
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
