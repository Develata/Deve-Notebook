//! The Eg-walker internal state ([E] §3.3–3.6): a linear sequence of records
//! that captures the document at two versions at once, the *prepare*
//! version (where the next event is interpreted) and the *effect* version
//! (everything replayed so far).
//!
//! # Records
//!
//! A record ([`Rec`]) is a run of characters with consecutive identities
//! and identical states. Its characters are either characters
//! `start..start+len` (store module docs, "Numbering") of one insert op, or
//! the positions `start..start+len` of the *base document*: the visible text
//! at the critical version the state was started from ([E] §3.6
//! placeholders). A record never spans two ops, even when their character
//! numbers are consecutive.
//!
//! Per character, the state machine is ([E] §3.3, Fig. 5):
//!
//! ```text
//!   s_p:  NotInsertedYet --advance(ins)--> Ins --advance(del)--> Del 1 --> Del 2 --> ...
//!                        <--retreat(ins)--     <--retreat(del)--       <--
//!   s_e:  Ins --apply(del)--> Del            (never moves back)
//! ```
//!
//! Invariants, for every character `x` of the sequence (`P` is the prepare
//! version, `E` the effect version, `P ⊆ E`):
//!
//! - **(I1) order:** the sequence is the in-order traversal of the FugueMax
//!   tree of all characters in `E`, tombstones included, except that
//!   characters deleted before the base version are absent and the base
//!   characters stand in for the base tree (see "Base characters" below);
//! - **(I2) prepare state:** `s_p(x) = NotInsertedYet` iff `x`'s insert is
//!   not in `P`; otherwise `s_p(x) = Del n` where `n ≥ 1` is the number of
//!   delete events in `P` that target `x`, or `Ins` if there are none;
//! - **(I3) effect state:** `s_e(x) = Del` iff some delete in `E` targets `x`;
//! - **(I4) prepare/effect relationship:** since `P ⊆ E`, `s_p = Del n`
//!   implies `s_e = Del`. Nothing else is implied: a character whose delete
//!   is concurrent with `P` has `s_p = Ins, s_e = Del`, and a character
//!   whose insert is not in `P` has `s_p = NotInsertedYet` and either `s_e`;
//! - **(I5) materialized document:** the characters with `s_e = Ins`, in
//!   sequence order, are the visible document of `E` (only asserted once
//!   the effect version equals the replica's whole version).
//!
//! The tree structure is stored per record: the first character's parent
//! (the root, a character, or [`Parent::Opaque`] for base characters), its
//! side, and the right origin of the insert. Character `k ≥ 1` of a record
//! is implicitly the right child of character `k − 1` with the same right
//! origin, which is exactly the shape a multi-character insert has
//! (`docs/work/1a-semantics.md` §2). Splitting and merging records keeps
//! that shape, so they never change what the sequence means.
//!
//! # Base characters (why clearing at a critical version is safe)
//!
//! Let `C` be a critical version and `a_1 … a_m` its visible characters in
//! list order, `a_0` the root, and `s_q` the node that follows `a_q` in the
//! traversal of `tree(C)` including tombstones (or `end`). Every event not
//! in `C` has all of `C` in its past, so for each later insert the prepare
//! version contains `C`. Then:
//!
//! 1. **Gaps.** Every later character lies strictly between some `a_q` and
//!    `s_q` in list order. By induction over inserts: the left origin `L`
//!    is visible, so it is `a_q` or a later character inside gap `q`; the
//!    right origin is the next node after `L` in a tree that contains `s_q`,
//!    so it is a gap-`q` character or `s_q`; and Fugue places the new
//!    character between its origins ([F] proof of Theorem 1). Tombstones of
//!    `C` are deleted forever (no undo in 1a), so they never become left
//!    origins and they all sit outside the gaps.
//! 2. **Shape inside a gap.** The parent of a later character is a gap-`q`
//!    character, `a_q` (as a right child) or `s_q` (as a left child), and its
//!    right origin is a gap-`q` character or `s_q`. All children of `a_q`
//!    or `s_q` that come from later events are ordered by ascending
//!    `CharId`: as right children of `a_q` (when `a_q` has no right child in
//!    `tree(C)`) they all share the right origin `s_q`; as left children of
//!    `s_q` they are ordered by `CharId` by definition.
//! 3. **Emulation.** The base run treats `a_q` as a node with no right
//!    children of its own and uses the next base character `a_{q+1}` (or
//!    the end) as the gap's closing node. Inserts then become right
//!    children of `a_q` with right origin `a_{q+1}`, again ordered by
//!    ascending `CharId`, and every other decision (left origin, whether a
//!    later character has a right child, the next node after it, the list
//!    order of right origins) is the same as in the true tree, because it
//!    only involves gap-`q` characters, whose order agrees by induction,
//!    and the closing node, which follows every gap-`q` character in both.
//!
//! So the visible characters, and their order, are the same as with the
//! full state. This is the FugueMax counterpart of [E] §3.5's observation
//! that events up to a critical version do not affect how later events are
//! transformed.
//!
//! # Structures (Phase 1b, B2)
//!
//! - **`seq`**: the records in an order-statistic B-tree ([`Seq`]) whose
//!   summary is `(prepare-visible, effect-visible)` characters, so "the
//!   `v`-th prepare-visible character" and "the effect index of a record"
//!   are `O(log R)` ([E] §3.4).
//! - **`keymap`**: `head key → leaf`, for every record. A key names one
//!   character (`Key::Base(position)` or `Key::Char(number)`); the record
//!   holding key `k` is the one whose head is the greatest key `≤ k`, found
//!   with one ordered-map lookup and a scan of one leaf. Retreat and advance
//!   locate their records this way ([E] §3.4's second B-tree).
//! - **`prepare`**: the prepare version as a frontier (any set of events
//!   whose downward closure, together with `prefix(base)`, is `P`). Moving
//!   it walks only the events that differ ([`diff`]).
//! - **`targets`/`pool`**: the exact character ranges each applied delete
//!   targeted, in application order, so a delete's ranges are found by
//!   binary search and iterated without copying.
//!
//! Invariants on top of (I1)–(I5), checked by [`Walker::check`]:
//!
//! - **(W1) tree:** the B-tree invariants of `seq` (`seq` module docs) with
//!   the summary above.
//! - **(W2) keymap:** `keymap` has exactly one entry per record, from its
//!   head key to the leaf that holds it.
//! - **(W3) maximal records:** no record is empty and no two adjacent
//!   records are [`mergeable`]. Mergeability of two adjacent records is a
//!   property of their boundary characters alone (consecutive identities in
//!   one family, equal states, and for ops the implicit-child shape), so the
//!   maximal decomposition of a character sequence is unique. Every
//!   operation re-merges the records it touched with their neighbours,
//!   which keeps (W3); 1a merged globally after every step and so had the
//!   same records.
//! - **(W4) targets:** `targets` is ascending by event; entry `j` owns
//!   `pool[targets[j−1].1 .. targets[j].1]`.
//!
//! Because the records are a function of the character-level state (W3),
//! and that state is a function of `P` and the applied events (I2, I3),
//! moving the prepare version away and back restores exactly the same
//! records. `EgWalkerText::apply` relies on this to leave the replica
//! unchanged when an event fails validation, instead of cloning the state.
//!
//! **Room for undo (Phase 1b, B3, not implemented).** The per-character
//! state lives in [`Rec`]'s `prep` and `eff` fields, which can become
//! structs carrying more per-version flags (insert undone, count of active
//! deletes) without changing the tree: the summary only needs the two
//! visible counts. Delete targets are already exact character ranges, and a
//! record can be split at any character boundary, so undoing part of a run
//! needs no other representation. The clearing argument above does not
//! carry over unchanged: it uses that tombstones of a critical version stay
//! deleted forever, so they are dropped from the base run. An undo after
//! that version can revive them, so B3 must restate which versions are safe
//! to clear at (or keep tombstones in the base run).
//!
//! # Complexity
//!
//! `R` records, `K` records strictly between an insert's origins (concurrent
//! inserts at that place), `h` the length of a chain of left-child edges
//! above the right origin, `B` the node capacity (each step below scans at
//! most `B` entries per level).
//!
//! - locate, split, merge, effect index: `O(B · (H_w + 1))`, where `H_w`
//!   is the record tree's actual height (S2 bounds no logarithm of `R`);
//! - retreat or advance of an insert or one delete-target range: one
//!   keymap lookup plus a split, an update and a merge per record it
//!   covers;
//! - moving the prepare version: [`diff`] in `O(1 + M log(1 + M))` time and
//!   `O(1 + M)` extra space, where `M = |from| + |to| +` the parent edges
//!   scanned. Shared events can be popped and expanded too, and the heap
//!   holds one entry per push until duplicates are popped, so a wide DAG can
//!   make `M` quadratic in the events visited (B2 review). Then one shift
//!   per differing event;
//! - integrate: `O(K log K)` for the region, `O(h · B log R)` for the right
//!   child test.

use super::doc::Doc;
use super::seq::{Cursor, Item, Seq, Summary};
use super::store::{Kind, Store};
use deve_model::{CharId, OpId};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;

/// Prepare state `s_p` of a character ([E] §3.3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Prep {
    /// The insert is not in the prepare version.
    NotInsertedYet,
    /// Inserted and not deleted in the prepare version.
    Ins,
    /// Deleted by `n ≥ 1` delete events of the prepare version.
    ///
    /// `usize`, not a narrower type: `n` counts distinct stored delete
    /// events, so `n ≤ events.len() < usize::MAX` and neither `n + 1` on
    /// advance nor `n − 1` on retreat (only from `n ≥ 2`) can overflow.
    Del(usize),
}

/// Effect state `s_e` of a character ([E] §3.3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Eff {
    /// Visible in the effect version.
    Ins,
    /// Deleted in the effect version.
    Del,
}

/// Identity of one character of the internal state. Ordered by family,
/// then position, so the keys of one record are a contiguous range.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Key {
    /// The character at this position of the base document.
    Base(u32),
    /// The inserted character with this number.
    Char(u32),
}

impl Key {
    /// The key `n` places later in the same family.
    fn plus(self, n: u32) -> Key {
        match self {
            Key::Base(p) => Key::Base(p + n),
            Key::Char(c) => Key::Char(c + n),
        }
    }

    /// `self − from` within one family. Precondition: same family,
    /// `from ≤ self`.
    fn minus(self, from: Key) -> u32 {
        match (self, from) {
            (Key::Base(a), Key::Base(b)) | (Key::Char(a), Key::Char(b)) => a - b,
            _ => unreachable!("keys of different families"),
        }
    }

    /// Whether `k` is one of the `len` keys from `self`.
    fn covers(self, len: u32, k: Key) -> bool {
        match (self, k) {
            (Key::Base(a), Key::Base(b)) | (Key::Char(a), Key::Char(b)) => a <= b && b - a < len,
            _ => false,
        }
    }
}

/// A tree node that can be a parent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Parent {
    /// The virtual root ([F] Alg. 1).
    Root,
    /// A character.
    Of(Key),
    /// Base characters: their place in the tree is not known, and by the
    /// module-level argument it is not needed.
    Opaque,
}

/// Which side of its parent a node hangs on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Side {
    /// Left child: before the parent in the traversal.
    Left,
    /// Right child: after the parent in the traversal.
    Right,
}

/// The `op` of a base record.
const BASE: u32 = u32::MAX;

/// A record: a run of characters with consecutive identities and equal
/// states. Character `k ≥ 1` is the right child of character `k − 1`, with
/// right origin `right_origin` (module docs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Rec {
    /// The first character.
    key: Key,
    len: u32,
    /// The insert event holding the characters, or [`BASE`].
    op: u32,
    prep: Prep,
    eff: Eff,
    /// Parent of the first character.
    parent: Parent,
    /// Side of the first character.
    side: Side,
    /// Right origin of the insert (`None` is `end`). Unused for base runs.
    right_origin: Option<Key>,
}

/// Prepare- and effect-visible characters.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Counts {
    prep: usize,
    eff: usize,
}

impl Summary for Counts {
    fn add(&mut self, o: &Self) {
        self.prep += o.prep;
        self.eff += o.eff;
    }
    fn sub(&mut self, o: &Self) {
        self.prep -= o.prep;
        self.eff -= o.eff;
    }
}

impl Item for Rec {
    type Sum = Counts;
    fn summary(&self) -> Counts {
        let n = self.len as usize;
        Counts {
            prep: if self.prep == Prep::Ins { n } else { 0 },
            eff: if self.eff == Eff::Ins { n } else { 0 },
        }
    }
}

fn prep_metric(c: &Counts) -> usize {
    c.prep
}

fn eff_metric(c: &Counts) -> usize {
    c.eff
}

/// Whether `b`, directly after `a` in the sequence, continues `a` (module
/// docs, (W3)).
fn mergeable(a: &Rec, b: &Rec) -> bool {
    a.op == b.op
        && a.key.plus(a.len) == b.key
        && a.prep == b.prep
        && a.eff == b.eff
        && (a.op == BASE
            || (b.parent == Parent::Of(a.key.plus(a.len - 1))
                && b.side == Side::Right
                && b.right_origin == a.right_origin))
}

/// A range of character identities of one family; the target of a delete.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct KeyRange {
    start: Key,
    len: u32,
}

/// An operation to apply, from the store or from an event being applied.
#[derive(Clone, Copy, Debug)]
pub(super) struct Op {
    pub(super) id: OpId,
    pub(super) kind: Kind,
    pub(super) pos: u32,
    pub(super) len: u32,
    /// Number of the first inserted character.
    pub(super) chars_start: u32,
}

impl Op {
    /// Stored event `i`.
    pub(super) fn stored(store: &Store, i: u32) -> Self {
        let r = store.rec(i);
        Self {
            id: store.id(i),
            kind: r.kind,
            pos: r.pos,
            len: r.len,
            chars_start: r.chars_start,
        }
    }
}

/// The internal state of one replay, started at a critical version.
///
/// Ownership: the event store belongs to `EgWalkerText` and outlives every
/// replay, so methods borrow it as `&Store` per call instead of the walker
/// holding a reference. That keeps `Walker` free of a lifetime parameter, so
/// the replica can store it next to the store without a self-referential
/// struct.
#[derive(Clone)]
pub(super) struct Walker {
    /// Events `0..base` form the critical version the replay started from.
    base: u32,
    /// The record sequence.
    seq: Seq<Rec>,
    /// Head key of every record → its leaf (W2).
    keymap: BTreeMap<Key, u32>,
    /// The prepare version is `prefix(base) ∪ Events(prepare)`.
    prepare: Vec<u32>,
    /// `(delete event, end of its ranges in pool)`, ascending (W4).
    targets: Vec<(u32, usize)>,
    pool: Vec<KeyRange>,
}

impl Walker {
    /// A state at the critical version `prefix(base)`, whose visible text
    /// has `base_len` characters, represented as one base run. Tree nodes
    /// hold at most `cap` entries.
    pub(super) fn new(base: u32, base_len: u32, cap: usize) -> Self {
        let mut w = Self {
            base,
            seq: Seq::new(cap),
            keymap: BTreeMap::new(),
            prepare: Vec::new(),
            targets: Vec::new(),
            pool: Vec::new(),
        };
        if base_len > 0 {
            w.insert_rec(
                w.seq.end(),
                Rec {
                    key: Key::Base(0),
                    len: base_len,
                    op: BASE,
                    prep: Prep::Ins,
                    eff: Eff::Ins,
                    parent: Parent::Opaque,
                    side: Side::Right,
                    right_origin: None,
                },
            );
        }
        w
    }

    /// The first event index not in the base version.
    pub(super) fn base(&self) -> u32 {
        self.base
    }

    /// Number of records.
    pub(super) fn record_count(&self) -> usize {
        self.seq.len()
    }

    /// Number of visible characters in the prepare version.
    pub(super) fn prepare_len(&self) -> usize {
        self.seq.total().prep
    }

    /// The prepare frontier as last set.
    pub(super) fn prepare(&self) -> &[u32] {
        &self.prepare
    }

    // -- Record access, keeping (W2) and (W3) ------------------------------

    /// Inserts `rec` at position `c` and records it in the keymap.
    fn insert_rec(&mut self, c: Cursor, rec: Rec) -> Cursor {
        let (at, split) = self.seq.insert(c, rec);
        self.keymap.insert(rec.key, at.leaf);
        if let Some(leaf) = split {
            // The upper half of the old leaf moved; `seq` and `keymap` are
            // separate fields, so reading one while writing the other is a
            // plain disjoint borrow.
            for r in self.seq.leaf_items(leaf) {
                self.keymap.insert(r.key, leaf);
            }
        }
        at
    }

    fn remove_rec(&mut self, c: Cursor) -> Rec {
        let r = self.seq.remove(c);
        self.keymap.remove(&r.key);
        r
    }

    /// The record holding `k`.
    fn lookup(&self, k: Key) -> Cursor {
        let (&head, &leaf) = self
            .keymap
            .range(..=k)
            .next_back()
            .expect("every character of the state has a record");
        let idx = self
            .seq
            .leaf_items(leaf)
            .iter()
            .position(|r| r.key == head)
            .expect("the keymap names the record's leaf (W2)");
        debug_assert!(head.covers(self.seq.leaf_items(leaf)[idx].len, k));
        Cursor {
            leaf,
            idx: u32::try_from(idx).expect("leaf index fits in u32"),
        }
    }

    /// Splits record `c` so that a record starts at its offset `at`, and
    /// returns that record. Precondition: `at < len`.
    fn split_before(&mut self, c: Cursor, at: u32) -> Cursor {
        if at == 0 {
            return c;
        }
        let r = *self.seq.get(c);
        debug_assert!(at < r.len);
        self.seq.update(c, |h| h.len = at);
        let tail = Rec {
            key: r.key.plus(at),
            len: r.len - at,
            parent: if r.op == BASE {
                Parent::Opaque
            } else {
                Parent::Of(r.key.plus(at - 1))
            },
            side: Side::Right,
            ..r
        };
        let after = self.seq.next_position(c);
        self.insert_rec(after, tail)
    }

    /// Splits record `c` so that it ends after offset `at − 1`, and returns
    /// it. Precondition: `0 < at`.
    fn split_after(&mut self, c: Cursor, at: u32) -> Cursor {
        if at >= self.seq.get(c).len {
            return c;
        }
        let tail = self.split_before(c, at);
        self.seq.prev(tail).expect("the head precedes the tail")
    }

    /// Merges record `c` with its neighbours where they continue each other
    /// (W3), and returns the record now holding `c`'s characters.
    fn coalesce(&mut self, mut c: Cursor) -> Cursor {
        if let Some(p) = self.seq.prev(c)
            && mergeable(self.seq.get(p), self.seq.get(c))
        {
            // Removing `c` leaves `p` where it is: `p` is earlier in the
            // same leaf or in another leaf.
            let r = self.remove_rec(c);
            self.seq.update(p, |h| h.len += r.len);
            c = p;
        }
        if let Some(n) = self.seq.next(c)
            && mergeable(self.seq.get(c), self.seq.get(n))
        {
            let r = self.remove_rec(n);
            self.seq.update(c, |h| h.len += r.len);
        }
        c
    }

    /// Parent and side of character `k`.
    fn char_parent(&self, k: Key) -> (Parent, Side) {
        let r = self.seq.get(self.lookup(k));
        match k {
            _ if r.key == k => (r.parent, r.side),
            // Implicit shape inside a record.
            Key::Base(_) => (Parent::Opaque, Side::Right),
            Key::Char(n) => (Parent::Of(Key::Char(n - 1)), Side::Right),
        }
    }

    // -- Moving the prepare version ----------------------------------------

    /// Moves the prepare version to `prefix(base) ∪ Events(parents)` ([E]
    /// §3.2): retreats the events only in the old version in reverse
    /// topological order, then advances the events only in the new one in
    /// topological order. Event indices are the application order, which is
    /// topological.
    ///
    /// Precondition: `prefix(base) ⊆ Events(parents)` (the base is critical
    /// for the event about to be applied). Returns the numbers of retreated
    /// and advanced events. Moving back to the previous frontier restores
    /// the records exactly (module docs, "Structures").
    pub(super) fn move_to(&mut self, store: &Store, parents: &[u32]) -> (usize, usize) {
        let (retreat, advance) = diff(store, &self.prepare, parents, self.base);
        // `retreat` and `advance` are descending.
        for &i in &retreat {
            self.shift(store, i, false);
        }
        for &i in advance.iter().rev() {
            self.shift(store, i, true);
        }
        self.prepare.clear();
        self.prepare.extend_from_slice(parents);
        (retreat.len(), advance.len())
    }

    /// Retreats (`forward = false`) or advances (`forward = true`) event
    /// `i`, which has been applied.
    fn shift(&mut self, store: &Store, i: u32, forward: bool) {
        let r = store.rec(i);
        match r.kind {
            Kind::Insert => {
                let range = KeyRange {
                    start: Key::Char(r.chars_start),
                    len: r.len,
                };
                self.for_each_record_in(range, |p| match (p, forward) {
                    (Prep::NotInsertedYet, true) => Prep::Ins,
                    // A delete of this character in the prepare version
                    // happened after the insert, so it was retreated first
                    // (reverse topological order).
                    (Prep::Ins, false) => Prep::NotInsertedYet,
                    (state, _) => unreachable!("insert shift from {state:?}"),
                });
            }
            Kind::Delete => {
                let j = self
                    .targets
                    .binary_search_by_key(&i, |t| t.0)
                    .expect("every applied delete has recorded targets");
                let start = if j == 0 { 0 } else { self.targets[j - 1].1 };
                for t in start..self.targets[j].1 {
                    let range = self.pool[t];
                    self.for_each_record_in(range, |p| match (p, forward) {
                        (Prep::Ins, true) => Prep::Del(1),
                        (Prep::Del(n), true) => Prep::Del(n + 1),
                        (Prep::Del(1), false) => Prep::Ins,
                        (Prep::Del(n), false) => Prep::Del(n - 1),
                        // The insert precedes the delete, so it is in the
                        // prepare version whenever the delete is.
                        (state, _) => unreachable!("delete shift from {state:?}"),
                    });
                }
            }
        }
    }

    /// Applies `f` to the prepare state of exactly the characters of
    /// `range`, splitting records at the range's ends and re-merging.
    fn for_each_record_in(&mut self, range: KeyRange, f: impl Fn(Prep) -> Prep) {
        let end = range.start.plus(range.len);
        let mut k = range.start;
        while k < end {
            let c = self.lookup(k);
            let r = *self.seq.get(c);
            let off = k.minus(r.key);
            let c = self.split_before(c, off);
            let take = end.minus(k).min(r.len - off);
            let c = self.split_after(c, take);
            self.seq.update(c, |r| r.prep = f(r.prep));
            self.coalesce(c);
            k = k.plus(take);
        }
    }

    // -- Applying -----------------------------------------------------------

    /// Applies event `i` at the current prepare version, which must equal
    /// `Events(event.parents)`; positions must already be validated against
    /// [`Walker::prepare_len`]. If `doc` is given, the transformed operation
    /// is applied to it: `doc` must be the visible text of the effect
    /// version.
    ///
    /// `doc` is `None` during a rebuild, which replays without output
    /// ([E] §3.6 step 2). It is an `Option<&mut _>` rather than a callback,
    /// so the borrow is plain. The delete loop reborrows it on each pass
    /// with `as_deref_mut`, which leaves the outer `Option` usable.
    pub(super) fn apply(&mut self, store: &Store, i: u32, op: &Op, mut doc: Option<&mut Doc>) {
        match op.kind {
            Kind::Insert => {
                let c = self.integrate(store, i, op);
                if let Some(doc) = doc.as_deref_mut() {
                    // The effect index is taken after integration.
                    let at = self.seq.prefix(c, eff_metric);
                    doc.insert(at, op.chars_start, op.len);
                }
            }
            Kind::Delete => {
                let mut done = 0;
                while done < op.len {
                    // Earlier targets are now `Del 1`, so the next target is
                    // again the `pos`-th visible prepare character.
                    let (c, off) = self
                        .seq
                        .find(op.pos as usize, prep_metric)
                        .expect("position validated against the prepare length");
                    let c = self.split_before(c, to_u32(off));
                    let take = (op.len - done).min(self.seq.get(c).len);
                    let c = self.split_after(c, take);
                    let r = *self.seq.get(c);
                    debug_assert_eq!(r.prep, Prep::Ins);
                    // Already deleted in the effect version by a concurrent
                    // delete: nothing visible changes.
                    let effect_at = (r.eff == Eff::Ins).then(|| self.seq.prefix(c, eff_metric));
                    self.seq.update(c, |r| {
                        r.prep = Prep::Del(1);
                        r.eff = Eff::Del;
                    });
                    self.pool.push(KeyRange {
                        start: r.key,
                        len: take,
                    });
                    if let (Some(doc), Some(at)) = (doc.as_deref_mut(), effect_at) {
                        doc.delete(at, take as usize);
                    }
                    self.coalesce(c);
                    done += take;
                }
                self.targets.push((i, self.pool.len()));
            }
        }
        self.prepare.clear();
        self.prepare.push(i);
    }

    /// Inserts the record of op `i` (`op.len` characters) at prepare-visible
    /// position `op.pos` and returns its cursor.
    ///
    /// FugueMax ([F] Alg. 1 lines 21–28 with §5.3; semantics doc §2),
    /// evaluated on `tree(P)` where `P` is the prepare version, i.e. the
    /// records with `s_p ≠ NotInsertedYet`:
    ///
    /// - `L` is the `(pos−1)`-th visible prepare character, or the root;
    /// - `R` is the next record after `L` with `s_p ≠ NotInsertedYet`
    ///   (tombstones included), or `end`;
    /// - if `L` has no right child in `tree(P)`, the new node is a right
    ///   child of `L` with right origin `R`; otherwise a left child of `R`.
    ///
    /// The new node lies between `L` and `R` in list order ([F] Theorem 1's
    /// proof), and every record strictly between them is `NotInsertedYet`
    /// (by the choice of `R`). Those records are concurrent inserts; the
    /// scan below places the new node among them exactly where the in-order
    /// traversal of the FugueMax tree puts it, using only sibling order:
    ///
    /// - for each record `x` in `(L, R)`, climb from `x` through its
    ///   `NotInsertedYet` ancestors to the first ancestor `a` in `tree(P)`,
    ///   and let `c` be the child of `a` on that path. All those ancestors
    ///   lie in `(L, R)`: between a node and its descendant the traversal
    ///   visits only that node's subtree, and the subtree of a node outside
    ///   `P` contains no node of `P` (parents precede children causally);
    /// - right child of `L`: the right subtrees of `L` come first in
    ///   `(L, R)`, one sibling subtree after another. If `a ≠ L`, `x` is past
    ///   them, so the new node goes before `x`. If `a = L`, `c` is a right
    ///   sibling and the new node goes before `x` iff it precedes `c`: its
    ///   right origin `R` is later in the list than `c`'s, or the origins are
    ///   equal and its `CharId` is smaller ([F] Definition 6, §5.3 item 2). A
    ///   right origin of `c` inside `(L, R)` is earlier than `R`; one outside
    ///   and different from `R` is later (it follows `L`, being the next node
    ///   after `L` when `c` was inserted);
    /// - left child of `R`: the left subtree of `R` is the last block of
    ///   `(L, R)`. Records with `a ≠ R` come before it; for `a = R`, `c` is a
    ///   left sibling and the new node goes before `x` iff its `CharId` is
    ///   smaller;
    /// - since sibling subtrees are contiguous and in sibling order, the
    ///   first `x` that the new node precedes starts that sibling's subtree,
    ///   so inserting just before `x` (or just before `R` if there is no such
    ///   `x`) yields the in-order traversal.
    fn integrate(&mut self, store: &Store, i: u32, op: &Op) -> Cursor {
        let pos = op.pos as usize;
        // Left origin, and the first record of the region (L, R).
        let (left, mut cur) = if pos == 0 {
            (Parent::Root, self.seq.first())
        } else {
            let (c, off) = self
                .seq
                .find(pos - 1, prep_metric)
                .expect("position validated against the prepare length");
            let off = to_u32(off);
            let left = Parent::Of(self.seq.get(c).key.plus(off));
            // Make `L` the last character of its record, so the region
            // starts right after it. If the record continues, the rest is
            // `L`'s right child (or, for base runs, the next base character).
            let c = self.split_after(c, off + 1);
            (left, self.seq.next(c))
        };
        // The region and the right origin. Cursors stay valid until the
        // insertion below, the first structural change.
        let mut region: Vec<(Cursor, Rec)> = Vec::new();
        let (right, region_end) = loop {
            match cur {
                None => break (None, self.seq.end()),
                Some(c) => {
                    let r = *self.seq.get(c);
                    if r.prep != Prep::NotInsertedYet {
                        break (Some(r.key), c);
                    }
                    region.push((c, r));
                    cur = self.seq.next(c);
                }
            }
        };

        let has_right_child = self.has_right_child(left, right);
        debug_assert_eq!(
            has_right_child,
            self.has_right_child_by_scan(left),
            "right-child test disagrees with the 1a scan"
        );
        let (parent, side) = if has_right_child {
            let r = right.expect("L has a right child in tree(P), so a next node exists");
            (Parent::Of(r), Side::Left)
        } else {
            (left, Side::Right)
        };

        let me = CharId {
            op: op.id,
            offset: 0,
        };
        let head_id = |x: usize| -> CharId {
            let r = &region[x].1;
            let Key::Char(n) = r.key else {
                unreachable!("region records are inserts")
            };
            CharId {
                op: store.id(r.op),
                offset: n - store.rec(r.op).chars_start,
            }
        };
        // Region records by head key, to find the one holding a key.
        let mut by_key: Vec<(Key, u32, usize)> = region
            .iter()
            .enumerate()
            .map(|(x, (_, r))| (r.key, r.len, x))
            .collect();
        by_key.sort_unstable();
        let find_in = |k: Key| -> Option<usize> {
            let p = by_key.partition_point(|e| e.0 <= k);
            let e = by_key.get(p.checked_sub(1)?)?;
            e.0.covers(e.1, k).then_some(e.2)
        };

        let mut slot = region_end;
        // Memo of the climb: region index -> (first P-ancestor, child on path).
        let mut tops: Vec<Option<(Parent, usize)>> = vec![None; region.len()];
        for x in 0..region.len() {
            let (a, c) = climb(x, &region, &find_in, &mut tops);
            let before = match side {
                Side::Right if a != parent => true,
                Side::Right => {
                    let theirs = region[c].1.right_origin;
                    if theirs == right {
                        me < head_id(c)
                    } else {
                        // `R` is later than `c`'s origin iff that origin
                        // lies in the region.
                        theirs.is_some_and(|k| find_in(k).is_some())
                    }
                }
                Side::Left => a == parent && me < head_id(c),
            };
            if before {
                slot = region[x].0;
                break;
            }
        }

        self.insert_rec(
            slot,
            Rec {
                key: Key::Char(op.chars_start),
                len: op.len,
                op: i,
                prep: Prep::Ins,
                eff: Eff::Ins,
                parent,
                side,
                right_origin: right,
            },
        )
    }

    /// Whether `L` (`left`) has a right child in `tree(P)`, where `right` is
    /// the next node after `L` in the traversal of `tree(P)` (`None` for
    /// `end`) and `L` is the last character of its record.
    ///
    /// In-order traversal visits a node's right subtrees right after the
    /// node, and the first node of a subtree is reached from its top by
    /// left-child edges only. So `L` has a right child in `tree(P)` iff
    /// `right` is in `L`'s right subtree, iff climbing from `right` along
    /// left-child edges reaches a right child of `L`. The nodes climbed are
    /// ancestors of `right`, hence in `P` (a parent is an origin of its
    /// child's insert, so it is in that insert's past). A base character's
    /// parent is opaque, and it is never a right child of `L` in the
    /// emulated tree (module docs, "Emulation"), so the climb stops there.
    /// 1a scanned every record instead ([`Walker::has_right_child_by_scan`],
    /// kept as a debug oracle).
    fn has_right_child(&self, left: Parent, right: Option<Key>) -> bool {
        let Some(mut k) = right else {
            // A right child would follow `L`, so a next node would exist.
            return false;
        };
        loop {
            match self.char_parent(k) {
                (p, Side::Right) => return p == left,
                (Parent::Of(up), Side::Left) => k = up,
                (_, Side::Left) => unreachable!("left children have a character parent"),
            }
        }
    }

    /// The 1a test: some record of `P` whose first character is a right
    /// child of `left`. `O(R)`; debug oracle only.
    fn has_right_child_by_scan(&self, left: Parent) -> bool {
        self.seq
            .iter()
            .any(|r| r.parent == left && r.side == Side::Right && r.prep != Prep::NotInsertedYet)
    }

    // -- Checks ---------------------------------------------------------------

    /// Checks (W1)–(W4), and (I2), (I3) and (I5) against a direct
    /// recomputation. `doc` must be the visible text of the effect version,
    /// which must be every applied event. Test support only: it walks per
    /// character.
    pub(super) fn check(&self, store: &Store, doc: &Doc) -> Result<(), String> {
        self.seq.check()?;
        // (W2), (W3), and record sanity.
        let mut c = self.seq.first();
        let mut prev: Option<Rec> = None;
        let mut count = 0;
        while let Some(at) = c {
            let r = *self.seq.get(at);
            count += 1;
            if self.keymap.get(&r.key) != Some(&at.leaf) {
                return Err(format!("{:?}: keymap does not name its leaf", r.key));
            }
            if r.len == 0 {
                return Err("empty record".into());
            }
            match r.key {
                Key::Base(_) if r.op != BASE => return Err("base record with an op".into()),
                Key::Char(n) => {
                    let e = store.event_of_char(n);
                    let er = store.rec(e);
                    if e != r.op || n + r.len > er.chars_start + er.len {
                        return Err(format!("{:?}: record crosses its op", r.key));
                    }
                }
                Key::Base(_) => {}
            }
            if let Some(p) = prev
                && mergeable(&p, &r)
            {
                return Err(format!("{:?} and {:?} should be one record", p.key, r.key));
            }
            prev = Some(r);
            c = self.seq.next(at);
        }
        if count != self.keymap.len() {
            return Err("keymap has entries for no record".into());
        }
        if self
            .targets
            .windows(2)
            .any(|w| w[0].0 >= w[1].0 || w[0].1 > w[1].1)
        {
            return Err("targets out of order".into());
        }

        // (I5): effect-visible records spell the document.
        let doc_chars: Vec<u32> = doc.spans().flat_map(|s| s.start..s.start + s.len).collect();
        let mut at = 0;
        for r in self.seq.iter() {
            if r.eff != Eff::Ins {
                continue;
            }
            for k in 0..r.len {
                let Some(&n) = doc_chars.get(at) else {
                    return Err("more effect-visible records than characters".into());
                };
                if let Key::Char(m) = r.key.plus(k)
                    && m != n
                {
                    return Err(format!("record {m} at effect index {at}, doc has {n}"));
                }
                at += 1;
            }
        }
        if at != doc_chars.len() {
            return Err(format!(
                "{at} effect-visible records, {} characters",
                doc_chars.len()
            ));
        }

        // (I2), (I3): states agree with the prepare set and the targets.
        let prepare = closure_above(store, &self.prepare, self.base);
        // key -> (deletes in P targeting it, deletes in E targeting it)
        let mut dels: BTreeMap<Key, (usize, usize)> = BTreeMap::new();
        let mut start = 0;
        for &(e, end) in &self.targets {
            let in_p = prepare.contains(&e);
            for range in &self.pool[start..end] {
                for k in 0..range.len {
                    let d = dels.entry(range.start.plus(k)).or_default();
                    d.0 += usize::from(in_p);
                    d.1 += 1;
                }
            }
            start = end;
        }
        for r in self.seq.iter() {
            let inserted = r.op == BASE || r.op < self.base || prepare.contains(&r.op);
            for k in 0..r.len {
                let key = r.key.plus(k);
                let (in_prepare, all) = dels.get(&key).copied().unwrap_or_default();
                let expected_prep = match (inserted, in_prepare) {
                    (false, 0) => Prep::NotInsertedYet,
                    (false, _) => return Err(format!("{key:?} deleted but not inserted in P")),
                    (true, 0) => Prep::Ins,
                    (true, n) => Prep::Del(n),
                };
                if r.prep != expected_prep {
                    return Err(format!(
                        "{key:?}: s_p {:?}, expected {expected_prep:?}",
                        r.prep
                    ));
                }
                let expected_eff = if all > 0 { Eff::Del } else { Eff::Ins };
                if r.eff != expected_eff {
                    return Err(format!(
                        "{key:?}: s_e {:?}, expected {expected_eff:?}",
                        r.eff
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Renders the logical state (records, prepare version, targets), never the
/// tree layout or the keymap, so that equal states print the same.
impl fmt::Debug for Walker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut start = 0;
        let targets: Vec<(u32, &[KeyRange])> = self
            .targets
            .iter()
            .map(|&(e, end)| {
                let t = (e, &self.pool[start..end]);
                start = end;
                t
            })
            .collect();
        f.debug_struct("Walker")
            .field("base", &self.base)
            .field("records", &self.seq)
            .field("prepare", &self.prepare)
            .field("targets", &targets)
            .finish()
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).expect("offset inside a u32 record")
}

/// For region record `x` (all `NotInsertedYet`), the first ancestor of `x`
/// in `tree(P)` and the region record whose first character is its child on
/// the path. Memoized in `tops`.
fn climb(
    x: usize,
    region: &[(Cursor, Rec)],
    find_in: &impl Fn(Key) -> Option<usize>,
    tops: &mut [Option<(Parent, usize)>],
) -> (Parent, usize) {
    let mut path = Vec::new();
    let mut cur = x;
    let top = loop {
        if let Some(t) = tops[cur] {
            break t;
        }
        path.push(cur);
        let parent = region[cur].1.parent;
        match parent {
            // Within a record, the characters before the parent are in the
            // same (NotInsertedYet) record, so climbing continues from the
            // record's first character.
            Parent::Of(k) => match find_in(k) {
                Some(up) => cur = up,
                None => break (parent, cur),
            },
            Parent::Root | Parent::Opaque => break (parent, cur),
        }
    };
    for p in path {
        tops[p] = Some(top);
    }
    top
}

/// The events `≥ floor` in exactly one of `Events(from)` and `Events(to)`:
/// `(only in from, only in to)`, each descending. Precondition: both
/// versions contain `prefix(floor)`.
///
/// A max-heap walk ([E] §3.2, as in diamond-types): every entry carries the
/// set of sides it was reached from. Popping in descending index order means
/// all children of an event were popped before it, so its merged flag is
/// exactly the set of sides whose version contains it; its parents inherit
/// the flag. Once every entry in the heap is reached from both sides, every
/// event below them is too, so the walk stops. Events below `floor` are in
/// both versions and are never pushed.
pub(super) fn diff(store: &Store, from: &[u32], to: &[u32], floor: u32) -> (Vec<u32>, Vec<u32>) {
    const FROM: u8 = 1;
    const TO: u8 = 2;
    const BOTH: u8 = 3;
    let mut heap: BinaryHeap<(u32, u8)> = BinaryHeap::new();
    // Entries in the heap not reached from both sides.
    let mut open = 0usize;
    let push = |heap: &mut BinaryHeap<(u32, u8)>, open: &mut usize, i: u32, f: u8| {
        if i >= floor {
            heap.push((i, f));
            *open += usize::from(f != BOTH);
        }
    };
    for &i in from {
        push(&mut heap, &mut open, i, FROM);
    }
    for &i in to {
        push(&mut heap, &mut open, i, TO);
    }
    let (mut only_from, mut only_to) = (Vec::new(), Vec::new());
    while open > 0 {
        let (i, mut f) = heap.pop().expect("open entries are in the heap");
        open -= usize::from(f != BOTH);
        while let Some(&(j, g)) = heap.peek()
            && j == i
        {
            heap.pop();
            open -= usize::from(g != BOTH);
            f |= g;
        }
        match f {
            FROM => only_from.push(i),
            TO => only_to.push(i),
            _ => {}
        }
        for p in store.parents(i) {
            push(&mut heap, &mut open, p, f);
        }
    }
    (only_from, only_to)
}

/// `Events(parents) ∩ [floor, ∞)` as event indices: a depth-first search
/// that does not descend below `floor`.
pub(super) fn closure_above(store: &Store, parents: &[u32], floor: u32) -> BTreeSet<u32> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<u32> = parents.iter().copied().filter(|&p| p >= floor).collect();
    while let Some(i) = stack.pop() {
        if seen.insert(i) {
            stack.extend(store.parents(i).filter(|&p| p >= floor));
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::egwalker::store::Pending;
    use deve_model::ActorId;

    fn pending(id: u64, parents: Vec<u32>, kind: Kind, pos: u32, len: u32, text: &str) -> Pending {
        Pending {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1),
            parents,
            kind,
            pos,
            len,
            text: text.into(),
        }
    }

    /// The delete count of one character, set directly to the old `u32`
    /// bound (reaching it through events would take billions of them).
    /// Advance and retreat must step across the bound without wrapping,
    /// and the character must stay hidden from position mapping until the
    /// last delete is retreated.
    #[test]
    fn delete_count_crosses_the_u32_bound() {
        let mut store = Store::default();
        store.push(&pending(1, vec![], Kind::Insert, 0, 1, "x"));
        store.push(&pending(2, vec![0], Kind::Delete, 0, 1, ""));
        let start = u32::MAX as usize;
        let mut w = Walker::new(0, 0, 8);
        let at = w.seq.end();
        w.insert_rec(
            at,
            Rec {
                key: Key::Char(0),
                len: 1,
                op: 0,
                prep: Prep::Del(start),
                eff: Eff::Del,
                parent: Parent::Root,
                side: Side::Right,
                right_origin: None,
            },
        );
        w.pool.push(KeyRange {
            start: Key::Char(0),
            len: 1,
        });
        w.targets.push((1, 1));
        let prep = |w: &Walker| w.seq.iter().next().unwrap().prep;
        w.shift(&store, 1, true);
        assert_eq!(prep(&w), Prep::Del(start + 1));
        assert_eq!(w.prepare_len(), 0);
        w.shift(&store, 1, true);
        assert_eq!(prep(&w), Prep::Del(start + 2));
        for expected in [start + 1, start, start - 1] {
            w.shift(&store, 1, false);
            assert_eq!(prep(&w), Prep::Del(expected));
            assert_eq!(w.prepare_len(), 0, "still deleted at {expected}");
        }
        // The last retreats: Del 2 -> Del 1 -> Ins.
        let c = w.seq.first().unwrap();
        w.seq.update(c, |r| r.prep = Prep::Del(2));
        w.shift(&store, 1, false);
        assert_eq!(prep(&w), Prep::Del(1));
        assert_eq!(w.prepare_len(), 0);
        w.shift(&store, 1, false);
        assert_eq!(prep(&w), Prep::Ins);
        assert_eq!(w.prepare_len(), 1);
    }

    /// The record size the module docs state.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn record_size() {
        assert_eq!(std::mem::size_of::<Rec>(), 56);
    }

    /// The heap walk against the set difference of two closures, on a
    /// graph with two long branches, a merge and a redundant parent.
    #[test]
    fn diff_matches_closures() {
        let mut store = Store::default();
        // 0; branch a: 1..=20 (chain from 0); branch b: 21..=40 (chain
        // from 0); 41 merges 20 and 40 and names 5 redundantly; 42 after 41.
        let mut add = |parents: Vec<u32>| {
            let id = store.len() as u64 + 1;
            store.push(&pending(id, parents, Kind::Insert, 0, 1, "x"));
        };
        add(vec![]);
        for i in 1..=20 {
            add(vec![i - 1]);
        }
        add(vec![0]);
        for i in 22..=40 {
            add(vec![i - 1]);
        }
        add(vec![5, 20, 40]);
        add(vec![41]);
        let versions: Vec<Vec<u32>> = vec![
            vec![],
            vec![0],
            vec![20],
            vec![40],
            vec![10, 30],
            vec![20, 40],
            vec![41],
            vec![42],
            vec![3, 42],
        ];
        for floor in [0, 1, 5] {
            // Versions that contain prefix(floor), the precondition.
            let ok: Vec<(&Vec<u32>, BTreeSet<u32>)> = versions
                .iter()
                .map(|v| (v, closure_above(&store, v, 0)))
                .filter(|(_, all)| (0..floor).all(|x| all.contains(&x)))
                .collect();
            for (a, ca) in &ok {
                for (b, cb) in &ok {
                    let mut want_a: Vec<u32> = ca.difference(cb).copied().collect();
                    want_a.reverse();
                    let mut want_b: Vec<u32> = cb.difference(ca).copied().collect();
                    want_b.reverse();
                    let got = diff(&store, a, b, floor);
                    assert_eq!(got, (want_a, want_b), "{a:?} {b:?} floor {floor}");
                }
            }
        }
    }
}
