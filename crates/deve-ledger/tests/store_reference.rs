//! The existing reference cases, routed through a differential ledger.
//! Their signed inputs and assertions remain in the original test files.
#![cfg(all(feature = "store", feature = "testkit"))]
// Each reused suite keeps its original local fixture/helper modules.
#![allow(clippy::duplicate_mod)]

extern crate deve_ledger as reference_crate;
extern crate self as deve_ledger;

pub(crate) use persistent::Pair as Ledger;
pub(crate) use reference_crate::*;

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
