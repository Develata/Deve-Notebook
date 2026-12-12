//! Table consistency and the stop shared between reads and writes.
#![cfg(all(unix, feature = "store", feature = "testkit"))]

extern crate deve_ledger as reference_crate;

#[path = "../common/mod.rs"]
mod common;
#[path = "../p2d_fixture/mod.rs"]
mod fixture;
#[path = "../harness/mod.rs"]
mod harness;
#[path = "../persistent/mod.rs"]
mod persistent;
#[path = "../support/mod.rs"]
mod support;

mod checks;
#[cfg(feature = "store-metrics")]
mod concurrency;
mod judgments;
