//! Shared test support for `deve-crdt` integration tests: causal delivery
//! orders and the paper fixtures.
//!
//! Owned by W0 (`docs/work/1a.md`). Implementers must not edit the expected
//! outputs here; they come from the papers, not from either implementation.

// Each integration test binary uses only part of this module.
#![allow(dead_code)]

pub mod order;
pub mod text_fixtures;
pub mod tree_fixtures;
