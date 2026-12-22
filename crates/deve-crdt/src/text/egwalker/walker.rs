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
//! Per character, the state is ([E] §3.3, Fig. 5, extended for undo,
//! `docs/work/1b-undo.md` §3.3):
//!
//! ```text
//!   s_p = (ins, undone, dels)   ins: the insert is in P
//!                               undone: the insert is undone in P
//!                               dels: deletes in P targeting it, not undone in P
//!   s_e = (undone, deleted)     undone: the insert is undone in E
//!                               deleted: some delete in E targeting it is not undone in E
//!
//!   prepare-visible  iff  ins ∧ ¬undone ∧ dels = 0
//!   effect-visible   iff  ¬undone ∧ ¬deleted
//! ```
//!
//! Advancing an insert sets `ins`, a delete adds one to `dels` of its
//! targets; retreats undo that. Turning a control op on or off in `P` flips
//! the undone bits of some primary ops (`control` module docs), which sets
//! `undone` on an insert's characters or moves a delete's contribution to
//! `dels`. Without control ops, `undone` is always false and this is [E]'s
//! machine: `ins = false` is `NotInsertedYet`, `dels = n ≥ 1` is `Del n`.
//!
//! Invariants, for every character `x` of the sequence (`P` is the prepare
//! version, `E` the effect version, `P ⊆ E`):
//!
//! - **(I1) order:** the sequence is the in-order traversal of the FugueMax
//!   tree of all characters in `E`, invisible ones included, except that
//!   characters inserted before the base version and invisible there are
//!   absent and the base characters stand in for the base tree (see "Base
//!   characters" below);
//! - **(I2) prepare state:** `ins` iff `x`'s insert is in `P`; `undone` iff
//!   that insert is in `P` and undone at `P`; `dels` is the number of
//!   deletes in `P` that target `x` and are not undone at `P` (spec §2,
//!   evaluated at `P`);
//! - **(I3) effect state:** `undone` iff `x`'s insert is undone at `E`;
//!   `deleted` iff some delete in `E` that targets `x` is not undone at `E`.
//!   Base characters are never undone (`egwalker` module docs, "Base
//!   check");
//! - **(I4) prepare/effect relationship:** none beyond `P ⊆ E`. 1a had
//!   "deleted in `P` implies deleted in `E`"; it fails now, because `E` can
//!   hold a `Revert` that `P` lacks (spec §3.3, "Replaced invariant"), and
//!   "undone in `P`" does not imply "undone in `E`" either;
//! - **(I5) materialized document:** the effect-visible characters, in
//!   sequence order, are the visible document of `E` (only asserted once
//!   the effect version equals the replica's whole version).
//!
//! The tree structure is stored per record: the first character's parent
//! (the root, a character, or [`Parent::Opaque`] for base characters), its
//! side, and the right origin of the insert. Character `k ≥ 1` of an
//! insert's record is implicitly the right child of character `k − 1` with
//! the same right origin, which is exactly the shape a multi-character
//! insert has (`docs/work/1a-semantics.md` §2). Every base character's
//! parent is opaque, inner ones included. Splitting and merging records keeps
//! that shape, so they never change what the sequence means. Undo never
//! moves a character (spec §3.1): it changes states, never the tree.
//!
//! **Origins with hidden characters.** An insert is interpreted at `P`
//! (spec §3.2): its left origin is the `(i−1)`-th prepare-visible
//! character, and its right origin the next record with `ins`, which counts
//! characters that are in `P` but hidden, by a delete or by an undo of
//! their insert. The right-child test also counts every character with
//! `ins`. Example (r4 review): `x`, undo `x`, insert `y` at 0, revert the
//! undo gives `yx`; treating the hidden `x` as not inserted would lose the
//! origin.
//!
//! # Base characters (why a rebuild from a checked critical version is safe)
//!
//! Let `C` be a critical version that passes the base check (`egwalker`
//! module docs, "Undo": no control op after `C`, nor the event being
//! applied, can show or hide a character inserted in `C`). Call the
//! characters of `C` that are invisible at `C`, by a delete or an undone
//! insert, its *tombstones*. Let `a_1 … a_m` be its visible characters in
//! list order, `a_0` the root, and `s_q` the node that follows `a_q` in the
//! traversal of `tree(C)` including tombstones (or `end`). Every event not
//! in `C` has all of `C` in its past, so for each later insert the prepare
//! version contains `C`. The base check gives, for every version `V ⊇ C`
//! the state reaches, prepare or effect (`egwalker` module docs, "Base
//! check", points 3–5):
//!
//! - **tombstones of `C` are invisible in `V`**;
//! - a visible character `a` of `C` is visible in `V` iff no delete in `V \
//!   C` targets it, and no such delete is ever undone.
//!
//! The second is a statement per version. `P` can retreat past such a
//! delete, and then `a` is visible in `P` again; only the effect version,
//! which only grows, keeps a hidden `a` hidden. 1a had both for free (no
//! undo); with undo they are exactly what the base check is for. Then:
//!
//! 1. **Gaps.** Every later character lies strictly between some `a_q` and
//!    `s_q` in list order. By induction over inserts: the left origin `L`
//!    is visible, so it is `a_q` or a later character inside gap `q`
//!    (tombstones of `C` are never visible, so they are never left
//!    origins); the right origin is the next node after `L` in a tree that
//!    contains `s_q`, so it is a gap-`q` character or `s_q`; and Fugue
//!    places the new character between its origins ([F] proof of Theorem
//!    1). So the tombstones of `C` all sit outside the gaps.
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
//!    A gap-`q` character may be hidden or shown by later control ops; it
//!    is a real record with its true tree data either way, so this changes
//!    nothing above.
//!
//!    The emulated tree is not the true tree. A later character's parent
//!    edge can differ: from one insert `ab` as the base, an `x` inserted
//!    between them is a left child of `b` in the true tree (`b` is `a`'s
//!    right child), but a right child of `a` in the emulation (`b` is
//!    opaque). What agrees is the order inside every gap, and so the
//!    visible output. The right-child test and (W6) are statements about
//!    the emulated tree the walker holds.
//! 4. **States.** A base character's state needs no undo data: it is never
//!    undone, and the deletes after `C` that target it are never undone. So
//!    its prepare delete count is the number of deletes in `P \ C` that
//!    target it (it goes up and down as `P` moves, like any other
//!    character's), and its effect bit is whether `E` holds one; both are
//!    exact without knowing its insert. Every character a control op of the
//!    replay touches is a real record (inserted after `C`).
//!
//! So the visible characters, and their order, are the same as with the
//! full state. This is the FugueMax counterpart of [E] §3.5's observation
//! that events up to a critical version do not affect how later events are
//! transformed, restated for characters that can come back: it holds for
//! the critical versions that pass the base check, and only those are used
//! as bases. Clearing itself drops nothing the replica outputs (the
//! document and the effect counts live outside the state), so clearing is
//! unrestricted; what is restricted is the choice of base when a state is
//! built again. The empty version always passes.
//!
//! # Structures (Phase 1b, B2)
//!
//! - **`seq`**: the records in an order-statistic B-tree ([`Seq`]) whose
//!   summary is `(prepare-visible, effect-visible)` characters, so "the
//!   `v`-th prepare-visible character" and "the effect index of a record"
//!   cost `O(B · (H_w + 1))`, the tree's actual height times its node
//!   capacity ("Complexity"; [E] §3.4 has `O(log R)` for a balanced tree).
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
//!   binary search and iterated without copying. Records are split along
//!   them, so undoing a delete touches exactly its targets, across runs
//!   and inserts.
//! - **`pc`** (B3): the undo counts of `P` (`control` module docs) for the
//!   events from the base.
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
//! - **(W5) prepare counts:** `pc` has one entry per event the state has
//!   applied (`base .. base + pc.len()`, all the replica's events after a
//!   completed apply); entry `i − base` is event `i`'s count at `P` if `i ∈
//!   P`, else 0. Every op a control op of the state lists is at or after
//!   the base (`egwalker` module docs, "Base check", point 1), so no other
//!   count is needed. The effect counts are the replica's, and for events
//!   from the base they equal the counts computed from those events alone.
//! - **(W6) climb stops:** `left_stops` has exactly one entry per record
//!   whose head is a left child in the walker's emulated tree ("Base
//!   characters", point 3), from that head key to the node where the climb
//!   from the head's parent along left-child edges stops (the first node
//!   on it that is not a left child). Only `integrate` makes left
//!   children; a left-child head is never merged away ([`mergeable`] asks
//!   the later record to be a right child) and a split keeps the head, so
//!   the map changes only when `integrate` adds a left-child record. Tree
//!   positions never change, so an entry never goes stale. Like the
//!   records, the map is a function of the character-level state.
//!
//! Because the records are a function of the character-level state (W3),
//! and that state and `pc` are functions of `P` and the applied events (I2,
//! I3, W5), moving the prepare version away and back restores the same
//! records, in the same order with the same states, and the same counts.
//! `EgWalkerText::apply` relies on this to leave the replica's logical
//! state unchanged when an event fails validation, instead of cloning the
//! state. The B-tree's node layout is not part of it: splitting a record
//! can split a full leaf, and merging the records back later does not undo
//! that split (`seq` removes only empty leaves). Nothing the replica
//! outputs or decides reads the layout, and the `Debug` rendering omits it.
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
//! - retreat or advance of a control op: its propagation (`control` module
//!   docs), then one insert range or the delete ranges per net flip;
//! - moving the prepare version: [`diff`] in `O(1 + M log(1 + M))` time and
//!   `O(1 + M)` extra space, where `M = |from| + |to| +` the parent edges
//!   scanned. Shared events can be popped and expanded too, and the heap
//!   holds one entry per push until duplicates are popped, so a wide DAG can
//!   make `M` quadratic in the events visited (B2 review). Then one shift
//!   per differing event;
//! - integrate: `O(K log K)` for the region, and one `left_stops` lookup
//!   plus one locate for the right child test. Walking the climb instead
//!   costs `O(h · B log R)`, with `h` the climb's length; P0 measured it as
//!   `O(k² log k)` for a replay of `k` inserts at position 0, which (W6)
//!   removes. A left-child record costs one `left_stops` entry.

use super::control::{self, Flip};
use super::doc::Doc;
use super::seq::{Cursor, Item, Seq, Summary};
use super::since::DiffRun;
use super::slots::SlotRun;
use super::store::{Kind, Store};
use deve_model::{CharId, OpId};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;

/// Prepare state `s_p` of a character ([E] §3.3, extended for undo).
///
/// `dels` is `usize`, not a narrower type: it counts distinct stored delete
/// events, so `dels ≤ events.len() < usize::MAX` and neither `+ 1` nor
/// `− 1` (only from `≥ 1`) can overflow.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Prep {
    /// The insert is in the prepare version ([E]'s `s_p ≠ NotInsertedYet`).
    ins: bool,
    /// The insert is undone in the prepare version. Only set when `ins`.
    undone: bool,
    /// Deletes in the prepare version that target the character and are
    /// not undone there. Only non-zero when `ins`.
    dels: usize,
}

impl Prep {
    /// Not in the prepare version.
    const ABSENT: Prep = Prep {
        ins: false,
        undone: false,
        dels: 0,
    };
    /// Inserted, not undone, not deleted.
    const VISIBLE: Prep = Prep {
        ins: true,
        undone: false,
        dels: 0,
    };

    fn visible(self) -> bool {
        self.ins && !self.undone && self.dels == 0
    }
}

/// Effect state `s_e` of a character ([E] §3.3, extended for undo). Every
/// character of the sequence is inserted in the effect version.
///
/// Whether the character is deleted is a bit, not a count as in [`Prep`]:
/// the effect version only moves forward, and when an undo removes a
/// delete's contribution the bit is recomputed from the deletes the state
/// holds ([`Walker::apply_eff_flips`]). A count would split records that
/// 1a and B2 kept whole (two concurrent deletes of part of a run).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Eff {
    /// The insert is undone in the effect version.
    undone: bool,
    /// Some delete in the effect version that is not undone there targets
    /// the character.
    deleted: bool,
}

impl Eff {
    const VISIBLE: Eff = Eff {
        undone: false,
        deleted: false,
    };

    fn visible(self) -> bool {
        !self.undone && !self.deleted
    }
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
            prep: if self.prep.visible() { n } else { 0 },
            eff: if self.eff.visible() { n } else { 0 },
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

/// The primary materialization path, for diagnostics when locating an edit.
#[derive(Clone, Copy)]
pub(super) enum Path {
    Kept,
    Rebuilt,
    Replaying,
}

impl Path {
    fn insert_position(self) -> &'static str {
        match self {
            Self::Kept => "kept insert: locate past end",
            Self::Rebuilt => "rebuilt insert: locate past end",
            Self::Replaying => "replaying insert: locate past end",
        }
    }

    fn delete_position(self, end: bool) -> &'static str {
        match (self, end) {
            (Self::Kept, false) => "kept delete: locate past end",
            (Self::Kept, true) => "kept delete: end with characters left",
            (Self::Rebuilt, false) => "rebuilt delete: locate past end",
            (Self::Rebuilt, true) => "rebuilt delete: end with characters left",
            (Self::Replaying, false) => "replaying delete: locate past end",
            (Self::Replaying, true) => "replaying delete: end with characters left",
        }
    }
}

impl Op {
    /// Stored event `i`.
    pub(super) fn stored(store: &Store, i: u32) -> Step<Self> {
        let r = store.try_rec(i)?;
        Ok(Self {
            id: store.id(i),
            kind: r.kind,
            pos: r.pos,
            len: r.len,
            chars_start: r.chars_start,
        })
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
    /// Head key of every left-child record → where the climb from it along
    /// left-child edges stops (W6). Sparse: typing forward makes right
    /// children.
    left_stops: BTreeMap<Key, Key>,
    /// The prepare version is `prefix(base) ∪ Events(prepare)`.
    prepare: Vec<u32>,
    /// `(delete event, end of its ranges in pool)`, ascending (W4).
    targets: Vec<(u32, usize)>,
    pool: Vec<KeyRange>,
    /// Undo counts of the prepare version (`control` module docs) for the
    /// events `base..base + pc.len()` this state has applied (W5).
    pc: Vec<u32>,
}

/// The prepare version's counts as [`control::Counts`]: `pc` is indexed by
/// event index minus `base`. Every op that a control op of the state lists
/// is at or after `base` (`egwalker` module docs, "Base check", point 1),
/// so no other index is asked for.
struct PrepCounts<'a> {
    base: u32,
    pc: &'a mut Vec<u32>,
}

use crate::replay::{ReplayMetrics, Step, WalkSource};

impl control::Counts for PrepCounts<'_> {
    fn get(&self, i: u32) -> Step<u32> {
        let offset = i
            .checked_sub(self.base)
            .ok_or("prepare count: below base")?;
        self.pc
            .get(offset as usize)
            .copied()
            .ok_or("prepare count: event index")
    }
    fn set(&mut self, i: u32, value: u32) -> Step<()> {
        let offset = i
            .checked_sub(self.base)
            .ok_or("prepare count: below base")?;
        *self
            .pc
            .get_mut(offset as usize)
            .ok_or("prepare count: event index")? = value;
        Ok(())
    }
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
            left_stops: BTreeMap::new(),
            prepare: Vec::new(),
            targets: Vec::new(),
            pool: Vec::new(),
            pc: Vec::new(),
        };
        if base_len > 0 {
            w.insert_rec(
                w.seq.end(),
                Rec {
                    key: Key::Base(0),
                    len: base_len,
                    op: BASE,
                    prep: Prep::VISIBLE,
                    eff: Eff::VISIBLE,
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
    fn lookup(&self, k: Key) -> Step<Cursor> {
        let (&head, &leaf) = self
            .keymap
            .range(..=k)
            .next_back()
            .ok_or("walker lookup: no preceding record")?;
        let items = self
            .seq
            .try_leaf_items(leaf)
            .ok_or("walker lookup: leaf index")?;
        let (idx, record) = items
            .iter()
            .enumerate()
            .find(|(_, r)| r.key == head)
            .ok_or("walker lookup: missing record in leaf")?;
        if !head.covers(record.len, k) {
            return Err("walker lookup: record coverage");
        }
        Ok(Cursor {
            leaf,
            idx: u32::try_from(idx).map_err(|_| "walker lookup: leaf item index")?,
        })
    }

    /// Enumerates an open interval of a full walker. Both bounds are
    /// character numbers, so finding the interval does not scan its prefix.
    pub(super) fn order_in_slot(
        &self,
        store: &Store,
        left: Option<u32>,
        right: Option<u32>,
        out: &mut Vec<SlotRun>,
    ) {
        debug_assert_eq!(self.base, 0);
        let anchor = |number| {
            let key = Key::Char(number);
            let c = self.lookup(key).expect("slot anchor must have a record");
            let r = self.seq.get(c);
            assert!(r.eff.visible(), "slot anchor must be visible");
            (c, key.minus(r.key))
        };
        let right = right.map(anchor);
        let (mut cursor, mut start) = match left {
            Some(left) => {
                let (c, offset) = anchor(left);
                (Some(c), offset + 1)
            }
            None => (self.seq.first(), 0),
        };
        while let Some(c) = cursor {
            let r = self.seq.get(c);
            let stop = right.filter(|&(bound, _)| bound == c);
            let end = stop.map_or(r.len, |(_, offset)| offset);
            assert!(start <= end, "slot anchors must be ordered");
            if start < end {
                let Key::Char(number) = r.key else {
                    unreachable!("a full walker has no base records");
                };
                out.push(SlotRun {
                    op: store.id(r.op),
                    offset: number - store.rec(r.op).chars_start + start,
                    len: end - start,
                    visible: r.eff.visible(),
                });
            }
            if stop.is_some() {
                return;
            }
            cursor = self.seq.next(c);
            start = 0;
        }
        assert!(right.is_none(), "slot anchors must be ordered");
    }

    /// The runs between the prepare version (the older one) and the effect
    /// version (the newer one), in sequence order: one pass over the
    /// records (`since` module docs, step 3). A base record has no
    /// identity, so it is never `New` here, and with `named` never `Lost`
    /// either; either is an error.
    pub(super) fn since_runs(&self, store: &Store, named: bool) -> Step<Vec<DiffRun>> {
        let mut out: Vec<DiffRun> = Vec::new();
        for r in self.seq.iter() {
            let len = r.len;
            match (r.prep.visible(), r.eff.visible()) {
                (false, false) => {}
                (true, true) => match out.last_mut() {
                    Some(DiffRun::Same { len: n }) => *n += len,
                    _ => out.push(DiffRun::Same { len }),
                },
                (false, true) => {
                    if matches!(r.key, Key::Base(_)) {
                        return Err("text since: base character only in the newer version");
                    }
                    match out.last_mut() {
                        Some(DiffRun::New { len: n }) => *n += len,
                        _ => out.push(DiffRun::New { len }),
                    }
                }
                (true, false) => {
                    let first = match r.key {
                        Key::Base(_) if named => {
                            return Err("text since: base character lost in the named form");
                        }
                        Key::Base(_) => None,
                        Key::Char(n) => Some(CharId {
                            op: store.try_id(r.op)?,
                            offset: n
                                .checked_sub(store.try_rec(r.op)?.chars_start)
                                .ok_or("text since: character number")?,
                        }),
                    };
                    match (out.last_mut(), first) {
                        (
                            Some(DiffRun::Lost {
                                first: None,
                                len: n,
                            }),
                            None,
                        ) => *n += len,
                        (
                            Some(DiffRun::Lost {
                                first: Some(f),
                                len: n,
                            }),
                            Some(id),
                        ) if f.op == id.op && f.offset + *n == id.offset => *n += len,
                        _ => out.push(DiffRun::Lost { first, len }),
                    }
                }
            }
        }
        Ok(out)
    }

    /// Splits record `c` so that a record starts at its offset `at`, and
    /// returns that record. Precondition: `at < len`.
    fn split_before(&mut self, c: Cursor, at: u32) -> Step<Cursor> {
        if at == 0 {
            return Ok(c);
        }
        let r = *self.seq.get(c);
        if at >= r.len {
            return Err("walker split before: offset outside record");
        }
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
        Ok(self.insert_rec(after, tail))
    }

    /// Splits record `c` so that it ends after offset `at − 1`, and returns
    /// it. Precondition: `0 < at`.
    fn split_after(&mut self, c: Cursor, at: u32) -> Step<Cursor> {
        if at == 0 {
            return Err("walker split after: empty head");
        }
        if at >= self.seq.get(c).len {
            return Ok(c);
        }
        let tail = self.split_before(c, at)?;
        self.seq
            .prev(tail)
            .ok_or("walker split after: missing head")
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
    fn char_parent(&self, k: Key) -> Step<(Parent, Side)> {
        let r = self.seq.get(self.lookup(k)?);
        Ok(match k {
            _ if r.key == k => (r.parent, r.side),
            // Implicit shape inside a record.
            Key::Base(_) => (Parent::Opaque, Side::Right),
            Key::Char(n) => (Parent::Of(Key::Char(n - 1)), Side::Right),
        })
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
    /// the same records and counts, not the same node layout (module docs,
    /// "Structures").
    pub(super) fn move_to(&mut self, store: &Store, parents: &[u32]) -> Step<Moves> {
        let (retreat, advance) = diff(store, &self.prepare, parents, self.base);
        let mut edges: u64 = 0;
        // `retreat` and `advance` are descending.
        for &i in &retreat {
            edges = edges.saturating_add(self.shift(store, i, false)?);
        }
        for &i in advance.iter().rev() {
            edges = edges.saturating_add(self.shift(store, i, true)?);
        }
        self.prepare.clear();
        self.prepare.extend_from_slice(parents);
        Ok(Moves {
            retreats: retreat.len(),
            advances: advance.len(),
            edges,
        })
    }

    /// Retreats (`forward = false`) or advances (`forward = true`) event
    /// `i`, which has been applied.
    ///
    /// A primary op is never undone in the prepare version when it moves:
    /// the `Undo`s covering it follow it, so they advance after it and
    /// retreat before it. So an insert moves between [`Prep::ABSENT`] and
    /// [`Prep::VISIBLE`], and a moving delete always counts on its targets.
    /// A control op is turned on or off ([`control::propagate`]). Returns
    /// the list entries its propagation visited (0 for a primary op).
    fn shift(&mut self, store: &Store, i: u32, forward: bool) -> Step<u64> {
        use control::Counts as _;
        let r = store.try_rec(i)?;
        let mut counts = PrepCounts {
            base: self.base,
            pc: &mut self.pc,
        };
        // From a sound state neither case occurs: the prepare version gains
        // ops ancestors first and loses them descendants first, so no op
        // listing `i` is in it while `i` moves, and `i`'s count is 0. A
        // count left by an incorrect membership answer (in this call or an
        // earlier one) fails here, in release builds too.
        if counts.get(i)? != 0 {
            return Err(if r.kind.is_control() {
                "walker shift: moving control is ineffective"
            } else {
                "walker shift: moving primary is undone"
            });
        }
        match r.kind {
            Kind::Insert => {
                let range = KeyRange {
                    start: Key::Char(r.chars_start),
                    len: r.len,
                };
                self.for_each_record_in(range, |p| match (p, forward) {
                    (Prep::ABSENT, true) => Ok(Prep::VISIBLE),
                    // A delete or undo of this character in the prepare
                    // version happened after the insert, so it was
                    // retreated first (reverse topological order).
                    (Prep::VISIBLE, false) => Ok(Prep::ABSENT),
                    _ => Err("walker shift: insert prepare state"),
                })?;
            }
            Kind::Delete => self.count_targets(i, forward)?,
            Kind::Undo | Kind::Revert => {
                let list: Vec<u32> = store.try_ctl(i)?.collect();
                let (flips, edges) =
                    control::propagate(store, r.kind, &list, forward, &mut counts)?;
                self.apply_prep_flips(store, &flips)?;
                return Ok(edges);
            }
        }
        Ok(0)
    }

    /// Adds (`add`) or removes delete `d`'s contribution to the prepare
    /// delete count of its targets.
    fn count_targets(&mut self, d: u32, add: bool) -> Step<()> {
        for t in self.delete_target_slice(d)? {
            let range = self.pool[t];
            self.for_each_record_in(range, |p| {
                // The insert precedes the delete, so it is in the prepare
                // version whenever the delete is.
                if !p.ins {
                    return Err("walker count targets: insert absent");
                }
                let dels = if add {
                    p.dels
                        .checked_add(1)
                        .ok_or("walker count targets: delete count overflow")?
                } else {
                    p.dels
                        .checked_sub(1)
                        .ok_or("walker count targets: delete count underflow")?
                };
                Ok(Prep { dels, ..p })
            })?;
        }
        Ok(())
    }

    /// Applies net flips of the prepare version's undone bits to the
    /// characters: an insert's characters take the bit, and a delete's
    /// targets gain or lose its contribution. The order is irrelevant: each
    /// flip changes its own characters by a fixed amount.
    fn apply_prep_flips(&mut self, store: &Store, flips: &[Flip]) -> Step<()> {
        for f in flips {
            let r = store.try_rec(f.op)?;
            match r.kind {
                Kind::Insert => {
                    let range = KeyRange {
                        start: Key::Char(r.chars_start),
                        len: r.len,
                    };
                    self.for_each_record_in(range, |p| {
                        if !p.ins {
                            return Err("walker prepare flips: insert absent");
                        }
                        Ok(Prep {
                            undone: f.undone,
                            ..p
                        })
                    })?;
                }
                Kind::Delete => self.count_targets(f.op, !f.undone)?,
                Kind::Undo | Kind::Revert => return Err("walker prepare flips: control target"),
            }
        }
        Ok(())
    }

    /// Applies `f` to the prepare state of exactly the characters of
    /// `range`, splitting records at the range's ends and re-merging.
    fn for_each_record_in(&mut self, range: KeyRange, f: impl Fn(Prep) -> Step<Prep>) -> Step<()> {
        let end = range.start.plus(range.len);
        let mut k = range.start;
        while k < end {
            let c = self.lookup(k)?;
            let r = *self.seq.get(c);
            let prep = f(r.prep)?;
            let off = k.minus(r.key);
            let c = self.split_before(c, off)?;
            let take = end.minus(k).min(r.len - off);
            let c = self.split_after(c, take)?;
            self.seq.update(c, |r| r.prep = prep);
            self.coalesce(c);
            k = k.plus(take);
        }
        Ok(())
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
    ///
    /// `undone_e` says whether the op is undone in the effect version. Live
    /// (with `doc`) it is always `false`: nothing can cover a new op yet. A
    /// rebuild passes the replica's final value instead (`egwalker` module
    /// docs, "Rebuilds with control ops"), so that the effect state is final
    /// when the replay ends.
    ///
    /// For a delete with `doc`, returns a lower bound on the insert index of
    /// every character it targets (store module docs, `low`): exact for
    /// targets that are inserted characters or visible in the effect
    /// version, whose numbers are known; 0 if a target is a base character
    /// already hidden in the effect version. Otherwise returns 0.
    pub(super) fn apply(
        &mut self,
        store: &Store,
        i: u32,
        op: &Op,
        undone_e: bool,
        mut doc: Option<&mut Doc>,
        path: Path,
    ) -> Step<u32> {
        if doc.is_some() && undone_e {
            return Err("walker apply: live event undone");
        }
        self.start_event(i)?;
        let mut low = 0;
        match op.kind {
            Kind::Insert => {
                let c = self.integrate(store, i, op, undone_e, path)?;
                if let Some(doc) = doc.as_deref_mut() {
                    // The effect index is taken after integration.
                    let at = self.seq.prefix(c, eff_metric);
                    doc.insert(at, op.chars_start, op.len).map_err(|e| {
                        if e == "sequence locate: out of range" {
                            "walker insert: effect locate past end"
                        } else {
                            e
                        }
                    })?;
                }
            }
            Kind::Delete => {
                // Smallest target number, unless one is unknown.
                let mut min_num: Option<u32> = Some(u32::MAX);
                let mut done = 0;
                while done < op.len {
                    // Earlier targets now have a prepare delete, so the next
                    // target is again the `pos`-th visible prepare
                    // character.
                    let (c, off) = self
                        .seq
                        .locate(op.pos as usize, prep_metric)
                        .map_err(|e| {
                            if e == "sequence locate: out of range" {
                                path.delete_position(false)
                            } else {
                                e
                            }
                        })?
                        .ok_or_else(|| path.delete_position(true))?;
                    let c = self.split_before(c, to_u32(off))?;
                    let take = (op.len - done).min(self.seq.get(c).len);
                    let c = self.split_after(c, take)?;
                    let r = *self.seq.get(c);
                    if !r.prep.visible() {
                        return Err("walker delete: located record is hidden");
                    }
                    // Already hidden in the effect version (a concurrent
                    // delete, or an undo of the insert): nothing visible
                    // changes.
                    let effect_at = r.eff.visible().then(|| self.seq.prefix(c, eff_metric));
                    self.seq.update(c, |r| {
                        r.prep.dels = 1;
                        // An undone delete leaves the effect state alone
                        // (rebuilds only).
                        r.eff.deleted |= !undone_e;
                    });
                    self.pool.push(KeyRange {
                        start: r.key,
                        len: take,
                    });
                    let removed = match (doc.as_deref_mut(), effect_at) {
                        (Some(doc), Some(at)) => {
                            Some(doc.delete(at, take as usize).map_err(|e| {
                                if e == "sequence locate: out of range" {
                                    "walker delete: effect locate past end"
                                } else {
                                    e
                                }
                            })?)
                        }
                        _ => None,
                    };
                    min_num = match (r.key, removed) {
                        (Key::Char(n), _) => min_num.map(|m| m.min(n)),
                        (Key::Base(_), Some(n)) => min_num.map(|m| m.min(n)),
                        (Key::Base(_), None) => None,
                    };
                    self.coalesce(c);
                    done += take;
                }
                self.targets.push((i, self.pool.len()));
                if doc.is_some()
                    && let Some(n) = min_num
                {
                    low = store.event_of_char(n)?;
                }
            }
            Kind::Undo | Kind::Revert => return Err("walker apply: control event"),
        }
        self.prepare.clear();
        self.prepare.push(i);
        Ok(low)
    }

    fn start_event(&mut self, i: u32) -> Step<()> {
        if i.checked_sub(self.base).map(|n| n as usize) != Some(self.pc.len()) {
            return Err("walker apply: nonconsecutive event index");
        }
        self.pc.push(0);
        Ok(())
    }

    /// Applies control op `i` (of `kind`, listing `list`) at the current
    /// prepare version, which must equal `Events(event.parents)`: turns it
    /// on in the prepare version, which becomes `parents ∪ {i}`.
    ///
    /// With `effect`, the op is live: the replica has already turned it on
    /// in the effect version, and `effect` holds the net flips that gave,
    /// the replica's final undone bits and the document to update
    /// ([`Walker::apply_eff_flips`]). A rebuild passes `None`: its effect
    /// state is final already.
    ///
    /// Returns the characters shown and hidden in the effect version, and
    /// the list entries the prepare propagation visited.
    pub(super) fn apply_control(
        &mut self,
        store: &Store,
        i: u32,
        kind: Kind,
        list: &[u32],
        effect: Option<Effect<'_>>,
    ) -> Step<(usize, usize, u64)> {
        self.start_event(i)?;
        let (flips, edges) = control::propagate(
            store,
            kind,
            list,
            true,
            &mut PrepCounts {
                base: self.base,
                pc: &mut self.pc,
            },
        )?;
        self.apply_prep_flips(store, &flips)?;
        let (shown, hidden) = match effect {
            Some(effect) => self.apply_eff_flips(store, effect)?,
            None => (0, 0),
        };
        self.prepare.clear();
        self.prepare.push(i);
        Ok((shown, hidden, edges))
    }

    /// Applies the net flips of the effect version's undone bits (one live
    /// control op) to the characters, and updates the document by the net
    /// visibility change of each character.
    ///
    /// The characters concerned are those of the flipped inserts and the
    /// targets of the flipped deletes. For each, the new effect state is
    /// recomputed from the replica's final bits, not changed step by step:
    ///
    /// - `undone` is whether its insert is undone now;
    /// - for a target of a flipped delete, `deleted` is whether some delete
    ///   the state holds (all deletes since the base) that is not undone
    ///   now targets it, found by one scan of the target ranges; for any
    ///   other character it does not change.
    ///
    /// So each character changes once, by the net effect of the whole
    /// event, even when one event flips an insert and a delete of the same
    /// character (E8: undoing `abc` together with the delete of `b` leaves
    /// `b` hidden, with no change emitted for it). The document changes only
    /// where the visibility before and after differ: a delete at the
    /// character's effect index, or a [`Doc::reinsert`] there. Every step
    /// updates one record and the document together, so (I5) holds after
    /// each step and the effect indices stay right.
    ///
    /// Every flipped op is at or after `base`, and so is every character
    /// they touch (`egwalker` module docs, "Base check"), so all keys are
    /// character numbers.
    ///
    /// The deleted bits within `redo` come from the active delete ranges
    /// that meet `redo`, taken whole and merged first, then intersected with
    /// the merged `redo` by two pointers. Intersecting each delete range with
    /// `redo` separately would make one piece per pair: `m` concurrent
    /// deletes over a whole insert and `u` undone small deletes inside it
    /// give `m·u` pieces before any merge (U2 review, finding 3).
    ///
    /// Cost: `O(F log F + P log U + P' log P' + U)` plus the record updates,
    /// for `F` flipped ranges, `P` target ranges in the state, `U` ranges of
    /// flipped deletes and `P' ≤ P` active target ranges that meet them;
    /// extra space `O(F + P' + U)`.
    fn apply_eff_flips(&mut self, store: &Store, effect: Effect<'_>) -> Step<(usize, usize)> {
        let Effect { flips, undone, doc } = effect;
        // Characters whose state is recomputed, and among them the targets
        // of flipped deletes, as `(start, end)` character numbers.
        let mut touched: Vec<(u32, u32)> = Vec::new();
        let mut redo: Vec<(u32, u32)> = Vec::new();
        for f in flips {
            let r = store.try_rec(f.op)?;
            match r.kind {
                Kind::Insert => touched.push((r.chars_start, r.chars_start + r.len)),
                Kind::Delete => {
                    for i in self.delete_target_slice(f.op)? {
                        let range = self.pool[i];
                        let n = char_number(range.start)?;
                        redo.push((
                            n,
                            n.checked_add(range.len)
                                .ok_or("walker effect flips: target range overflow")?,
                        ));
                    }
                }
                Kind::Undo | Kind::Revert => return Err("walker effect flips: control target"),
            }
        }
        let redo = merge_ranges(redo);
        touched.extend_from_slice(&redo);
        let touched = merge_ranges(touched);
        // Within `redo`, the characters some delete still hides.
        let mut hidden: Vec<(u32, u32)> = Vec::new();
        if !redo.is_empty() {
            let mut active: Vec<(u32, u32)> = Vec::new();
            let mut start = 0;
            for &(d, end) in &self.targets {
                if !undone(d)? {
                    for range in self
                        .pool
                        .get(start..end)
                        .ok_or("walker effect flips: target pool bounds")?
                    {
                        // A base target is never in `redo` (its delete is
                        // never flipped), so it is skipped.
                        if let Key::Char(n) = range.start {
                            let r = (
                                n,
                                n.checked_add(range.len)
                                    .ok_or("walker effect flips: target range overflow")?,
                            );
                            if overlaps(&redo, r) {
                                active.push(r);
                            }
                        }
                    }
                }
                start = end;
            }
            hidden = intersect_merged(&merge_ranges(active), &redo);
        }
        // Elementary intervals of `touched`, split where membership in
        // `redo` or `hidden` changes.
        let mut cuts: Vec<u32> = Vec::new();
        for list in [&touched, &redo, &hidden] {
            for &(a, b) in list {
                cuts.extend([a, b]);
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut changed = (0, 0);
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if !contains(&touched, a) {
                continue;
            }
            let deleted = contains(&redo, a).then(|| contains(&hidden, a));
            let (s, h) = self.change_eff(a, b - a, deleted, undone, doc)?;
            changed = (changed.0 + s, changed.1 + h);
        }
        Ok(changed)
    }

    /// The target ranges of delete `d`, which the state has applied.
    fn delete_target_slice(&self, d: u32) -> Step<std::ops::Range<usize>> {
        let j = self
            .targets
            .binary_search_by_key(&d, |t| t.0)
            .map_err(|_| "walker delete targets: missing record")?;
        let start = if j == 0 { 0 } else { self.targets[j - 1].1 };
        let end = self.targets[j].1;
        if start >= end || end > self.pool.len() {
            return Err("walker delete targets: pool bounds");
        }
        Ok(start..end)
    }

    /// Recomputes the effect state of the characters numbered `start ..
    /// start + len`: `undone` from their insert, and `deleted` if given.
    /// Updates `doc` by each record's visibility change.
    fn change_eff(
        &mut self,
        start: u32,
        len: u32,
        deleted: Option<bool>,
        undone: &dyn Fn(u32) -> Step<bool>,
        doc: &mut Doc,
    ) -> Step<(usize, usize)> {
        let mut changed = (0, 0);
        let end = Key::Char(start + len);
        let mut k = Key::Char(start);
        while k < end {
            let c = self.lookup(k)?;
            let r = *self.seq.get(c);
            let off = k.minus(r.key);
            let c = self.split_before(c, off)?;
            let take = end.minus(k).min(r.len - off);
            let c = self.split_after(c, take)?;
            let old = r.eff;
            let new = Eff {
                undone: undone(r.op)?,
                deleted: deleted.unwrap_or(old.deleted),
            };
            // The effect index of `c` counts the records before it, so it
            // is the same before and after `c` changes.
            let at = self.seq.prefix(c, eff_metric);
            self.seq.update(c, |r| r.eff = new);
            match (old.visible(), new.visible()) {
                (true, false) => {
                    doc.delete(at, take as usize).map_err(|e| {
                        if e == "sequence locate: out of range" {
                            "walker effect delete: locate past end"
                        } else {
                            e
                        }
                    })?;
                    changed.1 += take as usize;
                }
                (false, true) => {
                    // A `Char` key: `r.op` is the insert holding it.
                    doc.reinsert(at, r.op, char_number(k)?, take).map_err(|e| {
                        if e == "sequence locate: out of range" {
                            "walker effect reinsert: locate past end"
                        } else {
                            e
                        }
                    })?;
                    changed.0 += take as usize;
                }
                _ => {}
            }
            self.coalesce(c);
            k = k.plus(take);
        }
        Ok(changed)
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
    fn integrate(
        &mut self,
        store: &Store,
        i: u32,
        op: &Op,
        undone_e: bool,
        path: Path,
    ) -> Step<Cursor> {
        let pos = op.pos as usize;
        // Left origin, and the first record of the region (L, R).
        let (left, mut cur) = if pos == 0 {
            (Parent::Root, self.seq.first())
        } else {
            let (c, off) = self
                .seq
                .locate(pos - 1, prep_metric)
                .map_err(|e| {
                    if e == "sequence locate: out of range" {
                        path.insert_position()
                    } else {
                        e
                    }
                })?
                .ok_or_else(|| path.insert_position())?;
            let off = to_u32(off);
            let left = Parent::Of(self.seq.get(c).key.plus(off));
            // Make `L` the last character of its record, so the region
            // starts right after it. If the record continues, the rest is
            // `L`'s right child (or, for base runs, the next base character).
            let c = self.split_after(c, off + 1)?;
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
                    if r.prep.ins {
                        break (Some(r.key), c);
                    }
                    region.push((c, r));
                    cur = self.seq.next(c);
                }
            }
        };

        let has_right_child = self.has_right_child(left, right)?;
        if cfg!(debug_assertions) && has_right_child != self.has_right_child_by_scan(left) {
            return Err("walker integrate: right-child oracle disagrees");
        }
        let (parent, side) = if has_right_child {
            let r = right.ok_or("walker integrate: missing right origin")?;
            (Parent::Of(r), Side::Left)
        } else {
            (left, Side::Right)
        };
        // (W6): a left child's climb continues into its parent's, so it
        // stops where the climb from `R` stops. Read before the insertion,
        // which cannot change it (tree positions never change).
        let left_stop = match parent {
            Parent::Of(r) if side == Side::Left => Some(self.climb_stop(r)),
            _ => None,
        };

        let me = CharId {
            op: op.id,
            offset: 0,
        };
        let head_id = |x: usize| -> Step<CharId> {
            let r = &region[x].1;
            let Key::Char(n) = r.key else {
                return Err("walker integrate: base record in insert region");
            };
            Ok(CharId {
                op: store.id(r.op),
                offset: n
                    .checked_sub(store.try_rec(r.op)?.chars_start)
                    .ok_or("walker integrate: character before insert")?,
            })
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
            let (a, c) = climb(x, &region, &find_in, &mut tops)?;
            let before = match side {
                Side::Right if a != parent => true,
                Side::Right => {
                    let theirs = region[c].1.right_origin;
                    if theirs == right {
                        me < head_id(c)?
                    } else {
                        // `R` is later than `c`'s origin iff that origin
                        // lies in the region.
                        theirs.is_some_and(|k| find_in(k).is_some())
                    }
                }
                Side::Left => a == parent && me < head_id(c)?,
            };
            if before {
                slot = region[x].0;
                break;
            }
        }

        let at = self.insert_rec(
            slot,
            Rec {
                key: Key::Char(op.chars_start),
                len: op.len,
                op: i,
                prep: Prep::VISIBLE,
                eff: Eff {
                    undone: undone_e,
                    deleted: false,
                },
                parent,
                side,
                right_origin: right,
            },
        );
        if let Some(stop) = left_stop {
            self.left_stops.insert(Key::Char(op.chars_start), stop);
        }
        Ok(at)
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
    ///
    /// The climb's stopping node comes from (W6) in one map lookup, so the
    /// test costs one `char_parent` whatever the length of the climb (P0,
    /// `docs/research/2026-12-02-p0-position0-replay.md`: walking it made a
    /// replay of `k` inserts at position 0 cost `O(k² log k)`).
    fn has_right_child(&self, left: Parent, right: Option<Key>) -> Step<bool> {
        let Some(r) = right else {
            // A right child would follow `L`, so a next node would exist.
            return Ok(false);
        };
        let stop = self.climb_stop(r);
        if cfg!(debug_assertions) && stop != self.climb_stop_by_walk(r)? {
            return Err("walker right child: left-stop oracle disagrees");
        }
        match self.char_parent(stop)? {
            (p, Side::Right) => Ok(p == left),
            (_, Side::Left) => Err("walker right child: left stop is left child"),
        }
    }

    /// Where the climb from `k` along left-child edges stops: the first node
    /// on it that is not a left child, `k` included (W6). Only the head of a
    /// left-child record is a left child (a record's other characters are
    /// right children of their predecessors, and a base character's parent
    /// is opaque), and those heads are exactly the keys of `left_stops`.
    fn climb_stop(&self, k: Key) -> Key {
        self.left_stops.get(&k).copied().unwrap_or(k)
    }

    /// [`Walker::climb_stop`] by walking the climb, one `char_parent` per
    /// step: the definition, kept as the oracle for (W6).
    fn climb_stop_by_walk(&self, mut k: Key) -> Step<Key> {
        loop {
            match self.char_parent(k)? {
                (_, Side::Right) => return Ok(k),
                (Parent::Of(up), Side::Left) if up < k => k = up,
                (_, Side::Left) => return Err("walker left-stop oracle: invalid parent"),
            }
        }
    }

    /// The 1a test: some record of `P` whose first character is a right
    /// child of `left`. `O(R)`; debug oracle only.
    fn has_right_child_by_scan(&self, left: Parent) -> bool {
        self.seq
            .iter()
            .any(|r| r.parent == left && r.side == Side::Right && r.prep.ins)
    }

    // -- Checks ---------------------------------------------------------------

    /// Checks (W1)–(W6), and (I2), (I3) and (I5) against a direct
    /// recomputation. `doc` must be the visible text of the effect version,
    /// which must be every applied event, and `e_count(i)` the replica's
    /// effect count of event `i` (`control` module docs). Test support
    /// only: it walks per character, and (W6) walks each left-child climb,
    /// so a left-child chain of length `h` costs `Θ(h²)` steps per check.
    pub(super) fn check(
        &self,
        store: &Store,
        doc: &Doc,
        e_count: impl Fn(u32) -> u32,
    ) -> Result<(), String> {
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
                    let e = store.event_of_char(n).map_err(str::to_owned)?;
                    let er = store.rec(e);
                    if e != r.op || n + r.len > er.chars_start + er.len {
                        return Err(format!("{:?}: record crosses its op", r.key));
                    }
                    if e < self.base {
                        return Err(format!("{:?}: inserted before the base", r.key));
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
        // (W6): one entry per left-child record, each the walked climb's stop.
        let mut lefts = 0;
        for r in self.seq.iter().filter(|r| r.side == Side::Left) {
            lefts += 1;
            let Parent::Of(up) = r.parent else {
                return Err(format!("{:?}: a left child without a parent", r.key));
            };
            let walked = self.climb_stop_by_walk(up).map_err(str::to_owned)?;
            if self.left_stops.get(&r.key) != Some(&walked) {
                return Err(format!(
                    "{:?}: left_stops {:?}, climb stops at {walked:?}",
                    r.key,
                    self.left_stops.get(&r.key)
                ));
            }
        }
        if lefts != self.left_stops.len() {
            return Err("left_stops has entries for no left-child record".into());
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
            if !r.eff.visible() {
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

        // Undo counts of P and E over the events from the base, by reverse
        // topological evaluation (`control` module docs); (W5) and the
        // replica's counts must agree with them.
        let n = u32::try_from(store.len()).expect("event indices fit in u32");
        if self.base as usize + self.pc.len() != n as usize {
            return Err("(W5): prepare counts do not cover the applied events".into());
        }
        let prepare = closure_above(store, &self.prepare, self.base);
        let in_p = |i: u32| prepare.contains(&i);
        let count_p = counts_from(store, self.base, n, in_p)?;
        let count_e = counts_from(store, self.base, n, |_| true)?;
        for i in self.base..n {
            let k = (i - self.base) as usize;
            let want = if in_p(i) { count_p[k] } else { 0 };
            if self.pc[k] != want {
                return Err(format!(
                    "(W5): event {i}: count {}, expected {want}",
                    self.pc[k]
                ));
            }
            if count_e[k] != e_count(i) {
                return Err(format!(
                    "event {i}: effect count {} from the base, {} in the replica",
                    count_e[k],
                    e_count(i)
                ));
            }
        }
        let active = |counts: &[u32], d: u32| counts[(d - self.base) as usize] == 0;

        // (I2), (I3): states agree with the prepare set, the counts and the
        // targets. key -> (active deletes in P, active deletes in E).
        let mut dels: BTreeMap<Key, (usize, usize)> = BTreeMap::new();
        let mut start = 0;
        for &(e, end) in &self.targets {
            let p = in_p(e) && active(&count_p, e);
            let a = active(&count_e, e);
            for range in &self.pool[start..end] {
                for k in 0..range.len {
                    let d = dels.entry(range.start.plus(k)).or_default();
                    d.0 += usize::from(p);
                    d.1 += usize::from(a);
                }
            }
            start = end;
        }
        for r in self.seq.iter() {
            let real = r.op != BASE;
            let inserted = !real || in_p(r.op);
            let undone_p = real && inserted && !active(&count_p, r.op);
            let undone_e = real && !active(&count_e, r.op);
            for k in 0..r.len {
                let key = r.key.plus(k);
                let (dels_p, dels_e) = dels.get(&key).copied().unwrap_or_default();
                if !inserted && dels_p > 0 {
                    return Err(format!("{key:?} deleted but not inserted in P"));
                }
                let expected_prep = Prep {
                    ins: inserted,
                    undone: undone_p,
                    dels: dels_p,
                };
                if r.prep != expected_prep {
                    return Err(format!(
                        "{key:?}: s_p {:?}, expected {expected_prep:?}",
                        r.prep
                    ));
                }
                let expected_eff = Eff {
                    undone: undone_e,
                    deleted: dels_e > 0,
                };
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

impl Walker {
    /// Checks that every delete the state holds has a `low` (store module
    /// docs) at most the insert index of each target it knows by number,
    /// and below the base if it targets a base character, whose insert is
    /// before the base. Test support.
    pub(super) fn check_delete_lows(&self, store: &Store) -> Result<(), String> {
        let mut start = 0;
        for &(d, end) in &self.targets {
            let low = store.low(d);
            for range in &self.pool[start..end] {
                let bound = match range.start {
                    Key::Char(n) => store.event_of_char(n).map_err(str::to_owned)?,
                    Key::Base(_) => self.base.saturating_sub(1),
                };
                if low > bound {
                    return Err(format!("delete {d}: low {low} above a target ({bound})"));
                }
            }
            start = end;
        }
        Ok(())
    }
}

/// The undo counts (`control` module docs) of the version `{i ∈ base..n :
/// in_version(i)}`, indexed by `i − base`, by reverse topological
/// evaluation: a control op is effective iff its count is 0 once every
/// later op has been evaluated. Errs if a control op lists an op below
/// `base`. Test support.
pub(super) fn counts_from(
    store: &Store,
    base: u32,
    n: u32,
    in_version: impl Fn(u32) -> bool,
) -> Result<Vec<u32>, String> {
    let mut count = vec![0u32; (n - base) as usize];
    for i in (base..n).rev() {
        if !in_version(i) || !store.rec(i).kind.is_control() {
            continue;
        }
        if count[(i - base) as usize] == 0 {
            for t in store.ctl(i) {
                if t < base {
                    return Err(format!("control op {i} lists {t}, below the base {base}"));
                }
                count[(t - base) as usize] += 1;
            }
        }
    }
    Ok(count)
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
            .field("prepare_counts", &self.pc)
            .finish()
    }
}

/// What [`Walker::move_to`] did: events retreated and advanced, and the
/// list entries the control ops among them visited in propagation.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moves {
    pub(super) retreats: usize,
    pub(super) advances: usize,
    pub(super) edges: u64,
}

/// What a live control op does to the effect version, for
/// [`Walker::apply_control`].
///
/// Ownership: the replica owns the undo counts and the document in separate
/// fields, so it lends the counts as a shared closure and the document as
/// `&mut` at once, while the state is borrowed from a third field.
pub(super) struct Effect<'a> {
    /// The net flips the replica's propagation returned.
    pub(super) flips: &'a [Flip],
    /// Whether op `i` is undone in the effect version, after the op.
    pub(super) undone: &'a dyn Fn(u32) -> Step<bool>,
    /// The visible text of the effect version, before the op.
    pub(super) doc: &'a mut Doc,
}

/// The character number of an inserted character's key.
fn char_number(k: Key) -> Step<u32> {
    match k {
        Key::Char(n) => Ok(n),
        Key::Base(_) => Err("walker effect flips: base character"),
    }
}

/// `ranges` (half-open) sorted by start, with overlapping or touching
/// ranges merged and empty ones dropped.
fn merge_ranges(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ if a < b => out.push((a, b)),
            _ => {}
        }
    }
    out
}

/// Whether the half-open `(a, b)` meets some range of the merged `list`.
fn overlaps(list: &[(u32, u32)], (a, b): (u32, u32)) -> bool {
    let k = list.partition_point(|r| r.1 <= a);
    list.get(k).is_some_and(|r| r.0 < b)
}

/// The intersection of two merged lists (as [`merge_ranges`] returns them),
/// merged again, in `O(|x| + |y|)` time and at most `|x| + |y|` pieces.
///
/// Two pointers: each step intersects the current pair and moves past the
/// range that ends first, which meets nothing later in the other list. The
/// pieces are ascending and disjoint, and two never touch: a piece ending
/// at `e` and the next starting at `e` would need a range of one list to
/// end at `e` and another range of the same list to start at `e`, which
/// merging excludes.
fn intersect_merged(x: &[(u32, u32)], y: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < x.len() && j < y.len() {
        let (lo, hi) = (x[i].0.max(y[j].0), x[i].1.min(y[j].1));
        if lo < hi {
            out.push((lo, hi));
        }
        if x[i].1 < y[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    debug_assert!(out.windows(2).all(|w| w[0].1 < w[1].0));
    out
}

/// Whether the merged `list` contains `x`.
fn contains(list: &[(u32, u32)], x: u32) -> bool {
    let k = list.partition_point(|r| r.1 <= x);
    list.get(k).is_some_and(|r| r.0 <= x)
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
) -> Step<(Parent, usize)> {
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
                Some(up) if k < region[cur].1.key => cur = up,
                Some(_) => return Err("walker integrate: region parent does not precede child"),
                None => break (parent, cur),
            },
            Parent::Root | Parent::Opaque => break (parent, cur),
        }
    };
    for p in path {
        tops[p] = Some(top);
    }
    Ok(top)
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
    walk_closure(store, parents, floor, || {})
}

pub(super) fn counted_closure(
    store: &Store,
    parents: &[u32],
    floor: u32,
    metrics: &mut ReplayMetrics,
    source: WalkSource,
) -> BTreeSet<u32> {
    walk_closure(store, parents, floor, || metrics.visit(source))
}

fn walk_closure(
    store: &Store,
    parents: &[u32],
    floor: u32,
    mut visit: impl FnMut(),
) -> BTreeSet<u32> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<u32> = parents.iter().copied().filter(|&p| p >= floor).collect();
    while let Some(i) = stack.pop() {
        visit();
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
    use deve_model::{ActorId, IntentId};

    fn pending(id: u64, parents: Vec<u32>, kind: Kind, pos: u32, len: u32, text: &str) -> Pending {
        Pending {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(id),
            parents,
            kind,
            pos,
            len,
            text: text.into(),
            ctl: Vec::new(),
            low: 0,
        }
    }

    fn deleted(dels: usize) -> Prep {
        Prep {
            ins: true,
            undone: false,
            dels,
        }
    }

    /// The delete count of one character, set directly to the old `u32`
    /// bound (reaching it through events would take billions of them).
    /// Advance and retreat must step across the bound without wrapping,
    /// and the character must stay hidden from position mapping until the
    /// last delete is retreated. 64-bit only: the count is a `usize`.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn delete_count_crosses_the_u32_bound() {
        let mut store = Store::default();
        store
            .push(&pending(1, vec![], Kind::Insert, 0, 1, "x"))
            .unwrap();
        store
            .push(&pending(2, vec![0], Kind::Delete, 0, 1, ""))
            .unwrap();
        let start = u32::MAX as usize;
        let mut w = Walker::new(0, 0, 8);
        w.pc = vec![0, 0];
        let at = w.seq.end();
        w.insert_rec(
            at,
            Rec {
                key: Key::Char(0),
                len: 1,
                op: 0,
                prep: deleted(start),
                eff: Eff {
                    undone: false,
                    deleted: true,
                },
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
        w.shift(&store, 1, true).unwrap();
        assert_eq!(prep(&w), deleted(start + 1));
        assert_eq!(w.prepare_len(), 0);
        w.shift(&store, 1, true).unwrap();
        assert_eq!(prep(&w), deleted(start + 2));
        for expected in [start + 1, start, start - 1] {
            w.shift(&store, 1, false).unwrap();
            assert_eq!(prep(&w), deleted(expected));
            assert_eq!(w.prepare_len(), 0, "still deleted at {expected}");
        }
        // The last retreats: 2 deletes -> 1 -> visible.
        let c = w.seq.first().unwrap();
        w.seq.update(c, |r| r.prep = deleted(2));
        w.shift(&store, 1, false).unwrap();
        assert_eq!(prep(&w), deleted(1));
        assert_eq!(w.prepare_len(), 0);
        w.shift(&store, 1, false).unwrap();
        assert_eq!(prep(&w), Prep::VISIBLE);
        assert_eq!(w.prepare_len(), 1);
    }

    /// [`intersect_merged`] and [`overlaps`] against a per-number brute
    /// force, on merged lists drawn from a fixed-seed generator.
    #[test]
    fn range_intersection_matches_brute_force() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |m: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            u32::try_from(seed % m).unwrap()
        };
        let list = |next: &mut dyn FnMut(u64) -> u32| {
            let n = next(6);
            merge_ranges(
                (0..n)
                    .map(|_| {
                        let a = next(40);
                        (a, a + next(8))
                    })
                    .collect(),
            )
        };
        let members =
            |l: &[(u32, u32)]| -> BTreeSet<u32> { l.iter().flat_map(|&(a, b)| a..b).collect() };
        for _ in 0..2_000 {
            let (x, y) = (list(&mut next), list(&mut next));
            let got = intersect_merged(&x, &y);
            let want: BTreeSet<u32> = members(&x).intersection(&members(&y)).copied().collect();
            assert_eq!(members(&got), want, "{x:?} {y:?}");
            assert_eq!(merge_ranges(got.clone()), got, "{x:?} {y:?}");
            let a = next(40);
            let r = (a, a + 1 + next(8));
            assert_eq!(
                overlaps(&x, r),
                (r.0..r.1).any(|n| members(&x).contains(&n)),
                "{x:?} {r:?}"
            );
        }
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
            store
                .push(&pending(id, parents, Kind::Insert, 0, 1, "x"))
                .unwrap();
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

    // Defensive points of the trusted replay entry (`docs/work/2-p2c.md`,
    // the text table's row "The walker's use of a past it was told
    // about"): steps no membership answer can reach from a sound prefix,
    // made fallible and tested here on hand-built inconsistent state.

    fn err<T>(r: Step<T>) -> &'static str {
        match r {
            Ok(_) => panic!("expected an error"),
            Err(e) => e,
        }
    }

    /// A walker over one record: the characters `0..len` of event 0.
    fn one_record(len: u32, prep: Prep) -> Walker {
        let mut w = Walker::new(0, 0, 8);
        w.pc = vec![0];
        let at = w.seq.end();
        w.insert_rec(
            at,
            Rec {
                key: Key::Char(0),
                len,
                op: 0,
                prep,
                eff: Eff::VISIBLE,
                parent: Parent::Root,
                side: Side::Right,
                right_origin: None,
            },
        );
        w
    }

    fn store_with(events: &[Pending]) -> Store {
        let mut store = Store::default();
        for e in events {
            store.push(e).unwrap();
        }
        store
    }

    #[test]
    fn trusted_defensive_prepare_counts_outside_the_state() {
        crate::within(20, || {
            use control::Counts as _;
            let mut pc = vec![0];
            let mut c = PrepCounts {
                base: 2,
                pc: &mut pc,
            };
            assert_eq!(err(c.get(1)), "prepare count: below base");
            assert_eq!(err(c.get(3)), "prepare count: event index");
            assert_eq!(err(c.set(1, 0)), "prepare count: below base");
            assert_eq!(err(c.set(3, 0)), "prepare count: event index");
        });
    }

    #[test]
    fn trusted_defensive_record_lookup() {
        crate::within(20, || {
            let w = Walker::new(0, 0, 8);
            assert_eq!(
                err(w.lookup(Key::Char(0))),
                "walker lookup: no preceding record"
            );
            let w = one_record(2, Prep::VISIBLE);
            assert_eq!(
                err(w.lookup(Key::Char(5))),
                "walker lookup: record coverage"
            );
            let mut w = one_record(2, Prep::VISIBLE);
            w.keymap.insert(Key::Char(0), 99);
            assert_eq!(err(w.lookup(Key::Char(1))), "walker lookup: leaf index");
            let mut w = one_record(2, Prep::VISIBLE);
            let leaf = w.keymap[&Key::Char(0)];
            w.keymap.remove(&Key::Char(0));
            w.keymap.insert(Key::Char(1), leaf);
            assert_eq!(
                err(w.lookup(Key::Char(1))),
                "walker lookup: missing record in leaf"
            );
        });
    }

    #[test]
    fn trusted_defensive_record_splits() {
        crate::within(20, || {
            let mut w = one_record(2, Prep::VISIBLE);
            let c = w.lookup(Key::Char(0)).unwrap();
            assert_eq!(
                err(w.split_before(c, 2)),
                "walker split before: offset outside record"
            );
            assert_eq!(err(w.split_after(c, 0)), "walker split after: empty head");
        });
    }

    #[test]
    fn trusted_defensive_event_numbering() {
        crate::within(20, || {
            let mut w = Walker::new(0, 0, 8);
            assert_eq!(
                err(w.start_event(1)),
                "walker apply: nonconsecutive event index"
            );
            let mut w = Walker::new(3, 0, 8);
            assert_eq!(
                err(w.start_event(2)),
                "walker apply: nonconsecutive event index"
            );
        });
    }

    /// `count_targets`'s recorded targets of a delete.
    #[test]
    fn trusted_defensive_delete_targets() {
        crate::within(20, || {
            let mut w = one_record(1, Prep::VISIBLE);
            assert_eq!(
                err(w.count_targets(1, true)),
                "walker delete targets: missing record"
            );
            w.targets.push((1, 3));
            assert_eq!(
                err(w.count_targets(1, true)),
                "walker delete targets: pool bounds"
            );
        });
    }

    /// `shift`'s insert-state step: an insert moving forward whose
    /// characters are already in the prepare version, and one moving back
    /// whose characters are not visible there.
    #[test]
    fn trusted_defensive_shift_insert_state() {
        crate::within(20, || {
            let store = store_with(&[pending(1, vec![], Kind::Insert, 0, 1, "x")]);
            let mut w = one_record(1, Prep::VISIBLE);
            assert_eq!(
                err(w.shift(&store, 0, true)),
                "walker shift: insert prepare state"
            );
            let mut w = one_record(1, Prep::ABSENT);
            assert_eq!(
                err(w.shift(&store, 0, false)),
                "walker shift: insert prepare state"
            );
            let mut w = one_record(1, deleted(1));
            assert_eq!(
                err(w.shift(&store, 0, false)),
                "walker shift: insert prepare state"
            );
        });
    }

    /// Flips name primary ops only.
    #[test]
    fn trusted_defensive_flips_of_a_control_op() {
        crate::within(20, || {
            let mut undo = pending(2, vec![0], Kind::Undo, 0, 1, "");
            undo.ctl = vec![0];
            undo.low = 0;
            let store = store_with(&[pending(1, vec![], Kind::Insert, 0, 1, "x"), undo]);
            let flips = [Flip {
                op: 1,
                undone: true,
            }];
            let mut w = one_record(1, Prep::VISIBLE);
            assert_eq!(
                err(w.apply_prep_flips(&store, &flips)),
                "walker prepare flips: control target"
            );
            let mut doc = Doc::with_capacity(8);
            let effect = Effect {
                flips: &flips,
                undone: &|_| Ok(false),
                doc: &mut doc,
            };
            assert_eq!(
                err(w.apply_eff_flips(&store, effect)),
                "walker effect flips: control target"
            );
        });
    }

    /// The effect flips of a delete whose recorded targets are missing.
    #[test]
    fn trusted_defensive_effect_flips_of_a_delete() {
        crate::within(20, || {
            let store = store_with(&[
                pending(1, vec![], Kind::Insert, 0, 1, "x"),
                pending(2, vec![0], Kind::Delete, 0, 1, ""),
            ]);
            let mut w = one_record(1, Prep::VISIBLE);
            let flips = [Flip {
                op: 1,
                undone: true,
            }];
            let mut doc = Doc::with_capacity(8);
            let effect = Effect {
                flips: &flips,
                undone: &|_| Ok(false),
                doc: &mut doc,
            };
            assert_eq!(
                err(w.apply_eff_flips(&store, effect)),
                "walker delete targets: missing record"
            );
        });
    }
}
