//! Phase 1b benchmark entry (`docs/work/1b.md`, B1): trace replay against the
//! 1a text kernel, with latency, memory and correctness measurements, the B2
//! trigger evaluation, and the JSON artifact. Not shipped.
//!
//! The scenario list (traces, fetch commands, run commands, the concurrent
//! load shape) is in this crate's `README.md`.

pub mod alloc_count;
pub mod convert;
pub mod host;
pub mod measure;
pub mod run;
pub mod stats;
pub mod trace;
pub mod triggers;
