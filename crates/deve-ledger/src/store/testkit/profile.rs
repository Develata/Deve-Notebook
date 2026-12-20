//! Opt-in timings for release measurements of the two cold-load paths.

use super::{QueryWork, Result};
use deve_model::OpId;
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Timings and replay membership work for one cold replica load.
#[derive(Debug, Default)]
pub struct LoadProfile {
    /// Scan, decoding, integrity checks and materialization.
    pub elapsed: Duration,
    /// Time in the DAG log range, including decode and application.
    #[cfg(feature = "store-metrics")]
    pub log_range: Duration,
    /// Stored envelope and body decoding and the OpId hash.
    pub decode: Duration,
    /// Replica construction and checked totals, excluding membership queries.
    pub materialization: Duration,
    /// Time inside the index query, including its primary state lookup.
    pub index: Duration,
    /// Replay membership questions.
    pub questions: u64,
    /// Reachability op and node rows read.
    pub index_reads: u64,
    /// Per-Undo work, in log order.
    pub undos: Vec<UndoReplay>,
}

/// Replay work attributable to one Undo.
#[derive(Debug)]
pub struct UndoReplay {
    /// The Undo's OpId.
    pub id: OpId,
    /// Time spent materializing the Undo, including index queries.
    pub elapsed: Duration,
    /// Replay membership questions.
    pub questions: u64,
    /// Reachability op and node rows read.
    pub index_reads: u64,
}

thread_local! {
    static PROFILE: RefCell<Option<LoadProfile>> = const { RefCell::new(None) };
}

pub(in crate::store) fn active() -> bool {
    crate::store::crash::count_hook(|counts| counts.profile_active += 1);
    PROFILE.with_borrow(Option::is_some)
}

pub(in crate::store) fn run<T>(load: impl FnOnce() -> Result<T>) -> Result<LoadProfile> {
    crate::store::crash::count_hook(|c| c.profile_run += 1);
    struct Restore(Option<LoadProfile>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PROFILE.replace(self.0.take());
        }
    }
    let _restore = Restore(PROFILE.replace(Some(LoadProfile::default())));
    let start = Instant::now();
    let replica = load()?;
    let elapsed = start.elapsed();
    let mut profile = PROFILE.take().expect("active load timer");
    profile.elapsed = elapsed;
    profile.materialization = profile.materialization.saturating_sub(profile.index);
    drop(replica);
    Ok(profile)
}

pub(in crate::store) fn decode<T>(decode: impl FnOnce() -> T) -> T {
    crate::store::crash::count_hook(|c| c.profile_decode += 1);
    if !active() {
        return decode();
    }
    let start = Instant::now();
    let result = decode();
    let elapsed = start.elapsed();
    update(|profile| profile.decode += elapsed);
    result
}

#[cfg(feature = "store-metrics")]
pub(in crate::store) fn log_range<T>(scan: impl FnOnce() -> T) -> T {
    crate::store::crash::count_hook(|c| c.profile_log_range += 1);
    if !active() {
        return scan();
    }
    let start = Instant::now();
    let result = scan();
    update(|profile| profile.log_range += start.elapsed());
    result
}

pub(in crate::store) fn materialize<T>(undo: Option<OpId>, apply: impl FnOnce() -> T) -> T {
    crate::store::crash::count_hook(|c| c.profile_materialize += 1);
    if !active() {
        return apply();
    }
    let before = undo.map(|_| {
        PROFILE.with_borrow(|p| {
            let p = p.as_ref().expect("active load timer");
            (p.questions, p.index_reads)
        })
    });
    let start = Instant::now();
    let result = apply();
    let elapsed = start.elapsed();
    update(|profile| {
        profile.materialization += elapsed;
        if let (Some(id), Some((questions, reads))) = (undo, before) {
            profile.undos.push(UndoReplay {
                id,
                elapsed,
                questions: profile.questions - questions,
                index_reads: profile.index_reads - reads,
            });
        }
    });
    result
}

pub(in crate::store) fn query<T>(query: impl FnOnce() -> (T, QueryWork)) -> T {
    crate::store::crash::count_hook(|c| c.profile_query += 1);
    if !active() {
        return query().0;
    }
    let start = Instant::now();
    let (result, work) = query();
    let elapsed = start.elapsed();
    update(|profile| {
        profile.index += elapsed;
        profile.questions += 1;
        profile.index_reads += work.op_rows + work.node_rows;
    });
    result
}

fn update(update: impl FnOnce(&mut LoadProfile)) {
    PROFILE.with_borrow_mut(|p| update(p.as_mut().expect("active load timer")));
}
