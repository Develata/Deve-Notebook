//! The builder's diff against Claude's independent oracle (P5-6, 6b): exact
//! hunks, slide ranges, raw hunks and trace, exhaustively on small alphabets,
//! over a limits sweep, and on seeded random pairs at both sides of each
//! input's D and W thresholds.

#[path = "../oracle/diff_v1.rs"]
mod oracle;

use deve_core::diff::{DiffLimits, DiffResult, Hunk, StopReason, diff_v1};
use oracle::{ODiff, OHunk};

fn reason(r: StopReason) -> &'static str {
    match r {
        StopReason::Equal => "equal",
        StopReason::OneSided => "one-sided",
        StopReason::Precheck => "precheck",
        StopReason::DMax => "d_max",
        StopReason::WMax => "w_max",
        StopReason::Myers => "myers",
    }
}

fn hunk(draft: &[char], h: &Hunk) -> OHunk {
    let ins = draft[h.ins.start as usize..h.ins.end as usize].to_vec();
    (h.pos as usize, h.del as usize, ins)
}

/// Compares every field; panics with the input on the first difference.
fn same(a: &str, b: &str, d_max: u32, w_max: u64) -> ODiff {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let want = oracle::diff(&ac, &bc, u64::from(d_max), w_max);
    let got: DiffResult = diff_v1(&ac[..], b, DiffLimits::for_tests(d_max, w_max));
    let ctx = format!("{a:?} -> {b:?} at d_max {d_max}, w_max {w_max}");
    let hunks: Vec<OHunk> = got.hunks.iter().map(|h| hunk(&bc, h)).collect();
    assert_eq!(hunks, want.hunks, "hunks: {ctx}");
    let ranges: Vec<Option<(usize, usize)>> = want.ranges.iter().map(|&r| Some(r)).collect();
    let got_ranges: Vec<Option<(usize, usize)>> = got
        .ranges
        .iter()
        .map(|r| r.map(|(lo, hi)| (lo as usize, hi as usize)))
        .collect();
    assert_eq!(got_ranges, ranges, "ranges: {ctx}");
    let raw: Vec<OHunk> = got.trace.raw.iter().map(|h| hunk_raw(&bc, h)).collect();
    assert_eq!(raw, want.raw, "raw hunks: {ctx}");
    let t = &got.trace;
    assert_eq!(reason(t.reason), want.trace.reason, "reason: {ctx}");
    assert_eq!(t.d.map(u64::from), want.trace.d, "D: {ctx}");
    assert_eq!(t.d_stop.map(u64::from), want.trace.d_stop, "d_stop: {ctx}");
    assert_eq!(t.k_stop, want.trace.k_stop, "k_stop: {ctx}");
    assert_eq!(t.w, want.trace.w, "W: {ctx}");
    want
}

/// Raw hunks name their insertion as a draft range too (before the slide the
/// range is the middle's own text, which the replay places at the same
/// offset), so the same conversion applies.
fn hunk_raw(draft: &[char], h: &Hunk) -> OHunk {
    hunk(draft, h)
}

#[test]
fn exhaustive_unlimited() {
    for (alpha, max) in [(&['a', 'b'][..], 7), (&['a', 'b', 'c'][..], 5)] {
        for (a, b) in oracle::pairs(alpha, max) {
            same(&a, &b, u32::MAX, u64::MAX);
        }
    }
}

#[test]
fn limits_sweep() {
    for (a, b) in oracle::pairs(&['a', 'b'], 5) {
        for d in 0..=5 {
            for w in 0..=40 {
                same(&a, &b, d, w);
            }
        }
    }
}

#[test]
fn random_thresholds() {
    for (a, b) in oracle::random_pairs(182, 20_000) {
        let free = same(&a, &b, u32::MAX, u64::MAX);
        if free.trace.reason != "myers" {
            continue;
        }
        let d = u32::try_from(free.trace.d.unwrap()).unwrap();
        let w = free.trace.w;
        for d_max in [d.saturating_sub(1), d] {
            same(&a, &b, d_max, u64::MAX);
        }
        for w_max in [w - 1, w] {
            same(&a, &b, u32::MAX, w_max);
        }
    }
}
