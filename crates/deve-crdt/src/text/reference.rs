//! FugueMax reference interpreter (work item W1, `docs/work/1a.md`).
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

use super::{TextReplica, VisibleChar};
use crate::ReplayError;
use deve_model::{ActorId, CharId, Frontier, OpId, TextEvent, TextOp};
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
/// point, tombstones included, or `end`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RightOrigin {
    /// An existing character (possibly a tombstone).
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

/// The FugueMax reference text replica.
///
/// Invariants (hold between calls to [`TextReplica::apply`]):
///
/// - `closures` has one entry per applied event: its causal closure over
///   `text_parents`, the event included. `auth_deps` are never followed.
/// - Every key of `chars` and every element of `deletes` belongs to an
///   applied insert; `left_children` and `right_children` index exactly the
///   `parent`/`side` fields of `chars`.
/// - `order` lists every key of `chars` exactly once, and equals the
///   traversal of the whole tree with right siblings sorted by the positions
///   of their right origins in `order` itself (the fixed point described in
///   the module docs).
///
/// `Clone` and `PartialEq` exist so that tests can check that a failed
/// `apply` leaves the whole state unchanged.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct ReferenceText {
    /// Causal closure of each applied event, the event included.
    closures: BTreeMap<OpId, BTreeSet<OpId>>,
    /// Every inserted character, tombstones included.
    chars: BTreeMap<CharId, CharNode>,
    /// Left children of each node. A `BTreeSet` keeps them in ascending
    /// `CharId` order, which is the left-sibling order.
    left_children: BTreeMap<Node, BTreeSet<CharId>>,
    /// Right children of each node; sorted at traversal time, because their
    /// order depends on the list order.
    right_children: BTreeMap<Node, BTreeSet<CharId>>,
    /// For each applied delete, the characters it hid at its parent version.
    deletes: BTreeMap<OpId, BTreeSet<CharId>>,
    /// The list order of every character, tombstones included.
    order: Vec<CharId>,
}

/// What `apply` will commit, computed before any mutation.
enum Effect {
    /// New nodes, in offset order.
    Insert(Vec<(CharId, CharNode)>),
    /// The characters hidden by a delete.
    Delete(BTreeSet<CharId>),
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

    /// Positions in `order`, the sort key source for right siblings.
    fn positions(order: &[CharId]) -> BTreeMap<CharId, usize> {
        order.iter().enumerate().map(|(i, &c)| (c, i)).collect()
    }

    /// Depth-first in-order traversal of the tree restricted to characters
    /// whose op satisfies `in_version`, tombstones included.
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

    /// The characters hidden by the deletes of `version`.
    fn deleted_in(&self, version: &BTreeSet<OpId>) -> BTreeSet<CharId> {
        self.deletes
            .iter()
            .filter(|(op, _)| version.contains(op))
            .flat_map(|(_, targets)| targets)
            .copied()
            .collect()
    }

    /// Checks `event` and computes its effect without changing `self`.
    ///
    /// Precedence (`1a-semantics.md` §2): `DuplicateEvent`, `MissingParent`,
    /// `EmptyOperation`, `InsertTooLong`, `OutOfRange`.
    fn prepare(&self, event: &TextEvent) -> Result<(BTreeSet<OpId>, Effect), ReplayError> {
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
        let empty = match &event.op {
            TextOp::Insert { text, .. } => text.is_empty(),
            TextOp::Delete { len, .. } => *len == 0,
            TextOp::Undo { .. } | TextOp::Revert { .. } => unreachable!("rejected in `apply`"),
        };
        if empty {
            return Err(ReplayError::EmptyOperation(event.id));
        }
        if let TextOp::Insert { text, .. } = &event.op {
            // `usize` is at most 64 bits on every supported target.
            let count = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
            if insert_too_long(count) {
                return Err(ReplayError::InsertTooLong(event.id));
            }
        }

        // V = text_parents, the version the event's positions refer to.
        let base = self.version(&event.text_parents);
        let keys = Self::positions(&self.order);
        // The traversal of tree(V), tombstones included, and its visible part.
        let all = self.traverse(&keys, |op| base.contains(&op));
        let deleted = self.deleted_in(&base);
        let visible: Vec<CharId> = all
            .iter()
            .copied()
            .filter(|c| !deleted.contains(c))
            .collect();
        let visible_len = u32::try_from(visible.len()).unwrap_or(u32::MAX);

        let effect = match &event.op {
            TextOp::Insert { pos, text } => {
                let pos_usize = *pos as usize;
                if pos_usize > visible.len() {
                    return Err(ReplayError::OutOfRange {
                        event: event.id,
                        pos: *pos,
                        len: 0,
                        visible: visible_len,
                    });
                }
                Effect::Insert(self.place(event, pos_usize, text, &all, &visible, &base))
            }
            TextOp::Delete { pos, len } => {
                // u64 arithmetic: `pos + len` cannot overflow.
                let end = u64::from(*pos) + u64::from(*len);
                if end > visible.len() as u64 {
                    return Err(ReplayError::OutOfRange {
                        event: event.id,
                        pos: *pos,
                        len: *len,
                        visible: visible_len,
                    });
                }
                // `end ≤ visible.len()`, so both casts are lossless.
                Effect::Delete(
                    visible[*pos as usize..end as usize]
                        .iter()
                        .copied()
                        .collect(),
                )
            }
            TextOp::Undo { .. } | TextOp::Revert { .. } => unreachable!("rejected in `apply`"),
        };
        let mut closure = base;
        closure.insert(event.id);
        Ok((closure, effect))
    }

    /// The new nodes of an insert of `text` at visible position `pos` of the
    /// version `base` ([F] Alg. 1 lines 21–28 with §5.3 item 1; the
    /// multi-character rule of `1a-semantics.md` §2).
    ///
    /// Preconditions: `all` is the traversal of `tree(base)` with
    /// tombstones, `visible` its visible part, `pos ≤ visible.len()`, and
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
        // tree(base) including tombstones, or `end`.
        let next_index = match left_origin {
            Node::Root => 0,
            Node::Char(c) => all.iter().position(|&x| x == c).expect("visible ⊆ all") + 1,
        };
        let right_origin = all
            .get(next_index)
            .map_or(RightOrigin::End, |&c| RightOrigin::Char(c));
        // Does leftOrigin have a right child in tree(base), tombstones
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
    /// [`ReplayError::MissingParent`] (smallest missing parent),
    /// [`ReplayError::EmptyOperation`], [`ReplayError::InsertTooLong`],
    /// [`ReplayError::OutOfRange`] (the precedence `1a-semantics.md` §2
    /// pins). All checks run before any mutation, so an error leaves `self`
    /// unchanged.
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        if !matches!(event.op, TextOp::Insert { .. } | TextOp::Delete { .. }) {
            todo!("B3: undo and revert are implemented by the B3 work items");
        }
        let (closure, effect) = self.prepare(event)?;

        // Commit. Nothing below can fail.
        self.closures.insert(event.id, closure);
        match effect {
            Effect::Delete(targets) => {
                self.deletes.insert(event.id, targets);
            }
            Effect::Insert(nodes) => {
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
            }
        }
        Ok(())
    }

    fn visible(&self) -> Vec<VisibleChar> {
        let deleted: BTreeSet<CharId> = self.deletes.values().flatten().copied().collect();
        self.order
            .iter()
            .filter(|c| !deleted.contains(c))
            .map(|&id| {
                let node = &self.chars[&id];
                VisibleChar {
                    id,
                    value: node.value,
                    author: node.author,
                }
            })
            .collect()
    }

    fn undone(&self) -> Vec<crate::UndoneOp> {
        // B3 fills this in.
        Vec::new()
    }

    fn control(&self) -> Vec<crate::ControlState> {
        // B3 fills this in.
        Vec::new()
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
