//! Myers (1999), bit-vector edit distance. Each bit of positive/negative
//! records the vertical difference (+1/-1) in the current column. Work
//! from low to high bits as if the words were one unsigned integer.

use std::collections::HashMap;

pub(super) struct Pattern {
    masks: HashMap<char, Vec<u64>>,
    words: Vec<Word>,
    last: u64,
    score: usize,
}

#[derive(Clone, Copy)]
struct Word {
    positive: u64,
    negative: u64,
}

const INITIAL: Word = Word {
    positive: !0,
    negative: 0,
};

impl Pattern {
    pub(super) fn new(query: &[char]) -> Self {
        let len = query.len();
        let width = len.div_ceil(64);
        let mut masks = HashMap::new();
        for (i, &c) in query.iter().enumerate() {
            masks.entry(c).or_insert_with(|| vec![0; width])[i / 64] |= 1 << (i % 64);
        }
        Self {
            masks,
            words: vec![INITIAL; width],
            last: 1 << ((len - 1) % 64),
            score: len,
        }
    }

    pub(super) fn reset(&mut self, len: usize) {
        self.words.fill(INITIAL);
        self.score = len;
    }

    /// A free prefix finds a substring. A fixed start charges one for
    /// each leading insertion, by shifting a +1 into the top row.
    pub(super) fn step(&mut self, c: char, fixed_start: bool) -> usize {
        let mask = self.masks.get(&c);
        let mut carry = false;
        let (mut plus, mut minus) = (u64::from(fixed_start), 0);
        let mut delta = (0, 0);
        for (i, word) in self.words.iter_mut().enumerate() {
            let eq = mask.map_or(0, |bits| bits[i]);
            let Word {
                positive: p,
                negative: n,
            } = *word;
            let vertical = eq | n;
            let (sum, next) = (eq & p).carrying_add(p, carry);
            carry = next;
            let horizontal = (sum ^ p) | eq;
            let ph = n | !(horizontal | p);
            let mh = p & horizontal;
            delta = (ph, mh);
            let down = (ph << 1) | plus;
            let up = (mh << 1) | minus;
            (plus, minus) = (ph >> 63, mh >> 63);
            word.positive = up | !(vertical | down);
            word.negative = down & vertical;
        }
        self.score += usize::from(delta.0 & self.last != 0);
        self.score -= usize::from(delta.1 & self.last != 0);
        self.score
    }
}
