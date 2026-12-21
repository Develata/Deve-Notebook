//! A complete aggregate or an exact fallback. Nothing escapes on exhaustion.
use super::trie::{Id, Node, Nodes};
use super::{Result, Row, StoreError};
use deve_model::{Frontier, OpId};
use std::collections::HashMap;

/// The budget is per query; the host runs one query at a time (every store read and write on its one engine thread). A later change that runs reads on several threads must share one pool.
pub(super) const BUDGET: usize = 32 << 20;

#[cfg(feature = "testkit")]
thread_local! {
    static LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(BUDGET) };
}

/// Override the frontier scratch budget for subsequent queries on this test thread.
/// Returns the previous limit.
#[cfg(feature = "testkit")]
pub fn test_set_frontier_budget(bytes: usize) -> usize {
    LIMIT.replace(bytes)
}

pub(super) fn budget() -> usize {
    #[cfg(feature = "testkit")]
    return LIMIT.get();
    #[cfg(not(feature = "testkit"))]
    BUDGET
}

// Pinned std HashMap, inserts only. Capacity is 3, 7, then 7/8 of the
// power-of-two bucket count. Entries here are multiples of eight bytes.
// Include one control byte per bucket and the trailing group (at most 16).
fn bytes<V>(buckets: usize) -> usize {
    if buckets == 0 {
        return 0;
    }
    buckets
        .saturating_mul(size_of::<(u64, V)>() + 1)
        .saturating_add(16)
}

fn reserve<V>(map: &mut HashMap<u64, V>, remaining: &mut usize) -> bool {
    let cap = map.capacity();
    if map.len() < cap {
        return true;
    }
    let old = if cap == 0 { 0 } else { cap.next_power_of_two() };
    let next = (old * 2).max(4);
    // Both allocations are live while rehashing.
    if bytes::<V>(next) > *remaining {
        return false;
    }
    map.reserve(1);
    debug_assert_eq!(map.capacity().next_power_of_two(), next);
    *remaining -= bytes::<V>(next) - bytes::<V>(old);
    true
}

// The visited table alone must fit, including its last growth.
pub(super) fn node_limit(budget: usize) -> usize {
    let mut buckets = 0;
    loop {
        let next = (buckets * 2).max(4);
        if bytes::<u8>(next) > budget - bytes::<u8>(buckets) {
            break;
        }
        buckets = next;
    }
    buckets - (buckets / 8).max(1).min(buckets)
}

pub(super) trait Aggregate: Default {
    fn own(&mut self, id: OpId, row: Row, left: &mut usize) -> bool;
    fn literal(&mut self, chain: u64, pos: u64, left: &mut usize) -> bool;
}

#[derive(Default)]
pub(super) struct Inclusive(HashMap<u64, u64>);

impl Inclusive {
    pub(super) fn contains(&self, row: Row) -> bool {
        self.0.get(&row.chain).is_some_and(|&pos| pos >= row.pos)
    }
}

impl Aggregate for Inclusive {
    fn own(&mut self, _: OpId, row: Row, left: &mut usize) -> bool {
        self.literal(row.chain, row.pos, left)
    }
    fn literal(&mut self, chain: u64, pos: u64, left: &mut usize) -> bool {
        if let Some(old) = self.0.get_mut(&chain) {
            *old = (*old).max(pos);
        } else {
            if !reserve(&mut self.0, left) {
                return false;
            }
            self.0.insert(chain, pos);
        }
        true
    }
}

#[derive(Default)]
pub(super) struct Maxima(HashMap<u64, (u64, Option<OpId>)>);

impl Maxima {
    pub(super) fn finish(self) -> Frontier {
        self.0.into_values().filter_map(|(_, id)| id).collect()
    }
}

impl Aggregate for Maxima {
    fn own(&mut self, id: OpId, row: Row, left: &mut usize) -> bool {
        if let Some(old) = self.0.get_mut(&row.chain) {
            if row.pos > old.0 {
                *old = (row.pos, Some(id));
            }
        } else {
            if !reserve(&mut self.0, left) {
                return false;
            }
            self.0.insert(row.chain, (row.pos, Some(id)));
        }
        true
    }
    fn literal(&mut self, chain: u64, pos: u64, _: &mut usize) -> bool {
        // Even a stale own-chain literal is strictly below its owner.
        // Equality therefore proves coverage by a different member.
        if let Some((own, id)) = self.0.get_mut(&chain)
            && pos >= *own
        {
            *id = None;
        }
        true
    }
}

pub(super) struct Build<A> {
    roots: Vec<Id>,
    aggregate: A,
    left: usize,
    // Minimum permitted incoming bound: zero for leaves, bit + 1 otherwise.
    visited: HashMap<Id, u8>,
}

impl<A: Aggregate> Build<A> {
    pub(super) fn new(n: usize, budget: usize) -> Option<Self> {
        let left = budget.checked_sub(n.checked_mul(size_of::<Id>())?)?;
        Some(Self {
            roots: Vec::with_capacity(n),
            aggregate: A::default(),
            left,
            visited: HashMap::new(),
        })
    }

    pub(super) fn member(&mut self, id: OpId, row: Row) -> bool {
        if let Some(root) = row.root {
            self.roots.push(root);
        }
        self.aggregate.own(id, row, &mut self.left)
    }

    pub(super) fn finish(mut self, nodes: &impl Nodes) -> Result<Option<A>> {
        while let Some(root) = self.roots.pop() {
            if !self.visit(nodes, root, 64)? {
                return Ok(None);
            }
        }
        Ok(Some(self.aggregate))
    }

    fn visit(&mut self, nodes: &impl Nodes, id: Id, above: u8) -> Result<bool> {
        if let Some(&bound) = self.visited.get(&id) {
            return if bound <= above {
                Ok(true)
            } else {
                Err(StoreError::StoreCorrupt("reach trie bit order"))
            };
        }
        if !reserve(&mut self.visited, &mut self.left) {
            return Ok(false);
        }
        match nodes.node(id)? {
            Node::Leaf { key, pos } => {
                self.visited.insert(id, 0);
                Ok(self.aggregate.literal(key, pos, &mut self.left))
            }
            Node::Branch {
                bit, left, right, ..
            } if bit < above => {
                self.visited.insert(id, bit + 1);
                Ok(self.visit(nodes, left, bit)? && self.visit(nodes, right, bit)?)
            }
            _ => Err(StoreError::StoreCorrupt("reach trie bit order")),
        }
    }
}
