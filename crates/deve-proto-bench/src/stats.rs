//! Latency summaries.

use serde::{Deserialize, Serialize};

/// A latency distribution in nanoseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Percentiles {
    /// Number of samples.
    pub count: u64,
    /// Median (nearest rank).
    pub p50_ns: u64,
    /// 95th percentile (nearest rank).
    pub p95_ns: u64,
    /// 99th percentile (nearest rank).
    pub p99_ns: u64,
    /// Largest sample.
    pub max_ns: u64,
    /// Sum of all samples (so totals can be cross-checked).
    pub sum_ns: u64,
}

/// Nearest-rank percentile summary, or `None` for no samples. Sorts a copy,
/// so the caller's order (event order) is kept.
pub fn percentiles(samples: &[u64]) -> Option<Percentiles> {
    summarize(&mut samples.to_vec())
}

pub(crate) fn summarize(s: &mut [u64]) -> Option<Percentiles> {
    if s.is_empty() {
        return None;
    }
    s.sort_unstable();
    let rank = |p: u64| {
        // Nearest rank: the smallest value with at least p% of samples at
        // or below it.
        let n = s.len() as u64;
        let r = (p * n).div_ceil(100).max(1);
        s[(r - 1) as usize]
    };
    Some(Percentiles {
        count: s.len() as u64,
        p50_ns: rank(50),
        p95_ns: rank(95),
        p99_ns: rank(99),
        max_ns: *s.last().expect("non-empty"),
        sum_ns: s.iter().sum(),
    })
}

/// Percentiles of the samples whose flag equals `want`.
pub fn percentiles_where(samples: &[u64], flags: &[bool], want: bool) -> Option<Percentiles> {
    let picked: Vec<u64> = samples
        .iter()
        .zip(flags)
        .filter(|&(_, &f)| f == want)
        .map(|(&s, _)| s)
        .collect();
    percentiles(&picked)
}
