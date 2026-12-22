//! P2d-3a's production-store adapter for the B6 workload.

pub(super) mod calibrate;
pub(crate) mod plan;
mod report;
pub(super) mod saturate;
mod setup;
#[cfg(test)]
mod tests;
mod throughput;
pub(crate) mod writer;
pub(super) use plan::plan_digest;
pub(super) use report::collect;
pub(super) use setup::{SetupLedger, directory};
pub(crate) use setup::{check_inputs, read_setup, read_worker_setup};
pub(super) use writer::{RunEvidence, run_writer};

use deve_ledger::store::Options;

const DB_NAME: &str = "ledger.redb";
const SETUP_REPLICA_BYTES: u64 = 512 << 20;

pub(crate) fn options(replica_budget: u64) -> Options<'static> {
    Options {
        replica_budget,
        ..Options::default()
    }
}

pub(crate) fn clock() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_millis().try_into().ok())
}

/// The harness's read replicas are bounded separately from store judging.
pub(super) const TEXT_BUDGET: u64 = 96 << 20;
