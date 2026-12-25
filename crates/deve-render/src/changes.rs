//! Where a place of an earlier text is now.

use std::collections::VecDeque;

use crate::document::TextRevision;

/// Which of its two neighbours a position belongs to.
///
/// One offset can have two places on screen: at a soft line break, at a change
/// of direction, and around hidden syntax. And when text is inserted at it, it
/// can stay before that text or go after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Affinity {
    /// It belongs with the character before it.
    Before,
    /// It belongs with the character after it.
    After,
}

/// A place between two characters of one text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pos {
    /// Bytes of UTF-8 before it. It lies on a character boundary.
    pub offset: usize,
    /// The neighbour that it belongs to.
    pub affinity: Affinity,
}

/// Replacements that are kept, except that the last change is kept whole.
const KEPT: usize = 8192;

/// `old` bytes at `at` became `new` ones. `at` is an offset before the change.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Replaced {
    pub at: u32,
    pub old: u32,
    pub new: u32,
}

/// The last changes of a text.
///
/// **Invariant:** `steps` are consecutive and ascending: the first one starts
/// from `first`, and each other one from the revision that the one before it
/// leads to. Their replacements lie in `replaced` one after another, in each
/// step ascending and disjoint.
#[derive(Debug)]
pub(crate) struct Changes {
    first: TextRevision,
    /// The revision that a step leads to, and how many replacements it has.
    steps: VecDeque<(TextRevision, usize)>,
    replaced: VecDeque<Replaced>,
}

impl Changes {
    pub fn new(revision: TextRevision) -> Self {
        Self {
            first: revision,
            steps: VecDeque::new(),
            replaced: VecDeque::new(),
        }
    }

    /// Adds the step to `to`. Drops the oldest ones beyond [`KEPT`] first, so
    /// neither list ever has more places than that, except while the last step
    /// alone needs them.
    pub fn push(&mut self, to: TextRevision, replaced: impl ExactSizeIterator<Item = Replaced>) {
        let new = replaced.len();
        while (self.steps.len() == KEPT || self.replaced.len() + new > KEPT)
            && let Some((to, count)) = self.steps.pop_front()
        {
            self.replaced.drain(..count);
            self.first = to;
        }
        self.replaced.shrink_to(KEPT);
        self.replaced.extend(replaced);
        self.steps.push_back((to, new));
    }

    /// Where `at`, a place in the text of `from`, is in the last text. `None`
    /// if `from` is no revision of this text, or its steps have been dropped.
    ///
    /// The place goes with the neighbour that it belongs to. If that one was
    /// deleted, it goes to the nearest one on the same side that was not.
    ///
    /// O(log steps + replacements since `from`).
    pub fn map(&self, from: TextRevision, at: Pos) -> Option<Pos> {
        let next = if from == self.first {
            0
        } else {
            1 + self.steps.binary_search_by_key(&from, |s| s.0).ok()?
        };
        let since: usize = self.steps.range(next..).map(|s| s.1).sum();
        let mut replaced = self.replaced.range(self.replaced.len() - since..);
        let mut offset = at.offset;
        for (_, count) in self.steps.range(next..) {
            offset = step(replaced.by_ref().take(*count), offset, at.affinity);
        }
        Some(Pos { offset, ..at })
    }
}

/// The new place of `offset` after one step.
fn step<'a>(
    replaced: impl Iterator<Item = &'a Replaced>,
    mut offset: usize,
    affinity: Affinity,
) -> usize {
    // What the replacements so far add and take away. A place `at` that is not
    // in one of them is `at + added - taken` now.
    let (mut added, mut taken) = (0, 0);
    // Replacements that touch, up to the last one: where they start now, and
    // where they end in the old text.
    let mut touching: Option<(usize, usize)> = None;
    for r in replaced {
        let (at, old, new) = (r.at as usize, r.old as usize, r.new as usize);
        match affinity {
            Affinity::After if at <= offset => offset = offset.max(at + old),
            Affinity::Before if at < offset => {
                let start = touching
                    .filter(|t| t.1 == at)
                    .map_or(at + added - taken, |t| t.0);
                touching = Some((start, at + old));
            }
            // It is behind the place. The rest is taken from the iterator all
            // the same, since the next step follows.
            _ => continue,
        }
        added += new;
        taken += old;
    }
    match touching {
        Some((start, end)) if end >= offset => start,
        _ => offset + added - taken,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn at(offset: usize, affinity: Affinity) -> Pos {
        Pos { offset, affinity }
    }

    /// Every character has a number of its own, so where a place went can be
    /// seen without an offset.
    fn follow(old: &[u32], new: &[u32], at: Pos) -> usize {
        match at.affinity {
            Affinity::Before => {
                let kept = old[..at.offset].iter().rev();
                let place = |c: &u32| new.iter().position(|n| n == c);
                kept.filter_map(place).next().map_or(0, |i| i + 1)
            }
            Affinity::After => {
                let place = |c: &u32| new.iter().position(|n| n == c);
                let kept = old[at.offset..].iter();
                kept.filter_map(place).next().unwrap_or(new.len())
            }
        }
    }

    #[test]
    fn places_follow_their_neighbours() {
        // Each step cuts the text at some places; between two cuts there is
        // something to delete and something to insert.
        let part = (0usize..3, 0usize..4, 0usize..3);
        let steps = prop::collection::vec(prop::collection::vec(part, 0..6), 1..5);
        let config = ProptestConfig {
            cases: 20_000,
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x6a_0020),
            failure_persistence: None,
            ..ProptestConfig::default()
        };
        proptest!(config, |(steps in steps)| {
            let mut changes = Changes::new(TextRevision(0));
            let mut texts: Vec<Vec<u32>> = vec![(0..12).collect()];
            let mut next = 100;
            for (n, parts) in steps.iter().enumerate() {
                let old = texts[n].clone();
                let (mut new, mut from) = (Vec::new(), 0);
                let mut replaced = Vec::new();
                for (keep, delete, insert) in parts {
                    let start = (from + keep).min(old.len());
                    let end = (start + delete).min(old.len());
                    new.extend(&old[from..start]);
                    new.extend(next..next + *insert as u32);
                    next += *insert as u32;
                    replaced.push(Replaced {
                        at: start as u32,
                        old: (end - start) as u32,
                        new: *insert as u32,
                    });
                    from = end;
                }
                new.extend(&old[from..]);
                changes.push(TextRevision(2 * n as u64 + 2), replaced.into_iter());
                texts.push(new);
            }
            let last = texts.last().unwrap();
            for affinity in [Affinity::Before, Affinity::After] {
                // One step against the model, and all steps against one by one.
                let old = &texts[texts.len() - 2];
                let from = TextRevision(2 * texts.len() as u64 - 4);
                for offset in 0..=old.len() {
                    let place = at(offset, affinity);
                    let now = changes.map(from, place).unwrap();
                    prop_assert_eq!(now, at(follow(old, last, place), affinity));
                }
                let mut before = 0;
                for offset in 0..=texts[0].len() {
                    let mut one_by_one = at(offset, affinity);
                    for pair in texts.windows(2) {
                        one_by_one.offset = follow(&pair[0], &pair[1], one_by_one);
                    }
                    let now = changes.map(TextRevision(0), at(offset, affinity)).unwrap();
                    prop_assert_eq!(now, one_by_one);
                    prop_assert!(before <= now.offset, "the order is kept");
                    before = now.offset;
                }
            }
            // A number between two revisions is not one.
            prop_assert_eq!(changes.map(TextRevision(1), at(0, Affinity::After)), None);
        });
    }

    #[test]
    fn old_steps_are_dropped_and_the_last_one_never_is() {
        let one = Replaced {
            at: 0,
            old: 0,
            new: 1,
        };
        let place = at(0, Affinity::After);
        let mut changes = Changes::new(TextRevision(0));
        for n in 1..=10_000 {
            // Every second step changes nothing. It counts all the same.
            let replaced = (n % 2 == 0).then_some(one);
            changes.push(TextRevision(n), replaced.into_iter());
        }
        assert_eq!(changes.steps.len(), 8192);
        let places = |c: &Changes| (c.steps.capacity(), c.replaced.capacity());
        assert_eq!(places(&changes), (8192, 4096));
        assert_eq!(changes.map(TextRevision(1807), place), None);
        let mapped = changes.map(TextRevision(1808), place).unwrap();
        assert_eq!(mapped.offset, 4096);
        // More than are kept, in one step.
        let many = (0..20_000).map(|at| Replaced { at, ..one });
        changes.push(TextRevision(10_001), many);
        assert_eq!(changes.steps.len(), 1);
        assert_eq!(changes.map(TextRevision(9_999), place), None);
        let mapped = changes.map(TextRevision(10_000), at(19_999, Affinity::Before));
        assert_eq!(mapped.unwrap().offset, 39_998);
        changes.push(TextRevision(10_002), std::iter::once(one));
        assert_eq!(changes.replaced.len(), 1);
        assert_eq!(changes.first, TextRevision(10_001));
        // Its memory is given back, and no more is taken again.
        for n in 10_003..30_000 {
            changes.push(TextRevision(n), std::iter::once(one));
        }
        assert_eq!(changes.steps.len(), 8192);
        assert_eq!(places(&changes), (8192, 8192));
        // Exactly one of the steps before still has room beside this one.
        let many = (0..8191).map(|at| Replaced { at, ..one });
        changes.push(TextRevision(30_000), many);
        assert_eq!((changes.steps.len(), changes.replaced.len()), (2, 8192));
    }
}
