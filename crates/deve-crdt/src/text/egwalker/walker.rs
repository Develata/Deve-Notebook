//! The Eg-walker internal state ([E] §3.3–3.6): a linear sequence of records
//! that captures the document at two versions at once, the *prepare*
//! version (where the next event is interpreted) and the *effect* version
//! (everything replayed so far).
//!
//! # Records
//!
//! A record ([`Run`]) is a run of characters with consecutive identities
//! and identical states. Its characters are either the characters
//! `offset start..start+len` of one insert op, or the positions
//! `start..start+len` of the *base document*: the visible text at the
//! critical version the state was started from ([E] §3.6 placeholders).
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
//! The tree structure is stored per run: the first character's parent
//! (the root, a character, or [`Parent::Opaque`] for base characters), its
//! side, and the right origin of the insert. Character `k ≥ 1` of a run is
//! implicitly the right child of character `k − 1` with the same right
//! origin, which is exactly the shape a multi-character insert has
//! (`docs/work/1a-semantics.md` §2). Splitting and merging runs keeps that
//! shape, so they never change what the sequence means.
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

use super::{EventKind, StoredEvent};
use crate::text::VisibleChar;
use deve_model::{CharId, OpId};
use std::collections::BTreeSet;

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

/// Which characters a run holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Family {
    /// Positions of the base document.
    Base,
    /// Offsets of one insert op.
    Op(OpId),
}

/// Identity of one character of the internal state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Key {
    /// The character at this position of the base document.
    Base(usize),
    /// An inserted character.
    Char(CharId),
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

/// A record: a run of characters with consecutive identities and equal
/// states. Character `k ≥ 1` is the right child of character `k − 1`, with
/// right origin `right_origin` (module docs).
#[derive(Clone, Debug)]
pub(super) struct Run {
    family: Family,
    start: usize,
    len: usize,
    prep: Prep,
    eff: Eff,
    /// Parent of the first character.
    parent: Parent,
    /// Side of the first character.
    side: Side,
    /// Right origin of the insert (`None` is `end`). Unused for base runs.
    right_origin: Option<Key>,
}

impl Run {
    fn key(&self, i: usize) -> Key {
        debug_assert!(i < self.len);
        match self.family {
            Family::Base => Key::Base(self.start + i),
            Family::Op(op) => Key::Char(char_id(op, self.start + i)),
        }
    }

    /// The offset of `key` inside this run, if it holds it.
    fn offset_of(&self, key: Key) -> Option<usize> {
        let at = match (self.family, key) {
            (Family::Base, Key::Base(p)) => p,
            (Family::Op(op), Key::Char(c)) if c.op == op => c.offset as usize,
            _ => return None,
        };
        (self.start..self.start + self.len)
            .contains(&at)
            .then(|| at - self.start)
    }

    fn prep_len(&self) -> usize {
        if self.prep == Prep::Ins { self.len } else { 0 }
    }

    fn eff_len(&self) -> usize {
        if self.eff == Eff::Ins { self.len } else { 0 }
    }
}

/// A range of character identities of one family; the target of a delete.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct KeyRange {
    family: Family,
    start: usize,
    len: usize,
}

fn char_id(op: OpId, offset: usize) -> CharId {
    CharId {
        op,
        // Offsets fit: `EgWalkerText::apply` rejects texts longer than
        // `u32::MAX` characters.
        offset: u32::try_from(offset).expect("offsets are validated to fit in u32"),
    }
}

/// The internal state of one replay, started at a critical version.
///
/// Ownership: the event graph belongs to `EgWalkerText` and outlives every
/// replay, so methods borrow it as `&[StoredEvent]` per call instead of the
/// walker holding a reference. That keeps `Walker` free of a lifetime
/// parameter, so the replica can store it next to the graph without a
/// self-referential struct. `Clone` is derived because `apply` stages its
/// work on a copy and installs it only after validation succeeds.
///
/// Collections are `BTreeSet`s rather than hash sets: the prepare set's
/// ascending iteration is the topological order that retreat and advance
/// need, and ordered iteration keeps runs deterministic.
#[derive(Clone, Debug)]
pub(super) struct Walker {
    /// Events `0..base` form the critical version the replay started from.
    base: usize,
    /// The record sequence.
    runs: Vec<Run>,
    /// The events `≥ base` of the prepare version. The prepare version is
    /// always `prefix(base) ∪ prepare`, a version (downward closed).
    prepare: BTreeSet<usize>,
    /// For each applied delete event `≥ base`, the characters it targets.
    /// Retreat and advance of a delete act on these records ([E] §3.4).
    targets: Vec<(usize, Vec<KeyRange>)>,
}

impl Walker {
    /// A state at the critical version `prefix(base)`, whose visible text
    /// has `base_len` characters, represented as one base run.
    pub(super) fn new(base: usize, base_len: usize) -> Self {
        let mut runs = Vec::new();
        if base_len > 0 {
            runs.push(Run {
                family: Family::Base,
                start: 0,
                len: base_len,
                prep: Prep::Ins,
                eff: Eff::Ins,
                parent: Parent::Opaque,
                side: Side::Right,
                right_origin: None,
            });
        }
        Self {
            base,
            runs,
            prepare: BTreeSet::new(),
            targets: Vec::new(),
        }
    }

    /// The first event index not in the base version.
    pub(super) fn base(&self) -> usize {
        self.base
    }

    /// Number of records.
    pub(super) fn record_count(&self) -> usize {
        self.runs.len()
    }

    /// Number of visible characters in the prepare version.
    pub(super) fn prepare_len(&self) -> usize {
        self.runs.iter().map(Run::prep_len).sum()
    }

    /// Moves the prepare version to `Events(parents)` ([E] §3.2): retreats
    /// `old − new` in reverse topological order, then advances `new − old`
    /// in topological order. Event indices are the application order, which
    /// is topological.
    ///
    /// Precondition: `prefix(base) ⊆ Events(parents)` (the base is critical
    /// for the event about to be applied). Returns the numbers of retreated
    /// and advanced events.
    pub(super) fn move_to(&mut self, events: &[StoredEvent], parents: &[usize]) -> (usize, usize) {
        let target = closure_above(events, parents, self.base);
        let mut retreat: Vec<usize> = self.prepare.difference(&target).copied().collect();
        retreat.reverse();
        let advance: Vec<usize> = target.difference(&self.prepare).copied().collect();
        for &i in &retreat {
            self.shift(events, i, false);
        }
        for &i in &advance {
            self.shift(events, i, true);
        }
        self.prepare = target;
        self.coalesce();
        (retreat.len(), advance.len())
    }

    /// Retreats (`forward = false`) or advances (`forward = true`) event
    /// `i`, which has been applied.
    fn shift(&mut self, events: &[StoredEvent], i: usize, forward: bool) {
        match events[i].kind {
            EventKind::Insert { len, .. } => {
                let range = KeyRange {
                    family: Family::Op(events[i].id),
                    start: 0,
                    len,
                };
                self.for_each_run_in(range, |run| {
                    run.prep = match (run.prep, forward) {
                        (Prep::NotInsertedYet, true) => Prep::Ins,
                        // A delete of this character in the prepare version
                        // happened after the insert, so it was retreated
                        // first (reverse topological order).
                        (Prep::Ins, false) => Prep::NotInsertedYet,
                        (state, _) => unreachable!("insert shift from {state:?}"),
                    };
                });
            }
            EventKind::Delete { .. } => {
                let ranges = self
                    .targets
                    .iter()
                    .find(|(e, _)| *e == i)
                    .map(|(_, r)| r.clone())
                    .expect("every applied delete has recorded targets");
                for range in ranges {
                    self.for_each_run_in(range, |run| {
                        run.prep = match (run.prep, forward) {
                            (Prep::Ins, true) => Prep::Del(1),
                            (Prep::Del(n), true) => Prep::Del(n + 1),
                            (Prep::Del(1), false) => Prep::Ins,
                            (Prep::Del(n), false) => Prep::Del(n - 1),
                            // The insert precedes the delete, so it is in the
                            // prepare version whenever the delete is.
                            (state, _) => unreachable!("delete shift from {state:?}"),
                        };
                    });
                }
            }
        }
    }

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
    pub(super) fn apply(
        &mut self,
        i: usize,
        event: &StoredEvent,
        mut doc: Option<&mut Vec<VisibleChar>>,
    ) {
        match &event.kind {
            EventKind::Insert { pos, len } => {
                let slot = self.integrate(event.id, *pos, *len);
                if let Some(doc) = doc.as_deref_mut() {
                    // The effect index is taken after integration.
                    let at: usize = self.runs[..slot].iter().map(Run::eff_len).sum();
                    doc.splice(at..at, event.visible_chars());
                }
            }
            EventKind::Delete { pos, len } => {
                let mut ranges: Vec<KeyRange> = Vec::new();
                let mut done = 0;
                while done < *len {
                    // Earlier targets are now `Del 1`, so the next target is
                    // again the `pos`-th visible prepare character.
                    let (ri, off) = self.locate(*pos);
                    let ri = self.split(ri, off);
                    let take = (*len - done).min(self.runs[ri].len);
                    self.split(ri, take);
                    let run = &mut self.runs[ri];
                    debug_assert_eq!(run.prep, Prep::Ins);
                    run.prep = Prep::Del(1);
                    ranges.push(KeyRange {
                        family: run.family,
                        start: run.start,
                        len: run.len,
                    });
                    if run.eff == Eff::Ins {
                        run.eff = Eff::Del;
                        if let Some(doc) = doc.as_deref_mut() {
                            let at: usize = self.runs[..ri].iter().map(Run::eff_len).sum();
                            doc.drain(at..at + take);
                        }
                    }
                    // Already deleted in the effect version by a concurrent
                    // delete: nothing visible changes.
                    done += take;
                }
                self.targets.push((i, ranges));
            }
        }
        self.prepare.insert(i);
        self.coalesce();
    }

    /// Inserts the run of `len` characters of op `id` at prepare-visible
    /// position `pos` and returns its index in the sequence.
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
    fn integrate(&mut self, id: OpId, pos: usize, len: usize) -> usize {
        // Left origin, and the start of the region (L, R).
        let (left, region_start) = if pos == 0 {
            (Parent::Root, 0)
        } else {
            let (ri, off) = self.locate(pos - 1);
            let left = Parent::Of(self.runs[ri].key(off));
            // Make `L` the last character of its run, so the region starts
            // right after it. If the run continues, the rest is `L`'s right
            // child (or, for base runs, the next base character).
            self.split(ri, off + 1);
            (left, ri + 1)
        };
        // Right origin, and the end of the region.
        let region_end = (region_start..self.runs.len())
            .find(|&j| self.runs[j].prep != Prep::NotInsertedYet)
            .unwrap_or(self.runs.len());
        let right = self.runs.get(region_end).map(|r| r.key(0));

        // Does `L` have a right child in tree(P)? Base characters have none
        // of their own (module docs, "Emulation").
        let has_right_child = self
            .runs
            .iter()
            .any(|r| r.parent == left && r.side == Side::Right && r.prep != Prep::NotInsertedYet);
        let (parent, side) = if has_right_child {
            let r = right.expect("L has a right child in tree(P), so a next node exists");
            (Parent::Of(r), Side::Left)
        } else {
            (left, Side::Right)
        };

        let me = char_id(id, 0);
        let region = region_start..region_end;
        let mut slot = region_end;
        // Memo of the climb: region index -> (first P-ancestor, child on path).
        let mut tops: Vec<Option<(Parent, usize)>> = vec![None; region.len()];
        for x in region.clone() {
            let (a, c) = self.climb(x, &region, &mut tops);
            let before = match side {
                Side::Right if a != parent => true,
                Side::Right => {
                    let theirs = self.runs[c].right_origin;
                    if theirs == right {
                        me < self.head_id(c)
                    } else {
                        // `R` is later than `c`'s origin iff that origin
                        // lies in the region.
                        theirs.is_some_and(|k| self.find_in(k, &region).is_some())
                    }
                }
                Side::Left => a == parent && me < self.head_id(c),
            };
            if before {
                slot = x;
                break;
            }
        }

        self.runs.insert(
            slot,
            Run {
                family: Family::Op(id),
                start: 0,
                len,
                prep: Prep::Ins,
                eff: Eff::Ins,
                parent,
                side,
                right_origin: right,
            },
        );
        slot
    }

    /// For a record `x` of the region (all `NotInsertedYet`), the first
    /// ancestor of `x` in `tree(P)` and the region record whose first
    /// character is its child on the path. Memoized in `tops`.
    fn climb(
        &self,
        x: usize,
        region: &std::ops::Range<usize>,
        tops: &mut [Option<(Parent, usize)>],
    ) -> (Parent, usize) {
        let mut path = Vec::new();
        let mut cur = x;
        let top = loop {
            if let Some(t) = tops[cur - region.start] {
                break t;
            }
            path.push(cur);
            let parent = self.runs[cur].parent;
            match parent {
                // Within a run, the characters before the parent are in the
                // same (NotInsertedYet) run, so climbing continues from the
                // run's first character.
                Parent::Of(k) => match self.find_in(k, region) {
                    Some(up) => cur = up,
                    None => break (parent, cur),
                },
                Parent::Root | Parent::Opaque => break (parent, cur),
            }
        };
        for p in path {
            tops[p - region.start] = Some(top);
        }
        top
    }

    /// The `CharId` of the first character of run `i` (an insert run).
    fn head_id(&self, i: usize) -> CharId {
        match self.runs[i].key(0) {
            Key::Char(c) => c,
            Key::Base(_) => unreachable!("region records are inserts"),
        }
    }

    /// The index of the run in `range` that holds `key`.
    fn find_in(&self, key: Key, range: &std::ops::Range<usize>) -> Option<usize> {
        range
            .clone()
            .find(|&i| self.runs[i].offset_of(key).is_some())
    }

    /// The run and offset of the `v`-th visible prepare character.
    fn locate(&self, mut v: usize) -> (usize, usize) {
        for (i, run) in self.runs.iter().enumerate() {
            let n = run.prep_len();
            if v < n {
                return (i, v);
            }
            v -= n;
        }
        unreachable!("position validated against the prepare length")
    }

    /// Splits run `i` so that its first `at` characters stay at `i`, and
    /// returns the index of the part that starts at offset `at` (which is
    /// `i` if `at = 0`, and `i + 1` otherwise).
    fn split(&mut self, i: usize, at: usize) -> usize {
        let run = &self.runs[i];
        if at == 0 || at >= run.len {
            return if at == 0 { i } else { i + 1 };
        }
        let tail = Run {
            family: run.family,
            start: run.start + at,
            len: run.len - at,
            prep: run.prep,
            eff: run.eff,
            parent: match run.family {
                Family::Base => Parent::Opaque,
                Family::Op(_) => Parent::Of(run.key(at - 1)),
            },
            side: Side::Right,
            right_origin: run.right_origin,
        };
        self.runs[i].len = at;
        self.runs.insert(i + 1, tail);
        i + 1
    }

    /// Calls `f` on runs that together hold exactly the characters of
    /// `range`, splitting runs at the range's ends as needed.
    fn for_each_run_in(&mut self, range: KeyRange, mut f: impl FnMut(&mut Run)) {
        let mut start = range.start;
        let end = range.start + range.len;
        while start < end {
            let key = match range.family {
                Family::Base => Key::Base(start),
                Family::Op(op) => Key::Char(char_id(op, start)),
            };
            let (ri, off) = self
                .runs
                .iter()
                .enumerate()
                .find_map(|(i, r)| r.offset_of(key).map(|o| (i, o)))
                .expect("every target character has a record");
            let ri = self.split(ri, off);
            let take = (end - start).min(self.runs[ri].len);
            self.split(ri, take);
            f(&mut self.runs[ri]);
            start += take;
        }
    }

    /// Merges adjacent runs that continue each other (run-length grouping,
    /// [E] §3.3). Merging keeps the meaning: the second run's first
    /// character must already be the right child of the first run's last
    /// character with the same right origin, and all states must agree.
    fn coalesce(&mut self) {
        let mut out: Vec<Run> = Vec::with_capacity(self.runs.len());
        for run in self.runs.drain(..) {
            if let Some(last) = out.last_mut() {
                let continues = last.family == run.family
                    && last.start + last.len == run.start
                    && last.prep == run.prep
                    && last.eff == run.eff
                    && match run.family {
                        Family::Base => true,
                        Family::Op(_) => {
                            run.parent == Parent::Of(last.key(last.len - 1))
                                && run.side == Side::Right
                                && run.right_origin == last.right_origin
                        }
                    };
                if continues {
                    last.len += run.len;
                    continue;
                }
            }
            out.push(run);
        }
        self.runs = out;
    }

    /// Checks invariants (I2), (I3) and (I5) against a direct recomputation.
    /// `doc` must be the visible text of the effect version, which must be
    /// every applied event. Test support only. It walks per character, not
    /// per run: for `C` characters in the sequence, `D` deletes and `F`
    /// stored target fragments, `O(C · (|G| + D + F))`.
    pub(super) fn check(&self, events: &[StoredEvent], doc: &[VisibleChar]) -> Result<(), String> {
        // (I5): effect-visible records spell the document.
        let mut at = 0;
        for run in &self.runs {
            if run.eff != Eff::Ins {
                continue;
            }
            for k in 0..run.len {
                let Some(c) = doc.get(at) else {
                    return Err("more effect-visible records than characters".into());
                };
                if let Key::Char(id) = run.key(k)
                    && id != c.id
                {
                    return Err(format!(
                        "record {id:?} at effect index {at}, doc has {:?}",
                        c.id
                    ));
                }
                at += 1;
            }
        }
        if at != doc.len() {
            return Err(format!(
                "{at} effect-visible records, {} characters",
                doc.len()
            ));
        }
        // (I2), (I3): states agree with the prepare set and the targets.
        for run in &self.runs {
            for k in 0..run.len {
                let key = run.key(k);
                let deleters = |set: &dyn Fn(usize) -> bool| -> usize {
                    self.targets
                        .iter()
                        .filter(|(e, _)| set(*e))
                        .filter(|(_, rs)| rs.iter().any(|r| range_holds(r, key)))
                        .count()
                };
                let inserted = match key {
                    Key::Base(_) => true,
                    Key::Char(c) => {
                        let i = events
                            .iter()
                            .position(|e| e.id == c.op)
                            .ok_or("record of an unknown op")?;
                        i < self.base || self.prepare.contains(&i)
                    }
                };
                let in_prepare = deleters(&|e| self.prepare.contains(&e));
                let expected_prep = match (inserted, in_prepare) {
                    (false, 0) => Prep::NotInsertedYet,
                    (false, _) => return Err(format!("{key:?} deleted but not inserted in P")),
                    (true, 0) => Prep::Ins,
                    (true, n) => Prep::Del(n),
                };
                if run.prep != expected_prep {
                    return Err(format!(
                        "{key:?}: s_p {:?}, expected {expected_prep:?}",
                        run.prep
                    ));
                }
                let expected_eff = if deleters(&|_| true) > 0 {
                    Eff::Del
                } else {
                    Eff::Ins
                };
                if run.eff != expected_eff {
                    return Err(format!(
                        "{key:?}: s_e {:?}, expected {expected_eff:?}",
                        run.eff
                    ));
                }
            }
        }
        Ok(())
    }
}

fn range_holds(range: &KeyRange, key: Key) -> bool {
    let at = match (range.family, key) {
        (Family::Base, Key::Base(p)) => p,
        (Family::Op(op), Key::Char(c)) if c.op == op => c.offset as usize,
        _ => return false,
    };
    (range.start..range.start + range.len).contains(&at)
}

/// `Events(parents) ∩ [floor, ∞)` as event indices: a depth-first search
/// that does not descend below `floor`.
pub(super) fn closure_above(
    events: &[StoredEvent],
    parents: &[usize],
    floor: usize,
) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<usize> = parents.iter().copied().filter(|&p| p >= floor).collect();
    while let Some(i) = stack.pop() {
        if seen.insert(i) {
            stack.extend(events[i].parents.iter().copied().filter(|&p| p >= floor));
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::ActorId;

    fn event(id: u64, parents: Vec<usize>, kind: EventKind) -> StoredEvent {
        StoredEvent {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1),
            parents,
            kind,
            text: String::new(),
        }
    }

    /// The delete count of one character, set directly to the old `u32`
    /// bound (reaching it through events would take billions of them).
    /// Advance and retreat must step across the bound without wrapping,
    /// and the character must stay hidden from position mapping until the
    /// last delete is retreated.
    #[test]
    fn delete_count_crosses_the_u32_bound() {
        let insert = OpId::from_u64(1);
        let events = vec![
            event(1, vec![], EventKind::Insert { pos: 0, len: 1 }),
            event(2, vec![0], EventKind::Delete { pos: 0, len: 1 }),
        ];
        let start = u32::MAX as usize;
        let mut w = Walker {
            base: 0,
            runs: vec![Run {
                family: Family::Op(insert),
                start: 0,
                len: 1,
                prep: Prep::Del(start),
                eff: Eff::Del,
                parent: Parent::Root,
                side: Side::Right,
                right_origin: None,
            }],
            prepare: BTreeSet::from([0, 1]),
            targets: vec![(
                1,
                vec![KeyRange {
                    family: Family::Op(insert),
                    start: 0,
                    len: 1,
                }],
            )],
        };
        w.shift(&events, 1, true);
        assert_eq!(w.runs[0].prep, Prep::Del(start + 1));
        assert_eq!(w.prepare_len(), 0);
        w.shift(&events, 1, true);
        assert_eq!(w.runs[0].prep, Prep::Del(start + 2));
        for expected in [start + 1, start, start - 1] {
            w.shift(&events, 1, false);
            assert_eq!(w.runs[0].prep, Prep::Del(expected));
            assert_eq!(w.prepare_len(), 0, "still deleted at {expected}");
        }
        // The last retreats: Del 2 -> Del 1 -> Ins.
        w.runs[0].prep = Prep::Del(2);
        w.shift(&events, 1, false);
        assert_eq!(w.runs[0].prep, Prep::Del(1));
        assert_eq!(w.prepare_len(), 0);
        w.shift(&events, 1, false);
        assert_eq!(w.runs[0].prep, Prep::Ins);
        assert_eq!(w.prepare_len(), 1);
    }
}
