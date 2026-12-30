//! A device-wide LRU of exact head sets. A worker can only name its own entries.
//! No registry lock across engine work. No view or Frontier is retained.
use super::instance::Owner;
use deve_model::{
    OpId,
    wire::{Digest, FrontierRef},
};
use sha2::{Digest as _, Sha256};
use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex, atomic::Ordering::Relaxed},
};

/// Maximum number of IDs in one frontier.heads result.
pub const HEADS_PER_PAGE: usize = 1024;

/// D137 (4). The 178 slots bound linear searches. The ID
/// budget is 32 MiB, enough for 524,287 and 524,288 heads together
/// (16,777,184 + 16,777,216 = 33,554,400 bytes, with 32 bytes left).
/// The default adds the full cost of the slots to that budget.
#[derive(Clone, Copy, Debug)]
pub struct VersionLimits {
    /// Fixed number of slots.
    pub entries: usize,
    /// Total retained allocation, including vacant slots.
    pub bytes: usize,
}

impl Default for VersionLimits {
    fn default() -> Self {
        Self::with_ids(178, Self::DEFAULT_IDS)
    }
}

impl VersionLimits {
    pub(super) const DEFAULT_IDS: usize = 32 << 20;
    pub(super) fn with_ids(entries: usize, ids: usize) -> Self {
        Self {
            entries,
            bytes: ids + entries * size_of::<Slot>(),
        }
    }
}

/// Metadata for a live registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// Host-local random name.
    pub fref: FrontierRef,
    /// Digest of the counted, ordered set.
    pub fingerprint: Digest,
    /// Number of distinct heads.
    pub count: u32,
}

/// Registration failed without changing the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VersionError {
    /// The slots or the requested sets together exceed the limits.
    #[error("version budget exceeded")]
    TooWide,
    /// No new random reference could be drawn.
    #[error("frontier reference randomness unavailable")]
    Random,
}

/// A live set has no page with this number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("no such heads page")]
pub struct NoSuchPage;

/// S2 §5.6 digest of strictly increasing heads, with no domain tag.
/// The caller supplies a canonical set. Panics if its count exceeds u32.
pub fn fingerprint(ids: &[OpId]) -> Digest {
    let count = u32::try_from(ids.len()).expect("version count must fit u32");
    let mut hash = Sha256::new().chain_update(count.to_be_bytes());
    for id in ids {
        hash.update(id.0);
    }
    hash.finalize().into()
}

#[derive(Default, Clone)]
struct Scope {
    owner: Option<Owner>,
    // An opening has only one writer. The turn number avoids a scan or
    // an allocation for every answer and fits in the prepaid slot.
    answer: u64,
}

struct Entry {
    scope: Scope,
    held: Held,
    ids: Box<[OpId]>,
}

impl Entry {
    fn pinned(&self, pins: &[FrontierRef], scope: &Scope) -> bool {
        // The caller knows the exact list of refs in its own answer.
        // Other writers are still constructing theirs.
        if self.scope.owner == scope.owner {
            pins.contains(&self.held.fref)
        } else {
            self.scope.answer != 0
                && self
                    .scope
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.version_turn.load(Relaxed) == self.scope.answer)
        }
    }
}

#[derive(Default)]
struct Slot {
    entry: Option<Entry>,
    older: Option<NonZeroUsize>,
    newer: Option<NonZeroUsize>,
}

// One-based links leave room for the scope in the same prepaid slot.
fn link(i: usize) -> NonZeroUsize {
    NonZeroUsize::new(i + 1).expect("an allocated slot")
}
fn index(link: NonZeroUsize) -> usize {
    link.get() - 1
}

struct Set {
    ids: Box<[OpId]>,
    count: u32,
    fingerprint: Digest,
}

impl Set {
    fn new(mut ids: Box<[OpId]>) -> Result<Self, VersionError> {
        if !ids.is_sorted_by(|a, b| a < b) {
            let mut v = ids.into_vec();
            v.sort_unstable();
            v.dedup();
            ids = v.into_boxed_slice();
        }
        let count = u32::try_from(ids.len()).map_err(|_| VersionError::TooWide)?;
        Ok(Self {
            count,
            fingerprint: fingerprint(&ids),
            ids,
        })
    }
}

/// The entire retained heap charge is entries × size_of::<Slot>() plus
/// the sum of len × size_of::<OpId>() for the live boxes. Each entry,
/// including the empty set, occupies one prepaid slot. Links, names and
/// fingerprints are inline. There is no other index or spare ID capacity.
/// A reader's temporary Frontier belongs to engine working memory.
pub struct Versions {
    slots: Vec<Slot>,
    capacity: usize,
    oldest: Option<usize>,
    newest: Option<usize>,
    remaining: usize,
}

impl Versions {
    /// Charge all slots before allocating them, even when none are live.
    pub fn new(limits: VersionLimits) -> Result<Self, VersionError> {
        let fixed = limits
            .entries
            .checked_mul(size_of::<Slot>())
            .filter(|&bytes| bytes <= isize::MAX as usize)
            .ok_or(VersionError::TooWide)?;
        let remaining = limits
            .bytes
            .checked_sub(fixed)
            .ok_or(VersionError::TooWide)?;
        Ok(Self {
            slots: Vec::new(),
            capacity: limits.entries,
            oldest: None,
            newest: None,
            remaining,
        })
    }

    /// Register a standalone set. Input order and duplicates do not matter, so
    /// this is no substitute for the check that `frontier.finish` makes: an
    /// upload that is not strictly increasing is `InvalidParams` before it
    /// reaches the registry.
    pub fn register(&mut self, ids: Box<[OpId]>) -> Result<Held, VersionError> {
        self.register_pinned(ids, &[])
    }

    /// Pass every live ref already included in this response on each call,
    /// adding the returned ref to that list on success. Pins are borrowed
    /// only for this call. TooWide leaves even unpinned entries untouched,
    /// so the caller may end the page before the proposed row.
    pub fn register_pinned(
        &mut self,
        ids: Box<[OpId]>,
        pins: &[FrontierRef],
    ) -> Result<Held, VersionError> {
        self.insert(Set::new(ids)?, pins, &Scope::default())
    }

    fn insert(
        &mut self,
        set: Set,
        pins: &[FrontierRef],
        scope: &Scope,
    ) -> Result<Held, VersionError> {
        let Set {
            ids,
            fingerprint,
            count,
        } = set;
        if let Some(held) = self.reuse(fingerprint, &ids, scope) {
            return Ok(held);
        }

        let bytes = size_of_val(&*ids);
        if !self.can_fit(bytes, pins, scope) {
            return Err(VersionError::TooWide);
        }
        let fref =
            self.fresh_ref(|out| getrandom::getrandom(out).map_err(|_| VersionError::Random))?;
        let held = Held {
            fref,
            fingerprint,
            count,
        };
        // All fallible work is done. Reclaim only as much as needed, in
        // LRU order, skipping the response's refs.
        let mut free = self.slots.iter().position(|s| s.entry.is_none());
        if free.is_none() && self.slots.len() < self.capacity && self.remaining >= bytes {
            // Grow only on demand. Plain push could double past the prepaid limit.
            let n = self.slots.len();
            if n == self.slots.capacity() {
                self.slots.reserve_exact(n.max(1).min(self.capacity - n));
            }
            free = Some(n);
            self.slots.push(Slot::default());
        }
        let mut next = self.oldest;
        while free.is_none() || self.remaining < bytes {
            let i = next.expect("can_fit found sufficient unpinned space");
            next = self.slots[i].newer.map(index);
            let e = self.entry(i);
            if !e.pinned(pins, scope) {
                self.remaining += size_of_val(&*e.ids);
                self.unlink(i);
                self.slots[i].entry = None;
                free = Some(i);
            }
        }
        self.remaining -= bytes;
        let i = free.expect("vacant or reclaimed slot");
        self.slots[i].entry = Some(Entry {
            held,
            ids,
            scope: scope.clone(),
        });
        self.append(i);
        Ok(held)
    }

    fn can_fit(&self, bytes: usize, pins: &[FrontierRef], scope: &Scope) -> bool {
        let mut available = self.remaining;
        for slot in &self.slots {
            if let Some(e) = &slot.entry {
                if e.pinned(pins, scope) {
                    continue;
                }
                available += size_of_val(&*e.ids);
            }
            // At least this slot is vacant or reclaimable, even for zero IDs.
            if available >= bytes {
                return true;
            }
        }
        self.slots.len() < self.capacity && available >= bytes
    }

    /// The live set equal to `ids`, which must be strictly increasing, marked
    /// most recent. It allocates nothing: a continuation that names its version
    /// by heads finds the ref and fingerprint to carry on without a `Box`.
    pub fn find_set(&mut self, ids: &[OpId]) -> Option<Held> {
        self.reuse(fingerprint(ids), ids, &Scope::default())
    }

    /// What a live ref names, marked most recent. A continuation compares its
    /// token's version fingerprint with this one, at no hashing cost.
    pub fn held(&mut self, fref: FrontierRef) -> Option<Held> {
        let i = self.find(|e| e.held.fref == fref)?;
        self.touch(i);
        Some(self.entry(i).held)
    }

    fn reuse(&mut self, fingerprint: Digest, ids: &[OpId], scope: &Scope) -> Option<Held> {
        let i = self.find(|e| {
            e.scope.owner == scope.owner && e.held.fingerprint == fingerprint && *e.ids == *ids
        })?;
        self.slots[i].entry.as_mut()?.scope.answer = scope.answer;
        self.touch(i);
        Some(self.entry(i).held)
    }

    /// Resolve a ref and mark it most recent. None means FrontierRefExpired.
    pub fn lookup(&mut self, fref: FrontierRef) -> Option<&[OpId]> {
        let i = self.find(|e| e.held.fref == fref)?;
        self.touch(i);
        Some(&self.entry(i).ids)
    }

    /// Borrow a zero-based page. An empty set has no page.
    pub fn heads_page(
        &mut self,
        fref: FrontierRef,
        page: u32,
    ) -> Option<Result<&[OpId], NoSuchPage>> {
        let ids = self.lookup(fref)?;
        Some(
            ids.chunks(HEADS_PER_PAGE)
                .nth(page as usize)
                .ok_or(NoSuchPage),
        )
    }

    fn fresh_ref(
        &self,
        mut draw: impl FnMut(&mut FrontierRef) -> Result<(), VersionError>,
    ) -> Result<FrontierRef, VersionError> {
        loop {
            let mut fref = [0; 16];
            draw(&mut fref)?;
            if self.find(|e| e.held.fref == fref).is_none() {
                return Ok(fref);
            }
        }
    }

    fn find(&self, mut matches: impl FnMut(&Entry) -> bool) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.entry.as_ref().is_some_and(&mut matches))
    }

    fn entry(&self, i: usize) -> &Entry {
        self.slots[i].entry.as_ref().expect("live slot")
    }

    fn touch(&mut self, i: usize) {
        if self.newest != Some(i) {
            self.unlink(i);
            self.append(i);
        }
    }

    fn unlink(&mut self, i: usize) {
        let older = self.slots[i].older.take().map(index);
        let newer = self.slots[i].newer.take().map(index);
        if let Some(j) = older {
            self.slots[j].newer = newer.map(link);
        } else {
            self.oldest = newer;
        }
        if let Some(j) = newer {
            self.slots[j].older = older.map(link);
        } else {
            self.newest = older;
        }
    }

    fn append(&mut self, i: usize) {
        self.slots[i].older = self.newest.map(link);
        if let Some(j) = self.newest {
            self.slots[j].newer = Some(link(i));
        } else {
            self.oldest = Some(i);
        }
        self.newest = Some(i);
    }
}

/// One writer's handle. Hash and normalize its input before taking the lock.
pub(super) struct Refs {
    entries: Arc<Mutex<Versions>>,
    scope: Scope,
}

impl Refs {
    pub fn new(entries: Arc<Mutex<Versions>>, owner: Owner) -> Self {
        Self {
            entries,
            scope: Scope {
                owner: Some(owner),
                answer: 0,
            },
        }
    }

    pub fn answer(&mut self) -> impl Drop + use<> {
        struct Page(Owner);
        impl Drop for Page {
            fn drop(&mut self) {
                self.0.version_turn.store(0, Relaxed);
            }
        }
        let owner = self.scope.owner.as_ref().expect("instance");
        self.scope.answer = self.scope.answer.checked_add(1).expect("version turn");
        owner.version_turn.store(self.scope.answer, Relaxed);
        Page(owner.clone())
    }

    pub fn register(&self, ids: Box<[OpId]>) -> Result<Held, VersionError> {
        self.register_pinned(ids, &[])
    }

    pub fn register_pinned(
        &self,
        ids: Box<[OpId]>,
        pins: &[FrontierRef],
    ) -> Result<Held, VersionError> {
        let set = Set::new(ids)?;
        self.entries.lock().unwrap().insert(set, pins, &self.scope)
    }

    fn with<T>(&self, fref: FrontierRef, read: impl FnOnce(&Entry) -> T) -> Option<T> {
        let mut all = self.entries.lock().unwrap();
        let i = all.find(|e| e.scope.owner == self.scope.owner && e.held.fref == fref)?;
        all.touch(i);
        let e = all.slots[i].entry.as_mut()?;
        e.scope.answer = self.scope.answer;
        Some(read(e))
    }

    pub fn resolve(&self, fref: FrontierRef) -> Option<(Held, Vec<OpId>)> {
        self.with(fref, |e| (e.held, e.ids.to_vec()))
    }

    pub fn heads_page(
        &self,
        fref: FrontierRef,
        page: u32,
    ) -> Option<Result<Vec<OpId>, NoSuchPage>> {
        self.with(fref, |e| {
            e.ids
                .chunks(HEADS_PER_PAGE)
                .nth(page as usize)
                .map(<[OpId]>::to_vec)
                .ok_or(NoSuchPage)
        })
    }
}

impl Drop for Refs {
    fn drop(&mut self) {
        let mut all = self.entries.lock().unwrap();
        for i in 0..all.slots.len() {
            if let Some(e) = &all.slots[i].entry
                && e.scope.owner == self.scope.owner
            {
                all.remaining += size_of_val(&*e.ids);
                all.unlink(i);
                all.slots[i].entry = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use VersionError::TooWide;

    fn cache(entries: usize, heads: usize) -> Versions {
        Versions::new(VersionLimits {
            entries,
            bytes: entries * size_of::<Slot>() + heads * size_of::<OpId>(),
        })
        .unwrap()
    }

    fn ids(xs: &[u64]) -> Box<[OpId]> {
        xs.iter().copied().map(OpId::from_u64).collect()
    }

    #[test]
    fn counted_raw_ids_without_a_tag() {
        // Independent SHA-256 vectors for 00000000 and 00000002 || 01*32 || 02*32.
        assert_eq!(
            format!(
                "{:x}",
                sha2::digest::Output::<Sha256>::from(fingerprint(&[]))
            ),
            "df3f619804a92fdb4057192dc43dd748ea778adc52bc498ce80524c014b81119"
        );
        let mut v = cache(1, 2);
        let a = OpId([1; 32]);
        let b = OpId([2; 32]);
        let held = v.register(Box::new([b, a, b])).unwrap();
        assert_eq!(
            format!(
                "{:x}",
                sha2::digest::Output::<Sha256>::from(held.fingerprint)
            ),
            "329859a8d37888f5da0119376da72efa96bf367f5eed31bf6ddbb0bad3ff6e6f"
        );
        assert_eq!(held.count, 2);
        assert_eq!(v.remaining, 0);
        assert_eq!(v.lookup(held.fref), Some([a, b].as_slice()));
        assert_eq!(v.register(Box::new([a, b])).unwrap(), held);
    }

    /// The refs from oldest to newest, walking the links both ways. The links
    /// must agree with each other and hold exactly the live entries.
    fn chain(v: &Versions) -> Vec<FrontierRef> {
        let mut forward = Vec::new();
        let mut at = v.oldest;
        while let Some(i) = at {
            assert!(forward.len() <= v.slots.len(), "cycle");
            forward.push(v.entry(i).held.fref);
            at = v.slots[i].newer.map(index);
        }
        let mut backward = Vec::new();
        let mut at = v.newest;
        while let Some(i) = at {
            assert!(backward.len() <= v.slots.len(), "cycle");
            backward.push(v.entry(i).held.fref);
            at = v.slots[i].older.map(index);
        }
        backward.reverse();
        assert_eq!(forward, backward);
        let live = v.slots.iter().filter(|s| s.entry.is_some()).count();
        assert_eq!(forward.len(), live);
        forward
    }

    #[test]
    fn refs_belong_to_one_opening_and_one_shared_lru() {
        let slots = Arc::new(Mutex::new(cache(2, 2)));
        let mut a = Refs::new(slots.clone(), Owner::default());
        let b = Refs::new(slots.clone(), Owner::default());
        let answer = a.answer();
        let first = a.register(ids(&[1])).unwrap();
        assert!(b.resolve(first.fref).is_none());
        let other = b.register(ids(&[1])).unwrap();
        assert_ne!(first.fref, other.fref);
        assert!(a.heads_page(other.fref, 0).is_none());
        // A concurrent answer pins only its own references.
        a.register_pinned(ids(&[2]), &[first.fref]).unwrap();
        assert_eq!(b.register(ids(&[3])), Err(TooWide));
        drop(answer);
        b.register(ids(&[3])).unwrap();
        assert!(a.resolve(first.fref).is_none());
        drop(a);
        drop(b);
        let table = slots.lock().unwrap();
        assert_eq!(table.remaining, 64);
        assert!(chain(&table).is_empty());
    }

    #[test]
    fn two_independent_anchor_pages_and_one_version_per_live_stream() {
        // A capacity example for part 9's 12 clients, not a retention promise.
        let limits = deve_protocol::limits::HostLimits::default();
        let windows = limits.window_total_bytes / u64::from(limits.wire.window_min_bytes);
        let streams = windows.min(u64::from(limits.subscriptions)) as usize;
        assert_eq!(streams, 4);
        let page = 1 + crate::host::PageUnits::default().anchors;
        let demand = 2 * page + 12 * streams;
        assert_eq!(demand, 178);
        let defaults = VersionLimits::default();
        assert_eq!(defaults.entries, demand);
        assert_eq!(defaults.bytes - demand * size_of::<Slot>(), 32 << 20);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<Slot>(), 104);

        // Distinct singleton sets isolate slot pressure from ID bytes. Pins
        // cover only one page. No later request refreshes the oldest ref.
        for slots in [demand - 1, demand] {
            let mut registry = cache(slots, demand);
            let mut refs = Vec::new();
            for _ in 0..2 {
                let start = refs.len();
                for _ in 0..page {
                    let held = registry
                        .register_pinned(ids(&[refs.len() as u64]), &refs[start..])
                        .unwrap();
                    refs.push(held.fref);
                }
            }
            for _ in 0..12 * streams {
                let held = registry.register(ids(&[refs.len() as u64])).unwrap();
                refs.push(held.fref);
            }
            assert_eq!(chain(&registry), refs[demand - slots..]);
        }
    }

    #[test]
    fn the_lru_links_survive_head_tail_and_sole_evictions() {
        // The only entry is both ends of the chain.
        let mut v = cache(1, 10);
        let a = v.register(ids(&[1])).unwrap();
        assert_eq!(chain(&v), [a.fref]);
        let b = v.register(ids(&[2])).unwrap();
        assert_eq!(chain(&v), [b.fref]);
        let c = v.register(ids(&[3])).unwrap();
        assert_eq!(chain(&v), [c.fref]);
        // The newest entry goes when the response pins every older one.
        let mut v = cache(3, 100);
        let a = v.register(ids(&[1])).unwrap();
        let b = v.register(ids(&[2])).unwrap();
        let c = v.register(ids(&[3])).unwrap();
        assert_eq!(chain(&v), [a.fref, b.fref, c.fref]);
        assert!(v.lookup(a.fref).is_some());
        assert_eq!(chain(&v), [b.fref, c.fref, a.fref]);
        let d = v.register_pinned(ids(&[4]), &[b.fref, c.fref]).unwrap();
        assert_eq!(chain(&v), [b.fref, c.fref, d.fref]);
        // Then the oldest, and the middle one.
        let e = v.register_pinned(ids(&[5]), &[c.fref, d.fref]).unwrap();
        assert_eq!(chain(&v), [c.fref, d.fref, e.fref]);
        let f = v.register_pinned(ids(&[6]), &[c.fref, e.fref]).unwrap();
        assert_eq!(chain(&v), [c.fref, e.fref, f.fref]);
        assert_eq!(v.held(c.fref), Some(c));
        assert_eq!(chain(&v), [e.fref, f.fref, c.fref]);
    }

    #[test]
    fn a_set_has_strictly_increasing_unique_ids() {
        let mut v = cache(4, 20);
        let (a, b) = (OpId::from_u64(1), OpId::from_u64(2));
        let plain = v.register(Box::new([a, b])).unwrap();
        for dup in [
            Box::new([a, a, b]) as Box<[OpId]>,
            Box::new([a, b, b]),
            Box::new([b, a, a, b]),
        ] {
            assert_eq!(v.register(dup), Ok(plain));
        }
        let one = v.register(Box::new([a, a])).unwrap();
        assert_eq!(one.count, 1);
        assert_eq!(v.lookup(one.fref), Some([a].as_slice()));
        assert_eq!(one.fingerprint, fingerprint(&[a]));
        assert_eq!(v.remaining, 20 * size_of::<OpId>() - 3 * size_of::<OpId>());
    }

    #[test]
    fn a_ref_or_a_set_found_by_heads_is_made_recent() {
        let mut v = cache(2, 10);
        let a = v.register(ids(&[1])).unwrap();
        let b = v.register(ids(&[2])).unwrap();
        assert_eq!(v.held(a.fref), Some(a));
        assert_eq!(chain(&v), [b.fref, a.fref]);
        assert_eq!(v.find_set(&ids(&[2])), Some(b));
        assert_eq!(chain(&v), [a.fref, b.fref]);
        assert_eq!(v.find_set(&ids(&[3])), None);
        assert_eq!(v.held([9; 16]), None);
        assert_eq!(chain(&v), [a.fref, b.fref]);
        v.register(ids(&[3])).unwrap();
        assert_eq!(v.held(a.fref), None);
    }

    #[test]
    fn fixed_slots_even_for_empty_sets() {
        let slot = size_of::<Slot>();
        for (entries, bytes) in [(1, slot - 1), (usize::MAX, usize::MAX)] {
            assert!(matches!(
                Versions::new(VersionLimits { entries, bytes }),
                Err(TooWide)
            ));
        }
        assert_eq!(cache(0, 1).register(ids(&[])), Err(TooWide));
        let mut v = cache(1, 0);
        let empty = v.register(ids(&[])).unwrap();
        assert_eq!(empty.count, 0);
        assert_eq!(v.register(ids(&[])), Ok(empty));
        assert_eq!(v.register(ids(&[1])), Err(TooWide));
        assert_eq!(v.heads_page(empty.fref, 0), Some(Err(NoSuchPage)));
        let mut v = cache(1, 10);
        let empty = v.register(ids(&[])).unwrap();
        v.register(ids(&[1])).unwrap();
        assert_eq!(v.heads_page(empty.fref, 0), None);
    }

    #[test]
    fn lookup_and_reuse_refresh_lru_before_count_eviction() {
        let mut v = cache(3, 100);
        let a = v.register(ids(&[1])).unwrap();
        let b = v.register(ids(&[2])).unwrap();
        let c = v.register(ids(&[3])).unwrap();
        assert_eq!(v.lookup(b.fref), Some(&*ids(&[2])));
        assert_eq!(v.register(ids(&[1])), Ok(a));
        let d = v.register(ids(&[4])).unwrap();
        assert_eq!(v.lookup(c.fref), None);
        let again = v.register(ids(&[3])).unwrap();
        assert_ne!(again.fref, c.fref);
        assert_eq!(again.fingerprint, c.fingerprint);
        assert_eq!(v.lookup(b.fref), None);
        assert!(v.lookup(a.fref).is_some());
        assert!(v.lookup(d.fref).is_some());
    }

    #[test]
    fn page_use_refreshes_recency_and_only_the_needed_bytes_are_reclaimed() {
        let mut v = cache(4, 4);
        let a = v.register(ids(&[1])).unwrap();
        let b = v.register(ids(&[2, 3])).unwrap();
        let c = v.register(ids(&[4])).unwrap();
        assert_eq!(v.heads_page(a.fref, 0), Some(Ok(&*ids(&[1]))));
        v.register(ids(&[5])).unwrap();
        assert_eq!(v.lookup(b.fref), None);
        assert_eq!(v.remaining, size_of::<OpId>());
        assert!(v.lookup(c.fref).is_some());
        assert!(v.lookup(a.fref).is_some());
    }

    #[test]
    fn byte_eviction_skips_response_pins_and_failure_is_atomic() {
        let mut v = cache(5, 5);
        let a = v.register(ids(&[1, 2])).unwrap();
        let b = v.register(ids(&[3])).unwrap();
        let c = v.register(ids(&[4])).unwrap();
        let d = v.register(ids(&[5])).unwrap();
        assert_eq!(v.register(ids(&[1, 2, 3, 4, 5, 6])), Err(TooWide));
        assert_eq!(
            v.register_pinned(ids(&[6, 7, 8, 9]), &[a.fref]),
            Err(TooWide)
        );
        assert_eq!(v.remaining, 0);
        assert_eq!(v.entry(v.oldest.unwrap()).held, a);
        for h in [a, b, c, d] {
            assert!(v.find(|e| e.held == h).is_some());
        }
        let e = v.register_pinned(ids(&[6, 7]), &[a.fref, c.fref]).unwrap();
        assert_eq!(v.lookup(b.fref), None);
        assert_eq!(v.lookup(d.fref), None);
        let pins = [a.fref, c.fref, e.fref];
        assert_eq!(v.register_pinned(ids(&[8]), &pins), Err(TooWide));
        assert_eq!(v.register_pinned(ids(&[4]), &pins), Ok(c));
        assert_eq!(v.lookup(a.fref), Some(&*ids(&[1, 2])));
        assert_eq!(v.lookup(e.fref), Some(&*ids(&[6, 7])));
        assert_eq!(v.remaining, 0);
    }

    #[test]
    fn pins_last_only_for_the_supplied_response() {
        let mut v = cache(2, 20);
        let a = v.register(ids(&[1])).unwrap();
        let b = v.register_pinned(ids(&[2]), &[a.fref]).unwrap();
        let pins = [a.fref, b.fref];
        assert_eq!(v.register_pinned(ids(&[]), &pins), Err(TooWide));
        assert_eq!(v.register_pinned(ids(&[1]), &pins), Ok(a));
        v.register(ids(&[3])).unwrap();
        assert!(v.lookup(a.fref).is_some());
        assert_eq!(v.lookup(b.fref), None);
    }

    #[test]
    fn a_digest_hit_needs_identical_ids_and_a_live_name_is_retried() {
        let mut v = cache(2, 2);
        let a = v.register(ids(&[1])).unwrap();
        let i = v.oldest.unwrap();
        v.slots[i].entry.as_mut().unwrap().held.fingerprint = fingerprint(&ids(&[2]));
        let b = v.register(ids(&[2])).unwrap();
        assert_ne!(a.fref, b.fref);
        assert_eq!(v.lookup(a.fref), Some(&*ids(&[1])));
        assert_eq!(v.register(ids(&[2])), Ok(b));
        let fresh = [0, 1, 2]
            .map(|x| [x; 16])
            .into_iter()
            .find(|r| ![a.fref, b.fref].contains(r))
            .unwrap();
        let mut names = [a.fref, b.fref, fresh].into_iter();
        assert_eq!(
            v.fresh_ref(|out| {
                *out = names.next().unwrap();
                Ok(())
            }),
            Ok(fresh)
        );
        assert_eq!(
            v.fresh_ref(|_| Err(VersionError::Random)),
            Err(VersionError::Random)
        );
    }

    #[test]
    fn default_holds_both_widths_and_pages_borrow_the_original_box() {
        let limits = VersionLimits::default();
        let mut v = Versions::new(limits).unwrap();
        assert_eq!(size_of::<OpId>(), 32);
        assert_eq!(v.slots.capacity(), 0);
        let fixed = limits.entries * size_of::<Slot>();
        assert_eq!(limits.bytes - fixed, v.remaining);
        let heads = |n: u32| {
            (0..n)
                .map(|i| OpId::from_u64(i.into()))
                .collect::<Box<[_]>>()
        };
        let a = v.register(heads(524_287)).unwrap();
        let wide = heads(524_288);
        let start = wide.as_ptr();
        let b = v.register_pinned(wide, &[a.fref]).unwrap();
        assert_eq!(v.remaining, 32);
        assert_eq!(v.remaining + fixed + 16_777_184 + 16_777_216, limits.bytes);
        assert_eq!(v.lookup(a.fref).unwrap().len(), 524_287);
        assert_eq!(v.heads_page(a.fref, 511).unwrap().unwrap().len(), 1023);
        let mut expected = (0..524_288).map(OpId::from_u64);
        for page in 0..512 {
            let part = v.heads_page(b.fref, page).unwrap().unwrap();
            assert_eq!(part.len(), 1024);
            assert_eq!(part.as_ptr(), start.wrapping_add(page as usize * 1024));
            assert!(part.iter().copied().eq(expected.by_ref().take(1024)));
        }
        assert_eq!(expected.next(), None);
        for page in [512, u32::MAX] {
            assert_eq!(v.heads_page(b.fref, page), Some(Err(NoSuchPage)));
        }
    }
}
