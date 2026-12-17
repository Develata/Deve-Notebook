//! CPython's `random.Random`, ported for the reference's own random set
//! (`diff_v1.py`'s `random_checks`). Written by Claude from CPython's
//! `_randommodule.c` and `random.py`; checked against `trace_digests.json`'s
//! `reference_random.inputs_sha256`.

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

/// CPython's `random.Random` for an integer seed, as far as `diff_v1.py`'s
/// `random_checks` uses it: MT19937 seeded by `init_by_array` with the seed's
/// 32-bit words, `random()` from two draws (53 bits), and `_randbelow(n)` by
/// rejection on `getrandbits(n.bit_length())`, which `randrange` and `choice`
/// call. Written from CPython's `_randommodule.c` and `random.py`.
pub struct PyRandom {
    mt: [u32; 624],
    index: usize,
}

impl PyRandom {
    /// `random.Random(seed)` for `0 <= seed < 2**32`.
    pub fn new(seed: u32) -> Self {
        let mut r = Self {
            mt: [0; 624],
            index: 624,
        };
        r.init_genrand(19_650_218);
        let key = [seed];
        let (mut i, mut j) = (1usize, 0usize);
        for _ in 0..624.max(key.len()) {
            let prev = r.mt[i - 1] ^ (r.mt[i - 1] >> 30);
            r.mt[i] = (r.mt[i] ^ prev.wrapping_mul(1_664_525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                r.mt[0] = r.mt[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            let prev = r.mt[i - 1] ^ (r.mt[i - 1] >> 30);
            r.mt[i] = (r.mt[i] ^ prev.wrapping_mul(1_566_083_941)).wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                r.mt[0] = r.mt[623];
                i = 1;
            }
        }
        r.mt[0] = 0x8000_0000;
        r.index = 624;
        r
    }

    fn init_genrand(&mut self, s: u32) {
        self.mt[0] = s;
        for i in 1..624 {
            let prev = self.mt[i - 1] ^ (self.mt[i - 1] >> 30);
            self.mt[i] = 1_812_433_253u32.wrapping_mul(prev).wrapping_add(i as u32);
        }
        self.index = 624;
    }

    fn genrand(&mut self) -> u32 {
        if self.index >= 624 {
            for k in 0..624 {
                let y = (self.mt[k] & 0x8000_0000) | (self.mt[(k + 1) % 624] & 0x7fff_ffff);
                let mut v = self.mt[(k + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_b0df;
                }
                self.mt[k] = v;
            }
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    /// `random()`.
    pub fn random(&mut self) -> f64 {
        let a = self.genrand() >> 5;
        let b = self.genrand() >> 6;
        (f64::from(a) * 67_108_864.0 + f64::from(b)) / 9_007_199_254_740_992.0
    }

    /// `getrandbits(k)` for `1 <= k <= 32`.
    fn getrandbits(&mut self, k: u32) -> u32 {
        self.genrand() >> (32 - k)
    }

    /// `_randbelow(n)` for `1 <= n < 2**32`.
    pub fn below(&mut self, n: u32) -> u32 {
        let k = 32 - n.leading_zeros();
        loop {
            let r = self.getrandbits(k);
            if r < n {
                return r;
            }
        }
    }
}

/// `diff_v1.py`'s `random_checks(seed, cases)` inputs, in order.
pub fn reference_random_pairs(seed: u32, cases: usize) -> Vec<(String, String)> {
    let mut rng = PyRandom::new(seed);
    let mut out = Vec::with_capacity(cases);
    for _ in 0..cases {
        let alpha: &[char] = if rng.random() < 0.5 {
            &['a', 'b']
        } else {
            &['a', 'b', 'c', 'd']
        };
        let len = rng.below(200);
        let a: String = (0..len)
            .map(|_| alpha[rng.below(alpha.len() as u32) as usize])
            .collect();
        let mut b: Vec<char> = a.chars().collect();
        for _ in 0..rng.below(12) {
            let i = rng.below(b.len() as u32 + 1) as usize;
            if !b.is_empty() && rng.random() < 0.5 {
                b.remove(i.min(b.len() - 1));
            } else {
                b.insert(i, alpha[rng.below(alpha.len() as u32) as usize]);
            }
        }
        out.push((a, b.into_iter().collect()));
    }
    out
}
