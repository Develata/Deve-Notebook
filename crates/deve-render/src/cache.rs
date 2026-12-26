// Ported from StickyMD crates/stickymd-render/src/math/cache.rs @ 7264efc68b994d59d3f0671571b5f629ee2f21ec (MIT, see licenses/LICENSE-StickyMD).
// Left out: the limit on the number of entries, and the leases. Added: the order
// of use, and `retain`.
//! A store of a fixed size in bytes that drops what was used longest ago.
//! Formulas and glyphs have separate stores and separate budgets.

use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
};

/// **Invariant:** `bytes` is the sum of the bytes of the entries, and at most
/// `limit`. `order` has the key of every entry once, under its `used`.
///
/// Every operation on one entry takes O(log n) for n entries.
pub(crate) struct ByteLru<K, V> {
    entries: HashMap<K, Entry<V>>,
    order: BTreeMap<u64, K>,
    bytes: usize,
    limit: usize,
    clock: u64,
}

struct Entry<V> {
    value: V,
    bytes: usize,
    used: u64,
}

impl<K: Clone + Eq + Hash, V: Clone> ByteLru<K, V> {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            bytes: 0,
            limit,
            clock: 0,
        }
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<V> {
        let now = self.tick();
        let entry = self.entries.get_mut(key)?;
        if let Some(key) = self.order.remove(&entry.used) {
            self.order.insert(now, key);
        }
        entry.used = now;
        Some(entry.value.clone())
    }

    /// Stores `value`, unless it is larger than the whole store.
    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) {
        if bytes > self.limit {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.order.remove(&old.used);
            self.bytes -= old.bytes;
        }
        while self.bytes > self.limit - bytes {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes -= entry.bytes;
            }
        }
        let used = self.tick();
        self.order.insert(used, key.clone());
        self.entries.insert(key, Entry { value, bytes, used });
        self.bytes += bytes;
    }

    /// Drops the entries whose key `keep` refuses. Looks at all of them.
    pub(crate) fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        self.entries.retain(|key, entry| {
            let is_kept = keep(key);
            if !is_kept {
                self.order.remove(&entry.used);
                self.bytes -= entry.bytes;
            }
            is_kept
        });
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// 2⁶⁴ uses are never reached, so the clock does not wrap.
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl<K: Eq + Hash, V> ByteLru<K, V> {
        fn is_sound(&self) -> bool {
            let bytes: usize = self.entries.values().map(|entry| entry.bytes).sum();
            let mut order = self.order.iter();
            bytes == self.bytes
                && bytes <= self.limit
                && self.order.len() == self.entries.len()
                && order.all(|(used, key)| self.entries[key].used == *used)
        }
    }

    #[test]
    fn never_exceeds_its_budget() {
        let mut cache = ByteLru::new(10);
        cache.insert(1, "one", 6);
        cache.insert(2, "two", 6);
        assert_eq!((cache.get(&1), cache.get(&2)), (None, Some("two")));
        cache.insert(3, "large", 11);
        assert_eq!((cache.get(&2), cache.get(&3)), (Some("two"), None));
        assert!(cache.is_sound());
    }

    #[test]
    fn a_hit_protects_the_entry_from_the_next_eviction() {
        let mut cache = ByteLru::new(12);
        cache.insert(1, "one", 6);
        cache.insert(2, "two", 6);
        assert_eq!(cache.get(&1), Some("one"));
        cache.insert(3, "three", 6);
        assert_eq!(cache.get(&2), None);
        assert_eq!((cache.get(&1), cache.get(&3)), (Some("one"), Some("three")));
        assert!(cache.is_sound());
    }

    #[test]
    fn what_is_refused_is_dropped() {
        let mut cache = ByteLru::new(20);
        for key in 1..=5 {
            cache.insert(key, key, 4);
        }
        cache.retain(|key| key % 2 == 1);
        assert_eq!((cache.get(&1), cache.get(&2)), (Some(1), None));
        assert!(cache.is_sound());
        // The place of the dropped ones is free.
        cache.insert(6, 6, 8);
        assert_eq!((cache.get(&3), cache.get(&5)), (Some(3), Some(5)));
        assert!(cache.is_sound());
    }

    #[test]
    fn replacing_and_clearing_keep_the_account() {
        let mut cache = ByteLru::new(10);
        cache.insert(1, "one", 6);
        cache.insert(1, "uno", 9);
        assert_eq!(cache.get(&1), Some("uno"));
        assert!(cache.is_sound());
        cache.clear();
        assert_eq!(cache.get(&1), None);
        assert!(cache.is_sound());
    }
}
