//! A complete aggregate or an exact fallback. Nothing escapes on exhaustion.
use super::trie::{Id, Node, Nodes};
use super::{Result, Row, StoreError};
use deve_model::{Frontier, OpId};
use std::collections::HashMap;

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The budget is per read or command; every live query of one read or command draws on one pool.
pub(in crate::store) const BUDGET: usize = 32 << 20;

/// Owned by the transaction's Rows. Atomic reservations keep shared ReadCuts Sync.
pub(in crate::store) struct Pool {
    free: AtomicUsize,
    #[cfg(any(test, feature = "testkit"))]
    limit: AtomicUsize,
    #[cfg(any(test, feature = "testkit"))]
    peak: AtomicUsize,
    #[cfg(any(test, feature = "testkit"))]
    denied: AtomicUsize,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            free: AtomicUsize::new(BUDGET),
            #[cfg(any(test, feature = "testkit"))]
            limit: AtomicUsize::new(BUDGET),
            #[cfg(any(test, feature = "testkit"))]
            peak: AtomicUsize::new(0),
            #[cfg(any(test, feature = "testkit"))]
            denied: AtomicUsize::new(0),
        }
    }
}

impl Pool {
    pub(super) fn available(&self) -> usize {
        self.free.load(Relaxed)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(in crate::store) fn set(&self, bytes: usize) {
        assert_eq!(self.available(), self.limit.load(Relaxed), "live map");
        self.limit.store(bytes, Relaxed);
        self.free.store(bytes, Relaxed);
        self.peak.store(0, Relaxed);
        self.denied.store(0, Relaxed);
    }

    #[cfg(feature = "testkit")]
    pub(in crate::store) fn stats(&self) -> (usize, usize, usize) {
        (
            self.limit.load(Relaxed) - self.available(),
            self.peak.load(Relaxed),
            self.denied.load(Relaxed),
        )
    }
}

/// Keep the completed aggregate charged after roots and visited IDs drop.
pub(super) struct Lease<'a> {
    pool: &'a Pool,
    bytes: usize,
}

impl<'a> Lease<'a> {
    fn new(pool: &'a Pool) -> Self {
        Self { pool, bytes: 0 }
    }

    fn claim(&mut self, bytes: usize) -> bool {
        let taken = self
            .pool
            .free
            .fetch_update(Relaxed, Relaxed, |free| free.checked_sub(bytes));
        let Ok(_before) = taken else {
            #[cfg(any(test, feature = "testkit"))]
            self.pool.denied.fetch_add(1, Relaxed);
            return false;
        };
        #[cfg(any(test, feature = "testkit"))]
        self.pool
            .peak
            .fetch_max(self.pool.limit.load(Relaxed) - (_before - bytes), Relaxed);
        self.bytes += bytes;
        true
    }

    fn release(&mut self, bytes: usize) {
        self.bytes -= bytes;
        self.pool.free.fetch_add(bytes, Relaxed);
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.release(self.bytes);
    }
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

fn reserve<V>(map: &mut HashMap<u64, V>, remaining: &mut Lease<'_>) -> bool {
    let cap = map.capacity();
    if map.len() < cap {
        return true;
    }
    let old = if cap == 0 { 0 } else { cap.next_power_of_two() };
    let next = (old * 2).max(4);
    // Both allocations are live while rehashing.
    if !remaining.claim(bytes::<V>(next)) {
        return false;
    }
    map.reserve(1);
    debug_assert_eq!(map.capacity().next_power_of_two(), next);
    remaining.release(bytes::<V>(old));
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
    fn own(&mut self, id: OpId, row: Row, left: &mut Lease<'_>) -> bool;
    fn literal(&mut self, chain: u64, pos: u64, left: &mut Lease<'_>) -> bool;
}

#[derive(Default)]
pub(super) struct Inclusive(HashMap<u64, u64>);

impl Inclusive {
    pub(super) fn contains(&self, row: Row) -> bool {
        self.0.get(&row.chain).is_some_and(|&pos| pos >= row.pos)
    }
}

impl Aggregate for Inclusive {
    fn own(&mut self, _: OpId, row: Row, left: &mut Lease<'_>) -> bool {
        self.literal(row.chain, row.pos, left)
    }
    fn literal(&mut self, chain: u64, pos: u64, left: &mut Lease<'_>) -> bool {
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
    fn own(&mut self, id: OpId, row: Row, left: &mut Lease<'_>) -> bool {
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
    fn literal(&mut self, chain: u64, pos: u64, _: &mut Lease<'_>) -> bool {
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

pub(super) struct Build<'a, A> {
    roots: Vec<Id>,
    aggregate: A,

    // Minimum permitted incoming bound: zero for leaves, bit + 1 otherwise.
    visited: HashMap<Id, u8>,
    scratch: Lease<'a>,
    left: Lease<'a>,
}

impl<'a, A: Aggregate> Build<'a, A> {
    pub(super) fn new(n: usize, pool: &'a Pool) -> Option<Self> {
        let mut scratch = Lease::new(pool);
        if !scratch.claim(n.checked_mul(size_of::<Id>())?) {
            return None;
        }
        Some(Self {
            roots: Vec::with_capacity(n),
            aggregate: A::default(),
            left: Lease::new(pool),
            scratch,
            visited: HashMap::new(),
        })
    }

    pub(super) fn member(&mut self, id: OpId, row: Row) -> bool {
        if let Some(root) = row.root {
            self.roots.push(root);
        }
        self.aggregate.own(id, row, &mut self.left)
    }

    pub(super) fn finish(mut self, nodes: &impl Nodes) -> Result<Option<(A, Lease<'a>)>> {
        while let Some(root) = self.roots.pop() {
            if !self.visit(nodes, root, 64)? {
                return Ok(None);
            }
        }
        Ok(Some((self.aggregate, self.left)))
    }

    fn visit(&mut self, nodes: &impl Nodes, id: Id, above: u8) -> Result<bool> {
        if let Some(&bound) = self.visited.get(&id) {
            return if bound <= above {
                Ok(true)
            } else {
                Err(StoreError::StoreCorrupt("reach trie bit order"))
            };
        }
        if !reserve(&mut self.visited, &mut self.scratch) {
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
