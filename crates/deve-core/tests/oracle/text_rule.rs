//! Claude's independent text-edit oracle (P5-6, step 3): the stale-base rules
//! of `docs/work/2-s2.md` §2.2 and the ranges and hunks of `docs/work/2-s1.md`
//! §3 with errata F1, F2, U11 and U14, on explicit character lists. Written
//! from the signed text, never from the builder.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Reason {
    RunBroken = 1,
    GapBroken = 2,
    AmbiguousSlide = 3,
}

/// A splice against `B`; `index` is its place in the request's list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Splice {
    pub index: u32,
    pub pos: usize,
    pub len: usize,
    pub text: String,
    /// A whole draft's slide: the smallest and largest start. Equal otherwise.
    pub starts: (usize, usize),
}

impl Splice {
    pub fn at(index: u32, pos: usize, len: usize, text: &str) -> Self {
        Self {
            index,
            pos,
            len,
            text: text.into(),
            starts: (pos, pos),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Range {
    pub splice: u32,
    pub lo: usize,
    pub hi: usize,
    pub reason: Reason,
}

/// `B`'s visible characters, and `C`'s whole order, hidden characters
/// included, with each one's visibility.
pub struct Cut<'a, K> {
    pub b: &'a [K],
    pub c: &'a [(K, bool)],
}

/// One hunk, without the splice's own fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hunk<K> {
    pub range: Range,
    /// `None` is the start, and for `right` the end.
    pub left: Option<K>,
    pub right: Option<K>,
    /// Positions in `C`'s visible text with their characters.
    pub intruding: Vec<(usize, K)>,
    /// Each with its own nearest surviving neighbours.
    pub missing: Vec<(K, Option<K>, Option<K>)>,
    pub starts: Vec<usize>,
}

impl<K: Copy + Ord> Cut<'_, K> {
    fn visible(&self) -> BTreeMap<K, usize> {
        let shown = self.c.iter().filter(|(_, v)| *v);
        shown.enumerate().map(|(i, (k, _))| (*k, i)).collect()
    }

    /// The gap between `b[p - 1]` and `b[p]`, the sentinels included, is clean.
    fn clean(&self, p: usize) -> bool {
        let at = self.visible();
        let left = match p.checked_sub(1) {
            None => Some(0),
            Some(i) => at.get(&self.b[i]).map(|x| x + 1),
        };
        let right = match self.b.get(p) {
            None => Some(at.len()),
            Some(k) => at.get(k).copied(),
        };
        left.is_some() && left == right
    }

    /// `C` holds a new visible character between `b[g - 1]` and `b[g]`,
    /// whether those two are visible or not.
    fn intrudes(&self, g: usize) -> bool {
        let of = |k: &K| {
            let at = self.c.iter().position(|(x, _)| x == k);
            at.expect("B's characters are in C's order")
        };
        let old: BTreeSet<K> = self.b.iter().copied().collect();
        let (lo, hi) = (of(&self.b[g - 1]), of(&self.b[g]));
        self.c[lo..hi].iter().any(|(k, v)| *v && !old.contains(k))
    }

    /// The gap the splice's insert goes into; `None` when no gap qualifies.
    pub fn gap(&self, s: &Splice) -> Option<usize> {
        match s.len {
            0 => self.clean(s.pos).then_some(s.pos),
            1 => [s.pos, s.pos + 1].into_iter().find(|&g| self.clean(g)),
            _ => Some(s.pos + 1),
        }
    }

    /// The splice's failing ranges, ordered and without repeats (U14).
    pub fn ranges(&self, s: &Splice) -> Vec<Range> {
        let range = |lo, hi, reason| Range {
            splice: s.index,
            lo,
            hi,
            reason,
        };
        let (first, last) = s.starts;
        if first != last {
            // The slide's range, its boundary gaps and its adjacent anchors
            // are untouched exactly when each of these gaps is clean.
            if (first..=last + s.len).all(|g| self.clean(g)) {
                return Vec::new();
            }
            return vec![range(first, last + s.len, Reason::AmbiguousSlide)];
        }
        let at = self.visible();
        let (p, q) = (s.pos, s.pos + s.len);
        let mut out = Vec::new();
        let mut i = p;
        while i < q {
            let lo = i;
            while i < q && !at.contains_key(&self.b[i]) {
                i += 1;
            }
            if lo < i {
                out.push(range(lo, i, Reason::RunBroken));
            } else {
                i += 1;
            }
        }
        let inside = (p + 1..q).filter(|&g| self.intrudes(g));
        out.extend(inside.map(|g| range(g, g, Reason::RunBroken)));
        if !s.text.is_empty() && s.len <= 1 && self.gap(s).is_none() {
            out.push(range(p, p, Reason::GapBroken));
        }
        out.sort();
        out.dedup();
        out
    }

    /// The nearest characters of `B` outside `[lo, hi)` still visible in `C`.
    fn anchors(&self, lo: usize, hi: usize) -> (Option<K>, Option<K>) {
        let at = self.visible();
        let shown = |k: &&K| at.contains_key(*k);
        (
            self.b[..lo].iter().rev().find(shown).copied(),
            self.b[hi..].iter().find(shown).copied(),
        )
    }

    /// The hunks of the failing ranges `listed` keeps, in order; an intruder
    /// goes to the first of them whose anchors enclose it.
    pub fn hunks(&self, splices: &[Splice], listed: impl Fn(&Range) -> bool) -> Vec<Hunk<K>> {
        let at = self.visible();
        let old: BTreeSet<K> = self.b.iter().copied().collect();
        let mut told = BTreeSet::new();
        let mut out = Vec::new();
        for s in splices {
            for r in self.ranges(s).into_iter().filter(&listed) {
                let (left, right) = self.anchors(r.lo, r.hi);
                let from = left.map_or(0, |k| at[&k] + 1);
                let to = right.map_or(at.len(), |k| at[&k]);
                let mut intruding: Vec<(usize, K)> = at
                    .iter()
                    .filter(|(k, i)| (from..to).contains(*i) && !old.contains(k))
                    .map(|(k, i)| (*i, *k))
                    .filter(|(_, k)| told.insert(*k))
                    .collect();
                intruding.sort();
                // A run or slide range lists its own characters; a gap range
                // its two neighbours (F2).
                let listed = if r.lo == r.hi {
                    r.lo.saturating_sub(1)..(r.hi + 1).min(self.b.len())
                } else {
                    r.lo..r.hi
                };
                let missing = listed
                    .filter(|&i| !at.contains_key(&self.b[i]))
                    .map(|i| {
                        let (l, r) = self.anchors(i, i + 1);
                        (self.b[i], l, r)
                    })
                    .collect();
                let starts = match r.reason {
                    Reason::AmbiguousSlide => (s.starts.0..=s.starts.1).collect(),
                    _ => Vec::new(),
                };
                out.push(Hunk {
                    range: r,
                    left,
                    right,
                    intruding,
                    missing,
                    starts,
                });
            }
        }
        out
    }
}
