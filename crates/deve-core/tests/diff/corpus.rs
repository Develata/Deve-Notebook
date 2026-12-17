//! Canonical input and output order from trace_digests.py.
use deve_core::diff::{DiffLimits, StopReason, diff_v1};
use sha2::{Digest, Sha256};
use std::{
    fmt::{Display, Write as _},
    fs,
    io::{BufWriter, Write as _},
    path::Path,
};

pub fn pairs(alphabet: &str, max: usize, mut visit: impl FnMut(&str, &str)) {
    // Extend in lexical order, keeping lengths separate for la, lb, a, b.
    let mut words = vec![vec![String::new()]];
    for len in 1..=max {
        let mut next = Vec::new();
        for prefix in &words[len - 1] {
            for c in alphabet.chars() {
                next.push(format!("{prefix}{c}"));
            }
        }
        words.push(next);
    }
    for left in &words {
        for right in &words {
            for a in left {
                for b in right {
                    visit(a, b);
                }
            }
        }
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    fn pair(&mut self) -> (String, String) {
        let alpha = if self.below(2) == 0 {
            b"ab".as_slice()
        } else {
            b"abcd"
        };
        let a: String = (0..self.below(200))
            .map(|_| char::from(alpha[self.below(alpha.len())]))
            .collect();
        let mut b = a.clone();
        for _ in 0..self.below(12) {
            let i = self.below(b.len() + 1);
            if !b.is_empty() && self.below(2) == 0 {
                b.remove(i.min(b.len() - 1));
            } else {
                b.insert(i, char::from(alpha[self.below(alpha.len())]));
            }
        }
        (a, b)
    }
}

fn field(out: &mut String, value: Option<impl Display>, absent: &str) {
    if let Some(value) = value {
        write!(out, "{value}").unwrap();
    } else {
        out.push_str(absent);
    }
    out.push('\x1f');
}

fn line(out: &mut String, a: &str, b: &str, limits: Option<(u32, u64)>) {
    let (d, w) = limits.unwrap_or((u32::MAX, u64::MAX));
    let result = diff_v1(a, b, DiffLimits::for_tests(d, w));
    let trace = result.trace;
    let reason = match trace.reason {
        StopReason::Equal => "equal",
        StopReason::OneSided => "one-sided",
        StopReason::Precheck => "precheck",
        StopReason::DMax => "d_max",
        StopReason::WMax => "w_max",
        StopReason::Myers => "myers",
    };
    out.clear();
    write!(out, "{a}\x1f{b}\x1f").unwrap();
    field(out, limits.map(|v| v.0), "inf");
    field(out, limits.map(|v| v.1), "inf");
    write!(out, "{reason}\x1f").unwrap();
    field(out, trace.d, "-");
    field(out, trace.d_stop, "-");
    field(out, trace.k_stop, "-");
    write!(out, "{}\x1f", trace.w).unwrap();
    for (i, h) in result.hunks.iter().enumerate() {
        if i != 0 {
            out.push(';');
        }
        // All four sets are ASCII, hence these scalar indices are byte offsets.
        let text = &b[h.ins.start as usize..h.ins.end as usize];
        write!(out, "{},{},{text}", h.pos, h.del).unwrap();
    }
    out.push('\x1f');
    for (i, range) in result.ranges.iter().enumerate() {
        if i != 0 {
            out.push(';');
        }
        match range {
            Some((lo, hi)) => write!(out, "{lo},{hi}").unwrap(),
            None => out.push('-'),
        }
    }
    out.push('\n');
}

fn lines(set: &str, mut consume: impl FnMut(&[u8])) {
    let mut buf = String::new();
    let mut visit = |a: &str, b: &str, limits| {
        line(&mut buf, a, b, limits);
        consume(buf.as_bytes());
    };
    match set {
        "binary7" => pairs("ab", 7, |a, b| visit(a, b, None)),
        "ternary5" => pairs("abc", 5, |a, b| visit(a, b, None)),
        "random" => {
            let mut rng = SplitMix64(182);
            for _ in 0..20_000 {
                let (a, b) = rng.pair();
                visit(&a, &b, None);
            }
        }
        "limits" => pairs("ab", 5, |a, b| {
            for d in 0..=4 {
                for w in [0, 1, 2, 3, 5, 8, 13, 21, 34] {
                    visit(a, b, Some((d, w)));
                }
            }
        }),
        _ => unreachable!(),
    }
}

pub fn check_digests() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/research/2026-12-15-p5-diff/trace_digests.json");
    let expected: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    for set in ["binary7", "ternary5", "random", "limits"] {
        let mut hash = Sha256::new();
        let mut cases = 0u64;
        lines(set, |bytes| {
            hash.update(bytes);
            cases += 1;
        });
        let digest = format!("{:x}", hash.finalize());
        if expected[set]["cases"] != cases || expected[set]["sha256"] != digest {
            // Regenerate only on failure so the passing path retains one line.
            let (file, path) = tempfile::Builder::new()
                .prefix(&format!("diff-v1-{set}-"))
                .tempfile()
                .unwrap()
                .keep()
                .unwrap();
            let mut out = BufWriter::new(file);
            lines(set, |bytes| out.write_all(bytes).unwrap());
            out.flush().unwrap();
            panic!(
                "{set}: expected {}, got {cases} cases, {digest}. Compare {} with trace_digests.py --dump {set}",
                expected[set],
                path.display()
            );
        }
    }
}
