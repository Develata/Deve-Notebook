//! Phase 1b benchmark entry (`docs/work/1b.md`, B1): trace replay against the
//! 1a text kernel, with latency, memory and correctness measurements, the B2
//! trigger evaluation, and the JSON artifact. B6 (`docs/work/1b-b6.md`) adds
//! the discardable persistence prototype and spike 2 ([`spike2`]) and the B3
//! micro-benchmarks ([`b3`]). Not shipped.
//!
//! The scenario list (traces, fetch commands, run commands, the concurrent
//! load shape) is in this crate's `README.md`.

pub mod alloc_count;
pub mod args;
pub mod b3;
pub mod convert;
pub mod host;
pub mod measure;
pub mod p0;
pub mod p1;
#[cfg(feature = "metrics")]
pub mod p2d;
#[cfg(feature = "engine")]
pub mod p5;
pub mod run;
pub mod spike2;
pub mod stats;
#[cfg(test)]
mod test_dir;
pub mod trace;
pub mod triggers;
#[cfg(feature = "wire")]
pub mod wire;
