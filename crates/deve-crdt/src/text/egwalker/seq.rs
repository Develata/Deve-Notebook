//! An order-statistic B-tree: a sequence of items with summed metrics, so
//! that "the item holding the `n`-th unit of metric `m`" and "the metric
//! before this item" cost `O(log n)` instead of a scan ([E] §3.4 uses the
//! same structure for its records).
//!
//! # Shape
//!
//! Nodes live in two arenas (`leaves`, `inners`) and refer to each other by
//! `u32` index. Indices instead of `Box` pointers keep the tree `Clone`
//! without unsafe code and let a leaf name its parent (an upward pointer a
//! `Box` tree could not hold without `Rc`/`Weak`). Leaves are linked in
//! sequence order for iteration and for `prev`/`next`.
//!
//! # Invariants (checked by [`Seq::check`])
//!
//! - **(S1) levels:** every leaf is at depth `height`; the children of an
//!   inner node are all leaves (level 1) or all inner nodes.
//! - **(S2) capacity:** a leaf holds at most `cap` items and an inner node at
//!   most `cap` children. A non-root leaf holds at least one item and a
//!   non-root inner node at least one child; an inner root has at least two
//!   children. There is no minimum fill beyond that: removal deletes empty
//!   nodes but never rebalances. The height is therefore **not** bounded by
//!   a logarithm of any item count: alternately appending at the right and
//!   thinning the side subtrees keeps splitting the right path (B2 review:
//!   height 11 with a peak of 24 items at `cap = 3`). Every query costs
//!   `O(B · height)`. On the measured traces the trees stay shallow; a
//!   minimum fill or periodic rebuild is the fix if a workload needs a
//!   guarantee.
//! - **(S3) sums:** `inners[p].sums[k]` is the summary of every item below
//!   `inners[p].children[k]`, and `total` is the summary of all items.
//! - **(S4) links:** `parent` is the true parent (`NONE` at the root); the
//!   leaf chain `first → … → last` visits every leaf once, in order, with
//!   `prev` the inverse of `next`.
//! - **(S5) bytes:** `node_bytes` is the capacity of every node's vectors,
//!   free nodes included, so that [`Seq::heap`] walks no node. A leaf's
//!   capacity can be twice `cap`: it overflows before it splits, and the
//!   lower half keeps the room.
//!
//! A [`Cursor`] names a position by leaf and index. Any insertion or removal
//! may move items between leaves, so cursors are only valid until the next
//! structural change; [`Seq::insert`] reports the leaf it created, if any, so
//! that callers that index items by leaf can follow.

use super::heap;
use std::fmt;

/// Sentinel for "no node".
const NONE: u32 = u32::MAX;

/// A monoid of metrics: what an inner node stores for each child.
pub(super) trait Summary: Copy + Default + PartialEq + fmt::Debug {
    /// `self += other`.
    fn add(&mut self, other: &Self);
    /// `self -= other`. Precondition: `other` is part of `self`.
    fn sub(&mut self, other: &Self);
}

impl Summary for usize {
    fn add(&mut self, other: &Self) {
        *self += other;
    }
    fn sub(&mut self, other: &Self) {
        *self -= other;
    }
}

/// An item of a [`Seq`]. `Copy`: an item owns no heap, which (S5) would miss.
pub(super) trait Item: Copy + fmt::Debug {
    /// Its metrics.
    type Sum: Summary;
    /// The metrics of this item.
    fn summary(&self) -> Self::Sum;
}

/// A position: item `idx` of leaf `leaf`. `idx` may equal the leaf's length
/// as an insertion point ("after the last item of this leaf").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Cursor {
    pub(super) leaf: u32,
    pub(super) idx: u32,
}

#[derive(Clone)]
struct Leaf<T> {
    items: Vec<T>,
    parent: u32,
    prev: u32,
    next: u32,
}

#[derive(Clone)]
struct Inner<S> {
    children: Vec<u32>,
    sums: Vec<S>,
    parent: u32,
}

impl<T: Item> Leaf<T> {
    fn heap(&self) -> usize {
        let Self {
            items,
            parent: _,
            prev: _,
            next: _,
        } = self;
        heap::vec(items)
    }
}

impl<S: Copy> Inner<S> {
    fn heap(&self) -> usize {
        let Self {
            children,
            sums,
            parent: _,
        } = self;
        heap::vec(children) + heap::vec(sums)
    }
}

/// The tree. See the module docs for its invariants.
pub(super) struct Seq<T: Item> {
    leaves: Vec<Leaf<T>>,
    inners: Vec<Inner<T::Sum>>,
    free_leaves: Vec<u32>,
    free_inners: Vec<u32>,
    /// A leaf if `height == 0`, else an inner node.
    root: u32,
    height: u32,
    first: u32,
    last: u32,
    total: T::Sum,
    len: usize,
    cap: usize,
    /// (S5).
    node_bytes: usize,
}

/// As derived, but for `node_bytes`: a cloned vector has no spare capacity.
impl<T: Item> Clone for Seq<T> {
    fn clone(&self) -> Self {
        let mut clone = Self {
            leaves: self.leaves.clone(),
            inners: self.inners.clone(),
            free_leaves: self.free_leaves.clone(),
            free_inners: self.free_inners.clone(),
            node_bytes: 0,
            ..*self
        };
        clone.node_bytes = clone.count_node_bytes();
        clone
    }
}

use crate::replay::Step;

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).expect("node and item counts fit in u32")
}

impl<T: Item> Seq<T> {
    /// An empty sequence whose nodes hold at most `cap ≥ 3` entries.
    pub(super) fn new(cap: usize) -> Self {
        assert!(cap >= 3, "B-tree capacity must be at least 3");
        Self {
            leaves: vec![Leaf {
                items: Vec::new(),
                parent: NONE,
                prev: NONE,
                next: NONE,
            }],
            inners: Vec::new(),
            free_leaves: Vec::new(),
            free_inners: Vec::new(),
            root: 0,
            height: 0,
            first: 0,
            last: 0,
            total: T::Sum::default(),
            len: 0,
            cap,
            node_bytes: 0,
        }
    }

    /// The bytes of its containers, in constant time.
    pub(super) fn heap(&self) -> usize {
        let Self {
            leaves,
            inners,
            free_leaves,
            free_inners,
            root: _,
            height: _,
            first: _,
            last: _,
            total: _,
            len: _,
            cap: _,
            node_bytes,
        } = self;
        leaves.capacity() * size_of::<Leaf<T>>()
            + inners.capacity() * size_of::<Inner<T::Sum>>()
            + heap::vec(free_leaves)
            + heap::vec(free_inners)
            + node_bytes
    }

    /// Whether a removal left a leaf behind for reuse. Test support.
    #[cfg(test)]
    pub(super) fn has_free_nodes(&self) -> bool {
        !self.free_leaves.is_empty()
    }

    /// `node_bytes` by its definition (S5).
    fn count_node_bytes(&self) -> usize {
        self.leaves.iter().map(Leaf::heap).sum::<usize>()
            + self.inners.iter().map(Inner::heap).sum::<usize>()
    }

    /// Number of items.
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// Summary of all items.
    pub(super) fn total(&self) -> T::Sum {
        self.total
    }

    /// The first item, or `None` if empty.
    pub(super) fn first(&self) -> Option<Cursor> {
        self.normalize(Cursor {
            leaf: self.first,
            idx: 0,
        })
    }

    /// The insertion point after the last item.
    pub(super) fn end(&self) -> Cursor {
        Cursor {
            leaf: self.last,
            idx: to_u32(self.leaves[self.last as usize].items.len()),
        }
    }

    /// The item at `c`, which must name an item.
    pub(super) fn get(&self, c: Cursor) -> &T {
        &self.leaves[c.leaf as usize].items[c.idx as usize]
    }

    /// The items of one leaf (for callers that index items by leaf).
    pub(super) fn leaf_items(&self, leaf: u32) -> &[T] {
        &self.leaves[leaf as usize].items
    }

    pub(super) fn try_leaf_items(&self, leaf: u32) -> Option<&[T]> {
        self.leaves
            .get(leaf as usize)
            .map(|leaf| leaf.items.as_slice())
    }

    /// `c` as an item cursor: an insertion point at the end of a leaf moves
    /// to the first item of the next leaf; `None` past the last item.
    pub(super) fn normalize(&self, c: Cursor) -> Option<Cursor> {
        let leaf = &self.leaves[c.leaf as usize];
        if (c.idx as usize) < leaf.items.len() {
            Some(c)
        } else if leaf.next != NONE {
            // Non-root leaves are non-empty (S2).
            Some(Cursor {
                leaf: leaf.next,
                idx: 0,
            })
        } else {
            None
        }
    }

    /// The item after the item at `c`.
    pub(super) fn next(&self, c: Cursor) -> Option<Cursor> {
        self.normalize(Cursor {
            leaf: c.leaf,
            idx: c.idx + 1,
        })
    }

    /// The insertion point right after the item at `c`.
    pub(super) fn next_position(&self, c: Cursor) -> Cursor {
        Cursor {
            leaf: c.leaf,
            idx: c.idx + 1,
        }
    }

    /// The item before position `c` (an item cursor or an insertion point).
    pub(super) fn prev(&self, c: Cursor) -> Option<Cursor> {
        if c.idx > 0 {
            return Some(Cursor {
                leaf: c.leaf,
                idx: c.idx - 1,
            });
        }
        let p = self.leaves[c.leaf as usize].prev;
        (p != NONE).then(|| Cursor {
            leaf: p,
            idx: to_u32(self.leaves[p as usize].items.len()) - 1,
        })
    }

    /// The item holding unit `pos` and its offset. `None` is the legal
    /// end cursor. Greater positions have no cursor.
    pub(super) fn locate(
        &self,
        mut pos: usize,
        m: impl Fn(&T::Sum) -> usize,
    ) -> Step<Option<(Cursor, usize)>> {
        let total = m(&self.total);
        if pos == total {
            return Ok(None);
        }
        if pos > total {
            return Err("sequence locate: out of range");
        }
        let mut node = self.root;
        for _ in 0..self.height {
            let inner = self
                .inners
                .get(node as usize)
                .ok_or("sequence locate: inner node")?;
            let mut next = None;
            for (k, s) in inner.sums.iter().enumerate() {
                let n = m(s);
                if pos < n {
                    next = inner.children.get(k).copied();
                    break;
                }
                pos -= n;
            }
            node = next.ok_or("sequence locate: child summary")?;
        }
        let items = self
            .try_leaf_items(node)
            .ok_or("sequence locate: leaf node")?;
        for (i, item) in items.iter().enumerate() {
            let n = m(&item.summary());
            if pos < n {
                return Ok(Some((
                    Cursor {
                        leaf: node,
                        idx: u32::try_from(i).map_err(|_| "sequence locate: leaf index")?,
                    },
                    pos,
                )));
            }
            pos -= n;
        }
        Err("sequence locate: item summary")
    }

    #[cfg(test)]
    fn find(&self, pos: usize, m: impl Fn(&T::Sum) -> usize) -> Option<(Cursor, usize)> {
        self.locate(pos, m)
            .expect("the sequence test supplies an in-range position")
    }

    /// Metric `m` summed over every item before position `c`.
    pub(super) fn prefix(&self, c: Cursor, m: impl Fn(&T::Sum) -> usize) -> usize {
        let leaf = &self.leaves[c.leaf as usize];
        let mut acc: usize = leaf.items[..c.idx as usize]
            .iter()
            .map(|it| m(&it.summary()))
            .sum();
        let mut child = c.leaf;
        let mut parent = leaf.parent;
        while parent != NONE {
            let inner = &self.inners[parent as usize];
            let k = position(&inner.children, child);
            acc += inner.sums[..k].iter().map(&m).sum::<usize>();
            child = parent;
            parent = inner.parent;
        }
        acc
    }

    /// Changes the item at `c` in place and updates the sums above it.
    pub(super) fn update(&mut self, c: Cursor, f: impl FnOnce(&mut T)) {
        let item = &mut self.leaves[c.leaf as usize].items[c.idx as usize];
        let old = item.summary();
        f(item);
        let new = item.summary();
        if old != new {
            self.adjust(c.leaf, &old, &new);
        }
    }

    /// Replaces `old` by `new` in every sum above `leaf`.
    fn adjust(&mut self, leaf: u32, old: &T::Sum, new: &T::Sum) {
        self.total.sub(old);
        self.total.add(new);
        let mut child = leaf;
        let mut parent = self.leaves[leaf as usize].parent;
        while parent != NONE {
            let inner = &mut self.inners[parent as usize];
            let k = position(&inner.children, child);
            inner.sums[k].sub(old);
            inner.sums[k].add(new);
            child = parent;
            parent = inner.parent;
        }
    }

    /// Inserts `item` at position `c` (before the item there, or at the end
    /// of the leaf). Returns the inserted item's cursor and, if the leaf
    /// split, the new leaf: the items now in it moved there from `c.leaf`.
    pub(super) fn insert(&mut self, c: Cursor, item: T) -> (Cursor, Option<u32>) {
        let s = item.summary();
        let leaf_id = c.leaf;
        let leaf = &mut self.leaves[leaf_id as usize];
        let before = leaf.heap();
        leaf.items.insert(c.idx as usize, item);
        self.node_bytes += leaf.heap() - before;
        self.len += 1;
        self.adjust(leaf_id, &T::Sum::default(), &s);
        if self.leaves[leaf_id as usize].items.len() <= self.cap {
            return (c, None);
        }
        // Split the leaf in half; the upper half moves to a new leaf.
        let leaf = &mut self.leaves[leaf_id as usize];
        let mid = leaf.items.len() / 2;
        let upper = leaf.items.split_off(mid);
        let (parent, next) = (leaf.parent, leaf.next);
        let new_id = self.alloc_leaf(Leaf {
            items: upper,
            parent,
            prev: leaf_id,
            next,
        });
        self.leaves[leaf_id as usize].next = new_id;
        if next == NONE {
            self.last = new_id;
        } else {
            self.leaves[next as usize].prev = new_id;
        }
        let left = sum_items(&self.leaves[leaf_id as usize].items);
        let right = sum_items(&self.leaves[new_id as usize].items);
        self.insert_child(parent, leaf_id, left, new_id, right, 0);
        let at = c.idx as usize;
        let cursor = if at < mid {
            c
        } else {
            Cursor {
                leaf: new_id,
                idx: to_u32(at - mid),
            }
        };
        (cursor, Some(new_id))
    }

    /// After `left` (at `level`, 0 = leaf) split into `left` and `right`,
    /// records `right` in `parent` (a new root if `parent` is `NONE`), and
    /// splits `parent` in turn if it overflows.
    fn insert_child(
        &mut self,
        parent: u32,
        left: u32,
        left_sum: T::Sum,
        right: u32,
        right_sum: T::Sum,
        level: u32,
    ) {
        if parent == NONE {
            let root = self.alloc_inner(Inner {
                children: vec![left, right],
                sums: vec![left_sum, right_sum],
                parent: NONE,
            });
            self.set_parent(left, level, root);
            self.set_parent(right, level, root);
            self.root = root;
            self.height += 1;
            return;
        }
        let inner = &mut self.inners[parent as usize];
        let k = position(&inner.children, left);
        inner.sums[k] = left_sum;
        let before = inner.heap();
        inner.children.insert(k + 1, right);
        inner.sums.insert(k + 1, right_sum);
        self.node_bytes += inner.heap() - before;
        self.set_parent(right, level, parent);
        if self.inners[parent as usize].children.len() <= self.cap {
            return;
        }
        let inner = &mut self.inners[parent as usize];
        let mid = inner.children.len() / 2;
        let children = inner.children.split_off(mid);
        let sums = inner.sums.split_off(mid);
        let grand = inner.parent;
        let l_sum = sum_sums(&inner.sums);
        let r_sum = sum_sums(&sums);
        let moved = children.clone();
        let new_id = self.alloc_inner(Inner {
            children,
            sums,
            parent: grand,
        });
        for ch in moved {
            self.set_parent(ch, level, new_id);
        }
        self.insert_child(grand, parent, l_sum, new_id, r_sum, level + 1);
    }

    fn set_parent(&mut self, node: u32, level: u32, parent: u32) {
        if level == 0 {
            self.leaves[node as usize].parent = parent;
        } else {
            self.inners[node as usize].parent = parent;
        }
    }

    /// Removes and returns the item at `c`. Other items keep their leaves.
    pub(super) fn remove(&mut self, c: Cursor) -> T {
        let item = self.leaves[c.leaf as usize].items.remove(c.idx as usize);
        self.len -= 1;
        self.adjust(c.leaf, &item.summary(), &T::Sum::default());
        if self.height > 0 && self.leaves[c.leaf as usize].items.is_empty() {
            self.remove_leaf(c.leaf);
            self.collapse_root();
        }
        item
    }

    /// Unlinks an empty non-root leaf and removes it from its parent,
    /// removing ancestors that become empty.
    fn remove_leaf(&mut self, id: u32) {
        let Leaf {
            parent, prev, next, ..
        } = self.leaves[id as usize];
        if prev == NONE {
            self.first = next;
        } else {
            self.leaves[prev as usize].next = next;
        }
        if next == NONE {
            self.last = prev;
        } else {
            self.leaves[next as usize].prev = prev;
        }
        self.free_leaves.push(id);
        let mut child = id;
        let mut parent = parent;
        while parent != NONE {
            let inner = &mut self.inners[parent as usize];
            let k = position(&inner.children, child);
            inner.children.remove(k);
            inner.sums.remove(k);
            if !inner.children.is_empty() {
                return;
            }
            // Only a non-root inner node can become empty: the root has at
            // least two children (S2).
            child = parent;
            parent = inner.parent;
            self.free_inners.push(child);
        }
    }

    /// While the root is an inner node with one child, makes the child the
    /// root.
    fn collapse_root(&mut self) {
        while self.height > 0 && self.inners[self.root as usize].children.len() == 1 {
            let old = self.root;
            let child = self.inners[old as usize].children[0];
            self.inners[old as usize].children.clear();
            self.inners[old as usize].sums.clear();
            self.free_inners.push(old);
            self.height -= 1;
            self.set_parent(child, self.height, NONE);
            self.root = child;
        }
    }

    fn alloc_leaf(&mut self, leaf: Leaf<T>) -> u32 {
        self.node_bytes += leaf.heap();
        match self.free_leaves.pop() {
            Some(id) => {
                self.node_bytes -= self.leaves[id as usize].heap();
                self.leaves[id as usize] = leaf;
                id
            }
            None => {
                self.leaves.push(leaf);
                to_u32(self.leaves.len() - 1)
            }
        }
    }

    fn alloc_inner(&mut self, inner: Inner<T::Sum>) -> u32 {
        self.node_bytes += inner.heap();
        match self.free_inners.pop() {
            Some(id) => {
                self.node_bytes -= self.inners[id as usize].heap();
                self.inners[id as usize] = inner;
                id
            }
            None => {
                self.inners.push(inner);
                to_u32(self.inners.len() - 1)
            }
        }
    }

    /// All items in order.
    pub(super) fn iter(&self) -> impl Iterator<Item = &T> + '_ {
        let mut leaf = self.first;
        let mut idx = 0usize;
        std::iter::from_fn(move || {
            loop {
                if leaf == NONE {
                    return None;
                }
                let l = &self.leaves[leaf as usize];
                if idx < l.items.len() {
                    idx += 1;
                    return Some(&l.items[idx - 1]);
                }
                leaf = l.next;
                idx = 0;
            }
        })
    }

    /// Checks (S1)–(S5). Test support; `O(n)`.
    pub(super) fn check(&self) -> Result<(), String> {
        let mut leaves_seen = Vec::new();
        let total = self.check_node(self.root, self.height, NONE, &mut leaves_seen)?;
        if total != self.total {
            return Err(format!("total {:?}, items sum {total:?}", self.total));
        }
        if self.height > 0 && self.inners[self.root as usize].children.len() < 2 {
            return Err("inner root with fewer than two children".into());
        }
        // (S4): the chain matches the in-order leaves.
        let mut chain = Vec::new();
        let mut prev = NONE;
        let mut leaf = self.first;
        while leaf != NONE {
            if self.leaves[leaf as usize].prev != prev {
                return Err(format!("leaf {leaf}: wrong prev link"));
            }
            chain.push(leaf);
            prev = leaf;
            leaf = self.leaves[leaf as usize].next;
        }
        if prev != self.last || chain != leaves_seen {
            return Err("leaf chain does not match the tree".into());
        }
        let count: usize = chain
            .iter()
            .map(|&l| self.leaves[l as usize].items.len())
            .sum();
        if count != self.len {
            return Err(format!("len {}, items {count}", self.len));
        }
        let bytes = self.count_node_bytes();
        if bytes != self.node_bytes {
            return Err(format!("node bytes {}, counted {bytes}", self.node_bytes));
        }
        Ok(())
    }

    fn check_node(
        &self,
        node: u32,
        level: u32,
        parent: u32,
        leaves: &mut Vec<u32>,
    ) -> Result<T::Sum, String> {
        let is_root = parent == NONE;
        if level == 0 {
            let l = &self.leaves[node as usize];
            if l.parent != parent {
                return Err(format!("leaf {node}: wrong parent"));
            }
            if l.items.len() > self.cap || (!is_root && l.items.is_empty()) {
                return Err(format!("leaf {node}: {} items", l.items.len()));
            }
            leaves.push(node);
            return Ok(sum_items(&l.items));
        }
        let inner = &self.inners[node as usize];
        if inner.parent != parent {
            return Err(format!("inner {node}: wrong parent"));
        }
        if inner.children.len() > self.cap
            || inner.children.is_empty()
            || inner.children.len() != inner.sums.len()
        {
            return Err(format!("inner {node}: {} children", inner.children.len()));
        }
        let mut acc = T::Sum::default();
        for (ch, s) in inner.children.iter().zip(&inner.sums) {
            let got = self.check_node(*ch, level - 1, node, leaves)?;
            if got != *s {
                return Err(format!("inner {node}: child sum {s:?}, items {got:?}"));
            }
            acc.add(&got);
        }
        Ok(acc)
    }
}

/// Renders the items only, never the node layout, so that two trees with
/// the same sequence print the same.
impl<T: Item> fmt::Debug for Seq<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

fn position(children: &[u32], child: u32) -> usize {
    children
        .iter()
        .position(|&c| c == child)
        .expect("a node is among its parent's children (S4)")
}

fn sum_items<T: Item>(items: &[T]) -> T::Sum {
    let mut acc = T::Sum::default();
    for it in items {
        acc.add(&it.summary());
    }
    acc
}

fn sum_sums<S: Summary>(sums: &[S]) -> S {
    let mut acc = S::default();
    for s in sums {
        acc.add(s);
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed, TestRunner};

    /// An item of `len` units, tagged for identity.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    struct It {
        tag: u32,
        len: usize,
    }

    impl Item for It {
        type Sum = usize;
        fn summary(&self) -> usize {
            self.len
        }
    }

    #[derive(Clone, Debug)]
    enum Op {
        Insert { at: usize, len: usize },
        Remove { at: usize },
        Update { at: usize, len: usize },
    }

    fn cursor_of(seq: &Seq<It>, k: usize) -> Cursor {
        // Walks from the first item: the test model's index, independent of
        // `find`.
        let mut c = seq.first();
        for _ in 0..k {
            c = seq.next(c.unwrap());
        }
        c.unwrap_or_else(|| seq.end())
    }

    /// Random inserts, removals and updates against a `Vec` model, at a
    /// small capacity so that splits, cascading splits, empty-leaf removal
    /// and root collapse all happen.
    #[test]
    fn matches_a_vec_model() {
        let op = prop_oneof![
            3 => (0..1000usize, 0..4usize).prop_map(|(at, len)| Op::Insert { at, len }),
            2 => (0..1000usize).prop_map(|at| Op::Remove { at }),
            1 => (0..1000usize, 0..4usize).prop_map(|(at, len)| Op::Update { at, len }),
        ];
        let mut runner = TestRunner::new(Config {
            cases: 64,
            rng_seed: RngSeed::Fixed(0x5e9_0001),
            failure_persistence: None,
            ..Config::default()
        });
        runner
            .run(
                &(3..6usize, proptest::collection::vec(op, 0..400)),
                |(cap, ops)| {
                    let mut seq = Seq::new(cap);
                    let mut model: Vec<It> = Vec::new();
                    for (tag, op) in ops.into_iter().enumerate() {
                        let tag = tag as u32;
                        match op {
                            Op::Insert { at, len } => {
                                let k = at % (model.len() + 1);
                                let item = It { tag, len };
                                let (c, _) = seq.insert(cursor_of(&seq, k), item);
                                prop_assert_eq!(*seq.get(c), item);
                                model.insert(k, item);
                            }
                            Op::Remove { at } if !model.is_empty() => {
                                let k = at % model.len();
                                let got = seq.remove(cursor_of(&seq, k));
                                prop_assert_eq!(got, model.remove(k));
                            }
                            Op::Update { at, len } if !model.is_empty() => {
                                let k = at % model.len();
                                seq.update(cursor_of(&seq, k), |it| it.len = len);
                                model[k].len = len;
                            }
                            _ => {}
                        }
                        seq.check().map_err(TestCaseError::fail)?;
                        let items: Vec<It> = seq.iter().copied().collect();
                        prop_assert_eq!(&items, &model);
                        prop_assert_eq!(seq.len(), model.len());
                        // find and prefix against the model.
                        let total: usize = model.iter().map(|i| i.len).sum();
                        prop_assert_eq!(seq.total(), total);
                        let mut before = 0;
                        for (k, it) in model.iter().enumerate() {
                            let c = cursor_of(&seq, k);
                            prop_assert_eq!(seq.prefix(c, |s| *s), before);
                            for off in 0..it.len {
                                let (fc, fo) = seq.find(before + off, |s| *s).unwrap();
                                prop_assert_eq!((*seq.get(fc), fo), (*it, off));
                            }
                            before += it.len;
                        }
                        prop_assert!(seq.find(total, |s| *s).is_none());
                        // prev is the inverse of next.
                        let mut c = seq.first();
                        let mut last = None;
                        while let Some(x) = c {
                            prop_assert_eq!(seq.prev(x), last);
                            last = Some(x);
                            c = seq.next(x);
                        }
                        prop_assert_eq!(seq.prev(seq.end()), last);
                    }
                    Ok(())
                },
            )
            .unwrap();
    }

    /// Filling and draining a small-capacity tree grows it several levels
    /// and collapses it back to a single empty leaf.
    #[test]
    fn grows_and_collapses() {
        let mut seq = Seq::new(3);
        for tag in 0..500 {
            seq.insert(seq.end(), It { tag, len: 1 });
        }
        assert!(seq.height >= 4, "height {}", seq.height);
        seq.check().unwrap();
        while let Some(c) = seq.first() {
            seq.remove(c);
            seq.check().unwrap();
        }
        assert_eq!((seq.height, seq.len(), seq.total()), (0, 0, 0));
    }
}
