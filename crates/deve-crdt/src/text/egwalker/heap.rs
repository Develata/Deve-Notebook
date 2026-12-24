//! The bytes behind the replica's containers, for
//! [`EgWalkerText::heap_bytes`](super::EgWalkerText::heap_bytes).
//!
//! Every container-owning struct of the replica has a `heap` that takes it
//! apart without `..`, so a new field does not compile until it is counted
//! or named as owning nothing. The elements are `Copy`, so none of them owns
//! heap that a sum of capacities would miss.
//!
//! - **`Vec`:** exact, from its capacity.
//! - **Hash map:** from its capacity too, which tells the number of buckets.
//!   The layout is `hashbrown`'s: the entries, then one control byte a
//!   bucket and one group more. The group and the alignment are taken at
//!   their largest, 16 bytes, so the sum is at most 23 bytes above.
//! - **B-tree map:** std says nothing about its nodes, so this is a bound
//!   from its length and std's layout. A node holds up to 11 entries, and
//!   every node but the root at least 5; an inner node adds 12 pointers and
//!   has at least 6 children, the root at least 2. So `n` entries have at
//!   most `1 + (n − 1) / 5` nodes. With full nodes there would be `n / 11`:
//!   the bound is at most 2.4 times the map's bytes, and two nodes.
//!
//! The last two describe the std of the pinned toolchain, not a promise of
//! std. The tests hold them against the allocator, on their own. One thing
//! under the first is not promised either: that `Vec::reserve_exact` and
//! `with_capacity` give no more than was asked, so that a full chunk of a
//! `Chunked` has exactly its size. `push` asserts it in debug builds for
//! each chunk it has filled, and `Chunked::check` for all.

use std::collections::{BTreeMap, HashMap};

pub(super) fn vec<T: Copy>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

pub(super) fn btree_map<K: Copy, V: Copy>(map: &BTreeMap<K, V>) -> usize {
    // The parent pointer, the entries, and two `u16`.
    let leaf = (12 + 11 * (size_of::<K>() + size_of::<V>())).next_multiple_of(8);
    // An emptied map keeps its root.
    let nodes = 1 + map.len().saturating_sub(1) / 5;
    let inner = match nodes {
        1 => 0,
        _ => 1 + nodes.saturating_sub(3) / 6,
    };
    nodes * leaf + inner * 12 * size_of::<usize>()
}

/// Precondition: no entry was ever removed, since a removed one can lower
/// `capacity` without freeing its bucket.
pub(super) fn hash_map<K: Copy, V: Copy, S>(map: &HashMap<K, V, S>) -> usize {
    let buckets = match map.capacity() {
        0 => return 0,
        // One bucket stays empty in the smallest tables, one in 8 above.
        n @ 1..8 => n + 1,
        n => n / 7 * 8,
    };
    (buckets * size_of::<(K, V)>()).next_multiple_of(16) + buckets + 16
}

#[cfg(test)]
mod tests;
