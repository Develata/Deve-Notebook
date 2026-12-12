//! The existing reference cases, routed through a differential ledger.
//! Their signed inputs and assertions remain in the original test files.
#![cfg(all(feature = "store", feature = "testkit"))]
// Each reused suite keeps its original local fixture/helper modules.
#![allow(clippy::duplicate_mod)]

extern crate deve_ledger as reference_crate;
extern crate self as deve_ledger;

pub(crate) type Ledger = persistent::Pair;
pub(crate) use reference_crate::*;

const REPLICA_BUDGET: u64 = 0;
const REDUCED_CASES: bool = false;

mod common;
mod harness;
mod support;

#[path = "ledger_holds.rs"]
mod holds;
#[path = "repo_rewrite.rs"]
mod repository;
#[path = "ledger_scenarios.rs"]
mod scenarios;
#[path = "spike5_xa.rs"]
mod spike5;
#[path = "vectors_b7.rs"]
mod vectors_b7;

mod cold_replay;
mod oracle;
mod persistent;
mod reachability;
mod settlement;
mod store_cases;

#[cfg(not(debug_assertions))]
#[test]
#[ignore = "release measurement requiring the pinned P0 C2 trace"]
fn measure_p0_position_zero() {
    cold_replay::measure_p0_position_zero();
}
