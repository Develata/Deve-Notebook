//! Resident judging replicas, per-append work and measurement observations.
#![cfg(all(unix, feature = "store", feature = "testkit"))]
#![allow(
    clippy::duplicate_mod,
    reason = "Each budget registers the same differential tests with its own store configuration"
)]

extern crate deve_ledger as reference_crate;

#[path = "../common/mod.rs"]
mod common;
#[path = "../p2d_fixture/mod.rs"]
mod fixture;
#[path = "../p2d_fixture/group_f.rs"]
mod group_f;
#[path = "../harness/mod.rs"]
mod harness;
#[cfg(feature = "store-metrics")]
#[path = "../oracle/mod.rs"]
mod oracle;
#[path = "../persistent/mod.rs"]
mod persistent;
#[path = "../support/mod.rs"]
mod support;

mod a3;
mod d114;
mod lifecycle;
#[cfg(feature = "store-metrics")]
mod observation;

// The dedicated hot acceptance enables store-metrics. The store-only
// acceptance already runs the full reference target at budget zero.
#[cfg(feature = "store-metrics")]
macro_rules! differential_budget {
    ($suite:ident, $budget:expr) => {
        #[path = ".."]
        mod $suite {
            const REPLICA_BUDGET: u64 = $budget;
            const REDUCED_CASES: bool = cfg!(debug_assertions);

            #[path = "cold_replay/mod.rs"]
            mod cold_replay;
            #[path = "reachability/mod.rs"]
            mod reachability;
            #[path = "settlement/mod.rs"]
            mod settlement;
            #[path = "store_cases/mod.rs"]
            mod store_cases;
        }
    };
}

#[cfg(feature = "store-metrics")]
differential_budget!(hot_budget_zero, 0);
/// Two small replicas fit, three do not
/// (`hot_budget_small_is_between_two_and_three_replicas`), so the shared
/// differential suites keep two resident and evict.
#[cfg(feature = "store-metrics")]
const SMALL_BUDGET: u64 = 7_000;
#[cfg(feature = "store-metrics")]
differential_budget!(hot_budget_small, super::SMALL_BUDGET);
#[cfg(feature = "store-metrics")]
differential_budget!(hot_budget_unbounded, u64::MAX);
