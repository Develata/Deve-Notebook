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
//! - [`harness`]: `spike2-run`, the launcher and its artifact, with
//!   [`worker`] (the measured process), [`load`] (the generators),
//!   [`writer`], [`shared`] and [`sample`].
//!
//! `spike2-setup` builds the corpus database and the import frame file in
//! its own process; `spike2-run` is the measured process.

pub mod authority;
pub mod corpus;
pub mod frames;
pub mod harness;
pub mod ids;
pub mod load;
pub mod rng;
pub mod sample;
pub mod shared;
pub mod store;
pub mod validate;
pub mod worker;
pub mod writer;

use anyhow::Result;

/// `deve-proto-bench spike2-setup ...` (B6.2).
pub fn cmd_setup(args: &[String]) -> Result<()> {
    corpus::cmd(args)
}

/// `deve-proto-bench spike2-run ...` (B6.3).
pub fn cmd_run(args: &[String]) -> Result<()> {
    harness::cmd(args)
}
