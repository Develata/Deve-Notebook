// Named expectations from diff_v1.py, with insertion text expressed as
// scalar spans at the corresponding positions in the draft.
use super::corpus;
use deve_core::diff::{BaseText, DiffLimits, DiffResult, Hunk, StopReason, Trace, diff_v1};
use std::ops::Range;

fn run(a: &str, b: &str, d: u32, w: u64) -> DiffResult {
    diff_v1(a, b, DiffLimits::for_tests(d, w)).unwrap()
}

fn unlimited(a: &str, b: &str) -> DiffResult {
    run(a, b, u32::MAX, u64::MAX)
}

#[test]
fn signed_search_boundaries() {
    let limits = DiffLimits::V1;
    assert_eq!(limits.thresholds(), (10_000, 10_000_000));
    // The precheck is strict. At exactly D_max, every diagonal costs
    // work even when it has no point. One more scalar bypasses the search.
    let text = "b".repeat(10_002);
    let at = diff_v1("a", &text[..10_001], limits).unwrap();
    // Rounds 2i and 2i+1 cost i+1 and i+2. After 3161 pairs,
    // 1757 more probes fit. The next k is -6322 + 2 * 1757.
    assert_eq!(
        at,
        fallback(
            StopReason::WMax,
            Some(6322),
            Some(-2808),
            10_000_000,
            h(0, 1, 0..10_001)
        )
    );
    let over = diff_v1("a", &text, limits).unwrap();
    assert_eq!(
        over,
        fallback(StopReason::Precheck, None, None, 0, h(0, 1, 0..10_002))
    );
}

fn h(pos: u32, del: u32, ins: Range<u32>) -> Hunk {
    Hunk { pos, del, ins }
}

// In these cases every placement is unique and equal to the raw placement.
fn fixed(trace: Trace) -> DiffResult {
    DiffResult {
        hunks: trace.raw.clone(),
        ranges: trace.raw.iter().map(|h| Some((h.pos, h.pos))).collect(),
        trace,
    }
}

fn myers(d: u32, w: u64, raw: Vec<Hunk>) -> DiffResult {
    fixed(Trace {
        reason: StopReason::Myers,
        d: Some(d),
        d_stop: None,
        k_stop: None,
        w,
        raw,
    })
}

fn fallback(
    reason: StopReason,
    d_stop: Option<u32>,
    k_stop: Option<i64>,
    w: u64,
    raw: Hunk,
) -> DiffResult {
    fixed(Trace {
        reason,
        d: None,
        d_stop,
        k_stop,
        w,
        raw: vec![raw],
    })
}

fn one_sided(raw: Hunk, placed: Hunk, range: (u32, u32)) -> DiffResult {
    DiffResult {
        hunks: vec![placed],
        ranges: vec![Some(range)],
        trace: Trace {
            reason: StopReason::OneSided,
            d: None,
            d_stop: None,
            k_stop: None,
            w: 0,
            raw: vec![raw],
        },
    }
}

/// A base whose reported length disagrees with the scalars it yields.
struct LyingBase {
    real: &'static str,
    len: u32,
}

impl BaseText for LyingBase {
    fn len(&self) -> u32 {
        self.len
    }

    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self.real.chars().skip(start as usize)
    }
}

#[test]
fn defect_on_inconsistent_base() {
    // (yielded text, reported length, draft, the check that fires)
    let cases = [
        // Length too large.
        ("a", 2, "", "DiffDefect: cursor start past end"),
        ("a", 2, "a", "DiffDefect: replay deletion past base"),
        ("a", 2, "ab", "DiffDefect: short base tail"),
        ("a", 2, "xy", "DiffDefect: short base tail"),
        // Length too large with no aligned tail (r = 0): the trim passes.
        ("aaaa", 5, "aa", "DiffDefect: replay tail mismatch"),
        // Length too small.
        ("ab", 1, "", "DiffDefect: long base tail"),
        ("ab", 1, "a", "DiffDefect: long base tail"),
        ("ab", 1, "ab", "DiffDefect: long base tail"),
        ("ab", 1, "b", "DiffDefect: long base tail"),
    ];
    for (real, len, draft, want) in cases {
        let base = LyingBase { real, len };
        let got = diff_v1(&base, draft, DiffLimits::for_tests(4, 20))
            .map(|_| ())
            .map_err(|e| e.to_string());
        assert_eq!(
            got,
            Err(want.to_string()),
            "{real:?} reported as {len}, draft {draft:?}"
        );
    }
}

#[test]
fn counterexample_ab_ba() {
    assert_eq!(
        unlimited("ab", "ba"),
        myers(2, 7, vec![h(0, 1, 0..0), h(2, 0, 1..2)])
    );
}

#[test]
fn tie_aa_bab() {
    assert_eq!(
        unlimited("aa", "bab"),
        myers(3, 9, vec![h(0, 0, 0..1), h(1, 1, 2..3)])
    );
}

#[test]
fn slide_aab_aaab() {
    assert_eq!(
        unlimited("aab", "aaab"),
        one_sided(h(2, 0, 2..3), h(0, 0, 0..1), (0, 2))
    );
}

#[test]
fn slide_lf_splices() {
    assert_eq!(
        unlimited("x\ny\nz\n", "x\nz\n"),
        one_sided(h(2, 2, 2..2), h(1, 2, 1..1), (1, 2))
    );
}

#[test]
fn one_sided_long() {
    for n in [4_000, 400_000] {
        let a = "a".repeat(n as usize);
        assert_eq!(
            unlimited(&a, &format!("{a}a")),
            one_sided(h(n, 0, n..n + 1), h(0, 0, 0..1), (0, n))
        );
    }
}

#[test]
fn revisited_diagonal_abbaab_bba() {
    assert_eq!(
        unlimited("abbaab", "bba"),
        myers(3, 16, vec![h(0, 1, 0..0), h(4, 2, 3..3)])
    );
}

#[test]
fn quadratic_work_a_bm() {
    for (m, w) in [(10, 42), (100, 2652), (500, 63_252)] {
        let size = u64::from(m);
        assert_eq!(w, size + 2 + (size + 1).pow(2) / 4);
        assert_eq!(
            unlimited("a", &"b".repeat(m as usize)),
            myers(m + 1, w, vec![h(0, 1, 0..m)])
        );
    }
    assert_eq!(
        run("a", &"b".repeat(500), u32::MAX, 10_000),
        fallback(
            StopReason::WMax,
            Some(198),
            Some(-196),
            10_000,
            h(0, 1, 0..500)
        )
    );
}

fn azb(n: u32, d: u32, w: u64) -> DiffResult {
    let zs = "z".repeat(n as usize);
    run(&format!("a{zs}b"), &format!("c{zs}d"), d, w)
}

fn completed_azb(n: u32, w: u64) -> DiffResult {
    if n == 0 {
        myers(4, 10, vec![h(0, 2, 0..2)])
    } else {
        assert_eq!(w, 2 * u64::from(n) + 11);
        myers(4, w, vec![h(0, 1, 0..1), h(n + 1, 1, n + 1..n + 2)])
    }
}

#[test]
fn work_cutoff_azb() {
    for (n, w) in [(0, 10), (1, 13), (2, 15), (10, 31), (1000, 2011)] {
        assert_eq!(azb(n, u32::MAX, w), completed_azb(n, w));
        assert_eq!(
            azb(n, u32::MAX, w - 1),
            fallback(
                StopReason::WMax,
                Some(4),
                Some(0),
                w - 1,
                h(0, n + 2, 0..n + 2)
            )
        );
    }
}

#[test]
fn distance_cutoff_azb() {
    for (n, w, stopped) in [
        (0, 10, 8),
        (1, 13, 11),
        (2, 15, 12),
        (10, 31, 20),
        (1000, 2011, 1010),
    ] {
        assert_eq!(
            azb(n, 3, u64::MAX),
            fallback(
                StopReason::DMax,
                Some(4),
                None,
                stopped,
                h(0, n + 2, 0..n + 2)
            )
        );
        assert_eq!(azb(n, 4, u64::MAX), completed_azb(n, w));
    }
}

#[test]
fn precheck_xaaaaay_xby() {
    let diff = |d| run("xaaaaay", "xby", d, u64::MAX);
    let raw = h(1, 5, 1..2);
    assert_eq!(diff(6), myers(6, 18, vec![raw.clone()]));
    assert_eq!(
        diff(4),
        fallback(StopReason::DMax, Some(5), None, 11, raw.clone())
    );
    assert_eq!(diff(3), fallback(StopReason::Precheck, None, None, 0, raw));
}

#[test]
fn snake_cap_w5() {
    assert_eq!(
        azb(1000, u32::MAX, 5),
        fallback(StopReason::WMax, Some(2), Some(0), 5, h(0, 1002, 0..1002))
    );
}

#[test]
fn fallback_slide_range() {
    let result = azb(1000, u32::MAX, 5);
    assert_eq!(result.ranges, [Some((0, 0))]);
    assert_eq!(
        result,
        fallback(StopReason::WMax, Some(2), Some(0), 5, h(0, 1002, 0..1002))
    );
}

#[test]
fn trace_matches_reference_digests() {
    corpus::check_digests();
}

#[test]
fn properties_replay_and_distance() {
    for (alphabet, max) in [("ab", 7), ("abc", 5)] {
        corpus::pairs(alphabet, max, |a, b| {
            let result = unlimited(a, b);
            let distance = indel(a.as_bytes(), b.as_bytes());
            for script in [&result.hunks, &result.trace.raw] {
                let mut text = String::new();
                let (mut pos, mut size) = (0, 0);
                for h in script {
                    text.push_str(&a[pos..h.pos as usize]);
                    assert_eq!(text.len(), h.ins.start as usize);
                    text.push_str(&b[h.ins.start as usize..h.ins.end as usize]);
                    pos = (h.pos + h.del) as usize;
                    size += h.del as usize + h.ins.len();
                }
                text.push_str(&a[pos..]);
                assert_eq!(text, b, "{a:?} -> {b:?}");
                assert_eq!(size, distance, "{a:?} -> {b:?}");
            }
            if result.trace.reason == StopReason::Myers {
                let d = distance as u64;
                assert_eq!(result.trace.d, Some(d as u32));
                let prefix = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
                let suffix = a[prefix..]
                    .bytes()
                    .rev()
                    .zip(b[prefix..].bytes().rev())
                    .take_while(|(x, y)| x == y)
                    .count();
                let shorter = (a.len().min(b.len()) - prefix - suffix) as u64;
                let probes = (d + 1) * (d + 2) / 2;
                assert!(result.trace.w <= probes * (1 + shorter), "{a:?} -> {b:?}");
                assert!(
                    result.trace.w <= probes + (2 * d + 1) * shorter,
                    "{a:?} -> {b:?}"
                );
            }
        });
    }

    // The digest alphabets are ASCII. Exercise non-byte offsets in both
    // BaseText implementations, with a slide range reaching the suffix.
    let a = "🦀éℕé";
    let b = "🦀ℕéé";
    let mut expected = myers(2, 7, vec![h(1, 1, 1..1), h(3, 0, 2..3)]);
    expected.ranges[1] = Some((3, 4));
    assert_eq!(unlimited(a, b), expected);
    let scalars: Vec<_> = a.chars().collect();
    assert_eq!(
        diff_v1(&scalars[..], b, DiffLimits::for_tests(2, 7)).unwrap(),
        expected
    );
}

// Independent indel DP on the two small ASCII alphabets.
fn indel(a: &[u8], b: &[u8]) -> usize {
    let mut dp = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            dp[i + 1][j + 1] = if x == y {
                dp[i][j]
            } else {
                1 + dp[i][j + 1].min(dp[i + 1][j])
            };
        }
    }
    dp[a.len()][b.len()]
}
