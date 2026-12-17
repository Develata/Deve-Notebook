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

// MT19937 (`genrand` and `init_by_array`) is ported from CPython's
// `Modules/_randommodule.c`, which carries the original authors' notice:
//
//    Copyright (C) 1997 - 2002, Makoto Matsumoto and Takuji Nishimura,
//    All rights reserved.
//
//    Redistribution and use in source and binary forms, with or without
//    modification, are permitted provided that the following conditions
//    are met:
//
//      1. Redistributions of source code must retain the above copyright
//     notice, this list of conditions and the following disclaimer.
//
//      2. Redistributions in binary form must reproduce the above copyright
//     notice, this list of conditions and the following disclaimer in the
//     documentation and/or other materials provided with the distribution.
//
//      3. The names of its contributors may not be used to endorse or promote
//     products derived from this software without specific prior written
//     permission.
//
//    THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
//    "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
//    LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
//    A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR
//    CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
//    EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
//    PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
//    PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
//    LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
//    NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
//    SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
//
//    Any feedback is very welcome.
//    http://www.math.sci.hiroshima-u.ac.jp/~m-mat/MT/emt.html
//    email: m-mat @ math.sci.hiroshima-u.ac.jp (remove space)
//
// CPython v3.13.0, Modules/_randommodule.c and Lib/random.py. Only the
// single-word seed and small positive bounds used by random_checks.
mod cpython {
    const N: usize = 624;
    const HIGH: u32 = 1 << 31;

    pub(super) struct Random {
        state: [u32; N],
        index: usize,
    }

    impl Random {
        pub(super) fn new(seed: u32) -> Self {
            // MT19937 init_by_array with key [seed]. All mixing is mod 2^32.
            let mix = |x: u32, factor| (x ^ (x >> 30)).wrapping_mul(factor);
            let mut state = [0; N];
            state[0] = 19_650_218;
            for i in 1..N {
                state[i] = mix(state[i - 1], 1_812_433_253).wrapping_add(i as u32);
            }
            let mut i = 1;
            for step in 0..(2 * N - 1) {
                let prev = state[i - 1];
                state[i] = if step < N {
                    (state[i] ^ mix(prev, 1_664_525)).wrapping_add(seed)
                } else {
                    (state[i] ^ mix(prev, 1_566_083_941)).wrapping_sub(i as u32)
                };
                i += 1;
                if i == N {
                    state[0] = state[N - 1];
                    i = 1;
                }
            }
            state[0] = HIGH;
            Self { state, index: 0 }
        }

        fn word(&mut self) -> u32 {
            // Twist one word at a time in a ring, then temper its output.
            let i = self.index;
            self.index = (i + 1) % N;
            let y = (self.state[i] & HIGH) | (self.state[self.index] & !HIGH);
            let odd = if y & 1 == 0 { 0 } else { 0x9908_b0df };
            self.state[i] = self.state[(i + 397) % N] ^ (y >> 1) ^ odd;
            let mut x = self.state[i];
            x ^= x >> 11;
            x ^= (x << 7) & 0x9d2c_5680;
            x ^= (x << 15) & 0xefc6_0000;
            x ^ (x >> 18)
        }

        fn random(&mut self) -> f64 {
            let high = u64::from(self.word() >> 5);
            let low = u64::from(self.word() >> 6);
            ((high << 26) | low) as f64 / (1u64 << 53) as f64
        }

        fn below(&mut self, n: usize) -> usize {
            // _randbelow draws getrandbits(n.bit_length()), even for powers of two.
            let bits = n.ilog2() + 1;
            loop {
                let r = (self.word() >> (32 - bits)) as usize;
                if r < n {
                    return r;
                }
            }
        }

        pub(super) fn pair(&mut self) -> (String, String) {
            let alpha: &[u8] = if self.random() < 0.5 { b"ab" } else { b"abcd" };
            let a: String = (0..self.below(200))
                .map(|_| char::from(alpha[self.below(alpha.len())]))
                .collect();
            let mut b = a.clone();
            for _ in 0..self.below(12) {
                let i = self.below(b.len() + 1);
                if !b.is_empty() && self.random() < 0.5 {
                    b.remove(i.min(b.len() - 1));
                } else {
                    b.insert(i, char::from(alpha[self.below(alpha.len())]));
                }
            }
            (a, b)
        }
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
    let result = diff_v1(a, b, DiffLimits::for_tests(d, w)).unwrap();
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
        // All sets are ASCII, hence these scalar indices are byte offsets.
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

fn lines(set: &str, mut consume: impl FnMut(&str, &str, &[u8])) {
    let mut buf = String::new();
    let mut visit = |a: &str, b: &str, limits| {
        line(&mut buf, a, b, limits);
        consume(a, b, buf.as_bytes());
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
        "reference_random" => {
            let mut rng = cpython::Random::new(182);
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
    for set in [
        "binary7",
        "ternary5",
        "random",
        "reference_random",
        "limits",
    ] {
        let mut hash = Sha256::new();
        let mut inputs = Sha256::new();
        let mut cases = 0u64;
        lines(set, |a, b, bytes| {
            if set == "reference_random" {
                inputs.update(a);
                inputs.update(b"\x1f");
                inputs.update(b);
                inputs.update(b"\n");
            }
            hash.update(bytes);
            cases += 1;
        });
        if set == "reference_random" {
            assert_eq!(
                expected[set]["inputs_sha256"],
                format!("{:x}", inputs.finalize())
            );
        }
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
            lines(set, |_, _, bytes| out.write_all(bytes).unwrap());
            out.flush().unwrap();
            panic!(
                "{set}: expected {}, got {cases} cases, {digest}. Compare {} with trace_digests.py --dump {set}",
                expected[set],
                path.display()
            );
        }
    }
}
