// Ported from StickyMD crates/stickymd-render/src/math/cache.rs @ 7264efc68b994d59d3f0671571b5f629ee2f21ec (MIT, see licenses/LICENSE-StickyMD).
// Left out: the limit on the number of entries, and the leases.
//! A store of a fixed size in bytes that drops what was used longest ago.

use std::{collections::HashMap, hash::Hash};

/// **Invariant:** `bytes` is the sum of the bytes of the entries, and at most
/// `limit`.
pub(crate) struct ByteLru<K, V> {
    entries: HashMap<K, Entry<V>>,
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
            bytes: 0,
            limit,
            clock: 0,
        }
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<V> {
        let now = self.tick();
        let entry = self.entries.get_mut(key)?;
        entry.used = now;
        Some(entry.value.clone())
    }

    /// Stores `value`, unless it is larger than the whole store. An eviction
    /// looks at every entry, which is cheap beside the layout that causes it.
    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) {
        if bytes > self.limit {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.bytes -= old.bytes;
        }
        while self.bytes > self.limit - bytes {
            let oldest = self.entries.iter().min_by_key(|(_, entry)| entry.used);
            let Some(key) = oldest.map(|(key, _)| key.clone()) else {
                break;
            };
            if let Some(entry) = self.entries.remove(&key) {
                self.bytes -= entry.bytes;
            }
        }
        let used = self.tick();
        self.entries.insert(key, Entry { value, bytes, used });
        self.bytes += bytes;
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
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

    impl<K, V> ByteLru<K, V> {
        fn is_sound(&self) -> bool {
            let bytes: usize = self.entries.values().map(|entry| entry.bytes).sum();
            bytes == self.bytes && bytes <= self.limit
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
