//! Known ink outside logical block boxes. Only paths to such blocks
//! exist. A node's envelope is relative to the top of its first block,
//! so an edit of one height touches just its path, even when the block
//! that changed had no ink of its own.

use std::ops::Range;

use super::{Stretch, Units};
use crate::block::Spill;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Ink(Option<Box<Node>>);

#[derive(Clone, Debug, PartialEq)]
struct Node {
    extent: Range<Units>,
    what: What,
}

#[derive(Clone, Debug, PartialEq)]
enum What {
    Block(Spill),
    Split(Ink, Ink),
}

/// Chosen as if padded on the right to a power of two. Every left
/// child is a whole Fenwick bucket, [mid - lowbit(mid), mid).
fn split(blocks: &Range<usize>) -> usize {
    blocks.start + blocks.len().next_power_of_two() / 2
}

impl Ink {
    fn block(ink: Spill) -> Self {
        match ink.extent() {
            None => Self(None),
            Some(extent) => Self(Some(Box::new(Node {
                extent,
                what: What::Block(ink),
            }))),
        }
    }

    fn envelope(left: &Self, right: &Self, offset: Units) -> Option<Range<Units>> {
        let above = left.0.as_ref().map(|n| n.extent.clone());
        let below = right
            .0
            .as_ref()
            .map(|n| n.extent.start.saturating_add(offset)..n.extent.end.saturating_add(offset));
        match (above, below) {
            (Some(a), Some(b)) => Some(a.start.min(b.start)..a.end.max(b.end)),
            (a, b) => a.or(b),
        }
    }

    pub(super) fn replace(
        &mut self,
        tree: &[Stretch],
        blocks: Range<usize>,
        at: usize,
        ink: Spill,
    ) -> bool {
        if self.0.is_none() && ink.is_empty() {
            return false;
        }
        if blocks.len() == 1 {
            let new = Self::block(ink);
            let changed = *self != new;
            *self = new;
            return changed;
        }
        let mid = split(&blocks);
        // Reuse the path. Installing an ordinary measured height in
        // a sparsely populated tree should require no allocation.
        let node = self.0.get_or_insert_with(|| {
            Box::new(Node {
                extent: 0..0,
                what: What::Split(Self(None), Self(None)),
            })
        });
        let What::Split(left, right) = &mut node.what else {
            unreachable!("above a leaf")
        };
        let changed = if at < mid {
            left.replace(tree, blocks.start..mid, at, ink)
        } else {
            right.replace(tree, mid..blocks.end, at, ink)
        };
        if let Some(extent) = Self::envelope(left, right, tree[mid].height) {
            node.extent = extent;
        } else {
            self.0 = None;
        }
        changed
    }

    /// In document order. The envelope prunes a subtree, but only a
    /// leaf's own intervals can request a layout. The gaps may be large.
    pub(super) fn visit(
        &self,
        tree: &[Stretch],
        blocks: Range<usize>,
        top: Units,
        window: &Range<Units>,
        hit: &mut impl FnMut(usize, Units),
    ) {
        let Some(n) = &self.0 else { return };
        if n.extent.start.saturating_add(top) >= window.end
            || n.extent.end.saturating_add(top) <= window.start
        {
            return;
        }
        match &n.what {
            What::Block(ink) => {
                if ink.overlaps(window.start - top..window.end - top) {
                    hit(blocks.start, top);
                }
            }
            What::Split(left, right) => {
                let mid = split(&blocks);
                left.visit(tree, blocks.start..mid, top, window, hit);
                right.visit(tree, mid..blocks.end, top + tree[mid].height, window, hit);
            }
        }
    }

    fn drain(self, blocks: Range<usize>, found: &mut impl FnMut(usize, Spill)) {
        if let Some(n) = self.0 {
            match n.what {
                What::Block(ink) => found(blocks.start, ink),
                What::Split(left, right) => {
                    let mid = split(&blocks);
                    left.drain(blocks.start..mid, found);
                    right.drain(mid..blocks.end, found);
                }
            }
        }
    }

    fn build(
        tree: &[Stretch],
        blocks: Range<usize>,
        items: &mut std::iter::Peekable<impl Iterator<Item = (usize, Spill)>>,
    ) -> Self {
        if items.peek().is_none_or(|(i, _)| *i >= blocks.end) {
            return Self(None);
        }
        if blocks.len() == 1 {
            return Self::block(items.next().expect("peeked").1);
        }
        let mid = split(&blocks);
        let left = Self::build(tree, blocks.start..mid, items);
        let right = Self::build(tree, mid..blocks.end, items);
        let extent =
            Self::envelope(&left, &right, tree[mid].height).expect("there is a leaf in this range");
        Self(Some(Box::new(Node {
            extent,
            what: What::Split(left, right),
        })))
    }

    /// As in the block list, all survivors keep their relative order.
    /// Rebuild in linear time, with scratch space only for spills.
    pub(super) fn carried(
        self,
        count: usize,
        tree: &[Stretch],
        from: impl Iterator<Item = Option<usize>>,
    ) -> Self {
        if self.0.is_none() {
            return self;
        }
        let mut survivors = from
            .enumerate()
            .filter_map(|(i, j)| Some((i, j?)))
            .peekable();
        let mut items = Vec::new();
        self.drain(0..count, &mut |old, ink| {
            while survivors.next_if(|&(_, j)| j < old).is_some() {}
            if let Some((i, _)) = survivors.next_if(|&(_, j)| j == old) {
                items.push((i, ink));
            }
        });
        Self::build(tree, 0..tree.len() - 1, &mut items.into_iter().peekable())
    }
}
