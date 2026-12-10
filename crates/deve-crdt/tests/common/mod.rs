//! Shared test support for `deve-crdt` integration tests: causal delivery
//! orders, the paper fixtures and the undo fixtures (`docs/work/1b-b3.md`
//! U0).
//!
//! Owned by W0 (`docs/work/1a.md`). Implementers must not edit the expected
//! outputs here; they come from the papers, not from either implementation.

// Each integration test binary uses only part of this module.
#![allow(dead_code)]

pub mod order;
pub mod replay_past;
pub mod text_fixtures;
pub mod tree_fixtures;
pub mod tree_undo_fixtures;
pub mod undo_fixtures;
pub mod watchdog;
