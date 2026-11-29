//! B6: the discardable persistence prototype and spike 2
//! (`docs/work/1b-b6.md`).
//!
//! `spike2-setup` builds the corpus database and the import frame file in
//! its own process; `spike2-run` is the measured process. Both are filled in
//! by B6.1–B6.3.

use anyhow::{Result, bail};

/// `deve-proto-bench spike2-setup ...` (B6.2).
pub fn cmd_setup(_args: &[String]) -> Result<()> {
    bail!("spike2-setup is not implemented yet (docs/work/1b-b6.md, B6.2)")
}

/// `deve-proto-bench spike2-run ...` (B6.3).
pub fn cmd_run(_args: &[String]) -> Result<()> {
    bail!("spike2-run is not implemented yet (docs/work/1b-b6.md, B6.3)")
}
