//! FugueMax reference interpreter with undo (work items W1, `docs/work/1a.md`,
//! and U1, `docs/work/1b-b3.md`).
//!
//! Written for obviousness, not speed: it is the oracle the optimized
//! replay is compared against. It interprets `docs/work/1a-semantics.md`
//! §2, which is [F] Algorithm 1 (Weidner and Kleppmann, arXiv 2305.00583v3,
//! p. 5) with the FugueMax changes of [F] §5.3 (p. 8).
//!
//! # Model
//!
//! Every inserted character is a node of one tree under a virtual root. A
//! node records its parent and its side; a right child also records its
//! right origin (a character or `end`). The list order is the depth-first
//! in-order traversal (left children, the node, right children), tombstones
//! included. Left siblings go by ascending [`CharId`]; right siblings by
//! right origin in reverse list order (`end` after every character), ties
//! by ascending [`CharId`].
//!
//! # Breaking the circularity of the sibling order
//!
//! The right-sibling order refers to the list order, which is itself defined
//! by the traversal. The interpreter resolves this the way [F] §5.3 item 2
//! does: it keeps the current list order and, when new nodes arrive, sorts
//! right siblings by the position of their right origins in the *previous*
//! list order. That is sound because of two facts:
//!
//! - **Right origins are older.** A new node's right origin belongs to the
//!   version its event was interpreted at (character `k ≥ 1` of an insert
//!   reuses character 0's), so it was applied before the event and is in
//!   the previous order. A node's tree *parent* need not be: character
//!   `k ≥ 1` hangs under character `k − 1` of the same insert. That is
//!   harmless, because sort keys use right origins only, never parents.
//!   (The key lookup in `traverse` panics on a right origin missing from
//!   the previous order.)
//! - **Stability.** Adding a node as a new leaf of the tree inserts it into
//!   one sibling list and leaves the relative traversal order of every other
//!   node unchanged, provided the sibling keys of the old nodes are unchanged.
//!   They are, by induction: the keys compare old right origins, whose order
//!   is the previous order. `apply` debug-asserts stability and the fixed
//!   point below after every insert.
//!
//! So the list order is a fixed point: `order = traverse(keys(order))`.
//!
//! **Uniqueness**, by induction on the number of characters. Let `O` be any
//! fixed point for the tree of an applied event set. Take an event `e` that
//! no other applied event has in its causal past, and `c` its last
//! character. Then:
//!
//! - `c` is a leaf: a child of `c` would name `c` as its left or right origin,
//!   so its event would have `e` in its past, or it would be a later
//!   character of `e`; neither exists.
//! - no character uses `c` as its right origin: right origins are older than
//!   their event, and the characters of `e` share character 0's right origin.
//!
//! So removing `c` changes no other node's sort key, and `O` without `c` is
//! a fixed point of the tree without `c`, which holds the characters of an
//! older applied set (`e`'s first characters count as one-by-one inserts,
//! `1a-semantics.md` §2). By induction that fixed point is unique, and `c`'s
//! place in `O` is then determined by keys taken from it alone (its right
//! origin and its siblings' right origins are older). Hence `O` is unique,
//! and the order depends only on the set of applied events, not on their
//! delivery order.
//!
//! # Version views
//!
//! `tree(V)` is the tree restricted to characters inserted by events in the
//! version `V`. `V` is causally closed and every node's parent is causally
//! older, so `V` is closed under tree ancestors: skipping a node outside `V`
//! together with its subtree is the same as dropping exactly the nodes
//! outside `V`. Traversing `tree(V)` therefore gives the global list order
//! restricted to `V`.
//!
//! # Undo (work item U1, `docs/work/1b-b3.md`)
//!
//! Interprets `docs/work/1b-undo.md` §2–§3.2 under rules v1: the undo
//! horizon is always empty (D31), so no op is ever frozen and a control op
//! is effective for all of its reach or for none.
//!
//! The replica stores only facts fixed when an event is applied: each op's
//! causal closure, intent key and payload, and each delete's targets.
//! Everything else is a pure function of a version `V`, recomputed from
//! scratch on every query ([`UndoView`]):
//!
//! - **Covering.** An `Undo u` covers the primary ops `o` (inserts and
//!   deletes) with `key(o) = u.target` and `o` in `u`'s replay past. Control
//!   ops are never covered, even when their intent key matches.
//! - **Effectiveness at `V`.** A control op `c ∈ V` is effective iff no
//!   effective `Revert r ∈ V` lists `c`. It is evaluated in reverse
//!   topological order of the control ops of `V`, taken as descending size
//!   of their causal closure: if `r` lists `c`, then `c` lies in `r`'s
//!   replay past, so `closure(c) ⊊ closure(r)` and `r` comes first. Every
//!   `Revert` that can list `c` is therefore decided before `c`, and the
//!   result is unique (spec §2). Ties are between unrelated ops and do not
//!   matter.
//! - **Undone at `V`.** A primary op is undone iff an effective `Undo` in `V`
//!   covers it.
//! - **Visible at `V`** (§3.1). A character is visible iff its insert is in
//!   `V`, that insert is not undone at `V`, and no delete in `V` that is not
//!   undone at `V` targets it.
//!
//! **Delete targets** are fixed once, when the delete is applied: the
//! characters visible at its parent version, with visibility at that version
//! undo-aware (§3.1). **Positions** (§3.2) are interpreted at the event's
//! parent version against that same visibility, while the right origin and
//! the right-child test count every node of `tree(V)`, whether it is hidden
//! by a delete or by an undone insert. Control ops never touch the tree or
//! the list order (U4), so the fixed-point argument above is unchanged: the
//! list order still depends only on the inserts.
//!
//! The compared outputs ([`TextReplica::visible`], [`TextReplica::undone`],
//! [`TextReplica::control`]) are taken at the version holding every applied
//! event; positions, delete targets and validity only ever use the event's
//! parent version, so ops outside that version never influence them.

use super::{TextReplica, VisibleChar};
use crate::{ControlState, ReplayError, UndoneOp};
use deve_model::{ActorId, CharId, Frontier, IntentKey, OpId, TextEvent, TextOp};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// A position in the tree: the virtual root or a character node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Node {
    /// The virtual root ([F] Alg. 1 line 10, `root`). It has only right
    /// children and is never visible.
    Root,
    /// A character node.
    Char(CharId),
}

/// A right origin ([F] §5.1): the character that followed the insertion
/// point, invisible characters included, or `end`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RightOrigin {
    /// An existing character (possibly invisible).
    Char(CharId),
    /// The end of the list. Sorts after every character.
    End,
}

/// Which side of its parent a node hangs on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    /// A left child ([F] Alg. 1 line 28). Carries no right origin.
    Left,
    /// A right child ([F] Alg. 1 line 26) with its right origin ([F] §5.3
    /// item 1).
    Right(RightOrigin),
}

/// One character node of the tree.
#[derive(Clone, PartialEq, Eq, Debug)]
struct CharNode {
    /// The character.
    value: char,
    /// The author of the inserting event.
    author: ActorId,
    /// The parent: the root or a character applied before this one.
    parent: Node,
    /// The side of `parent` this node hangs on.
    side: Side,
}

/// What an applied op is, as far as undo state needs to know.
///
/// The control payloads are owned copies of the event's: `apply` only
/// borrows the event, and the replica must keep its history after the call.
#[derive(Clone, PartialEq, Eq, Debug)]
enum OpKind {
    /// An insert; its characters are in [`ReferenceText::chars`].
    Insert,
    /// A delete, with the characters visible in `[pos, pos + len)` at its
    /// parent version: `targets(d)` of spec §3.1, fixed once.
    Delete(BTreeSet<CharId>),
    /// `Undo { target }`.
    Undo(IntentKey),
    /// `Revert { targets }`: strictly ascending control ops of its replay
    /// past (checked before it was applied).
    Revert(Vec<OpId>),
}

impl OpKind {
    /// Whether this is a primary op (insert or delete).
    fn is_primary(&self) -> bool {
        matches!(self, Self::Insert | Self::Delete(_))
    }
}

/// One applied op.
#[derive(Clone, PartialEq, Eq, Debug)]
struct OpRecord {
    /// `(author, intent)` of the event.
    key: IntentKey,
    /// What it does.
    kind: OpKind,
}

/// The FugueMax reference text replica.
///
/// Invariants (hold between calls to [`TextReplica::apply`]):
///
/// - `closures` and `ops` have the same keys: the applied events. Each
///   closure is the event's causal closure over `text_parents`, the event
///   included; `auth_deps` are never followed.
/// - A `Delete` record's targets are characters of applied inserts in that
///   delete's closure. A `Revert` record's targets are strictly ascending
///   control ops in its closure, other than itself. An `Undo` record covers
///   at least one primary op of its closure.
/// - Every key of `chars` belongs to an applied insert; `left_children` and
///   `right_children` index exactly the `parent`/`side` fields of `chars`.
/// - `order` lists every key of `chars` exactly once, and equals the
///   traversal of the whole tree with right siblings sorted by the positions
///   of their right origins in `order` itself (the fixed point described in
///   the module docs).
///
/// No undo state is cached: it is derived per version by [`UndoView`].
///
/// `Clone` and `PartialEq` exist so that tests can check that a failed
/// `apply` leaves the whole state unchanged.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct ReferenceText {
    /// Causal closure of each applied event, the event included.
    closures: BTreeMap<OpId, BTreeSet<OpId>>,
    /// Intent key and payload of each applied event.
    ops: BTreeMap<OpId, OpRecord>,
    /// Every inserted character, invisible ones included.
    chars: BTreeMap<CharId, CharNode>,
    /// Left children of each node. A `BTreeSet` keeps them in ascending
    /// `CharId` order, which is the left-sibling order.
    left_children: BTreeMap<Node, BTreeSet<CharId>>,
    /// Right children of each node; sorted at traversal time, because their
    /// order depends on the list order.
    right_children: BTreeMap<Node, BTreeSet<CharId>>,
    /// The list order of every character, invisible ones included.
    order: Vec<CharId>,
}

#[cfg(all(test, feature = "testkit"))]
#[path = "reference/slot_tests.rs"]
mod slot_tests;

#[cfg(all(test, feature = "testkit"))]
#[path = "reference/since_tests.rs"]
mod since_tests;

/// The undo state of one version `V` (spec §2–§3.1), derived from scratch.
///
/// Invariants: `effective` holds exactly the control ops of `V` that no
/// effective `Revert` of `V` lists; `undone` maps exactly the primary ops of
/// `V` that some effective `Undo` covers to the set of those `Undo`s (never
/// empty); `deleted` is the union of the targets of the deletes of `V` that
/// are not undone.
struct UndoView<'a> {
    /// The version itself.
    version: &'a BTreeSet<OpId>,
    /// Effective control ops of `V`.
    effective: BTreeSet<OpId>,
    /// Undone primary ops of `V`, each with the effective `Undo`s covering
    /// it.
    undone: BTreeMap<OpId, BTreeSet<OpId>>,
    /// Characters hidden by an active (not undone) delete of `V`.
    deleted: BTreeSet<CharId>,
}

impl UndoView<'_> {
    /// Visibility at `V` (spec §3.1): the insert is in `V`, it is not
    /// undone at `V`, and no active delete of `V` targets the character.
    fn is_visible(&self, c: CharId) -> bool {
        self.version.contains(&c.op)
            && !self.undone.contains_key(&c.op)
            && !self.deleted.contains(&c)
    }
}

/// What `apply` will commit, computed before any mutation.
struct Prepared {
    /// The event's causal closure, the event included.
    closure: BTreeSet<OpId>,
    /// The record to store.
    kind: OpKind,
    /// New tree nodes, in offset order; empty unless the event inserts.
    nodes: Vec<(CharId, CharNode)>,
}

impl ReferenceText {
    /// The version named by `frontier`: the union of the closures of its
    /// ops.
    ///
    /// Precondition: every op in `frontier` has been applied.
    fn version(&self, frontier: &Frontier) -> BTreeSet<OpId> {
        frontier
            .iter()
            .flat_map(|op| &self.closures[op])
            .copied()
            .collect()
    }

    /// The version holding every applied event.
    fn everything(&self) -> BTreeSet<OpId> {
        self.closures.keys().copied().collect()
    }

    /// The primary ops of `past` whose intent key is `target`: what an
    /// `Undo` of `target` with replay past `past` covers (spec §1). Control
    /// ops are skipped even when their key matches (§2).
    ///
    /// Precondition: every op of `past` has been applied.
    fn covered(&self, past: &BTreeSet<OpId>, target: IntentKey) -> BTreeSet<OpId> {
        past.iter()
            .copied()
            .filter(|o| {
                let record = &self.ops[o];
                record.kind.is_primary() && record.key == target
            })
            .collect()
    }

    /// The primary ops an applied `Undo` covers. Its closure contains the
    /// `Undo` itself, which `covered` skips as a control op.
    fn covers_of(&self, undo: OpId, target: IntentKey) -> BTreeSet<OpId> {
        self.covered(&self.closures[&undo], target)
    }

    /// `reach(c)` (spec U9): for an `Undo`, the primary ops it covers; for a
    /// `Revert`, the union of the reaches of its targets, followed through
    /// `Revert` chains.
    ///
    /// Precondition: `c` is an applied control op.
    fn reach(&self, c: OpId) -> BTreeSet<OpId> {
        let mut reach = BTreeSet::new();
        // A worklist rather than recursion: chains can be long. Targets are
        // strictly older, so the walk terminates; `seen` only avoids
        // revisiting shared targets.
        let mut seen = BTreeSet::new();
        let mut stack = vec![c];
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            match &self.ops[&c].kind {
                OpKind::Undo(target) => reach.extend(self.covers_of(c, *target)),
                OpKind::Revert(targets) => stack.extend(targets.iter().copied()),
                OpKind::Insert | OpKind::Delete(_) => {
                    unreachable!("revert targets are control ops (checked at apply)")
                }
            }
        }
        reach
    }

    /// The undo state of `version` (spec §2–§3.1).
    ///
    /// Precondition: `version` is a causally closed set of applied ops.
    fn undo_view<'a>(&self, version: &'a BTreeSet<OpId>) -> UndoView<'a> {
        // Reverse topological order of the control ops of V: descending
        // closure size (module docs, "Effectiveness at V").
        let mut controls: Vec<OpId> = version
            .iter()
            .copied()
            .filter(|c| !self.ops[c].kind.is_primary())
            .collect();
        controls.sort_by_key(|c| (Reverse(self.closures[c].len()), *c));

        let lists = |r: &OpId, c: OpId| matches!(&self.ops[r].kind, OpKind::Revert(targets) if targets.contains(&c));
        let mut effective = BTreeSet::new();
        let mut decided = BTreeSet::new();
        for &c in &controls {
            debug_assert!(
                version.iter().all(|r| !lists(r, c) || decided.contains(r)),
                "every Revert listing {c:?} is decided before it"
            );
            let cancelled = version.iter().any(|r| effective.contains(r) && lists(r, c));
            if !cancelled {
                effective.insert(c);
            }
            decided.insert(c);
        }

        let mut undone: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        for &u in &effective {
            if let OpKind::Undo(target) = self.ops[&u].kind {
                // covers(u) ⊆ closure(u) ⊆ V.
                for o in self.covers_of(u, target) {
                    undone.entry(o).or_default().insert(u);
                }
            }
        }

        let deleted = version
            .iter()
            .filter(|d| !undone.contains_key(d))
            .filter_map(|d| match &self.ops[d].kind {
                OpKind::Delete(targets) => Some(targets),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();

        UndoView {
            version,
            effective,
            undone,
            deleted,
        }
    }

    /// Positions in `order`, the sort key source for right siblings.
    fn positions(order: &[CharId]) -> BTreeMap<CharId, usize> {
        order.iter().enumerate().map(|(i, &c)| (c, i)).collect()
    }

    /// Depth-first in-order traversal of the tree restricted to characters
    /// whose op satisfies `in_version`, invisible characters included.
    ///
    /// Precondition: `in_version` names a set closed under tree ancestors
    /// (a causally closed version is), and every right origin of a node it
    /// keeps is a key of `keys`. Right siblings are sorted by
    /// `(Reverse(position of right origin), CharId)`, `end` taking the
    /// greatest position.
    ///
    /// An explicit stack instead of recursion: a typed run of `n` characters
    /// is a chain of `n` right children, and recursion depth would be `n`.
    fn traverse(
        &self,
        keys: &BTreeMap<CharId, usize>,
        in_version: impl Fn(OpId) -> bool,
    ) -> Vec<CharId> {
        enum Visit {
            /// Visit the node's left children, the node, its right children.
            Expand(Node),
            /// Output the character.
            Emit(CharId),
        }
        let rank = |origin: RightOrigin| match origin {
            RightOrigin::Char(c) => keys[&c],
            RightOrigin::End => usize::MAX,
        };

        let mut out = Vec::with_capacity(self.chars.len());
        let mut stack = vec![Visit::Expand(Node::Root)];
        while let Some(visit) = stack.pop() {
            let node = match visit {
                Visit::Emit(c) => {
                    out.push(c);
                    continue;
                }
                Visit::Expand(node) => node,
            };
            // The stack is LIFO, so push in reverse of the visiting order:
            // right children (last first), the node, left children.
            let mut right: Vec<CharId> = self
                .right_children
                .get(&node)
                .into_iter()
                .flatten()
                .copied()
                .filter(|c| in_version(c.op))
                .collect();
            right.sort_by_key(|c| {
                let Side::Right(origin) = self.chars[c].side else {
                    unreachable!("right_children holds right children only")
                };
                (Reverse(rank(origin)), *c)
            });
            stack.extend(
                right
                    .into_iter()
                    .rev()
                    .map(|c| Visit::Expand(Node::Char(c))),
            );
            if let Node::Char(c) = node {
                stack.push(Visit::Emit(c));
            }
            let left = self.left_children.get(&node).into_iter().flatten();
            stack.extend(
                left.rev()
                    .copied()
                    .filter(|c| in_version(c.op))
                    .map(|c| Visit::Expand(Node::Char(c))),
            );
        }
        out
    }

    /// Checks `event` and computes its effect without changing `self`.
    ///
    /// Precedence (`1a-semantics.md` §2, `1b-b3.md` U0): `DuplicateEvent`,
    /// `MissingParent`, then for primary ops `EmptyOperation`,
    /// `InsertTooLong`, `OutOfRange`, and for control ops `EmptyUndo` or
    /// `InvalidRevert` (each control op has only one possible shape error).
    fn prepare(&self, event: &TextEvent) -> Result<Prepared, ReplayError> {
        if self.closures.contains_key(&event.id) {
            return Err(ReplayError::DuplicateEvent(event.id));
        }
        // `Frontier` iterates in ascending order, so this is the smallest
        // missing parent.
        if let Some(&parent) = event
            .text_parents
            .iter()
            .find(|p| !self.closures.contains_key(p))
        {
            return Err(ReplayError::MissingParent {
                event: event.id,
                parent,
            });
        }
        // V = text_parents: the version positions refer to, and the replay
        // past of the event.
        let base = self.version(&event.text_parents);

        let (kind, nodes) = match &event.op {
            TextOp::Insert { pos, text } => {
                if text.is_empty() {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                // `usize` is at most 64 bits on every supported target.
                let count = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
                if insert_too_long(count) {
                    return Err(ReplayError::InsertTooLong(event.id));
                }
                let (all, visible) = self.traversal_at(&base);
                let pos_usize = *pos as usize;
                if pos_usize > visible.len() {
                    return Err(ReplayError::OutOfRange {
                        event: event.id,
                        pos: *pos,
                        len: 0,
                        visible: u32::try_from(visible.len()).unwrap_or(u32::MAX),
                    });
                }
                let nodes = self.place(event, pos_usize, text, &all, &visible, &base);
                (OpKind::Insert, nodes)
            }
            TextOp::Delete { pos, len } => {
                if *len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                let (_, visible) = self.traversal_at(&base);
                // u64 arithmetic: `pos + len` cannot overflow.
                let end = u64::from(*pos) + u64::from(*len);
                if end > visible.len() as u64 {
                    return Err(ReplayError::OutOfRange {
                        event: event.id,
                        pos: *pos,
                        len: *len,
                        visible: u32::try_from(visible.len()).unwrap_or(u32::MAX),
                    });
                }
                // `end ≤ visible.len()`, so both casts are lossless.
                let targets = visible[*pos as usize..end as usize]
                    .iter()
                    .copied()
                    .collect();
                (OpKind::Delete(targets), Vec::new())
            }
            TextOp::Undo { target } => {
                // V1: it must cover at least one primary op of its replay
                // past. (With an empty horizon nothing is frozen.)
                if self.covered(&base, *target).is_empty() {
                    return Err(ReplayError::EmptyUndo(event.id));
                }
                (OpKind::Undo(*target), Vec::new())
            }
            TextOp::Revert { targets } => {
                // V1: one or more distinct control ops of its replay past,
                // listed strictly ascending (format §10). A target outside
                // `base` (never applied, or on a sibling branch) and a
                // primary-op target are both shape errors. Its reach is
                // then non-empty, because every `Undo` covers some op, and
                // with an empty horizon none of it is frozen, so the
                // "entirely frozen" rule never fires under rules v1.
                let valid = !targets.is_empty()
                    && targets.windows(2).all(|w| w[0] < w[1])
                    && targets
                        .iter()
                        .all(|t| base.contains(t) && !self.ops[t].kind.is_primary());
                if !valid {
                    return Err(ReplayError::InvalidRevert(event.id));
                }
                (OpKind::Revert(targets.clone()), Vec::new())
            }
        };
        let mut closure = base;
        closure.insert(event.id);
        Ok(Prepared {
            closure,
            kind,
            nodes,
        })
    }

    /// The traversal of `tree(base)`, invisible characters included, and its
    /// visible part under the undo-aware visibility of `base` (§3.1–§3.2).
    ///
    /// Precondition: `base` is a causally closed set of applied ops.
    fn traversal_at(&self, base: &BTreeSet<OpId>) -> (Vec<CharId>, Vec<CharId>) {
        let keys = Self::positions(&self.order);
        let all = self.traverse(&keys, |op| base.contains(&op));
        let view = self.undo_view(base);
        let visible = all
            .iter()
            .copied()
            .filter(|&c| view.is_visible(c))
            .collect();
        (all, visible)
    }

    /// The new nodes of an insert of `text` at visible position `pos` of the
    /// version `base` ([F] Alg. 1 lines 21–28 with §5.3 item 1; the
    /// multi-character rule of `1a-semantics.md` §2; undo spec §3.2).
    ///
    /// Preconditions: `all` is the traversal of `tree(base)` with every
    /// invisible node, `visible` its visible part, `pos ≤ visible.len()`, and
    /// `text` is non-empty with at most `u32::MAX` characters.
    fn place(
        &self,
        event: &TextEvent,
        pos: usize,
        text: &str,
        all: &[CharId],
        visible: &[CharId],
        base: &BTreeSet<OpId>,
    ) -> Vec<(CharId, CharNode)> {
        // leftOrigin: the (pos−1)-th visible character, or the root.
        let left_origin = match pos {
            0 => Node::Root,
            _ => Node::Char(visible[pos - 1]),
        };
        // rightOrigin: the node after leftOrigin in the traversal of
        // tree(base), counting every invisible node (deleted or undone), or
        // `end`.
        let next_index = match left_origin {
            Node::Root => 0,
            Node::Char(c) => all.iter().position(|&x| x == c).expect("visible ⊆ all") + 1,
        };
        let right_origin = all
            .get(next_index)
            .map_or(RightOrigin::End, |&c| RightOrigin::Char(c));
        // Does leftOrigin have a right child in tree(base), invisible ones
        // included? Children outside `base` are concurrent and do not count.
        let has_right_child = self
            .right_children
            .get(&left_origin)
            .is_some_and(|cs| cs.iter().any(|c| base.contains(&c.op)));
        let (parent, side) = if has_right_child {
            // leftOrigin has a right child, so the next node in the traversal
            // lies in leftOrigin's right subtree: it exists, and it has no
            // left child in tree(base) ([F] proof of Thm. 1, p. 6).
            let RightOrigin::Char(r) = right_origin else {
                unreachable!("a node with a right child is followed by a node")
            };
            (Node::Char(r), Side::Left)
        } else {
            (left_origin, Side::Right(right_origin))
        };

        let mut nodes = Vec::new();
        for (k, value) in text.chars().enumerate() {
            let id = CharId {
                op: event.id,
                // `prepare` rejected inserts of more than u32::MAX
                // characters, so `k < u32::MAX`.
                offset: u32::try_from(k).expect("bounded by insert_too_long"),
            };
            let (parent, side) = match nodes.last() {
                // Character 0 follows the insert rule.
                None => (parent, side),
                // Character k ≥ 1: the right child of character k−1, with
                // character 0's right origin.
                Some((prev, _)) => (Node::Char(*prev), Side::Right(right_origin)),
            };
            nodes.push((
                id,
                CharNode {
                    value,
                    author: event.author,
                    parent,
                    side,
                },
            ));
        }
        nodes
    }
}

impl TextReplica for ReferenceText {
    /// Interprets `event` at the version its `text_parents` name and adds it.
    ///
    /// Checks, in this order: [`ReplayError::DuplicateEvent`],
    /// [`ReplayError::MissingParent`] (smallest missing parent), then
    /// [`ReplayError::EmptyOperation`], [`ReplayError::InsertTooLong`],
    /// [`ReplayError::OutOfRange`] for inserts and deletes, or
    /// [`ReplayError::EmptyUndo`] / [`ReplayError::InvalidRevert`] for
    /// control ops. All checks run before any mutation, so an error leaves
    /// `self` unchanged.
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        let Prepared {
            closure,
            kind,
            nodes,
        } = self.prepare(event)?;

        // Commit. Nothing below can fail.
        self.closures.insert(event.id, closure);
        let key = IntentKey {
            author: event.author,
            intent: event.intent,
        };
        self.ops.insert(event.id, OpRecord { key, kind });
        if nodes.is_empty() {
            // Deletes and control ops leave the tree and the list order
            // alone (U4).
            return Ok(());
        }
        for (id, node) in nodes {
            let index = match node.side {
                Side::Left => &mut self.left_children,
                Side::Right(_) => &mut self.right_children,
            };
            index.entry(node.parent).or_default().insert(id);
            self.chars.insert(id, node);
        }
        // The new nodes' right origins are old, so the previous order
        // provides every key (module docs).
        let keys = Self::positions(&self.order);
        let order = self.traverse(&keys, |_| true);
        debug_assert!(
            is_subsequence(&self.order, &order),
            "stability: adding nodes keeps the order of old nodes"
        );
        debug_assert_eq!(
            self.traverse(&Self::positions(&order), |_| true),
            order,
            "the list order is a fixed point of the traversal"
        );
        self.order = order;
        Ok(())
    }

    fn visible(&self) -> Vec<VisibleChar> {
        let everything = self.everything();
        let view = self.undo_view(&everything);
        self.order
            .iter()
            .copied()
            .filter(|&c| view.is_visible(c))
            .map(|id| {
                let node = &self.chars[&id];
                VisibleChar {
                    id,
                    value: node.value,
                    author: node.author,
                }
            })
            .collect()
    }

    fn undone(&self) -> Vec<UndoneOp> {
        let everything = self.everything();
        // `BTreeMap` and `BTreeSet` iterate ascending, as U9 requires.
        self.undo_view(&everything)
            .undone
            .into_iter()
            .map(|(op, by)| UndoneOp {
                op,
                covered_by: by.into_iter().collect(),
            })
            .collect()
    }

    fn control(&self) -> Vec<ControlState> {
        let everything = self.everything();
        let view = self.undo_view(&everything);
        self.ops
            .iter()
            .filter(|(_, record)| !record.kind.is_primary())
            .map(|(&id, record)| ControlState {
                id,
                author: record.key.author,
                // Rules v1: effective for all of its reach, or for none.
                effective_on: if view.effective.contains(&id) {
                    self.reach(id).into_iter().collect()
                } else {
                    Vec::new()
                },
            })
            .collect()
    }
}

/// Whether an insert of `count` characters exceeds the `CharId` offset
/// range: offsets are `u32` and the semantics allow at most `u32::MAX`
/// characters per insert (`1a-semantics.md` §2). A pure function of the
/// count, so the bound is testable without allocating a huge string.
fn insert_too_long(count: u64) -> bool {
    count > u64::from(u32::MAX)
}

/// Whether `small` is a subsequence of `big` (used by a debug assertion).
fn is_subsequence(small: &[CharId], big: &[CharId]) -> bool {
    let mut rest = big.iter();
    small.iter().all(|c| rest.any(|b| b == c))
}

#[cfg(test)]
mod tests {
    use super::insert_too_long;

    #[test]
    fn insert_length_bound() {
        assert!(!insert_too_long(1));
        assert!(!insert_too_long(u64::from(u32::MAX) - 1));
        assert!(!insert_too_long(u64::from(u32::MAX)));
        assert!(insert_too_long(u64::from(u32::MAX) + 1));
        assert!(insert_too_long(u64::MAX));
    }
}
