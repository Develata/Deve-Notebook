//! B6: the discardable persistence prototype and spike 2
//! (`docs/work/1b-b6.md`).
//!
//! - [`store`]: the redb tables, the op header, cold loads, the digest;
//! - [`authority`]: the authority index `S(o)`;
//! - [`validate`]: the store-backed validator, stages 1–12 for the load's
//!   op kinds;
//! - [`ids`] and [`rng`]: deterministic identities, signed ops, the PRNG;
//! - [`corpus`]: `spike2-setup`, the corpus and the import frame file;
//! - [`frames`]: the frame file;
//! - [`harness`]: `spike2-run`, the launcher, and the artifact, with
//!   [`worker`] (the measured process), [`load`] (the generators),
//!   [`writer`], [`shared`], [`sample`] and [`viewer`] (the hot
//!   documents' viewer texts, B6.7);
//! - [`receipt`]: the run's role and preflight, the build receipt, the run
//!   receipt and the report (`spike2-run --mode build-receipt` and
//!   `--mode report`, exposed as [`cmd_build_receipt`] and [`cmd_report`]).
//!
//! `spike2-setup` builds the corpus database and the import frame file in
//! its own process; `spike2-run` launches the measured process (the
//! worker) and writes a receipt; the report builds the artifact in another
//! process, outside the measured cgroup.

pub mod authority;
#[cfg(any(feature = "engine", feature = "wire"))]
pub(crate) mod base;
pub mod corpus;
pub mod frames;
pub mod harness;
#[cfg(any(feature = "engine", feature = "wire"))]
pub(crate) mod host_check;
pub mod ids;
pub mod load;
#[cfg(feature = "metrics")]
pub(crate) mod production;
pub mod receipt;
pub mod rng;
pub mod sample;
pub mod shared;
pub mod store;
pub mod validate;
pub mod viewer;
pub mod worker;
pub mod writer;

use anyhow::Result;

const LEDGER_RUN_REPLICA_BUDGET: u64 = 184 << 20;

/// `deve-proto-bench spike2-setup ...` (B6.2).
pub fn cmd_setup(args: &[String]) -> Result<()> {
    corpus::cmd(args)
}

/// `deve-proto-bench spike2-run ...` (B6.3).
pub fn cmd_run(args: &[String]) -> Result<()> {
    harness::cmd(args)
}

/// `deve-proto-bench spike2-report --receipt PATH [--raw PATH] [--out
/// PATH]`, the same as `spike2-run --mode report ...`.
pub fn cmd_report(args: &[String]) -> Result<()> {
    receipt::cmd_report(&crate::args::Args::parse(args, &[])?)
}

/// `deve-proto-bench spike2-build-receipt --out PATH [--repo DIR]`, the
/// same as `spike2-run --mode build-receipt ...`.
pub fn cmd_build_receipt(args: &[String]) -> Result<()> {
    receipt::cmd_build_receipt(&crate::args::Args::parse(args, &[])?)
}

/// Single-process judging replica calibration on the production ledger.
#[cfg(feature = "metrics")]
pub fn cmd_calibrate(args: &[String]) -> Result<()> {
    production::calibrate::cmd(&crate::args::Args::parse(args, &[])?)
}

/// Saturates one production writer outside the scheduled workload.
#[cfg(feature = "metrics")]
pub fn cmd_saturate(args: &[String]) -> Result<()> {
    production::saturate::cmd(&crate::args::Args::parse(args, &[])?)
}

fn production_requested(args: &crate::args::Args) -> Result<bool> {
    match args.get("backend") {
        None | Some("prototype") => Ok(false),
        Some("ledger") if cfg!(feature = "metrics") => Ok(true),
        Some("ledger") => anyhow::bail!("--backend ledger requires --features metrics"),
        Some(other) => anyhow::bail!("unknown spike 2 backend {other}"),
    }
}
