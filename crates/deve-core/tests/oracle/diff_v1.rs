//! Claude's independent oracle for the whole-draft diff, v1 (P5-6, 6b).
//!
//! Written from `docs/work/2-p5.md` ("The diff, v1") and the Python reference
//! `docs/research/2026-12-15-p5-diff/diff_v1.py` only, never from the builder.
//! It favours plain transcription over speed: the middles and B are slices,
//! each round is a map, and the slide is the quadratic enumeration of every
//! start (the reference's `slide_enum`), so it is independent of the builder's
//! linear slide. Use it on small inputs only.

use std::collections::HashMap;

/// A hunk: base position, deleted count, inserted scalars.
pub type OHunk = (usize, usize, Vec<char>);

/// The reference's trace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OTrace {
    pub reason: &'static str,
    pub d: Option<u64>,
    pub d_stop: Option<u64>,
    pub k_stop: Option<i64>,
    pub w: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ODiff {
    pub hunks: Vec<OHunk>,
    pub ranges: Vec<(usize, usize)>,
    pub raw: Vec<OHunk>,
    pub trace: OTrace,
}

struct Stop {
    reason: &'static str,
    d: u64,
    k: Option<i64>,
    w: u64,
}

/// Prefix first, then the suffix of what remains, by the streamed rule.
fn trim(a: &[char], b: &[char]) -> (usize, usize) {
    let mut p = 0;
    while p < a.len() && p < b.len() && a[p] == b[p] {
        p += 1;
    }
    let r = (a.len() - p).min(b.len() - p);
    let mut s = 0;
    for (x, y) in a[a.len() - r..].iter().zip(&b[b.len() - r..]) {
        s = if x == y { s + 1 } else { 0 };
    }
    (p, s)
}

/// The in-grid move rule, shared by search and backtrack. `xr`, `xd`: the
/// values on diagonals k − 1 and k + 1 (−1 for no point). Returns
/// `Some(true)` for the down move, `Some(false)` for the right move.
fn rule(k: i64, d: i64, xr: i64, xd: i64, n: i64, m: i64) -> Option<bool> {
    let right_ok = xr >= 0 && xr < n;
    let down_ok = xd >= 0 && xd - (k + 1) < m;
    if down_ok && (!right_ok || k == -d || (k != d && xr < xd)) {
        Some(true)
    } else if right_ok {
        Some(false)
    } else {
        None
    }
}

/// Forward greedy Myers; returns the moves ('M', 'R', 'D'), D and W.
fn myers(a: &[char], b: &[char], d_max: u64, w_max: u64) -> Result<(Vec<u8>, u64, u64), Stop> {
    let (n, m) = (a.len() as i64, b.len() as i64);
    let mut v: HashMap<i64, i64> = HashMap::new();
    let mut rounds: Vec<HashMap<i64, i64>> = Vec::new();
    let mut w: u64 = 0;
    let mut d: i64 = 0;
    loop {
        if d as u64 > d_max {
            return Err(Stop {
                reason: "d_max",
                d: d as u64,
                k: None,
                w,
            });
        }
        let mut lo = (-d).max(-m);
        let hi = d.min(n);
        if (lo + d).rem_euclid(2) == 1 {
            lo += 1;
        }
        let mut stored = HashMap::new();
        let mut k = lo;
        while k <= hi {
            if w == w_max {
                return Err(Stop {
                    reason: "w_max",
                    d: d as u64,
                    k: Some(k),
                    w,
                });
            }
            w += 1;
            let mut x = if d == 0 {
                0
            } else {
                let xr = *v.get(&(k - 1)).unwrap_or(&-1);
                let xd = *v.get(&(k + 1)).unwrap_or(&-1);
                match rule(k, d, xr, xd, n, m) {
                    Some(true) => xd,
                    Some(false) => xr + 1,
                    None => {
                        v.insert(k, -1);
                        stored.insert(k, -1);
                        k += 2;
                        continue;
                    }
                }
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                if w == w_max {
                    return Err(Stop {
                        reason: "w_max",
                        d: d as u64,
                        k: Some(k),
                        w,
                    });
                }
                w += 1;
                x += 1;
                y += 1;
            }
            v.insert(k, x);
            stored.insert(k, x);
            if x == n && y == m {
                rounds.push(stored);
                return Ok((backtrack(n, m, &rounds, d, k), d as u64, w));
            }
            k += 2;
        }
        rounds.push(stored);
        d += 1;
    }
}

fn backtrack(n: i64, m: i64, rounds: &[HashMap<i64, i64>], d_end: i64, k_end: i64) -> Vec<u8> {
    let mut moves = Vec::new();
    let (mut x, mut k) = (n, k_end);
    for d in (1..=d_end).rev() {
        let prev = &rounds[(d - 1) as usize];
        let xr = *prev.get(&(k - 1)).unwrap_or(&-1);
        let xd = *prev.get(&(k + 1)).unwrap_or(&-1);
        let down = rule(k, d, xr, xd, n, m).expect("a point on the path has a predecessor");
        let (x0, kp, mv) = if down {
            (xd, k + 1, b'D')
        } else {
            (xr + 1, k - 1, b'R')
        };
        for _ in 0..(x - x0) {
            moves.push(b'M');
        }
        moves.push(mv);
        x = if mv == b'R' { x0 - 1 } else { x0 };
        k = kp;
    }
    for _ in 0..x {
        moves.push(b'M');
    }
    moves.reverse();
    moves
}

fn raw_hunks(a: &[char], b: &[char], moves: &[u8], base: usize) -> Vec<OHunk> {
    let (mut out, mut x, mut y, mut i) = (Vec::new(), 0, 0, 0);
    while i < moves.len() {
        if moves[i] == b'M' {
            assert_eq!(a[x], b[y]);
            x += 1;
            y += 1;
            i += 1;
            continue;
        }
        let (start, mut dels, mut ins) = (x, 0, Vec::new());
        while i < moves.len() && moves[i] != b'M' {
            if moves[i] == b'R' {
                x += 1;
                dels += 1;
            } else {
                ins.push(b[y]);
                y += 1;
            }
            i += 1;
        }
        out.push((base + start, dels, ins));
    }
    assert!(x == a.len() && y == b.len());
    out
}

/// S2's slide by enumeration of every start (quadratic).
fn slide_enum(base: &[char], hunks: &[OHunk]) -> (Vec<OHunk>, Vec<(usize, usize)>) {
    let (mut out, mut ranges) = (Vec::new(), Vec::new());
    for (i, (p, l, t)) in hunks.iter().enumerate() {
        let left = if i > 0 {
            hunks[i - 1].0 + hunks[i - 1].1
        } else {
            0
        };
        let right = if i + 1 < hunks.len() {
            hunks[i + 1].0
        } else {
            base.len()
        };
        let window_b = &base[left..right];
        let mut window_r: Vec<char> = base[left..*p].to_vec();
        window_r.extend_from_slice(t);
        window_r.extend_from_slice(&base[p + l..right]);
        let cands: Vec<usize> = (0..=(right - left - l))
            .filter(|&q| {
                window_r[..q] == window_b[..q] && window_r[q + t.len()..] == window_b[q + l..]
            })
            .collect();
        assert!(cands.contains(&(p - left)));
        let q = cands[0];
        out.push((left + q, *l, window_r[q..q + t.len()].to_vec()));
        ranges.push((left + cands[0], left + *cands.last().unwrap()));
    }
    (out, ranges)
}

/// The diff at the given limits (`u64::MAX` for none).
pub fn diff(a: &[char], b: &[char], d_max: u64, w_max: u64) -> ODiff {
    let (p, s) = trim(a, b);
    let (n_mid, m_mid) = (a.len() - p - s, b.len() - p - s);
    let mut trace = OTrace {
        reason: "",
        d: None,
        d_stop: None,
        k_stop: None,
        w: 0,
    };
    let whole = || vec![(p, n_mid, b[p..p + m_mid].to_vec())];
    let raw = if n_mid == 0 && m_mid == 0 {
        trace.reason = "equal";
        return ODiff {
            hunks: vec![],
            ranges: vec![],
            raw: vec![],
            trace,
        };
    } else if n_mid == 0 || m_mid == 0 {
        trace.reason = "one-sided";
        whole()
    } else if (n_mid as i64 - m_mid as i64).unsigned_abs() > d_max {
        trace.reason = "precheck";
        whole()
    } else {
        let (am, bm) = (&a[p..p + n_mid], &b[p..p + m_mid]);
        match myers(am, bm, d_max, w_max) {
            Ok((moves, d, w)) => {
                trace.reason = "myers";
                trace.d = Some(d);
                trace.w = w;
                raw_hunks(am, bm, &moves, p)
            }
            Err(stop) => {
                trace.reason = stop.reason;
                trace.d_stop = Some(stop.d);
                trace.k_stop = stop.k;
                trace.w = stop.w;
                whole()
            }
        }
    };
    let (hunks, ranges) = slide_enum(a, &raw);
    ODiff {
        hunks,
        ranges,
        raw,
        trace,
    }
}

/// splitmix64 with `below(n) = next() % n`, as `trace_digests.py` defines it.
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The 20,000 seeded pairs of `trace_digests.py`'s `random` set.
pub fn random_pairs(seed: u64, cases: usize) -> Vec<(String, String)> {
    let mut rng = SplitMix64(seed);
    let mut out = Vec::with_capacity(cases);
    for _ in 0..cases {
        let alpha: &[char] = if rng.below(2) == 0 {
            &['a', 'b']
        } else {
            &['a', 'b', 'c', 'd']
        };
        let len = rng.below(200);
        let a: String = (0..len)
            .map(|_| alpha[rng.below(alpha.len() as u64) as usize])
            .collect();
        let mut b: Vec<char> = a.chars().collect();
        for _ in 0..rng.below(12) {
            let i = rng.below(b.len() as u64 + 1) as usize;
            if !b.is_empty() && rng.below(2) == 0 {
                b.remove(i.min(b.len() - 1));
            } else {
                b.insert(i, alpha[rng.below(alpha.len() as u64) as usize]);
            }
        }
        out.push((a, b.into_iter().collect()));
    }
    out
}

/// Every pair over `alpha` with lengths `0..=max` each, in the reference's order.
pub fn pairs(alpha: &[char], max: usize) -> Vec<(String, String)> {
    let words = |len: usize| -> Vec<String> {
        let mut out = vec![String::new()];
        for _ in 0..len {
            out = out
                .iter()
                .flat_map(|w| alpha.iter().map(move |c| format!("{w}{c}")))
                .collect();
        }
        out
    };
    let mut out = Vec::new();
    for la in 0..=max {
        for lb in 0..=max {
            for a in words(la) {
                for b in words(lb) {
                    out.push((a.clone(), b));
                }
            }
        }
    }
    out
}

/// `trace_digests.py`'s canonical line (`u64::MAX` limits print as `inf`).
pub fn line(a: &str, b: &str, d_max: u64, w_max: u64, r: &ODiff) -> String {
    let opt = |x: Option<String>| x.unwrap_or_else(|| "-".into());
    let lim = |x: u64| {
        if x == u64::MAX {
            "inf".to_string()
        } else {
            x.to_string()
        }
    };
    let hunks: Vec<String> = r
        .hunks
        .iter()
        .map(|(p, l, t)| format!("{p},{l},{}", t.iter().collect::<String>()))
        .collect();
    let ranges: Vec<String> = r
        .ranges
        .iter()
        .map(|(lo, hi)| format!("{lo},{hi}"))
        .collect();
    let f = [
        a.to_string(),
        b.to_string(),
        lim(d_max),
        lim(w_max),
        r.trace.reason.to_string(),
        opt(r.trace.d.map(|x| x.to_string())),
        opt(r.trace.d_stop.map(|x| x.to_string())),
        opt(r.trace.k_stop.map(|x| x.to_string())),
        r.trace.w.to_string(),
        hunks.join(";"),
        ranges.join(";"),
    ];
    f.join("\u{1f}") + "\n"
}
