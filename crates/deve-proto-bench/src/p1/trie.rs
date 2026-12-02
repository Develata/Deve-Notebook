//! A persistent big-endian PATRICIA trie from chain number to position, in
//! an arena (Okasaki and Gill, "Fast Mergeable Integer Maps", 1998), with a
//! per-key maximum union that reuses input nodes.
//!
//! **Shape invariant.** A branch `{prefix, bit}` holds only keys `k` with
//! `mask(k, bit) == prefix`; keys with `bit` clear go left, set go right,
//! and both sides are non-empty. The shape therefore depends only on the key
//! set, so the tries of different ops share subtrees.
//!
//! **Reuse invariant.** Every operation returns an input node, unchanged,
//! wherever the result equals it. A union whose result equals one of its
//! inputs allocates nothing.
//!
//! **Stored nodes.** [`Arena::store`] marks every node a stored trie reaches.
//! Nodes allocated by a merge but never reached are garbage: they are not
//! counted as stored.

/// The empty trie.
pub const EMPTY: u32 = u32::MAX;

/// A trie node.
#[derive(Clone, Copy, Debug)]
pub enum Node {
    /// One entry.
    Leaf {
        /// The chain.
        key: u32,
        /// The position.
        val: u32,
    },
    /// Two non-empty subtries.
    Branch {
        /// The key bits above `bit`, shared by every key below.
        prefix: u32,
        /// The single bit where the two sides differ.
        bit: u32,
        /// Keys with `bit` clear.
        left: u32,
        /// Keys with `bit` set.
        right: u32,
        /// Number of leaves below.
        size: u32,
    },
}

/// A deliberately wrong union, for the check's power (`check` module).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TrieMutant {
    /// The correct union.
    #[default]
    None,
    /// Two branches with the same prefix and bit are taken as equal, and the
    /// first is returned without looking at the values.
    SkipEqualRegion,
}

/// The node arena.
#[derive(Default)]
pub struct Arena {
    nodes: Vec<Node>,
    stored: Vec<bool>,
    /// Union and insert steps since creation: the build work.
    pub steps: u64,
    /// Node visits by lookups since creation.
    pub visits: u64,
    /// The union under test.
    pub mutant: TrieMutant,
}

/// The key bits above `bit`, with `bit` and everything below it cleared.
fn mask(k: u32, bit: u32) -> u32 {
    k & !((bit << 1).wrapping_sub(1))
}

/// The highest set bit of `x`, which is non-zero.
fn highest_bit(x: u32) -> u32 {
    1 << (31 - x.leading_zeros())
}

impl Arena {
    /// Nodes allocated, stored or not.
    pub fn allocated(&self) -> usize {
        self.nodes.len()
    }

    /// A new leaf. It is not stored until a stored trie reaches it.
    pub fn leaf(&mut self, key: u32, val: u32) -> u32 {
        self.push(Node::Leaf { key, val })
    }

    fn push(&mut self, n: Node) -> u32 {
        let id = u32::try_from(self.nodes.len()).expect("arena below u32::MAX nodes");
        assert!(id != EMPTY, "arena full");
        self.nodes.push(n);
        self.stored.push(false);
        id
    }

    /// The number of entries of `t`.
    pub fn size(&self, t: u32) -> u32 {
        if t == EMPTY {
            return 0;
        }
        match self.nodes[t as usize] {
            Node::Leaf { .. } => 1,
            Node::Branch { size, .. } => size,
        }
    }

    /// The prefix of `t` for linking: a leaf's key, a branch's prefix.
    fn prefix_of(&self, t: u32) -> u32 {
        match self.nodes[t as usize] {
            Node::Leaf { key, .. } => key,
            Node::Branch { prefix, .. } => prefix,
        }
    }

    fn branch(&mut self, prefix: u32, bit: u32, left: u32, right: u32) -> u32 {
        let size = self.size(left) + self.size(right);
        self.push(Node::Branch {
            prefix,
            bit,
            left,
            right,
            size,
        })
    }

    /// `orig` if its children are `left` and `right`, else a new branch.
    fn rebranch(&mut self, orig: u32, left: u32, right: u32) -> u32 {
        match self.nodes[orig as usize] {
            Node::Branch {
                prefix,
                bit,
                left: l,
                right: r,
                ..
            } => {
                if l == left && r == right {
                    orig
                } else {
                    self.branch(prefix, bit, left, right)
                }
            }
            Node::Leaf { .. } => unreachable!("rebranch of a leaf"),
        }
    }

    /// Joins two non-empty tries whose prefixes `p1` and `p2` disagree.
    fn link(&mut self, p1: u32, t1: u32, p2: u32, t2: u32) -> u32 {
        let bit = highest_bit(p1 ^ p2);
        let prefix = mask(p1, bit);
        if p1 & bit == 0 {
            self.branch(prefix, bit, t1, t2)
        } else {
            self.branch(prefix, bit, t2, t1)
        }
    }

    /// The value of `key` in `t`, counting node visits.
    pub fn get(&mut self, mut t: u32, key: u32) -> Option<u32> {
        while t != EMPTY {
            self.visits += 1;
            match self.nodes[t as usize] {
                Node::Leaf { key: k, val } => return (k == key).then_some(val),
                Node::Branch {
                    prefix,
                    bit,
                    left,
                    right,
                    ..
                } => {
                    if mask(key, bit) != prefix {
                        return None;
                    }
                    t = if key & bit == 0 { left } else { right };
                }
            }
        }
        None
    }

    /// The per-key maximum of `a` and `b`.
    pub fn union(&mut self, a: u32, b: u32) -> u32 {
        self.steps += 1;
        if a == b || b == EMPTY {
            return a;
        }
        if a == EMPTY {
            return b;
        }
        match (self.nodes[a as usize], self.nodes[b as usize]) {
            // On equal values, the first argument's node is kept.
            (Node::Leaf { key, val }, _) => self.insert_leaf(b, a, key, val, false),
            (_, Node::Leaf { key, val }) => self.insert_leaf(a, b, key, val, true),
            (
                Node::Branch {
                    prefix: p1,
                    bit: m1,
                    left: l1,
                    right: r1,
                    ..
                },
                Node::Branch {
                    prefix: p2,
                    bit: m2,
                    left: l2,
                    right: r2,
                    ..
                },
            ) => {
                if m1 > m2 {
                    // `a` covers a wider key range.
                    if mask(p2, m1) != p1 {
                        return self.link(p1, a, p2, b);
                    }
                    if p2 & m1 == 0 {
                        let l = self.union(l1, b);
                        self.rebranch(a, l, r1)
                    } else {
                        let r = self.union(r1, b);
                        self.rebranch(a, l1, r)
                    }
                } else if m2 > m1 {
                    if mask(p1, m2) != p2 {
                        return self.link(p1, a, p2, b);
                    }
                    if p1 & m2 == 0 {
                        let l = self.union(a, l2);
                        self.rebranch(b, l, r2)
                    } else {
                        let r = self.union(a, r2);
                        self.rebranch(b, l2, r)
                    }
                } else if p1 == p2 {
                    if self.mutant == TrieMutant::SkipEqualRegion {
                        return a;
                    }
                    let l = self.union(l1, l2);
                    let r = self.union(r1, r2);
                    if l == l1 && r == r1 {
                        a
                    } else if l == l2 && r == r2 {
                        b
                    } else {
                        self.branch(p1, m1, l, r)
                    }
                } else {
                    self.link(p1, a, p2, b)
                }
            }
        }
    }

    /// `t` with `key ↦ max(val, t[key])`, where `leaf` is a leaf node holding
    /// exactly `key ↦ val`, reused when its value wins or the key is new.
    /// On equal values, `t`'s leaf is kept if `tie_keeps_t`, else `leaf`.
    fn insert_leaf(&mut self, t: u32, leaf: u32, key: u32, val: u32, tie_keeps_t: bool) -> u32 {
        self.steps += 1;
        if t == EMPTY {
            return leaf;
        }
        match self.nodes[t as usize] {
            Node::Leaf { key: k, val: v } => {
                if k == key {
                    if v > val || (v == val && tie_keeps_t) {
                        t
                    } else {
                        leaf
                    }
                } else {
                    self.link(key, leaf, k, t)
                }
            }
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                ..
            } => {
                if mask(key, bit) != prefix {
                    let p = self.prefix_of(t);
                    self.link(key, leaf, p, t)
                } else if key & bit == 0 {
                    let l = self.insert_leaf(left, leaf, key, val, tie_keeps_t);
                    self.rebranch(t, l, right)
                } else {
                    let r = self.insert_leaf(right, leaf, key, val, tie_keeps_t);
                    self.rebranch(t, left, r)
                }
            }
        }
    }

    /// Marks every node `t` reaches as stored, and returns how many leaves
    /// and branches were not stored before.
    pub fn store(&mut self, t: u32) -> (u32, u32) {
        let (mut leaves, mut branches) = (0, 0);
        let mut stack = vec![t];
        while let Some(n) = stack.pop() {
            if n == EMPTY || self.stored[n as usize] {
                continue;
            }
            self.stored[n as usize] = true;
            match self.nodes[n as usize] {
                Node::Leaf { .. } => leaves += 1,
                Node::Branch { left, right, .. } => {
                    branches += 1;
                    stack.push(left);
                    stack.push(right);
                }
            }
        }
        (leaves, branches)
    }

    /// The number of keys `k ≠ except` with `a[k] > b[k]`, a missing key
    /// counting as −1. Identical subtrees are skipped.
    pub fn count_greater(&mut self, a: u32, b: u32, except: u32) -> u64 {
        if a == b || a == EMPTY {
            return 0;
        }
        if b == EMPTY {
            let has = self.get_quiet(a, except).is_some();
            return u64::from(self.size(a)) - u64::from(has);
        }
        match self.nodes[a as usize] {
            Node::Leaf { key, val } => {
                if key == except {
                    return 0;
                }
                match self.get_quiet(b, key) {
                    Some(v) if v >= val => 0,
                    _ => 1,
                }
            }
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                ..
            } => {
                if let Node::Branch {
                    prefix: pb,
                    bit: mb,
                    left: lb,
                    right: rb,
                    ..
                } = self.nodes[b as usize]
                {
                    if pb == prefix && mb == bit {
                        return self.count_greater(left, lb, except)
                            + self.count_greater(right, rb, except);
                    }
                    if mb > bit && mask(prefix, mb) == pb {
                        let sub = if prefix & mb == 0 { lb } else { rb };
                        return self.count_greater(a, sub, except);
                    }
                }
                self.count_greater(left, b, except) + self.count_greater(right, b, except)
            }
        }
    }

    /// [`Arena::get`] without counting visits.
    pub fn get_quiet(&mut self, t: u32, key: u32) -> Option<u32> {
        let v = self.visits;
        let r = self.get(t, key);
        self.visits = v;
        r
    }

    /// Every entry of `t`, in key order.
    pub fn entries(&self, t: u32, out: &mut Vec<(u32, u32)>) {
        if t == EMPTY {
            return;
        }
        match self.nodes[t as usize] {
            Node::Leaf { key, val } => out.push((key, val)),
            Node::Branch { left, right, .. } => {
                self.entries(left, out);
                self.entries(right, out);
            }
        }
    }

    /// Checks the shape invariant below `t` and returns its size.
    pub fn check_shape(&self, t: u32) -> u32 {
        if t == EMPTY {
            return 0;
        }
        match self.nodes[t as usize] {
            Node::Leaf { .. } => 1,
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                size,
            } => {
                assert!(left != EMPTY && right != EMPTY, "a branch has two sides");
                let mut es = Vec::new();
                self.entries(left, &mut es);
                assert!(
                    es.iter()
                        .all(|&(k, _)| mask(k, bit) == prefix && k & bit == 0)
                );
                let n = es.len();
                es.clear();
                self.entries(right, &mut es);
                assert!(
                    es.iter()
                        .all(|&(k, _)| mask(k, bit) == prefix && k & bit != 0)
                );
                let s = self.check_shape(left) + self.check_shape(right);
                assert_eq!(s as usize, n + es.len());
                assert_eq!(s, size, "a branch's size");
                s
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn build(a: &mut Arena, m: &BTreeMap<u32, u32>) -> u32 {
        let mut t = EMPTY;
        for (&k, &v) in m {
            let l = a.leaf(k, v);
            t = a.union(t, l);
        }
        t
    }

    fn rng(s: &mut u64) -> u64 {
        *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[test]
    fn union_is_the_per_key_maximum_and_reuses_inputs() {
        let mut s = 7;
        for _ in 0..300 {
            let mut a = Arena::default();
            let mut ma = BTreeMap::new();
            let mut mb = BTreeMap::new();
            let span = 1 + rng(&mut s) % 200;
            for _ in 0..rng(&mut s) % 40 {
                ma.insert((rng(&mut s) % span) as u32, (rng(&mut s) % 50) as u32);
            }
            for _ in 0..rng(&mut s) % 40 {
                mb.insert((rng(&mut s) % span) as u32, (rng(&mut s) % 50) as u32);
            }
            let ta = build(&mut a, &ma);
            let tb = build(&mut a, &mb);
            let before = a.allocated();
            let u = a.union(ta, tb);
            a.check_shape(u);
            let mut want = ma.clone();
            for (&k, &v) in &mb {
                let e = want.entry(k).or_insert(v);
                *e = (*e).max(v);
            }
            let mut got = Vec::new();
            a.entries(u, &mut got);
            assert_eq!(got, want.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>());
            // A result equal to the first input is that input, with no
            // allocation; one equal to the second allocates nothing.
            if want == ma {
                assert_eq!(u, ta);
            }
            if want == ma || want == mb {
                assert_eq!(a.allocated(), before);
            }
            assert_eq!(a.union(u, ta), u);
            assert_eq!(a.union(u, tb), u);
            // count_greater against the maps.
            for except in [u32::MAX, (rng(&mut s) % span) as u32] {
                let n = mb
                    .iter()
                    .filter(|&(&k, &v)| k != except && ma.get(&k).is_none_or(|&x| v > x))
                    .count() as u64;
                assert_eq!(a.count_greater(tb, ta, except), n);
            }
        }
    }

    #[test]
    fn the_skip_mutant_loses_a_value() {
        let mut a = Arena {
            mutant: TrieMutant::SkipEqualRegion,
            ..Arena::default()
        };
        let x = build(&mut a, &BTreeMap::from([(0, 1), (1, 1)]));
        let y = build(&mut a, &BTreeMap::from([(0, 5), (1, 1)]));
        let u = a.union(x, y);
        assert_eq!(a.get(u, 0), Some(1), "the mutant keeps the smaller value");
    }
}
