//! B6: the discardable persistence prototype and spike 2
//! (`docs/work/1b-b6.md`).
//!
//! - [`store`]: the redb tables, the op header, cold loads, the digest;
//! - [`authority`]: the authority index `S(o)`;
//! - [`validate`]: the store-backed validator, stages 1–12 for the load's
//!   op kinds;
//! - [`ids`] and [`rng`]: deterministic identities, signed ops, the PRNG;
//! - [`corpus`]: `spike2-setup`, the corpus and the import frame file;
//! - [`frames`]: the frame file.
//!
//! `spike2-setup` builds the corpus database and the import frame file in
//! its own process; `spike2-run` is the measured process.

pub mod authority;
pub mod corpus;
pub mod frames;
pub mod ids;
pub mod rng;
pub mod store;
pub mod validate;

use anyhow::{Result, bail};

/// `deve-proto-bench spike2-setup ...` (B6.2).
pub fn cmd_setup(args: &[String]) -> Result<()> {
    corpus::cmd(args)
}

/// `deve-proto-bench spike2-run ...` (B6.3).
pub fn cmd_run(_args: &[String]) -> Result<()> {
    bail!("spike2-run is not implemented yet (docs/work/1b-b6.md, B6.3)")
}
