//! Resident judging replicas, per-append work and measurement observations.
#![cfg(all(unix, feature = "store", feature = "testkit"))]

extern crate deve_ledger as reference_crate;

#[path = "../common/mod.rs"]
mod common;
#[path = "../p2d_fixture/mod.rs"]
mod fixture;
#[path = "../p2d_fixture/group_f.rs"]
mod group_f;
#[path = "../harness/mod.rs"]
mod harness;
#[path = "../persistent/mod.rs"]
mod persistent;
#[path = "../support/mod.rs"]
mod support;

mod a3;
mod lifecycle;
#[cfg(feature = "store-metrics")]
mod observation;
