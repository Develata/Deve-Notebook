//! The builder's diff against Claude's independent oracle (P5-6, 6b): exact
//! hunks, slide ranges, raw hunks and trace, exhaustively on small alphabets,
//! over a limits sweep, and on seeded random pairs at both sides of each
//! input's D and W thresholds. The random pairs are two sets: splitmix64's,
//! and the reference's own (`diff_v1.py`'s `random_checks`, CPython's
//! Mersenne Twister seeded with 182, through `pyrandom`).

#[path = "../oracle/diff_v1.rs"]
mod oracle;
#[path = "../oracle/pyrandom.rs"]
mod pyrandom;

use std::path::Path;

use sha2::{Digest, Sha256};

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

/// A hunk with its insertion read from the draft range it names (raw hunks
/// name the middle's own text, at the same draft offset).
fn hunk(draft: &[char], h: &Hunk) -> OHunk {
    let ins = draft[h.ins.start as usize..h.ins.end as usize].to_vec();
    (h.pos as usize, h.del as usize, ins)
}

/// The draft range each hunk of an ordered script inserts: its base position
/// shifted by the net length change of the hunks before it.
fn draft_ranges(script: &[OHunk]) -> Vec<(usize, usize)> {
    let mut shift = 0isize;
    script
        .iter()
        .map(|(pos, del, ins)| {
            let start = pos.checked_add_signed(shift).unwrap();
            shift += ins.len() as isize - *del as isize;
            (start, start + ins.len())
        })
        .collect()
}

fn ins_ranges(script: &[Hunk]) -> Vec<(usize, usize)> {
    script
        .iter()
        .map(|h| (h.ins.start as usize, h.ins.end as usize))
        .collect()
}

/// Compares every field; panics with the input on the first difference.
fn same(a: &str, b: &str, d_max: u32, w_max: u64) -> ODiff {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let want = oracle::diff(&ac, &bc, u64::from(d_max), w_max);
    let got: DiffResult = diff_v1(&ac[..], b, DiffLimits::for_tests(d_max, w_max)).unwrap();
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
    let raw: Vec<OHunk> = got.trace.raw.iter().map(|h| hunk(&bc, h)).collect();
    assert_eq!(raw, want.raw, "raw hunks: {ctx}");
    assert_eq!(
        ins_ranges(&got.hunks),
        draft_ranges(&want.hunks),
        "draft ranges: {ctx}"
    );
    assert_eq!(
        ins_ranges(&got.trace.raw),
        draft_ranges(&want.raw),
        "raw draft ranges: {ctx}"
    );
    let t = &got.trace;
    assert_eq!(reason(t.reason), want.trace.reason, "reason: {ctx}");
    assert_eq!(t.d.map(u64::from), want.trace.d, "D: {ctx}");
    assert_eq!(t.d_stop.map(u64::from), want.trace.d_stop, "d_stop: {ctx}");
    assert_eq!(t.k_stop, want.trace.k_stop, "k_stop: {ctx}");
    assert_eq!(t.w, want.trace.w, "W: {ctx}");
    want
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
fn reference_random_inputs() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/research/2026-12-15-p5-diff/trace_digests.json");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut hash = Sha256::new();
    for (a, b) in pyrandom::reference_random_pairs(182, 20_000) {
        hash.update(format!("{a}\u{1f}{b}\n"));
    }
    assert_eq!(
        json["reference_random"]["inputs_sha256"],
        format!("{:x}", hash.finalize())
    );
}

#[test]
fn random_thresholds() {
    let sets = [
        oracle::random_pairs(182, 20_000),
        pyrandom::reference_random_pairs(182, 20_000),
    ];
    for (a, b) in sets.into_iter().flatten() {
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
