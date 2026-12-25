//! Compact storage for the applied event graph, and the critical-prefix
//! stack.
//!
//! # Numbering
//!
//! - **Event index** (`u32`): position in application order, a topological
//!   order since delivery is causal.
//! - **Character number** (`u32`): every inserted character gets the next
//!   number when its event is applied, so event `i`'s characters are
//!   `chars_start(i) .. chars_start(i) + len(i)` and the numbers are
//!   ascending in application order. `CharId { op: id(i), offset: n −
//!   chars_start(i) }` is the character's identity; the number is only an
//!   internal name, never compared for document order.
//!
//! Both are `u32` to keep the per-event and per-run records small. A replica
//! therefore holds fewer than `u32::MAX` events, inserted characters and
//! stored parent links, the three bounds of the public contract
//! (`docs/work/1a-semantics.md` §2, `ReplayError::CapacityExceeded`). If an
//! event would reach one, `EgWalkerText::apply` returns `CapacityExceeded`
//! after every validity check and changes nothing. 1a used `usize`. Four
//! billion characters take 16 GB of text alone, twenty times the server's
//! 768 MB, so the bound is not reachable in deployment; it is a replica
//! limit, not a validity rule.
//!
//! The control lists are not a fourth bound (U2 review, finding 1): their
//! total length grows by up to 64 with every `Undo`, so it can pass
//! `u32::MAX` before the events do. Their offsets into `ctl_pool` are
//! `u64`. A single list fits `u32`: a cover lists distinct events, and a
//! `Revert`'s targets are distinct stored events (strictly ascending IDs).
//!
//! # Undo records (Phase 1b, B3)
//!
//! Every event also stores what undo needs, fixed when it is applied:
//!
//! - **Intent chains.** Each insert or delete is linked to the previous
//!   insert or delete of the same intent key (`docs/work/1b-undo.md` §1),
//!   and `newest` names the last one per key, so the ops an `Undo` may
//!   cover are found without a scan of the graph. It also names the last
//!   `Undo` of the key, whose cover the next one can take over.
//! - **Control lists** (`ctl_pool`): an `Undo`'s *cover* (the primary ops
//!   it covers, ascending), or a `Revert`'s targets (control ops, in the
//!   order the event lists them). Both are event indices; what is stored
//!   for control op `c` is `ctl_pool[ctl_ends[k − 1] .. ctl_ends[k]]`,
//!   where `k` is `c`'s ordinal among the control ops. That is the list,
//!   but of a cover of more than 64 ops only the first and the last
//!   (`cover` module docs).
//! - **`low`** ([`Store::low`]): a lower bound on the insert index of every
//!   character whose visibility the event can change once something undoes
//!   or reverts it. An insert's is its own index. A delete's is at most the
//!   index of every insert whose characters it targets. An `Undo`'s is the
//!   minimum over its cover, a `Revert`'s the minimum over its targets. The
//!   rebuild-base check (`egwalker` module docs, "Undo") uses it; a lower
//!   value than the exact one is always safe, only slower.
//!
//! # Memory
//!
//! Per event: the 32-byte `OpId`, a 24-byte `EventRec`, a 4-byte character
//! start, a 4-byte intent link, 4 bytes per parent, and 5–11 bytes of
//! [`IdIndex`] slots (4 bytes each, between 3/8 and 3/4 full). Per inserted
//! character: 4 bytes of text. Authors are interned, so a 32-byte `ActorId`
//! is stored once per author. Per distinct intent key, one `newest`
//! entry (a 20-byte key and an 8-byte value, about 33–66 bytes with the
//! hash table's load factor). Per control op, 4 in `controls`, 8 for its end
//! in `ctl_ends`, and 4 bytes per entry of its control list: at most 256 for
//! an `Undo`, whatever it covers.
//! Every growing array is a [`Chunked`] vector, so its unused capacity is at
//! most one chunk and growing it never copies the elements (a doubling `Vec`
//! holds up to twice its length, and three times during a reallocation). The
//! index is the exception: it rehashes into a table of twice the size, a
//! pause of about 1.4 ms at 100,000 events on the development Mac.

use super::{cover, heap};
use deve_model::{ActorId, IntentId, IntentKey, OpId};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::BuildHasher;
use std::ops::Range;

/// Elements per chunk of a [`Chunked`] vector.
pub(super) const CHUNK: usize = 4096;

/// An append-only vector stored in fixed-size chunks.
///
/// Invariant: every chunk but the last holds exactly `CHUNK` elements; the
/// last holds `1..=CHUNK` (no chunk is empty). The first chunk grows like a
/// `Vec`, so small replicas (the exhaustive tests clone millions) stay small;
/// later chunks are allocated with capacity `CHUNK` once. No chunk's capacity
/// passes `CHUNK`: the last chunk of a clone starts at its length, and would
/// double past it. So a full chunk has exactly that capacity, and
/// [`Chunked::heap`] needs only the last one's.
#[derive(Clone)]
pub(super) struct Chunked<T> {
    chunks: Vec<Vec<T>>,
    len: usize,
}

impl<T> Default for Chunked<T> {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
        }
    }
}

use crate::replay::Step;

impl<T> Chunked<T> {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn push(&mut self, value: T) {
        match self.chunks.last_mut() {
            Some(c) if c.len() < CHUNK => {
                if c.len() == c.capacity() {
                    c.reserve_exact(c.len().max(4).min(CHUNK - c.len()));
                }
                c.push(value);
            }
            full => {
                let mut c = match full {
                    None => Vec::new(),
                    Some(full) => {
                        debug_assert_eq!(full.capacity(), CHUNK);
                        Vec::with_capacity(CHUNK)
                    }
                };
                c.push(value);
                self.chunks.push(c);
            }
        }
        self.len += 1;
    }

    pub(super) fn get(&self, i: usize) -> &T {
        &self.chunks[i / CHUNK][i % CHUNK]
    }

    pub(super) fn try_get(&self, i: usize) -> Option<&T> {
        self.chunks.get(i / CHUNK)?.get(i % CHUNK)
    }

    pub(super) fn try_get_mut(&mut self, i: usize) -> Option<&mut T> {
        self.chunks.get_mut(i / CHUNK)?.get_mut(i % CHUNK)
    }

    /// The number of leading elements that satisfy `pred`. Precondition:
    /// `pred` holds on a prefix and fails on the rest. A binary search over
    /// the chunks' first elements, then inside one chunk.
    pub(super) fn partition_point(&self, pred: impl Fn(&T) -> bool) -> usize {
        let k = self.chunks.partition_point(|c| pred(&c[0]));
        match k {
            0 => 0,
            _ => (k - 1) * CHUNK + self.chunks[k - 1].partition_point(&pred),
        }
    }

    pub(super) fn last(&self) -> Option<&T> {
        self.chunks.last().and_then(|c| c.last())
    }

    /// Drops elements `len..`.
    pub(super) fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        let keep = len.div_ceil(CHUNK);
        self.chunks.truncate(keep);
        if let Some(c) = self.chunks.last_mut() {
            c.truncate(len - (keep - 1) * CHUNK);
        }
        self.len = len;
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &T> + '_ {
        self.chunks.iter().flatten()
    }

    /// Elements `start..end`, as one slice per chunk they touch.
    /// Precondition: `start <= end <= len`.
    pub(super) fn slices(&self, start: usize, end: usize) -> impl Iterator<Item = &[T]> + '_ {
        debug_assert!(start <= end && end <= self.len);
        let (first, last) = (start / CHUNK, end.div_ceil(CHUNK));
        self.chunks[first..last.max(first)]
            .iter()
            .enumerate()
            .map(move |(k, c)| {
                let base = (first + k) * CHUNK;
                let lo = start.saturating_sub(base);
                let hi = (end - base).min(c.len());
                &c[lo..hi]
            })
    }
}

impl<T: Copy> Chunked<T> {
    /// Checks the invariant, chunk by chunk. Test support.
    pub(super) fn check(&self) -> Result<(), String> {
        let Self { chunks, len } = self;
        let full = chunks.len().saturating_sub(1);
        let sound = chunks[..full]
            .iter()
            .all(|c| c.len() == CHUNK && c.capacity() == CHUNK)
            && chunks
                .last()
                .is_none_or(|c| (1..=CHUNK).contains(&c.len()) && c.capacity() <= CHUNK)
            && chunks.iter().map(Vec::len).sum::<usize>() == *len;
        sound
            .then_some(())
            .ok_or_else(|| "a chunk of the wrong size".into())
    }

    /// The bytes of the chunks and of their list, in constant time.
    pub(super) fn heap(&self) -> usize {
        let Self { chunks, len: _ } = self;
        let full = chunks.len().saturating_sub(1);
        chunks.capacity() * size_of::<Vec<T>>()
            + full * CHUNK * size_of::<T>()
            + chunks.last().map_or(0, heap::vec)
    }
}

impl<T: fmt::Debug> fmt::Debug for Chunked<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// What an event does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    /// Insert `len` characters at prepare-visible position `pos`.
    Insert,
    /// Delete `len` characters from prepare-visible position `pos`.
    Delete,
    /// Undo the primary ops of its control list (its cover).
    Undo,
    /// Cancel the control ops of its control list.
    Revert,
}

impl Kind {
    /// Whether this is an `Undo` or a `Revert`.
    pub(super) fn is_control(self) -> bool {
        matches!(self, Kind::Undo | Kind::Revert)
    }
}

/// "No event": the end of an intent chain.
const NONE: u32 = u32::MAX;

/// The fixed-size part of a stored event (24 bytes).
///
/// `pos` and `len` are the op's for inserts and deletes. For control ops,
/// `pos` holds [`Store::low`] and `len` the length of the control list.
/// `extra` holds a delete's `low`, and a control op's ordinal among the
/// control ops (its index into `controls` and `ctl_ends`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct EventRec {
    /// End of this event's parents in the parent pool; they start at the
    /// previous event's end. Ascending, deduplicated event indices.
    parents_end: u32,
    pos: u32,
    len: u32,
    /// Interned author.
    author: u32,
    extra: u32,
    kind: Kind,
}

/// What an event does, as read from the store.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct EventView {
    /// Number of the first inserted character (deletes and control ops:
    /// the count so far).
    pub(super) chars_start: u32,
    pub(super) pos: u32,
    pub(super) len: u32,
    pub(super) kind: Kind,
}

/// An event that passed validation, before it is stored.
#[derive(Clone, Debug)]
pub(super) struct Pending {
    pub(super) id: OpId,
    pub(super) author: ActorId,
    /// The intent; only inserts and deletes are indexed by it.
    pub(super) intent: IntentId,
    /// Ascending, deduplicated event indices.
    pub(super) parents: Vec<u32>,
    pub(super) kind: Kind,
    pub(super) pos: u32,
    pub(super) len: u32,
    /// The inserted text (empty for other kinds).
    pub(super) text: String,
    /// The control list (module docs, "Undo records"); empty for primary
    /// ops.
    pub(super) ctl: Vec<u32>,
    /// The intent an `Undo` names; `None` for every other kind.
    pub(super) target: Option<IntentKey>,
    /// [`Store::low`]: set by validation for control ops and by the effect
    /// of a delete, once its targets are known. Unused for inserts.
    pub(super) low: u32,
}

/// The applied events.
#[derive(Clone, Default)]
pub(super) struct Store {
    ids: Chunked<OpId>,
    recs: Chunked<EventRec>,
    /// `chars_start` of every event, ascending: kept apart from `recs` so
    /// that [`Store::event_of_char`] binary-searches a dense array.
    starts: Chunked<u32>,
    parents: Chunked<u32>,
    /// The value of every inserted character, by character number.
    text: Chunked<char>,
    authors: Vec<ActorId>,
    author_index: BTreeMap<ActorId, u32>,
    index: IdIndex,
    /// Per event, the previous insert or delete of the same intent key, or
    /// [`NONE`] (also for control ops).
    intent_prev: Chunked<u32>,
    /// `(interned author, intent) → its newest events`. Keyed SipHash for
    /// the same reason as [`IdIndex`]: intents are chosen by authors.
    newest: HashMap<(u32, IntentId), Newest>,
    /// Control lists, concatenated (module docs, "Undo records").
    ctl_pool: Chunked<u32>,
    /// Indices of the control ops, ascending.
    controls: Chunked<u32>,
    /// Per control op, by ordinal: the end of its list in `ctl_pool`. `u64`,
    /// so that the pool is not a fourth capacity bound (module docs).
    ctl_ends: Chunked<u64>,
    /// Test-only bound below `u32::MAX`, so that `CapacityExceeded` can be
    /// tested without four billion characters.
    #[cfg(any(test, feature = "testkit"))]
    limit: Option<usize>,
    /// Test-only count of [`Store::event_of_char`] calls, so that tests can
    /// bound the lookups of a code path (B6.7 review, finding 1).
    #[cfg(any(test, feature = "testkit"))]
    lookups: LookupCount,
    /// Test-only count of the parent links that the passes for stored covers
    /// followed ([`Store::covered`]).
    #[cfg(any(test, feature = "testkit"))]
    cover_steps: LookupCount,
}

/// The last events of one intent key, in order of arrival.
#[derive(Clone, Copy, Debug)]
pub(super) struct Newest {
    /// The insert or delete.
    op: u32,
    /// The `Undo` of the key, or [`NONE`].
    undo: u32,
}

/// What `ctl_pool` holds for a control op.
pub(super) enum Stored {
    /// The whole list, there.
    List(Range<usize>),
    /// The oldest and the newest op of a long cover.
    Ends([u32; 2]),
}

/// A counter that clones by value. Atomic only so that `Store` stays
/// `Sync`; nothing reads it concurrently. Test builds only.
#[cfg(any(test, feature = "testkit"))]
#[derive(Default)]
struct LookupCount(std::sync::atomic::AtomicU64);

#[cfg(any(test, feature = "testkit"))]
impl Clone for LookupCount {
    fn clone(&self) -> Self {
        Self(std::sync::atomic::AtomicU64::new(self.get()))
    }
}

#[cfg(any(test, feature = "testkit"))]
impl LookupCount {
    fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn increment(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        self.0.update(Relaxed, Relaxed, |n| n.saturating_add(1));
    }
}

impl Store {
    /// The bytes of its containers (`heap` module docs).
    pub(super) fn heap(&self) -> usize {
        let Self {
            ids,
            recs,
            starts,
            parents,
            text,
            authors,
            author_index,
            index,
            intent_prev,
            newest,
            ctl_pool,
            controls,
            ctl_ends,
            #[cfg(any(test, feature = "testkit"))]
                limit: _,
            #[cfg(any(test, feature = "testkit"))]
                lookups: _,
            #[cfg(any(test, feature = "testkit"))]
                cover_steps: _,
        } = self;
        ids.heap()
            + recs.heap()
            + starts.heap()
            + parents.heap()
            + text.heap()
            + heap::vec(authors)
            + heap::btree_map(author_index)
            + index.heap()
            + intent_prev.heap()
            + heap::hash_map(newest)
            + ctl_pool.heap()
            + controls.heap()
            + ctl_ends.heap()
    }

    /// Number of events.
    pub(super) fn len(&self) -> usize {
        self.recs.len()
    }

    /// Number of inserted characters.
    pub(super) fn chars(&self) -> usize {
        self.text.len()
    }

    pub(super) fn id(&self, i: u32) -> OpId {
        *self.ids.get(i as usize)
    }

    pub(super) fn try_id(&self, i: u32) -> Step<OpId> {
        self.ids
            .try_get(i as usize)
            .copied()
            .ok_or("store event: id index")
    }

    pub(super) fn rec(&self, i: u32) -> EventView {
        self.try_rec(i).expect("event is stored")
    }

    pub(super) fn try_rec(&self, i: u32) -> Step<EventView> {
        let r = self
            .recs
            .try_get(i as usize)
            .ok_or("store record: event index")?;
        Ok(EventView {
            chars_start: *self
                .starts
                .try_get(i as usize)
                .ok_or("store record: character start")?,
            pos: r.pos,
            len: r.len,
            kind: r.kind,
        })
    }

    pub(super) fn author(&self, i: u32) -> ActorId {
        self.authors[self.recs.get(i as usize).author as usize]
    }

    /// The control list of control op `i` (module docs, "Undo records"), as
    /// the graph gives it: for reports, which change nothing by it and are
    /// not counted.
    pub(super) fn ctl(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        self.read_ctl(i, false, || {})
            .expect("event is a stored control")
    }

    /// The control list of control op `i`, for a caller that changes the
    /// state by it: a length other than the stored one is an error.
    pub(super) fn try_ctl(&self, i: u32) -> Step<impl Iterator<Item = u32> + '_> {
        self.read_ctl(i, true, || self.count_cover_step())
    }

    // Replay and the invariant check both require the stored length. Only
    // replay counts the parent links it follows.
    fn read_ctl(
        &self,
        i: u32,
        exact: bool,
        visit: impl FnMut(),
    ) -> Step<impl Iterator<Item = u32> + '_> {
        let (range, found) = match self.stored_ctl(i)? {
            Stored::List(range) => (range, Vec::new()),
            Stored::Ends(ends) => {
                let len = self.recs.get(i as usize).len as usize;
                let found = self.covered(i, ends, len, visit);
                if exact && found.len() != len {
                    return Err("store control: length of a stored cover");
                }
                (0..0, found)
            }
        };
        Ok(self.pool(range).chain(found))
    }

    /// The entries `range` of the pool.
    pub(super) fn pool(&self, range: Range<usize>) -> impl Iterator<Item = u32> + '_ {
        let slices = self.ctl_pool.slices(range.start, range.end);
        slices.flatten().copied()
    }

    /// What the pool holds for control op `i`.
    pub(super) fn stored_ctl(&self, i: u32) -> Step<Stored> {
        let r = self
            .recs
            .try_get(i as usize)
            .ok_or("store control: event index")?;
        if !r.kind.is_control() {
            return Err("store control: primary event");
        }
        let k = r.extra as usize;
        let start = match k {
            0 => 0,
            _ => *self
                .ctl_ends
                .try_get(k - 1)
                .ok_or("store control: list start")?,
        };
        let end = *self.ctl_ends.try_get(k).ok_or("store control: list end")?;
        let stored = end.checked_sub(start);
        if end <= self.ctl_pool.len() as u64 {
            let range = start as usize..end as usize;
            if stored == Some(u64::from(r.len)) {
                return Ok(Stored::List(range));
            }
            if stored == Some(2) && r.kind == Kind::Undo && r.len > 2 {
                let end = |at| *self.ctl_pool.get(at);
                return Ok(Stored::Ends([end(range.start), end(range.start + 1)]));
            }
        }
        Err("store control: list bounds")
    }

    /// The lower bound `low` of event `i` (module docs, "Undo records").
    pub(super) fn low(&self, i: u32) -> u32 {
        let r = self.recs.get(i as usize);
        match r.kind {
            Kind::Insert => i,
            Kind::Delete => r.extra,
            Kind::Undo | Kind::Revert => r.pos,
        }
    }

    /// The newest insert or delete of an intent key, and its newest `Undo`,
    /// in order of arrival.
    pub(super) fn newest(&self, target: &IntentKey) -> Option<(u32, Option<u32>)> {
        let author = *self.author_index.get(&target.author)?;
        let newest = self.newest.get(&(author, target.intent))?;
        Some((newest.op, (newest.undo != NONE).then_some(newest.undo)))
    }

    /// The insert or delete `op` and the earlier ones of its intent, newest
    /// first.
    pub(super) fn chain(&self, op: u32) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(op), |&i| {
            let p = *self.intent_prev.get(i as usize);
            (p != NONE).then_some(p)
        })
    }

    /// Number of control ops.
    pub(super) fn control_count(&self) -> usize {
        self.controls.len()
    }

    /// Index of the `k`-th control op, in ascending order.
    pub(super) fn control_at(&self, k: usize) -> u32 {
        *self.controls.get(k)
    }

    /// The value of character `n`.
    pub(super) fn char_value(&self, n: u32) -> char {
        *self.text.get(n as usize)
    }

    /// The values of characters `start..end`, as one slice per storage chunk.
    pub(super) fn char_slices(&self, start: u32, end: u32) -> impl Iterator<Item = &[char]> + '_ {
        self.text.slices(start as usize, end as usize)
    }

    /// The parents of event `i`.
    pub(super) fn parents(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let start = match i {
            0 => 0,
            _ => self.recs.get(i as usize - 1).parents_end,
        };
        let end = self.recs.get(i as usize).parents_end;
        (start..end).map(|k| *self.parents.get(k as usize))
    }

    /// The parents of event `i`, collected.
    pub(super) fn parents_vec(&self, i: u32) -> Vec<u32> {
        self.parents(i).collect()
    }

    /// The index of the event with ID `id`.
    pub(super) fn find(&self, id: &OpId) -> Option<u32> {
        self.index.find(id, &self.ids)
    }

    /// The insert holding character `n`: the last event whose
    /// `chars_start ≤ n`. That event is an insert: a delete's
    /// `chars_start` equals the next event's, so a delete is never the last
    /// such event unless `n` is past every character.
    pub(super) fn event_of_char(&self, n: u32) -> Step<u32> {
        #[cfg(any(test, feature = "testkit"))]
        self.lookups.increment();
        let first_above = self.starts.partition_point(|&start| start <= n);
        let e = first_above
            .checked_sub(1)
            .and_then(|e| u32::try_from(e).ok())
            .ok_or("store character: insert index")?;
        let r = self.try_rec(e)?;
        if r.kind != Kind::Insert || n - r.chars_start >= r.len {
            return Err("store character: insert coverage");
        }
        Ok(e)
    }

    /// How many times [`Store::event_of_char`] ran. Test support.
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn lookups(&self) -> u64 {
        self.lookups.get()
    }

    /// Counts one parent link that a pass for a stored cover followed.
    fn count_cover_step(&self) {
        #[cfg(any(test, feature = "testkit"))]
        self.cover_steps.increment();
    }

    /// How many parent links the passes for stored covers followed. Test
    /// support.
    #[cfg(feature = "testkit")]
    pub(super) fn cover_steps(&self) -> u64 {
        self.cover_steps.get()
    }

    /// Whether one more event with `inserted` characters and `parents`
    /// parents fits the `u32` numbering (module docs). Control lists are
    /// not bounded here.
    pub(super) fn has_room(&self, inserted: usize, parents: usize) -> bool {
        #[cfg(any(test, feature = "testkit"))]
        let max = self.limit.unwrap_or(u32::MAX as usize);
        #[cfg(not(any(test, feature = "testkit")))]
        let max = u32::MAX as usize;
        let below = |n: Option<usize>| n.is_some_and(|n| n < max);
        below(self.len().checked_add(1))
            && below(self.chars().checked_add(inserted))
            && below(self.parents.len().checked_add(parents))
    }

    /// Moves the two maps out: std does not tell their bytes, so `heap`'s
    /// tests drop them apart.
    #[cfg(test)]
    pub(super) fn take_maps(
        &mut self,
    ) -> (BTreeMap<ActorId, u32>, HashMap<(u32, IntentId), Newest>) {
        (
            std::mem::take(&mut self.author_index),
            std::mem::take(&mut self.newest),
        )
    }

    /// Total entries of the control lists. Test support.
    #[cfg(test)]
    pub(super) fn ctl_pool_len(&self) -> usize {
        self.ctl_pool.len()
    }

    /// Sets the test-only capacity bound.
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn set_limit(&mut self, n: usize) {
        self.limit = Some(n);
    }

    /// Appends a validated event. Precondition: [`Store::has_room`].
    pub(super) fn push(&mut self, e: &Pending) -> Step<()> {
        let idx = u32::try_from(self.len()).expect("checked by has_room");
        self.index.insert(&e.id, idx, &self.ids)?;
        let next_author = u32::try_from(self.authors.len()).expect("authors ≤ events");
        let author = *self.author_index.entry(e.author).or_insert(next_author);
        if author == next_author {
            self.authors.push(e.author);
        }
        for &p in &e.parents {
            self.parents.push(p);
        }
        let chars_start = u32::try_from(self.chars()).expect("checked by has_room");
        if e.kind == Kind::Insert {
            for c in e.text.chars() {
                self.text.push(c);
            }
        }
        let (pos, len, extra, prev) = match e.kind {
            Kind::Insert | Kind::Delete => {
                let newest = self.newest.entry((author, e.intent)).or_insert(Newest {
                    op: NONE,
                    undo: NONE,
                });
                let prev = std::mem::replace(&mut newest.op, idx);
                let extra = if e.kind == Kind::Delete { e.low } else { 0 };
                (e.pos, e.len, extra, prev)
            }
            Kind::Undo | Kind::Revert => {
                let ends = match &e.target {
                    Some(target) => {
                        let author = self.author_index.get(&target.author);
                        let newest = author.and_then(|&a| self.newest.get_mut(&(a, target.intent)));
                        newest.ok_or("store register: undone intent")?.undo = idx;
                        cover::ends(&e.ctl)
                    }
                    None => None,
                };
                for &t in ends.as_ref().map_or(&e.ctl[..], |ends| ends) {
                    self.ctl_pool.push(t);
                }
                let ordinal =
                    u32::try_from(self.controls.len()).expect("control ops ≤ events < u32::MAX");
                self.controls.push(idx);
                // Each list names distinct older events, so the sum of all
                // list lengths is bounded by the square of a u32.
                self.ctl_ends.push(self.ctl_pool.len() as u64);
                // Distinct events (module docs), so fewer than `u32::MAX`.
                let count = u32::try_from(e.ctl.len()).expect("a list names distinct events");
                (e.low, count, ordinal, NONE)
            }
        };
        self.intent_prev.push(prev);
        self.starts.push(chars_start);
        self.recs.push(EventRec {
            parents_end: u32::try_from(self.parents.len()).expect("checked by has_room"),
            pos,
            len,
            author,
            extra,
            kind: e.kind,
        });
        self.ids.push(e.id);
        Ok(())
    }

    /// Checks the arrays' chunks, the index, the intent chains and the
    /// control lists. Test support.
    pub(super) fn check(&self) -> Result<(), String> {
        self.ids.check()?;
        self.recs.check()?;
        self.starts.check()?;
        self.parents.check()?;
        self.text.check()?;
        self.intent_prev.check()?;
        self.ctl_pool.check()?;
        self.controls.check()?;
        self.ctl_ends.check()?;
        for i in 0..self.len() {
            let i = u32::try_from(i).expect("event indices fit in u32");
            if self.find(&self.id(i)) != Some(i) {
                return Err(format!("index misses event {i}"));
            }
        }
        if self.index.len != self.len() {
            return Err("index size differs from the event count".into());
        }
        // Intent chains: every insert and delete is on exactly one chain,
        // which descends; control ops are on none.
        let mut on_chain = vec![false; self.len()];
        for newest in self.newest.values() {
            let mut i = newest.op;
            loop {
                let k = self.recs.get(i as usize).kind;
                if k.is_control() || std::mem::replace(&mut on_chain[i as usize], true) {
                    return Err(format!(
                        "event {i} is on an intent chain twice or is control"
                    ));
                }
                let p = *self.intent_prev.get(i as usize);
                if p == NONE {
                    break;
                }
                if p >= i {
                    return Err(format!("intent chain does not descend at {i}"));
                }
                i = p;
            }
        }
        for (i, (on, r)) in on_chain.iter().zip(self.recs.iter()).enumerate() {
            if *on == r.kind.is_control() {
                return Err(format!("event {i}: intent chain membership"));
            }
        }
        let controls: Vec<u32> = self.controls.iter().copied().collect();
        let expected: Vec<u32> = (0..self.len() as u32)
            .filter(|&i| self.recs.get(i as usize).kind.is_control())
            .collect();
        if controls != expected {
            return Err("control index differs from the control events".into());
        }
        let pool_end = self.ctl_ends.last().copied().unwrap_or(0);
        if self.ctl_ends.len() != self.controls.len()
            || usize::try_from(pool_end) != Ok(self.ctl_pool.len())
        {
            return Err("control list ends differ from the pool".into());
        }
        for &c in self.controls.iter() {
            if let Err(e) = self.read_ctl(c, true, || {}) {
                return Err(format!("event {c}: {e}"));
            }
        }
        Ok(())
    }
}

/// Renders the events, not the storage layout or the index.
impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut list = f.debug_list();
        for i in 0..self.len() {
            let i = u32::try_from(i).expect("event indices fit in u32");
            let r = self.rec(i);
            let text: String = (r.chars_start..r.chars_start + self.inserted(i))
                .map(|n| self.char_value(n))
                .collect();
            let ctl: Vec<u32> = if r.kind.is_control() {
                self.ctl(i).collect()
            } else {
                Vec::new()
            };
            list.entry(&(
                self.id(i),
                self.author(i),
                self.parents_vec(i),
                r.kind,
                r.pos,
                r.len,
                text,
                self.low(i),
                ctl,
            ));
        }
        list.finish()
    }
}

impl Store {
    /// Characters event `i` inserted.
    pub(super) fn inserted(&self, i: u32) -> u32 {
        let r = self.rec(i);
        if r.kind == Kind::Insert { r.len } else { 0 }
    }
}

/// `OpId → event index`: open addressing with linear probing over `u32`
/// slots (0 = empty, else index + 1); the IDs themselves stay in the event
/// store. 4 bytes per slot, at most 3/4 full, instead of the 36-byte entries
/// plus node overhead of a `BTreeMap<OpId, usize>`.
///
/// The hash is std's keyed SipHash ([`RandomState`]): OpIds are content
/// hashes an author can grind, so an unkeyed hash could be driven into long
/// probe sequences. Iteration order is never observed, so the random key
/// cannot change results.
#[derive(Clone, Default)]
struct IdIndex {
    slots: Vec<u32>,
    len: usize,
    hasher: RandomState,
}

impl IdIndex {
    /// The bytes of the slots.
    fn heap(&self) -> usize {
        let Self {
            slots,
            len: _,
            hasher: _,
        } = self;
        heap::vec(slots)
    }

    fn slot_of(&self, id: &OpId) -> usize {
        // Truncation is the point: the low bits pick the slot.
        (self.hasher.hash_one(id) as usize) & (self.slots.len() - 1)
    }

    fn find(&self, id: &OpId, ids: &Chunked<OpId>) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut s = self.slot_of(id);
        loop {
            match self.slots[s] {
                0 => return None,
                v if ids.get(v as usize - 1) == id => return Some(v - 1),
                _ => s = (s + 1) & mask,
            }
        }
    }

    /// Registers the ID at the end of the store, rejecting an occupied slot
    /// with the same ID during the placement probe.
    fn insert(&mut self, id: &OpId, idx: u32, ids: &Chunked<OpId>) -> Step<()> {
        let capacity = self.slots.len();
        if self.len >= capacity - capacity / 4 {
            let cap = capacity
                .checked_mul(2)
                .ok_or("store register: index capacity")?
                .max(16);
            let old = std::mem::replace(&mut self.slots, vec![0; cap]);
            for v in old.into_iter().filter(|&v| v != 0) {
                self.place(ids.get(v as usize - 1), v);
            }
        }
        let mask = self.slots.len() - 1;
        let mut s = self.slot_of(id);
        loop {
            let v = self.slots[s];
            if v == 0 {
                self.slots[s] = idx + 1;
                self.len += 1;
                return Ok(());
            }
            if ids.get(v as usize - 1) == id {
                return Err("store register: duplicate event");
            }
            s = (s + 1) & mask;
        }
    }

    fn place(&mut self, id: &OpId, v: u32) {
        let mask = self.slots.len() - 1;
        let mut s = self.slot_of(id);
        while self.slots[s] != 0 {
            s = (s + 1) & mask;
        }
        self.slots[s] = v;
    }
}

/// One critical prefix: events `0..len`, with `doc_len` visible
/// characters; its frontier is `pool[previous frontier_end .. frontier_end]`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct CritEntry {
    len: u32,
    doc_len: u32,
    frontier_end: u32,
}

/// The critical prefixes of the application order, ascending (module docs
/// of `egwalker`). A stack: popping an entry pops its frontier from the
/// shared pool, so a prefix costs 12 bytes plus 4 per frontier element
/// instead of a heap-allocated `Vec` each.
#[derive(Clone, Default)]
pub(super) struct Critical {
    stack: Chunked<CritEntry>,
    pool: Chunked<u32>,
}

impl Critical {
    /// Checks the chunks of both arrays. Test support.
    pub(super) fn check(&self) -> Result<(), String> {
        self.stack.check()?;
        self.pool.check()
    }

    /// The bytes of the stack and of the frontier pool.
    pub(super) fn heap(&self) -> usize {
        let Self { stack, pool } = self;
        stack.heap() + pool.heap()
    }

    /// The stack holding only the empty prefix.
    pub(super) fn new() -> Self {
        let mut c = Self::default();
        c.push(0, &[], 0);
        c
    }

    pub(super) fn len(&self) -> usize {
        self.stack.len()
    }

    /// Prefix length of entry `k`.
    pub(super) fn prefix_len(&self, k: usize) -> u32 {
        self.stack.get(k).len
    }

    /// Visible characters of entry `k`'s version.
    pub(super) fn doc_len(&self, k: usize) -> u32 {
        self.stack.get(k).doc_len
    }

    /// Overwrites entry `k`'s visible length: a corrupt checkpoint, for
    /// the `replaying …` point-of-use tests (`docs/work/2-p2d.md`, I2).
    #[cfg(test)]
    pub(super) fn set_doc_len(&mut self, k: usize, doc_len: u32) {
        if let Some(e) = self.stack.try_get_mut(k) {
            e.doc_len = doc_len;
        }
    }

    /// Frontier of entry `k`, ascending.
    pub(super) fn frontier(&self, k: usize) -> impl Iterator<Item = u32> + '_ {
        let start = match k {
            0 => 0,
            _ => self.stack.get(k - 1).frontier_end,
        };
        let end = self.stack.get(k).frontier_end;
        (start..end).map(|i| *self.pool.get(i as usize))
    }

    /// Keeps entries `0..=k`.
    pub(super) fn truncate_after(&mut self, k: usize) {
        self.stack.truncate(k + 1);
        let end = self.stack.last().map_or(0, |e| e.frontier_end);
        self.pool.truncate(end as usize);
    }

    pub(super) fn push(&mut self, len: u32, frontier: &[u32], doc_len: u32) {
        for &f in frontier {
            self.pool.push(f);
        }
        self.stack.push(CritEntry {
            len,
            doc_len,
            frontier_end: u32::try_from(self.pool.len()).expect("frontier pool fits in u32"),
        });
    }
}

impl fmt::Debug for Critical {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut list = f.debug_list();
        for k in 0..self.len() {
            let fr: Vec<u32> = self.frontier(k).collect();
            list.entry(&(self.prefix_len(k), fr, self.doc_len(k)));
        }
        list.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_counters_saturate() {
        let mut store = Store::default();
        *store.lookups.0.get_mut() = u64::MAX - 1;
        *store.cover_steps.0.get_mut() = u64::MAX - 1;
        let original = store.clone();
        for _ in 0..3 {
            assert!(store.event_of_char(0).is_err());
            store.count_cover_step();
            assert_eq!((store.lookups(), store.cover_steps()), (u64::MAX, u64::MAX));
        }
        assert_eq!(original.lookups(), u64::MAX - 1);
        assert_eq!(original.cover_steps(), u64::MAX - 1);
    }

    /// The sizes the module docs state.
    #[test]
    fn record_sizes() {
        assert_eq!(std::mem::size_of::<EventRec>(), 24);
        assert_eq!(std::mem::size_of::<CritEntry>(), 12);
        assert_eq!(std::mem::size_of::<super::super::doc::Span>(), 8);
    }

    #[test]
    fn chunked_push_get_truncate() {
        let mut c = Chunked::default();
        for i in 0..(3 * CHUNK + 5) {
            c.push(i);
        }
        assert_eq!(c.len(), 3 * CHUNK + 5);
        assert!((0..c.len()).all(|i| *c.get(i) == i));
        for len in [3 * CHUNK + 1, 3 * CHUNK, 2 * CHUNK + 7, CHUNK, 1, 0] {
            c.truncate(len);
            assert_eq!(c.len(), len);
            assert_eq!(c.iter().count(), len);
            assert!(c.chunks.iter().all(|ch| !ch.is_empty()));
            assert_eq!(c.last().copied(), len.checked_sub(1));
        }
        c.push(9);
        assert_eq!(*c.get(0), 9);
        let mut evens = Chunked::default();
        for i in 0..(2 * CHUNK + 3) {
            evens.push(2 * i);
        }
        for x in [
            0,
            1,
            2,
            2 * CHUNK - 1,
            2 * CHUNK,
            4 * CHUNK + 4,
            4 * CHUNK + 5,
            9 * CHUNK,
        ] {
            let want = (0..evens.len()).filter(|&i| *evens.get(i) <= x).count();
            assert_eq!(evens.partition_point(|&v| v <= x), want, "{x}");
        }
        let mut c = Chunked::default();
        for i in 0..(2 * CHUNK + 3) {
            c.push(i);
        }
        for (a, b) in [
            (0, 0),
            (0, 5),
            (CHUNK - 2, CHUNK + 2),
            (CHUNK, 2 * CHUNK),
            (3, 2 * CHUNK + 3),
            (2 * CHUNK + 3, 2 * CHUNK + 3),
        ] {
            let got: Vec<usize> = c.slices(a, b).flatten().copied().collect();
            assert_eq!(got, (a..b).collect::<Vec<_>>(), "{a}..{b}");
        }
    }

    #[test]
    fn index_finds_every_id_across_growth() {
        let mut ids = Chunked::default();
        let mut index = IdIndex::default();
        for i in 0..5_000u32 {
            let id = OpId::from_u64(u64::from(i) * 7919);
            ids.push(id);
            index.insert(&id, i, &ids).unwrap();
        }
        for i in 0..5_000u32 {
            assert_eq!(
                index.find(&OpId::from_u64(u64::from(i) * 7919), &ids),
                Some(i)
            );
        }
        assert_eq!(index.find(&OpId::from_u64(1), &ids), None);
        assert!(index.len * 4 <= index.slots.len() * 3);
    }

    #[test]
    fn critical_stack_pops_frontiers() {
        let mut c = Critical::new();
        c.push(1, &[0], 3);
        c.push(3, &[1, 2], 5);
        c.push(4, &[3], 6);
        assert_eq!(c.frontier(2).collect::<Vec<_>>(), vec![1, 2]);
        c.truncate_after(1);
        assert_eq!(c.len(), 2);
        c.push(5, &[4, 0], 1);
        assert_eq!(c.frontier(1).collect::<Vec<_>>(), vec![0]);
        assert_eq!(c.frontier(2).collect::<Vec<_>>(), vec![4, 0]);
        assert_eq!(c.frontier(0).count(), 0);
        assert_eq!((c.prefix_len(2), c.doc_len(2)), (5, 1));
    }

    // Defensive points of the trusted replay entry (`docs/work/2-p2c.md`):
    // `Store::rec` and `ctl` indexes, and the character lookup.
    #[test]
    fn trusted_defensive_store_indexes() {
        crate::within(20, || {
            use crate::text::egwalker::store::Pending;
            use deve_model::{ActorId, IntentId};
            let mut store = Store::default();
            assert_eq!(store.try_rec(0).err(), Some("store record: event index"));
            assert_eq!(store.try_ctl(0).err(), Some("store control: event index"));
            assert_eq!(
                store.event_of_char(0).err(),
                Some("store character: insert index")
            );
            store
                .push(&Pending {
                    id: OpId::from_u64(1),
                    author: ActorId::from_u64(1),
                    intent: IntentId::from_u64(1),
                    parents: Vec::new(),
                    kind: Kind::Insert,
                    pos: 0,
                    len: 2,
                    text: "ab".into(),
                    ctl: Vec::new(),
                    target: None,
                    low: 0,
                })
                .unwrap();
            assert_eq!(store.try_ctl(0).err(), Some("store control: primary event"));
            assert!(store.event_of_char(1).is_ok());
            assert_eq!(
                store.event_of_char(2).err(),
                Some("store character: insert coverage")
            );
        });
    }

    #[test]
    fn a_short_chunk_before_the_last_is_refused() {
        let chunks = vec![vec![0u32; CHUNK - 1], vec![0]];
        let list = Chunked { chunks, len: CHUNK };
        assert!(list.check().is_err());
    }
}
