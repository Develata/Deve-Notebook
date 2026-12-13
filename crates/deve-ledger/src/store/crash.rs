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
    observer: Option<Observer>,
    repair: Option<Repair>,
    quick_repair: bool,
    n: u64,
    commit: Option<Publication>,
    ordinals: BTreeMap<(&'static str, &'static str), usize>,
}

#[derive(Default)]
struct Publication {
    primary_written: bool,
    synced: bool,
}

thread_local! {
    static HOOKS: RefCell<Hooks> = RefCell::default();
}

fn scoped<T>(hooks: Hooks, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Hooks>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HOOKS.replace(self.0.take().unwrap());
        }
    }
    let _restore = Restore(Some(HOOKS.replace(hooks)));
    run()
}

/// Observe transactions and barriers in a single store workload.
pub fn with_crash_observer<T>(
    observe: impl Fn(CrashEvent) + 'static,
    quick_repair: bool,
    run: impl FnOnce() -> T,
) -> T {
    scoped(
        Hooks {
            observer: Some(Rc::new(observe)),
            quick_repair,
            ..Hooks::default()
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
        Hooks {
            repair: Some(Rc::new(observe)),
            ..Hooks::default()
        },
        run,
    )
}

pub(super) fn configure(builder: &mut redb::Builder) {
    if let Some(repair) = HOOKS.with_borrow(|hooks| hooks.repair.clone()) {
        builder.set_repair_callback(move |session| repair(session));
    }
}

fn emit(event: impl FnOnce(&mut Hooks) -> CrashEvent) {
    let event = HOOKS.with_borrow_mut(|hooks| {
        let observer = hooks.observer.clone()?;
        Some((observer, event(hooks)))
    });
    if let Some((observer, event)) = event {
        observer(event);
    }
}

pub(super) fn armed() -> bool {
    HOOKS.with_borrow(|hooks| hooks.observer.is_some())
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
        hooks.commit = Some(Publication::default());
        hooks.quick_repair
    });
    if quick {
        txn.set_quick_repair(true);
    }
    let result = txn.commit().map_err(StoreError::Commit);
    let publication = HOOKS.with_borrow_mut(|hooks| hooks.commit.take().unwrap());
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
        if let Some(commit) = &mut hooks.commit {
            commit.primary_written = true;
        }
    });
}

pub(super) fn synced() {
    HOOKS.with_borrow_mut(|hooks| {
        if let Some(commit) = &mut hooks.commit {
            commit.synced |= commit.primary_written;
        }
    });
}

pub(super) fn barrier(site: &'static str, phase: &'static str) {
    emit(|hooks| {
        let ordinal = hooks.ordinals.entry((site, phase)).or_default();
        *ordinal += 1;
        let cut = match &hooks.commit {
            Some(commit) if commit.synced => CrashCut::Published,
            Some(_) => CrashCut::DuringCommit,
            None if site == "commit" && phase == "after" => CrashCut::Published,
            None => CrashCut::BeforeCommit,
        };
        CrashEvent::Barrier {
            site,
            phase,
            ordinal: *ordinal,
            cut,
        }
    });
}

pub(super) fn row(target: Target) {
    barrier(
        if target == Target::Tree {
            "tree_row"
        } else {
            "text_row"
        },
        "before",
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
