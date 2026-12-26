//! The heights of all blocks: which block is where, and what is an estimate.

mod ink;
use std::ops::{AddAssign, Range, Sub};

use crate::block::{Guess, Spill, Units};
use ink::Ink;

/// The height of a stretch of blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stretch {
    pub height: Units,
    /// How many of its blocks have a height that is an estimate.
    pub guesses: u32,
    /// How many of the others wait for the size of an image or a diagram.
    pub waits: u32,
}

impl Stretch {
    pub fn is_exact(self) -> bool {
        (self.guesses, self.waits) == (0, 0)
    }
}

impl From<Guess> for Stretch {
    fn from(guess: Guess) -> Self {
        let (height, guesses) = match guess {
            Guess::Exact(height) => (height, 0),
            Guess::About(height) => (height, 1),
        };
        Self {
            height,
            guesses,
            waits: 0,
        }
    }
}

impl AddAssign for Stretch {
    fn add_assign(&mut self, other: Self) {
        self.height += other.height;
        self.guesses += other.guesses;
        self.waits += other.waits;
    }
}

impl Sub for Stretch {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self {
            height: self.height - other.height,
            guesses: self.guesses - other.guesses,
            waits: self.waits - other.waits,
        }
    }
}

/// A Fenwick tree over the blocks of a text.
///
/// **Invariants:** `tree[i]` for i from 1 is the sum of the `i & i.wrapping_neg()`
/// blocks up to block `i - 1`. No height is negative, and an estimate is greater
/// than 0. The sums are of whole numbers, so they do not depend on the order of
/// the changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Heights {
    own: Vec<Stretch>,
    tree: Vec<Stretch>,
    ink: Ink,
}

impl Heights {
    /// O(blocks).
    pub fn new(own: Vec<Stretch>) -> Self {
        let mut tree = vec![Stretch::default(); own.len() + 1];
        for i in 1..tree.len() {
            tree[i] += own[i - 1];
            let next = i + (i & i.wrapping_neg());
            if next < tree.len() {
                let sum = tree[i];
                tree[next] += sum;
            }
        }
        Self {
            own,
            tree,
            ink: Ink::default(),
        }
    }

    /// Rebuild along with the surviving blocks. Like the sums this
    /// takes O(blocks), including a document in which every block spills.
    pub fn rebuild(&mut self, own: Vec<Stretch>, from: impl Iterator<Item = Option<usize>>) {
        let mut new = Self::new(own);
        new.ink = std::mem::take(&mut self.ink).carried(self.len(), &new.tree, from);
        *self = new;
    }

    /// Measured blocks outside the logical viewport whose ink reaches
    /// it, in document order. The top passed to hit is viewport-relative.
    pub fn overhangs(&self, window: Range<Units>, mut hit: impl FnMut(usize, Units)) {
        if window.is_empty() {
            return;
        }
        self.ink
            .visit(&self.tree, 0..self.len(), 0, &window, &mut |block, y| {
                if y >= window.end || y + self.own[block].height <= window.start {
                    hit(block, y - window.start);
                }
            });
    }

    pub fn len(&self) -> usize {
        self.own.len()
    }

    pub fn get(&self, block: usize) -> Stretch {
        self.own[block]
    }

    pub fn total(&self) -> Stretch {
        self.before(self.len())
    }

    /// The blocks before `block`. O(log blocks).
    pub fn before(&self, block: usize) -> Stretch {
        let mut sum = Stretch::default();
        let mut i = block;
        while i > 0 {
            sum += self.tree[i];
            i &= i - 1;
        }
        sum
    }

    /// Takes the height that a layout has found, and whether something in it
    /// waits for its size. Whether this is news. O(log blocks).
    pub fn set(&mut self, block: usize, height: Units, is_waiting: bool) -> bool {
        self.measured(block, height, is_waiting, Spill::default())
    }

    /// The logical height and any protruding ink change together.
    pub fn measured(&mut self, block: usize, height: Units, is_waiting: bool, ink: Spill) -> bool {
        let new = Stretch {
            height,
            guesses: 0,
            waits: u32::from(is_waiting),
        };
        self.replace(block, new, ink)
    }

    /// Takes a height that was not found by a layout. O(log blocks).
    pub fn guessed(&mut self, block: usize, guess: Guess) {
        self.replace(block, guess.into(), Spill::default());
    }

    /// Makes the height of a block an estimate, if it has one. O(log blocks).
    pub fn doubt(&mut self, block: usize) {
        let height = self.own[block].height;
        let new = Stretch {
            height,
            guesses: u32::from(height > 0),
            waits: 0,
        };
        self.replace(block, new, Spill::default());
    }

    fn replace(&mut self, block: usize, new: Stretch, ink: Spill) -> bool {
        let old = std::mem::replace(&mut self.own[block], new);
        let mut i = block + 1;
        while i < self.tree.len() && old != new {
            let node = &mut self.tree[i];
            node.height += new.height - old.height;
            node.guesses = node.guesses - old.guesses + new.guesses;
            node.waits = node.waits - old.waits + new.waits;
            i += i & i.wrapping_neg();
        }
        let changed = self.ink.replace(&self.tree, 0..self.len(), block, ink);
        changed || old != new
    }

    /// The block that holds `y`, and never one without height. `None` above the
    /// first and below the last one. O(log blocks).
    pub fn at(&self, y: Units) -> Option<usize> {
        self.find(|before| before.height <= y).filter(|_| y >= 0)
    }

    /// The estimate that has `count` others before it. O(log blocks).
    pub fn guess(&self, count: u32) -> Option<usize> {
        self.find(|before| before.guesses <= count)
    }

    /// The next block below one that has a height.
    pub fn below(&self, block: usize) -> Option<usize> {
        self.at(self.before(block + 1).height)
    }

    /// The next block above one that has a height.
    pub fn above(&self, block: usize) -> Option<usize> {
        self.at(self.before(block).height - 1)
    }

    /// The last block for which `holds` is true of the blocks before it. `None`
    /// if it is true of all blocks. It is true of none, and does not become true
    /// again.
    fn find(&self, holds: impl Fn(Stretch) -> bool) -> Option<usize> {
        let mut sum = Stretch::default();
        let mut block = 0;
        let mut step = self.tree.len().next_power_of_two();
        while step > 0 {
            if let Some(node) = self.tree.get(block + step) {
                let mut next = sum;
                next += *node;
                if holds(next) {
                    (sum, block) = (next, block + step);
                }
            }
            step /= 2;
        }
        (block < self.len()).then_some(block)
    }
}

#[cfg(test)]
mod tests {
    use proptest::{prelude::*, test_runner::RngSeed};

    use super::*;

    fn stretch(height: i64, is_guess: bool) -> Stretch {
        Stretch {
            height,
            guesses: u32::from(is_guess && height > 0),
            waits: 0,
        }
    }

    /// Everything against sums over a list.
    fn check(heights: &Heights, own: &[Stretch]) {
        let mut sum = Stretch::default();
        let mut guesses = Vec::new();
        for (i, one) in own.iter().enumerate() {
            assert_eq!(heights.before(i), sum);
            assert_eq!(heights.get(i), *one);
            for y in sum.height..sum.height + one.height {
                assert_eq!(heights.at(y), Some(i));
            }
            let has_height = |i: &usize| own[*i].height > 0;
            assert_eq!(heights.above(i), (0..i).rev().find(has_height));
            assert_eq!(heights.below(i), (i + 1..own.len()).find(has_height));
            if one.guesses > 0 {
                guesses.push(i);
            }
            sum += *one;
        }
        assert_eq!(heights.total(), sum);
        assert_eq!((heights.at(-1), heights.at(sum.height)), (None, None));
        for (count, block) in guesses.iter().enumerate() {
            assert_eq!(heights.guess(count as u32), Some(*block));
        }
        assert_eq!(heights.guess(guesses.len() as u32), None);
    }

    /// The oracle has no tree, no envelope, and no merging of ranges.
    /// It places every interval independently by summing all preceding boxes.
    fn check_ink(tree: &Heights, plain: &[(Units, Vec<Range<Units>>)]) {
        let height: Units = plain.iter().map(|x| x.0).sum();
        assert_eq!(tree.total().height, height);
        for y in -2..=height + 2 {
            for size in [1, 6] {
                let mut expected = Vec::new();
                let mut top = 0;
                for (i, (h, ink)) in plain.iter().enumerate() {
                    if (top >= y + size || top + h <= y)
                        && ink
                            .iter()
                            .any(|r| top + r.start < y + size && top + r.end > y)
                    {
                        expected.push((i, top - y));
                    }
                    top += h;
                }
                let mut got = Vec::new();
                tree.overhangs(y..y + size, |i, pos| got.push((i, pos)));
                assert_eq!(got, expected, "{y}+{size}, {plain:?}");
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 120,
            rng_seed: RngSeed::Fixed(0x6a_0033),
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn spilled_ink_tracks_measurement_doubt_and_reordering(
            rows in prop::collection::vec((0i64..8,prop::collection::vec((-30i64..30,1i64..8),0..5),0u8..4), 0..34),
        ) {
            let mut plain=vec![(0,Vec::new());rows.len()];
            let mut tree=Heights::new(vec![Stretch::default();rows.len()]);
            for (i,(height,items,_)) in rows.iter().enumerate().rev() {
                let spans=items.iter().map(|&(a,b)|a..a+b).collect::<Vec<_>>();
                let segments = if *height==0 {Vec::new()}else{spans};
                tree.measured(i,*height,false,Spill::union(segments.clone()));
                plain[i]=(*height,segments);
            }
            check_ink(&tree,&plain);
            for (i,(_,_,choose)) in rows.iter().enumerate() {
                match choose {
                    0=>{tree.doubt(i);plain[i].1.clear();}
                    1=>{tree.guessed(i,Guess::About(9));plain[i]=(9,Vec::new());}
                    2 if plain[i].0>0=>{
                        let spans=vec![32..36,-8..-6,34..39];
                        tree.measured(i,plain[i].0,true,Spill::union(spans.clone()));
                        plain[i].1=spans;
                    }
                    _=>{}
                }
            }
            check_ink(&tree,&plain);
            let mut from=Vec::new();
            for (i,(_,_,choose)) in rows.iter().enumerate(){
                if *choose==1 {from.push(None);}
                if *choose!=0 {from.push(Some(i));}
            }
            let mut after=Vec::new();
            let mut own=Vec::new();
            for &old in &from {
                if let Some(j)=old{
                    after.push(plain[j].clone());
                    own.push(tree.get(j));
                }else{
                    after.push((4,Vec::new()));
                    own.push(stretch(4,true));
                }
            }
            tree.rebuild(own,from.into_iter());
            check_ink(&tree,&after);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 400,
            rng_seed: RngSeed::Fixed(0x6a_0032),
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn the_index_says_what_a_list_says(
            own in prop::collection::vec((0i64..4, any::<bool>()), 0..40),
            changes in prop::collection::vec(
                (any::<prop::sample::Index>(), -1i64..6, any::<bool>()),
                0..12,
            ),
        ) {
            let mut own: Vec<_> = own.iter().map(|(h, g)| stretch(*h, *g)).collect();
            let mut heights = Heights::new(own.clone());
            check(&heights, &own);
            for (block, height, is_waiting) in changes {
                if own.is_empty() {
                    break;
                }
                let block = block.index(own.len());
                if height < 0 {
                    heights.doubt(block);
                    own[block] = stretch(own[block].height, true);
                } else {
                    let new = Stretch {
                        waits: u32::from(is_waiting),
                        ..stretch(height, false)
                    };
                    let is_news = own[block] != new;
                    prop_assert_eq!(heights.set(block, height, is_waiting), is_news);
                    own[block] = new;
                }
                check(&heights, &own);
                prop_assert_eq!(&heights, &Heights::new(own.clone()));
            }
        }
    }
}
