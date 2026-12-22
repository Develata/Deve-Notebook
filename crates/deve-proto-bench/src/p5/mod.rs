//! P5-7 measurements, compiled only for the dedicated benchmark.
mod a3;
mod charge;
mod diff;
mod evidence;
mod fixture;
mod hidden_order;
mod keystroke;
mod load;
mod nv1;
mod peaks;
mod run;
mod tables;
pub use run::{artifact_path, parse_maxrss, run};
