//! Tests for the FugueMax reference interpreter (W1, `docs/work/1a.md`).
//! Owned by W1.
//!
//! - the paper fixtures in every causal delivery order;
//! - every error case, with the replica unchanged afterwards;
//! - a fixed-seed `proptest` over random multi-replica histories, checking
//!   convergence across random causal delivery orders and that every event
//!   does to its parent version exactly what a plain splice would;
//! - an independent oracle, [`OracleText`], built from the alternative
//!   characterization of FugueMax's order at the end of [F] §5.5 (pp. 10–11)
//!   rather than from the tree, compared with the interpreter on the
//!   fixtures and on the `proptest` histories.

mod common;

use common::text_fixtures::{actor, ch, del, ins};
use common::undo_fixtures as uf;
use deve_crdt::ReplayError;
use deve_crdt::testkit::delivery_orders;
use deve_crdt::text::{ReferenceText, TextReplica, VisibleChar, replay, to_string};
use deve_model::{ActorId, CharId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use proptest::prelude::*;
use proptest::sample::Index;
use proptest::test_runner::{Config, FileFailurePersistence, RngSeed};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

#[test]
fn fixtures_in_every_delivery_order() {
    common::text_fixtures::check_text_fixtures::<ReferenceText>(10_000);
}

#[test]
fn oracle_passes_the_fixtures_in_every_delivery_order() {
    common::text_fixtures::check_text_fixtures::<OracleText>(10_000);
}

fn replica_of(events: &[TextEvent]) -> ReferenceText {
    let mut r = ReferenceText::default();
    for e in events {
        r.apply(e).unwrap_or_else(|err| panic!("{:?}: {err}", e.id));
    }
    r
}

fn text_of<R: TextReplica>(r: &R) -> String {
    to_string(&r.visible())
}

// ---------------------------------------------------------------------------
// Errors: each case, and the replica unchanged afterwards
// ---------------------------------------------------------------------------

/// Applies `bad` to a replica built from `history`, checks the error, that
/// the whole state is unchanged, and that the rejected ID is still free:
/// a corrected event with the same ID applies afterwards.
fn check_rejected(history: &[TextEvent], bad: &TextEvent, want: ReplayError, fixed: &TextEvent) {
    let mut r = replica_of(history);
    let before = r.clone();
    assert_eq!(r.apply(bad), Err(want));
    assert_eq!(r, before, "a failed apply leaves the state unchanged");
    assert_eq!(r.visible(), before.visible());
    assert_eq!(fixed.id, bad.id);
    r.apply(fixed).expect("the rejected id was not recorded");
}

fn base() -> Vec<TextEvent> {
    vec![ins(1, 1, &[], 0, "abc"), del(2, 1, &[1], 1, 1)]
}

#[test]
fn duplicate_event_is_rejected() {
    let mut r = replica_of(&base());
    let before = r.clone();
    let again = del(2, 1, &[1], 0, 1);
    assert_eq!(
        r.apply(&again),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(2)))
    );
    assert_eq!(r, before);
    // A duplicate is reported even when its own parents are missing.
    let again = ins(1, 1, &[77], 0, "z");
    assert_eq!(
        r.apply(&again),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(1)))
    );
    assert_eq!(r, before);
}

#[test]
fn missing_parent_names_the_smallest_missing_parent() {
    check_rejected(
        &base(),
        &ins(9, 1, &[2, 8, 5], 0, "x"),
        ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(5),
        },
        &ins(9, 1, &[2], 0, "x"),
    );
    // An event naming itself as a parent is missing that parent.
    check_rejected(
        &base(),
        &ins(9, 1, &[9], 0, "x"),
        ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(9),
        },
        &ins(9, 1, &[1], 0, "x"),
    );
}

#[test]
fn empty_operations_are_rejected() {
    check_rejected(
        &base(),
        &ins(9, 1, &[2], 0, ""),
        ReplayError::EmptyOperation(OpId::from_u64(9)),
        &ins(9, 1, &[2], 0, "x"),
    );
    check_rejected(
        &base(),
        &del(9, 1, &[2], 0, 0),
        ReplayError::EmptyOperation(OpId::from_u64(9)),
        &del(9, 1, &[2], 0, 1),
    );
}

#[test]
fn out_of_range_is_checked_against_the_parent_version() {
    // After 1 and 2 the text is "ac" (2 visible); at version {1} it is "abc".
    check_rejected(
        &base(),
        &ins(9, 1, &[2], 3, "x"),
        ReplayError::OutOfRange {
            event: OpId::from_u64(9),
            pos: 3,
            len: 0,
            visible: 2,
        },
        &ins(9, 1, &[2], 2, "x"),
    );
    check_rejected(
        &base(),
        &del(9, 1, &[2], 1, 2),
        ReplayError::OutOfRange {
            event: OpId::from_u64(9),
            pos: 1,
            len: 2,
            visible: 2,
        },
        &del(9, 1, &[2], 1, 1),
    );
    // Position 3 is in range at version {1} although the current text is
    // shorter: positions refer to the parent version, not the current one.
    let mut r = replica_of(&base());
    r.apply(&ins(9, 1, &[1], 3, "x")).unwrap();
    assert_eq!(text_of(&r), "acx");
    r.apply(&del(10, 1, &[1], 0, 3)).unwrap();
    assert_eq!(text_of(&r), "x");
    // The empty version has no characters at all.
    check_rejected(
        &base(),
        &ins(9, 1, &[], 1, "x"),
        ReplayError::OutOfRange {
            event: OpId::from_u64(9),
            pos: 1,
            len: 0,
            visible: 0,
        },
        &ins(9, 1, &[], 0, "x"),
    );
    // `pos + len` beyond u32::MAX must not wrap around.
    check_rejected(
        &base(),
        &del(9, 1, &[2], 1, u32::MAX),
        ReplayError::OutOfRange {
            event: OpId::from_u64(9),
            pos: 1,
            len: u32::MAX,
            visible: 2,
        },
        &del(9, 1, &[2], 1, 1),
    );
}

#[test]
fn checks_run_in_the_documented_order() {
    // The precedence `1a-semantics.md` §2 pins: Duplicate, MissingParent,
    // EmptyOperation, InsertTooLong, OutOfRange. InsertTooLong needs more
    // than u32::MAX characters, so its bound is unit-tested in
    // `reference.rs` instead of here.
    let r0 = replica_of(&base());
    let mut r = r0.clone();
    assert_eq!(
        r.apply(&ins(9, 1, &[8], 99, "")),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(8)
        })
    );
    assert_eq!(
        r.apply(&ins(9, 1, &[2], 99, "")),
        Err(ReplayError::EmptyOperation(OpId::from_u64(9)))
    );
    assert_eq!(
        r.apply(&del(9, 1, &[2], 99, 0)),
        Err(ReplayError::EmptyOperation(OpId::from_u64(9)))
    );
    assert_eq!(r, r0);
}

// ---------------------------------------------------------------------------
// Unit tests of individual rules
// ---------------------------------------------------------------------------

/// "If leftOrigin has no right child in tree(V), counting tombstones": a
/// deleted right child still counts.
///
/// Trace (`1a-semantics.md` §2): `a` (op 1) is a right child of the root
/// with origin end. `b` (op 2, at 1 in {1}) is a right child of `a` with
/// origin end. Op 3 deletes `b`. `x` (op 4, at 1 in {3}): leftOrigin `a`,
/// rightOrigin `b` (the tombstone). `a` has the right child `b`, so `x` is
/// a left child of `b`. Concurrently `y` (op 5, at 1 in {1}) is a right
/// child of `a` with origin end. Right children of `a`: `b`, `y` (both
/// origin end, by id). Traversal: a, x, b(†), y, so "axy".
///
/// Ignoring the tombstone would make `x` a right child of `a` with origin
/// `b`; it would sort after `b` and `y` (origin end comes first), giving
/// "ayx".
#[test]
fn tombstones_count_as_right_children() {
    let events = vec![
        ins(1, 1, &[], 0, "a"),
        ins(2, 1, &[1], 1, "b"),
        del(3, 1, &[2], 1, 1),
        ins(4, 1, &[3], 1, "x"),
        ins(5, 2, &[1], 1, "y"),
    ];
    for order in common::order::delivery_orders(&events, 1_000) {
        let mut r = ReferenceText::default();
        let mut o = OracleText::default();
        for &i in &order {
            r.apply(&events[i]).unwrap();
            o.apply(&events[i]).unwrap();
        }
        assert_eq!(text_of(&r), "axy", "order {order:?}");
        assert_eq!(r.visible(), o.visible(), "order {order:?}");
    }
}

/// Right children outside the parent version are concurrent and do not
/// count.
///
/// Trace: `a` (1). `b` (2, at 1 in {1}) and `c` (3, at 1 in {1}) are both
/// right children of `a` with origin end, ordered by id: "abc". `x` (4, at
/// 1 in {2}) sees `a`, `b`: `a` has the right child `b` in tree({2}), so
/// `x` is a left child of `b`. `y` (5, at 1 in {1}) sees only `a`, which
/// has no right child in tree({1}) although `b` and `c` exist in the
/// replica, so `y` is a right child of `a` with origin end, after `b`, `c`
/// by id. Traversal: a, x, b, c, y. (Counting `b` for `y` would make `y` a
/// left child of `a`'s successor in tree({1}), which is `end`: impossible.)
#[test]
fn only_right_children_in_the_parent_version_count() {
    let events = vec![
        ins(1, 1, &[], 0, "a"),
        ins(2, 1, &[1], 1, "b"),
        ins(3, 2, &[1], 1, "c"),
        ins(4, 1, &[2], 1, "x"),
        ins(5, 3, &[1], 1, "y"),
    ];
    for order in common::order::delivery_orders(&events, 1_000) {
        let mut r = ReferenceText::default();
        for &i in &order {
            r.apply(&events[i]).unwrap();
        }
        assert_eq!(text_of(&r), "axbcy", "order {order:?}");
    }
}

/// `end` sorts after every character, so among right siblings the one with
/// right origin `end` comes first. No paper fixture has right siblings with
/// origins `end` and a character, so this pins it.
///
/// Trace: `a` (1) and `b` (2) are both inserted at 0 of the empty version:
/// right children of the root with origin end, by id "ab". `x` (3, at 1 in
/// {1}) sees only `a`: a right child of `a` with origin end. `y` (4, at 1
/// in {1, 2}) sees "ab": `a` has no right child in tree({1, 2}), so `y` is a
/// right child of `a` with origin `b`. Right children of `a` in reverse
/// order of right origin: `x` (end) before `y` (`b`). Traversal "axyb":
/// `ax` and `yb` both stay consecutive ([F] Thm. 4 conditions 1 and 2).
#[test]
fn end_sorts_after_every_character() {
    let events = vec![
        ins(1, 1, &[], 0, "a"),
        ins(2, 2, &[], 0, "b"),
        ins(3, 1, &[1], 1, "x"),
        ins(4, 2, &[1, 2], 1, "y"),
    ];
    for order in common::order::delivery_orders(&events, 1_000) {
        let mut r = ReferenceText::default();
        let mut o = OracleText::default();
        for &i in &order {
            r.apply(&events[i]).unwrap();
            o.apply(&events[i]).unwrap();
        }
        assert_eq!(text_of(&r), "axyb", "order {order:?}");
        assert_eq!(r.visible(), o.visible(), "order {order:?}");
    }
}

/// A multi-character insert behaves like the same characters inserted one
/// by one, when no concurrent event competes for the tie-breaks.
#[test]
fn multi_character_insert_equals_one_by_one() {
    // Base "ab" with a tombstone in the middle: "a(x)b".
    let base = vec![ins(1, 1, &[], 0, "axb"), del(2, 1, &[1], 1, 1)];
    for pos in 0..=2 {
        let mut many = replica_of(&base);
        many.apply(&ins(10, 2, &[2], pos, "pqr")).unwrap();

        let mut one = replica_of(&base);
        one.apply(&ins(10, 2, &[2], pos, "p")).unwrap();
        one.apply(&ins(11, 2, &[10], pos + 1, "q")).unwrap();
        one.apply(&ins(12, 2, &[11], pos + 2, "r")).unwrap();
        assert_eq!(text_of(&many), text_of(&one), "pos {pos}");

        // Both replicas keep their order when a concurrent insert at the
        // same position arrives.
        let other = ins(20, 3, &[2], pos, "z");
        many.apply(&other).unwrap();
        one.apply(&other).unwrap();
        assert_eq!(text_of(&many), text_of(&one), "pos {pos} with z");
    }
}

#[test]
fn auth_deps_never_order_or_block_replay() {
    // auth_deps name ops that were never applied; text_parents is empty.
    let mut e = ins(1, 1, &[], 0, "a");
    e.auth_deps = Frontier::from([OpId::from_u64(500), OpId::from_u64(501)]);
    let mut r = ReferenceText::default();
    r.apply(&e).unwrap();
    assert_eq!(text_of(&r), "a");
}

#[test]
fn authors_come_from_the_inserting_event() {
    let mut r = ReferenceText::default();
    r.apply(&ins(1, 7, &[], 0, "ab")).unwrap();
    r.apply(&ins(2, 8, &[1], 1, "x")).unwrap();
    r.apply(&del(3, 9, &[2], 0, 1)).unwrap();
    let got: Vec<(CharId, char, ActorId)> = r
        .visible()
        .iter()
        .map(|c| (c.id, c.value, c.author))
        .collect();
    assert_eq!(
        got,
        vec![(ch(2, 0), 'x', actor(8)), (ch(1, 1), 'b', actor(7))]
    );
}

// ---------------------------------------------------------------------------
// Independent oracle: [F] §5.5, alternative characterization (pp. 10–11)
// ---------------------------------------------------------------------------

/// A left origin: `start` or a character.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LeftOrigin {
    Start,
    Char(CharId),
}

/// A right origin: a character or `end`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RightOrigin {
    Char(CharId),
    End,
}

#[derive(Clone, Debug)]
struct Elem {
    value: char,
    author: ActorId,
    left: LeftOrigin,
    right: RightOrigin,
}

/// A second FugueMax implementation that shares nothing with
/// [`ReferenceText`] but the event types. It keeps no tree: each element
/// stores only its left and right origins ([F] §5.1), and the list order is
/// a sort by the comparator [`OracleText::cmp`], which reads the four rules
/// at the end of [F] §5.5:
///
/// 1. pre-order of the left-origin tree (rooted at `start`);
/// 2. siblings under one left origin `P` (the set `S_P`) by a post-order of
///    their right-origin forest, in which an element's parent is its right
///    origin when that is in `S_P`;
/// 3. forest roots with different right origins by reverse order of their
///    right origins (`end` after everything);
/// 4. forest roots with the same right origin, and forest siblings, by ID.
///
/// Multi-character inserts are interpreted literally as one-by-one inserts
/// at `pos, pos + 1, …`, each against the version that holds the previous
/// characters, so this also checks the multi-character rule.
#[derive(Clone, Default, Debug)]
struct OracleText {
    closures: BTreeMap<OpId, BTreeSet<OpId>>,
    elems: BTreeMap<CharId, Elem>,
    deletes: BTreeMap<OpId, Vec<CharId>>,
}

impl OracleText {
    /// The left-origin path from `start` down to `x`: `x`'s ancestors below
    /// `start`, then `x`.
    fn left_path(&self, x: CharId) -> Vec<CharId> {
        let mut path = vec![x];
        while let LeftOrigin::Char(p) = self.elems[path.last().unwrap()].left {
            path.push(p);
        }
        path.reverse();
        path
    }

    /// The parent of `x` in the right-origin forest of its `S_P`: its right
    /// origin, when that has the same left origin.
    fn forest_parent(&self, x: CharId) -> Option<CharId> {
        match self.elems[&x].right {
            RightOrigin::Char(r) if self.elems[&r].left == self.elems[&x].left => Some(r),
            _ => None,
        }
    }

    /// The forest path from `x`'s forest root down to `x`.
    fn forest_path(&self, x: CharId) -> Vec<CharId> {
        let mut path = vec![x];
        while let Some(p) = self.forest_parent(*path.last().unwrap()) {
            path.push(p);
        }
        path.reverse();
        path
    }

    /// FugueMax's total order on elements, by the §5.5 characterization.
    ///
    /// Terminates: the recursive call compares the right origins of
    /// ancestors-or-self of `a` and `b`, which are causally older than `a`
    /// and `b` respectively.
    fn cmp(&self, a: CharId, b: CharId) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        // Rule 1: pre-order of the left-origin tree.
        let (pa, pb) = (self.left_path(a), self.left_path(b));
        let k = common_prefix(&pa, &pb);
        if k == pa.len() {
            return Ordering::Less; // a is an ancestor of b
        }
        if k == pb.len() {
            return Ordering::Greater;
        }
        // pa[k] and pb[k] are distinct siblings with the same left origin.
        let (sa, sb) = (pa[k], pb[k]);
        // Rule 2: post-order of the right-origin forest of S_P.
        let (fa, fb) = (self.forest_path(sa), self.forest_path(sb));
        let j = common_prefix(&fa, &fb);
        if j == fa.len() {
            return Ordering::Greater; // sa is a forest ancestor of sb: after it
        }
        if j == fb.len() {
            return Ordering::Less;
        }
        let (ra, rb) = (fa[j], fb[j]);
        if j > 0 {
            // Rule 4: forest siblings (same forest parent) by ID.
            return ra.cmp(&rb);
        }
        // ra and rb are distinct forest roots.
        match (self.elems[&ra].right, self.elems[&rb].right) {
            // Rule 4: same right origin, by ID.
            (x, y) if x == y => ra.cmp(&rb),
            // Rule 3: reverse order of right origins, `end` last.
            (RightOrigin::End, _) => Ordering::Less,
            (_, RightOrigin::End) => Ordering::Greater,
            (RightOrigin::Char(x), RightOrigin::Char(y)) => self.cmp(y, x),
        }
    }

    /// The list order of the version `v`, tombstones included.
    fn order_in(&self, v: &BTreeSet<OpId>) -> Vec<CharId> {
        let mut out: Vec<CharId> = self
            .elems
            .keys()
            .copied()
            .filter(|c| v.contains(&c.op))
            .collect();
        out.sort_by(|&a, &b| self.cmp(a, b));
        out
    }

    /// Checks that the comparator is a strict total order on all elements:
    /// every pair `i < j` of the sorted order compares `Less` one way and
    /// `Greater` the other. A sort alone would not notice an inconsistent
    /// comparator.
    fn assert_total_order(&self) {
        let all: BTreeSet<OpId> = self.closures.keys().copied().collect();
        let order = self.order_in(&all);
        for i in 0..order.len() {
            for j in i + 1..order.len() {
                assert_eq!(
                    self.cmp(order[i], order[j]),
                    Ordering::Less,
                    "oracle comparator is not a total order on {:?}, {:?}",
                    order[i],
                    order[j]
                );
                assert_eq!(
                    self.cmp(order[j], order[i]),
                    Ordering::Greater,
                    "oracle comparator is not antisymmetric on {:?}, {:?}",
                    order[j],
                    order[i]
                );
            }
        }
    }

    fn visible_in(&self, v: &BTreeSet<OpId>) -> (Vec<CharId>, Vec<CharId>) {
        let order = self.order_in(v);
        let deleted: BTreeSet<CharId> = self
            .deletes
            .iter()
            .filter(|(op, _)| v.contains(op))
            .flat_map(|(_, t)| t.iter().copied())
            .collect();
        let visible = order
            .iter()
            .copied()
            .filter(|c| !deleted.contains(c))
            .collect();
        (order, visible)
    }
}

fn common_prefix(a: &[CharId], b: &[CharId]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

impl TextReplica for OracleText {
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        if !matches!(event.op, TextOp::Insert { .. } | TextOp::Delete { .. }) {
            todo!("B3: undo and revert are implemented by the B3 work items");
        }
        if self.closures.contains_key(&event.id) {
            return Err(ReplayError::DuplicateEvent(event.id));
        }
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
        let mut v: BTreeSet<OpId> = event
            .text_parents
            .iter()
            .flat_map(|p| self.closures[p].iter().copied())
            .collect();
        let (_, visible) = self.visible_in(&v);
        // Ranges are compared in u64, never truncated; u32 only for the
        // error payload.
        let visible_len = u64::try_from(visible.len()).expect("usize fits in u64");
        let payload_len = u32::try_from(visible.len()).unwrap_or(u32::MAX);
        match &event.op {
            TextOp::Insert { pos, text } => {
                if text.is_empty() {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                // Offsets are u32: at most u32::MAX characters per insert.
                let count = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
                if count > u64::from(u32::MAX) {
                    return Err(ReplayError::InsertTooLong(event.id));
                }
                if u64::from(*pos) > visible_len {
                    return Err(ReplayError::OutOfRange {
                        event: event.id,
                        pos: *pos,
                        len: 0,
                        visible: payload_len,
                    });
                }
                let pos = usize::try_from(*pos).expect("pos ≤ visible.len()");
                // From here on nothing fails. Insert the characters one by
                // one, each at the version holding the previous ones.
                v.insert(event.id);
                for (k, value) in text.chars().enumerate() {
                    let (order, visible) = self.visible_in(&v);
                    let i = pos + k;
                    let (left, next) = match i {
                        0 => (LeftOrigin::Start, order.first()),
                        _ => {
                            let l = visible[i - 1];
                            let at = order.iter().position(|&c| c == l).unwrap();
                            (LeftOrigin::Char(l), order.get(at + 1))
                        }
                    };
                    let right = next.map_or(RightOrigin::End, |&c| RightOrigin::Char(c));
                    let id = CharId {
                        op: event.id,
                        offset: u32::try_from(k).expect("count ≤ u32::MAX was checked"),
                    };
                    self.elems.insert(
                        id,
                        Elem {
                            value,
                            author: event.author,
                            left,
                            right,
                        },
                    );
                }
            }
            TextOp::Delete { pos, len } => {
                if *len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                let end = u64::from(*pos) + u64::from(*len);
                if end > visible_len {
                    return Err(ReplayError::OutOfRange {
                        event: event.id,
                        pos: *pos,
                        len: *len,
                        visible: payload_len,
                    });
                }
                let start = usize::try_from(*pos).expect("pos < end ≤ visible.len()");
                let end = usize::try_from(end).expect("end ≤ visible.len()");
                self.deletes.insert(event.id, visible[start..end].to_vec());
                v.insert(event.id);
            }
            TextOp::Undo { .. } | TextOp::Revert { .. } => unreachable!("rejected above"),
        }
        self.closures.insert(event.id, v);
        Ok(())
    }

    fn visible(&self) -> Vec<VisibleChar> {
        let all: BTreeSet<OpId> = self.closures.keys().copied().collect();
        let (_, visible) = self.visible_in(&all);
        visible
            .into_iter()
            .map(|id| VisibleChar {
                id,
                value: self.elems[&id].value,
                author: self.elems[&id].author,
            })
            .collect()
    }

    fn undone(&self) -> Vec<deve_crdt::UndoneOp> {
        // B3 fills this in.
        Vec::new()
    }

    fn control(&self) -> Vec<deve_crdt::ControlState> {
        // B3 fills this in.
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Random multi-replica histories
// ---------------------------------------------------------------------------

/// Characters the generator types: ASCII, Latin-1, CJK, an astral-plane
/// emoji and a combining mark, so positions must count scalar values.
const ALPHABET: &[char] = &['a', 'b', 'x', 'y', 'é', 'ß', '中', '😀', '\u{301}'];

/// Upper bound on the number of events in one history.
const MAX_EVENTS: usize = 30;

/// One step of a script. Indices are resolved against the state when the
/// step runs, so every script yields a valid history.
#[derive(Clone, Debug)]
enum Step {
    /// The replica inserts 1–3 characters at a position of its current text.
    Insert {
        replica: Index,
        pos: Index,
        text: Vec<char>,
    },
    /// The replica deletes 1–3 characters of its current text (an insert
    /// when the text is empty).
    Delete {
        replica: Index,
        pos: Index,
        len: Index,
    },
    /// `into` receives every event `from` has.
    Merge { into: Index, from: Index },
}

#[derive(Clone, Debug)]
struct Script {
    replicas: usize,
    steps: Vec<Step>,
    /// Op IDs, drawn from a shuffled pool so that ID order is unrelated to
    /// creation order and tie-breaks are exercised both ways.
    ids: Vec<u64>,
    /// Choices that pick among ready events, one sequence per delivery order.
    orders: Vec<Vec<Index>>,
}

fn step() -> impl Strategy<Value = Step> {
    let text = prop::collection::vec(prop::sample::select(ALPHABET), 1..=3);
    prop_oneof![
        4 => (any::<Index>(), any::<Index>(), text)
            .prop_map(|(replica, pos, text)| Step::Insert { replica, pos, text }),
        2 => (any::<Index>(), any::<Index>(), any::<Index>())
            .prop_map(|(replica, pos, len)| Step::Delete { replica, pos, len }),
        1 => (any::<Index>(), any::<Index>())
            .prop_map(|(into, from)| Step::Merge { into, from }),
    ]
}

fn script() -> impl Strategy<Value = Script> {
    (
        2usize..=5,
        prop::collection::vec(step(), 1..=45),
        Just((1..=64u64).collect::<Vec<_>>()).prop_shuffle(),
        prop::collection::vec(prop::collection::vec(any::<Index>(), MAX_EVENTS), 4),
    )
        .prop_map(|(replicas, steps, ids, orders)| Script {
            replicas,
            steps,
            ids,
            orders,
        })
}

/// A simulated replica: the events it has, and its document.
#[derive(Default)]
struct Sim {
    known: Vec<OpId>,
    doc: ReferenceText,
}

impl Sim {
    /// The current frontier: known events that no known event names as a
    /// parent. Known sets are causally closed, so these are the heads.
    fn heads(&self, events: &BTreeMap<OpId, TextEvent>) -> Frontier {
        let parents: BTreeSet<OpId> = self
            .known
            .iter()
            .flat_map(|id| events[id].text_parents.iter().copied())
            .collect();
        self.known
            .iter()
            .copied()
            .filter(|id| !parents.contains(id))
            .collect()
    }
}

/// The visible sequence `before` with `op` spliced in positionally: what the
/// event's author sees right after the edit.
fn splice(before: &[VisibleChar], event: &TextEvent) -> Vec<VisibleChar> {
    let mut out = before.to_vec();
    match &event.op {
        TextOp::Insert { pos, text } => {
            let new = text.chars().enumerate().map(|(k, value)| VisibleChar {
                id: CharId {
                    op: event.id,
                    offset: u32::try_from(k).unwrap(),
                },
                value,
                author: event.author,
            });
            let at = usize::try_from(*pos).unwrap();
            out.splice(at..at, new);
        }
        TextOp::Delete { pos, len } => {
            let at = usize::try_from(*pos).unwrap();
            out.drain(at..at + usize::try_from(*len).unwrap());
        }
        TextOp::Undo { .. } | TextOp::Revert { .. } => {
            panic!("the generator emits no control ops")
        }
    }
    out
}

/// Runs `script` and returns the events in creation order (a causal order).
///
/// Checks the "naive replay" property inline: each new event, applied to
/// its author's replica (whose version is exactly the event's parent
/// version), changes the visible sequence exactly as a positional splice.
fn build(script: &Script) -> Vec<TextEvent> {
    let mut sims: Vec<Sim> = (0..script.replicas).map(|_| Sim::default()).collect();
    let mut events: Vec<TextEvent> = Vec::new();
    let mut by_id: BTreeMap<OpId, TextEvent> = BTreeMap::new();

    for step in &script.steps {
        if events.len() == MAX_EVENTS {
            break;
        }
        let (r, op) = match step {
            Step::Merge { into, from } => {
                let (into, from) = (into.index(sims.len()), from.index(sims.len()));
                let missing: Vec<OpId> = events
                    .iter()
                    .map(|e| e.id)
                    .filter(|id| sims[from].known.contains(id) && !sims[into].known.contains(id))
                    .collect();
                for id in missing {
                    sims[into]
                        .doc
                        .apply(&by_id[&id])
                        .expect("merge in causal order");
                    sims[into].known.push(id);
                }
                continue;
            }
            Step::Insert { replica, pos, text } => {
                let r = replica.index(sims.len());
                let len = sims[r].doc.visible().len();
                let op = TextOp::Insert {
                    pos: pos.index(len + 1) as u32,
                    text: text.iter().collect(),
                };
                (r, op)
            }
            Step::Delete { replica, pos, len } => {
                let r = replica.index(sims.len());
                let visible = sims[r].doc.visible().len();
                let op = if visible == 0 {
                    TextOp::Insert {
                        pos: 0,
                        text: "a".into(),
                    }
                } else {
                    let p = pos.index(visible);
                    let n = 1 + len.index((visible - p).min(3));
                    TextOp::Delete {
                        pos: p as u32,
                        len: n as u32,
                    }
                };
                (r, op)
            }
        };
        let event = TextEvent {
            id: OpId::from_u64(script.ids[events.len()]),
            author: ActorId::from_u64(r as u64 + 1),
            intent: IntentId::from_u64(script.ids[events.len()]),
            text_parents: sims[r].heads(&by_id),
            auth_deps: Frontier::root(),
            op,
        };
        let before = sims[r].doc.visible();
        sims[r].doc.apply(&event).expect("generated event is valid");
        assert_eq!(
            sims[r].doc.visible(),
            splice(&before, &event),
            "event {:?} at its parent version",
            event.id
        );
        sims[r].known.push(event.id);
        by_id.insert(event.id, event.clone());
        events.push(event);
    }
    events
}

/// A random causal delivery order: repeatedly pick one of the events whose
/// parents have all been delivered, using `choices` cyclically.
fn delivery_order(events: &[TextEvent], choices: &[Index]) -> Vec<usize> {
    let mut delivered: BTreeSet<OpId> = BTreeSet::new();
    let mut order = Vec::with_capacity(events.len());
    let mut pending: Vec<usize> = (0..events.len()).collect();
    for step in 0..events.len() {
        let ready: Vec<usize> = pending
            .iter()
            .copied()
            .filter(|&i| events[i].text_parents.iter().all(|p| delivered.contains(p)))
            .collect();
        let pick = ready[choices[step % choices.len()].index(ready.len())];
        pending.retain(|&i| i != pick);
        delivered.insert(events[pick].id);
        order.push(pick);
    }
    order
}

/// The events of the causal closure of `frontier`.
fn closure_events(events: &[TextEvent], frontier: &Frontier) -> Vec<TextEvent> {
    let by_id: BTreeMap<OpId, &TextEvent> = events.iter().map(|e| (e.id, e)).collect();
    let mut seen: BTreeSet<OpId> = BTreeSet::new();
    let mut stack: Vec<OpId> = frontier.iter().copied().collect();
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            stack.extend(by_id[&id].text_parents.iter().copied());
        }
    }
    events
        .iter()
        .filter(|e| seen.contains(&e.id))
        .cloned()
        .collect()
}

fn proptest_config() -> Config {
    Config {
        cases: 512,
        rng_seed: RngSeed::Fixed(0x1a_f00d_5eed),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/text_reference.txt"
        )))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(proptest_config())]

    /// Convergence, version views and oracle agreement on random histories.
    #[test]
    fn random_histories(script in script()) {
        let events = build(&script);
        let expected: Vec<VisibleChar> = replay::<ReferenceText>(&events).unwrap().visible();

        // Every random causal delivery order converges to the same output,
        // and the oracle agrees with it.
        for choices in &script.orders {
            let order = delivery_order(&events, choices);
            let mut r = ReferenceText::default();
            let mut o = OracleText::default();
            for (step, &i) in order.iter().enumerate() {
                r.apply(&events[i]).unwrap();
                o.apply(&events[i]).unwrap();
                // Compare after every step, not only at the end: a wrong
                // order at a merge can be hidden by a later delete.
                prop_assert_eq!(
                    r.visible(),
                    o.visible(),
                    "oracle after step {} of order {:?}",
                    step,
                    order
                );
            }
            prop_assert_eq!(&r.visible(), &expected, "order {:?}", order);
            prop_assert_eq!(&o.visible(), &expected, "oracle, order {:?}", order);
            o.assert_total_order();
        }

        // Each event, replayed from scratch over exactly its parent version,
        // is a positional splice of that version's visible sequence.
        for event in &events {
            let parents = closure_events(&events, &event.text_parents);
            let before = replay::<ReferenceText>(&parents).unwrap().visible();
            let mut with = parents;
            with.push(event.clone());
            let after = replay::<ReferenceText>(&with).unwrap().visible();
            prop_assert_eq!(after, splice(&before, event), "event {:?}", event.id);
        }
    }
}

// ---------------------------------------------------------------------------
// Undo and revert (U1, `docs/work/1b-b3.md`)
// ---------------------------------------------------------------------------

/// Delivery orders enumerated per undo fixture. Every fixture has fewer
/// (checked by `undo_fixture_orders_are_exhaustive`), so "up to the limit"
/// is "every causal delivery order".
const UNDO_ORDER_LIMIT: usize = 10_000;

/// The three U9 outputs of a replica.
type UndoOutput = (
    Vec<VisibleChar>,
    Vec<deve_crdt::UndoneOp>,
    Vec<deve_crdt::ControlState>,
);

fn undo_output<R: TextReplica>(r: &R) -> UndoOutput {
    (r.visible(), r.undone(), r.control())
}

#[test]
fn undo_fixtures_in_every_delivery_order() {
    uf::check_text_undo_fixtures::<ReferenceText>(UNDO_ORDER_LIMIT);
}

#[test]
fn undo_fixture_orders_are_exhaustive() {
    for f in uf::text_undo_fixtures() {
        let n = delivery_orders(&f.events, UNDO_ORDER_LIMIT).len();
        assert!(
            (1..UNDO_ORDER_LIMIT).contains(&n),
            "{}: {n} orders, limit {UNDO_ORDER_LIMIT}",
            f.name
        );
    }
}

#[test]
fn undo_error_fixtures() {
    uf::check_text_undo_errors::<ReferenceText>();
}

/// The fixture helper compares the U9 output only; this compares the whole
/// replica state.
#[test]
fn undo_error_fixtures_leave_the_whole_state_unchanged() {
    for f in uf::text_undo_errors() {
        let mut r = replica_of(&f.setup);
        let before = r.clone();
        let got = r.apply(&f.probe);
        assert_eq!(got, f.expected, "{}", f.name);
        if got.is_err() {
            assert_eq!(r, before, "{}: state changed", f.name);
        }
    }
}

/// U8 on every reachable version of every fixture: after each step of each
/// causal delivery order, the replica equals one built from the same event
/// set applied in the fixture's list order.
#[test]
fn every_prefix_of_every_undo_fixture_order_converges() {
    for f in uf::text_undo_fixtures() {
        for order in delivery_orders(&f.events, UNDO_ORDER_LIMIT) {
            let mut r = ReferenceText::default();
            let mut delivered = BTreeSet::new();
            for &i in &order {
                r.apply(&f.events[i]).unwrap();
                delivered.insert(i);
                let in_list_order: Vec<TextEvent> = (0..f.events.len())
                    .filter(|j| delivered.contains(j))
                    .map(|j| f.events[j].clone())
                    .collect();
                let reference = replica_of(&in_list_order);
                assert_eq!(
                    undo_output(&r),
                    undo_output(&reference),
                    "{}: order {order:?}, after {} events",
                    f.name,
                    delivered.len()
                );
            }
        }
    }
}

/// Two sequential undos of `(A, 1)` over `ab`.
fn two_undos() -> Vec<TextEvent> {
    vec![
        uf::insert(1, uf::A, 1, &[], 0, "ab"),
        uf::undo(2, uf::H, 90, &[1], uf::A, 1),
        uf::undo(3, uf::H, 91, &[2], uf::A, 1),
    ]
}

#[test]
fn empty_undo_is_rejected_and_its_id_stays_free() {
    let history = vec![uf::insert(1, uf::A, 1, &[], 0, "ab")];
    check_rejected(
        &history,
        &uf::undo(2, uf::H, 90, &[1], uf::A, 2),
        ReplayError::EmptyUndo(OpId::from_u64(2)),
        &uf::undo(2, uf::H, 90, &[1], uf::A, 1),
    );
    // Covering is author-scoped: (B, 1) has no op although (A, 1) does.
    check_rejected(
        &history,
        &uf::undo(2, uf::H, 90, &[1], uf::B, 1),
        ReplayError::EmptyUndo(OpId::from_u64(2)),
        &uf::undo(2, uf::H, 90, &[1], uf::A, 1),
    );
}

#[test]
fn invalid_revert_is_rejected_and_its_id_stays_free() {
    let fixed = uf::revert(4, uf::H, 92, &[3], &[2, 3]);
    for targets in [&[][..], &[3, 2], &[2, 2], &[1], &[1, 2], &[99], &[4]] {
        check_rejected(
            &two_undos(),
            &uf::revert(4, uf::H, 92, &[3], targets),
            ReplayError::InvalidRevert(OpId::from_u64(4)),
            &fixed,
        );
    }
    // A Revert is a control op, so a later Revert may target it; it may not
    // target a control op that is only concurrent with it.
    let mut history = two_undos();
    history.push(uf::revert(4, uf::H, 92, &[2], &[2]));
    check_rejected(
        &history,
        &uf::revert(5, uf::H, 93, &[3], &[4]),
        ReplayError::InvalidRevert(OpId::from_u64(5)),
        &uf::revert(5, uf::H, 93, &[3, 4], &[4]),
    );
}

#[test]
fn control_op_error_precedence() {
    // DuplicateEvent before InvalidRevert and EmptyUndo.
    let mut r = replica_of(&two_undos());
    let before = r.clone();
    assert_eq!(
        r.apply(&uf::revert(3, uf::H, 92, &[2], &[])),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(3)))
    );
    assert_eq!(
        r.apply(&uf::undo(1, uf::H, 92, &[77], uf::B, 9)),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(1)))
    );
    // MissingParent (smallest) before InvalidRevert.
    assert_eq!(
        r.apply(&uf::revert(4, uf::H, 92, &[3, 60, 50], &[3, 2])),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(4),
            parent: OpId::from_u64(50),
        })
    );
    assert_eq!(r, before);
}

#[test]
fn positions_are_checked_against_undo_aware_visibility() {
    // ab, then H undoes it: nothing is visible at {2}.
    let history = vec![
        uf::insert(1, uf::A, 1, &[], 0, "ab"),
        uf::undo(2, uf::H, 90, &[1], uf::A, 1),
    ];
    check_rejected(
        &history,
        &uf::insert(3, uf::B, 1, &[2], 1, "x"),
        ReplayError::OutOfRange {
            event: OpId::from_u64(3),
            pos: 1,
            len: 0,
            visible: 0,
        },
        &uf::insert(3, uf::B, 1, &[2], 0, "x"),
    );
    check_rejected(
        &history,
        &uf::delete(3, uf::B, 1, &[2], 0, 1),
        ReplayError::OutOfRange {
            event: OpId::from_u64(3),
            pos: 0,
            len: 1,
            visible: 0,
        },
        &uf::insert(3, uf::B, 1, &[2], 0, "x"),
    );
    // The same positions are valid at {1}, where the undo is not in the past.
    let mut r = replica_of(&history);
    r.apply(&uf::delete(3, uf::B, 1, &[1], 0, 1)).unwrap();
    // The delete hid a at {1}; the undo hides b and a anyway.
    assert_eq!(text_of(&r), "");
}

/// `targets(d)` is fixed at `parents(d)`: a character hidden by an undone
/// insert there is not targeted, and comes back when the undo is reverted
/// even though the delete stays active.
#[test]
fn delete_targets_are_fixed_by_undo_aware_visibility_at_the_parents() {
    //  1  A ins "abc" @0                abc
    //  2  B ins "X" @1 at {1}           aXbc   (X is the left child of b)
    //  3  H undoes (B, 2) at {2}        abc
    //  4  B dels @0 len 2 at {3}        c      targets a, b (X is invisible)
    //  5  H reverts 3 at {4}            Xc     X back; a, b still deleted
    let events = vec![
        uf::insert(1, uf::A, 1, &[], 0, "abc"),
        uf::insert(2, uf::B, 2, &[1], 1, "X"),
        uf::undo(3, uf::H, 90, &[2], uf::B, 2),
        uf::delete(4, uf::B, 3, &[3], 0, 2),
        uf::revert(5, uf::H, 91, &[4], &[3]),
    ];
    for order in delivery_orders(&events, UNDO_ORDER_LIMIT) {
        let mut r = ReferenceText::default();
        for &i in &order {
            r.apply(&events[i]).unwrap();
        }
        assert_eq!(
            r.visible(),
            uf::chars(&[(2, 0, "X", uf::B), (1, 2, "c", uf::A)]),
            "{order:?}"
        );
        assert_eq!(r.undone(), vec![]);
        assert_eq!(
            r.control(),
            uf::control(&[(3, uf::H, &[]), (5, uf::H, &[2])])
        );
    }
    // At {4}: X undone, a and b deleted.
    let r = replica_of(&events[..4]);
    assert_eq!(text_of(&r), "c");
    assert_eq!(r.undone(), uf::undone(&[(2, &[3])]));
}

/// The right-child test and the right origin count characters hidden by an
/// undone insert, observed by reverting the undo:
///
///  1  A ins "x" @0 at {}        x right child of the root, rO end
///  2  H undoes (A, 1) at {1}    nothing visible
///  3  B ins "y" @0 at {2}       lO = root, which has a right child (x,
///                               invisible): y is the left child of rO = x
///  4  H reverts 2 at {3}        yx
///
/// Skipping undone characters in both would make y a right child of the
/// root with rO end, after x by ascending `CharId`: xy.
#[test]
fn undone_insert_characters_count_for_placement() {
    let events = vec![
        uf::insert(1, uf::A, 1, &[], 0, "x"),
        uf::undo(2, uf::H, 90, &[1], uf::A, 1),
        uf::insert(3, uf::B, 2, &[2], 0, "y"),
        uf::revert(4, uf::H, 91, &[3], &[2]),
    ];
    let r = replica_of(&events);
    assert_eq!(
        r.visible(),
        uf::chars(&[(3, 0, "y", uf::B), (1, 0, "x", uf::A)])
    );
    assert_eq!(r.undone(), vec![]);
    assert_eq!(
        r.control(),
        uf::control(&[(2, uf::H, &[]), (4, uf::H, &[1])])
    );
}

/// An undo of a delete inside one intent with its insert (E8 shape) next to
/// an independent undo of the same delete: `covered_by` lists every
/// effective `Undo`, and reverting one of them leaves the other.
#[test]
fn covered_by_lists_every_effective_undo() {
    let events = vec![
        uf::insert(1, uf::A, 1, &[], 0, "ab"),
        uf::delete(2, uf::A, 1, &[1], 0, 1),
        uf::undo(3, uf::H, 90, &[2], uf::A, 1),
        uf::undo(4, uf::B, 91, &[2], uf::A, 1),
        uf::revert(5, uf::B, 92, &[4], &[4]),
    ];
    let r = replica_of(&events[..4]);
    assert_eq!(r.undone(), uf::undone(&[(1, &[3, 4]), (2, &[3, 4])]));
    let r = replica_of(&events);
    assert_eq!(r.undone(), uf::undone(&[(1, &[3]), (2, &[3])]));
    assert_eq!(text_of(&r), "");
    assert_eq!(
        r.control(),
        uf::control(&[(3, uf::H, &[1, 2]), (4, uf::B, &[]), (5, uf::B, &[1, 2])])
    );
}

// ---------------------------------------------------------------------------
// Random histories with control ops (U8; U4 extends the shared generator)
// ---------------------------------------------------------------------------

/// One step of a script with control ops. Indices are resolved against the
/// state when the step runs, so every script yields a valid history.
/// `intent` picks one of the author's two intents, so intents gather several
/// ops and control ops share keys with primary ops (which must not make
/// them coverable).
#[derive(Clone, Debug)]
enum CtlStep {
    Insert {
        replica: Index,
        pos: Index,
        text: Vec<char>,
        intent: bool,
    },
    Delete {
        replica: Index,
        pos: Index,
        len: Index,
        intent: bool,
    },
    /// Undo one of the intent keys of primary ops the replica has.
    Undo {
        replica: Index,
        target: Index,
        intent: bool,
    },
    /// Revert 1–3 of the control ops the replica has (deduplicated).
    Revert {
        replica: Index,
        targets: Vec<Index>,
        intent: bool,
    },
    Merge {
        into: Index,
        from: Index,
    },
}

#[derive(Clone, Debug)]
struct CtlScript {
    replicas: usize,
    steps: Vec<CtlStep>,
    ids: Vec<u64>,
    orders: Vec<Vec<Index>>,
}

/// Upper bound on the number of events in one history with control ops.
const MAX_CTL_EVENTS: usize = 24;

fn ctl_step() -> impl Strategy<Value = CtlStep> {
    let text = prop::collection::vec(prop::sample::select(ALPHABET), 1..=2);
    prop_oneof![
        4 => (any::<Index>(), any::<Index>(), text, any::<bool>())
            .prop_map(|(replica, pos, text, intent)| CtlStep::Insert { replica, pos, text, intent }),
        2 => (any::<Index>(), any::<Index>(), any::<Index>(), any::<bool>())
            .prop_map(|(replica, pos, len, intent)| CtlStep::Delete { replica, pos, len, intent }),
        2 => (any::<Index>(), any::<Index>(), any::<bool>())
            .prop_map(|(replica, target, intent)| CtlStep::Undo { replica, target, intent }),
        2 => (any::<Index>(), prop::collection::vec(any::<Index>(), 1..=3), any::<bool>())
            .prop_map(|(replica, targets, intent)| CtlStep::Revert { replica, targets, intent }),
        2 => (any::<Index>(), any::<Index>())
            .prop_map(|(into, from)| CtlStep::Merge { into, from }),
    ]
}

fn ctl_script() -> impl Strategy<Value = CtlScript> {
    (
        2usize..=4,
        prop::collection::vec(ctl_step(), 1..=40),
        Just((1..=64u64).collect::<Vec<_>>()).prop_shuffle(),
        prop::collection::vec(prop::collection::vec(any::<Index>(), MAX_CTL_EVENTS), 4),
    )
        .prop_map(|(replicas, steps, ids, orders)| CtlScript {
            replicas,
            steps,
            ids,
            orders,
        })
}

fn is_primary(event: &TextEvent) -> bool {
    matches!(event.op, TextOp::Insert { .. } | TextOp::Delete { .. })
}

/// Runs `script` and returns the events in creation order (a causal order).
/// Checks inline that every primary event, applied at its author's replica
/// (whose version is the event's parent version), is a positional splice of
/// the undo-aware visible text there.
fn build_with_control(script: &CtlScript) -> Vec<TextEvent> {
    let mut sims: Vec<Sim> = (0..script.replicas).map(|_| Sim::default()).collect();
    let mut events: Vec<TextEvent> = Vec::new();
    let mut by_id: BTreeMap<OpId, TextEvent> = BTreeMap::new();

    for step in &script.steps {
        if events.len() == MAX_CTL_EVENTS {
            break;
        }
        let (r, op, intent) = match step {
            CtlStep::Merge { into, from } => {
                let (into, from) = (into.index(sims.len()), from.index(sims.len()));
                let missing: Vec<OpId> = events
                    .iter()
                    .map(|e| e.id)
                    .filter(|id| sims[from].known.contains(id) && !sims[into].known.contains(id))
                    .collect();
                for id in missing {
                    sims[into].doc.apply(&by_id[&id]).expect("causal merge");
                    sims[into].known.push(id);
                }
                continue;
            }
            CtlStep::Insert {
                replica,
                pos,
                text,
                intent,
            } => {
                let r = replica.index(sims.len());
                let len = sims[r].doc.visible().len();
                let op = TextOp::Insert {
                    pos: pos.index(len + 1) as u32,
                    text: text.iter().collect(),
                };
                (r, op, *intent)
            }
            CtlStep::Delete {
                replica,
                pos,
                len,
                intent,
            } => {
                let r = replica.index(sims.len());
                let visible = sims[r].doc.visible().len();
                if visible == 0 {
                    continue;
                }
                let p = pos.index(visible);
                let n = 1 + len.index((visible - p).min(3));
                let op = TextOp::Delete {
                    pos: p as u32,
                    len: n as u32,
                };
                (r, op, *intent)
            }
            CtlStep::Undo {
                replica,
                target,
                intent,
            } => {
                let r = replica.index(sims.len());
                let keys: BTreeSet<IntentKey> = sims[r]
                    .known
                    .iter()
                    .map(|id| &by_id[id])
                    .filter(|e| is_primary(e))
                    .map(|e| IntentKey {
                        author: e.author,
                        intent: e.intent,
                    })
                    .collect();
                if keys.is_empty() {
                    continue;
                }
                let keys: Vec<IntentKey> = keys.into_iter().collect();
                let target = keys[target.index(keys.len())];
                (r, TextOp::Undo { target }, *intent)
            }
            CtlStep::Revert {
                replica,
                targets,
                intent,
            } => {
                let r = replica.index(sims.len());
                let mut controls: Vec<OpId> = sims[r]
                    .known
                    .iter()
                    .copied()
                    .filter(|id| !is_primary(&by_id[id]))
                    .collect();
                if controls.is_empty() {
                    continue;
                }
                controls.sort_unstable();
                let chosen: BTreeSet<OpId> = targets
                    .iter()
                    .map(|t| controls[t.index(controls.len())])
                    .collect();
                let targets = chosen.into_iter().collect();
                (r, TextOp::Revert { targets }, *intent)
            }
        };
        let event = TextEvent {
            id: OpId::from_u64(script.ids[events.len()]),
            author: ActorId::from_u64(r as u64 + 1),
            intent: IntentId::from_u64(u64::from(intent)),
            text_parents: sims[r].heads(&by_id),
            auth_deps: Frontier::root(),
            op,
        };
        let before = sims[r].doc.visible();
        sims[r].doc.apply(&event).expect("generated event is valid");
        if is_primary(&event) {
            assert_eq!(
                sims[r].doc.visible(),
                splice(&before, &event),
                "event {:?} at its parent version",
                event.id
            );
        }
        sims[r].known.push(event.id);
        by_id.insert(event.id, event.clone());
        events.push(event);
    }
    events
}

/// The causal closure of `id` over `text_parents`, `id` included.
fn closure_of(by_id: &BTreeMap<OpId, &TextEvent>, id: OpId) -> BTreeSet<OpId> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![id];
    while let Some(x) = stack.pop() {
        if seen.insert(x) {
            stack.extend(by_id[&x].text_parents.iter().copied());
        }
    }
    seen
}

/// What [`spec_undo_output`] derives: the visible characters as a set (their
/// order is FugueMax's business), `undone()` and `control()`.
struct SpecUndo {
    visible: BTreeSet<CharId>,
    undone: Vec<deve_crdt::UndoneOp>,
    control: Vec<deve_crdt::ControlState>,
}

/// An independent restatement of spec §2–§3.1 over a whole event set, by
/// plain recursion on the definitions rather than the interpreter's
/// reverse-topological pass. Delete targets are the one input taken from
/// the interpreter (a replay of each delete's parent version), so this
/// checks how undo state composes, not FugueMax placement.
fn spec_undo_output(events: &[TextEvent]) -> SpecUndo {
    let by_id: BTreeMap<OpId, &TextEvent> = events.iter().map(|e| (e.id, e)).collect();
    let key = |e: &TextEvent| IntentKey {
        author: e.author,
        intent: e.intent,
    };
    let covers = |u: &TextEvent| -> BTreeSet<OpId> {
        let TextOp::Undo { target } = u.op else {
            unreachable!()
        };
        closure_of(&by_id, u.id)
            .into_iter()
            .filter(|o| is_primary(by_id[o]) && key(by_id[o]) == target)
            .collect()
    };
    // effective(c) iff no effective Revert lists c.
    fn effective(c: OpId, events: &[TextEvent], memo: &mut BTreeMap<OpId, bool>) -> bool {
        if let Some(&e) = memo.get(&c) {
            return e;
        }
        let listers: Vec<OpId> = events
            .iter()
            .filter(|r| matches!(&r.op, TextOp::Revert { targets } if targets.contains(&c)))
            .map(|r| r.id)
            .collect();
        let e = !listers.into_iter().any(|r| effective(r, events, memo));
        memo.insert(c, e);
        e
    }
    fn reach(
        c: OpId,
        by_id: &BTreeMap<OpId, &TextEvent>,
        covers: &dyn Fn(&TextEvent) -> BTreeSet<OpId>,
    ) -> BTreeSet<OpId> {
        match &by_id[&c].op {
            TextOp::Undo { .. } => covers(by_id[&c]),
            TextOp::Revert { targets } => targets
                .iter()
                .flat_map(|&t| reach(t, by_id, covers))
                .collect(),
            _ => unreachable!(),
        }
    }
    let mut memo = BTreeMap::new();
    let mut undone: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    let mut control = Vec::new();
    for e in events.iter().filter(|e| !is_primary(e)) {
        let eff = effective(e.id, events, &mut memo);
        if eff && let TextOp::Undo { .. } = e.op {
            for o in covers(e) {
                undone.entry(o).or_default().push(e.id);
            }
        }
        control.push(deve_crdt::ControlState {
            id: e.id,
            author: e.author,
            effective_on: if eff {
                reach(e.id, &by_id, &covers).into_iter().collect()
            } else {
                Vec::new()
            },
        });
    }
    control.sort_by_key(|c| c.id);
    let undone: Vec<deve_crdt::UndoneOp> = undone
        .into_iter()
        .map(|(op, mut by)| {
            by.sort_unstable();
            deve_crdt::UndoneOp { op, covered_by: by }
        })
        .collect();
    let undone_ops: BTreeSet<OpId> = undone.iter().map(|u| u.op).collect();

    let mut visible: BTreeSet<CharId> = BTreeSet::new();
    let mut deleted: BTreeSet<CharId> = BTreeSet::new();
    for e in events {
        match &e.op {
            TextOp::Insert { text, .. } if !undone_ops.contains(&e.id) => {
                visible.extend((0..text.chars().count()).map(|k| CharId {
                    op: e.id,
                    offset: u32::try_from(k).unwrap(),
                }));
            }
            TextOp::Delete { pos, len } if !undone_ops.contains(&e.id) => {
                let at = replay::<ReferenceText>(&closure_events(events, &e.text_parents))
                    .unwrap()
                    .visible();
                let (pos, len) = (*pos as usize, *len as usize);
                deleted.extend(at[pos..pos + len].iter().map(|c| c.id));
            }
            _ => {}
        }
    }
    SpecUndo {
        visible: visible.difference(&deleted).copied().collect(),
        undone,
        control,
    }
}

proptest! {
    #![proptest_config(Config {
        cases: 256,
        rng_seed: RngSeed::Fixed(0x0b3_0001_5eed),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/text_reference_undo.txt"
        )))),
        ..Config::default()
    })]

    /// U8 on random histories with `Undo` and `Revert`: four random causal
    /// delivery orders give the same U9 output as creation order, after
    /// every event of the order as well as at the end; and that output
    /// agrees with a plain restatement of the spec.
    #[test]
    fn random_histories_with_control_ops(script in ctl_script()) {
        let events = build_with_control(&script);
        let expected = undo_output(&replay::<ReferenceText>(&events).unwrap());

        let spec = spec_undo_output(&events);
        let got_visible: BTreeSet<CharId> = expected.0.iter().map(|c| c.id).collect();
        prop_assert_eq!(got_visible, spec.visible, "visible set");
        prop_assert_eq!(&expected.1, &spec.undone, "undone()");
        prop_assert_eq!(&expected.2, &spec.control, "control()");

        for choices in &script.orders {
            let order = delivery_order(&events, choices);
            let mut r = ReferenceText::default();
            let mut delivered = BTreeSet::new();
            for &i in &order {
                r.apply(&events[i]).unwrap();
                delivered.insert(i);
                let prefix: Vec<TextEvent> = (0..events.len())
                    .filter(|j| delivered.contains(j))
                    .map(|j| events[j].clone())
                    .collect();
                prop_assert_eq!(
                    undo_output(&r),
                    undo_output(&replica_of(&prefix)),
                    "order {:?}, after {} events",
                    &order,
                    delivered.len()
                );
            }
            prop_assert_eq!(undo_output(&r), expected.clone(), "order {:?}", order);
        }
    }
}

/// The control-op generator really produces what the property needs: undos,
/// reverts, revert chains, control ops concurrent with other ops, and
/// cancelled control ops. Sampled with a fixed seed.
#[test]
fn control_op_generator_covers_the_interesting_shapes() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::new(Config {
        rng_seed: RngSeed::Fixed(0x0b3_0001_5eed),
        ..Config::default()
    });
    let (mut undos, mut reverts, mut chains, mut concurrent, mut cancelled, mut multi) =
        (0, 0, 0, 0, 0, 0);
    let cases = 200;
    for _ in 0..cases {
        let script = ctl_script().new_tree(&mut runner).unwrap().current();
        let events = build_with_control(&script);
        let by_id: BTreeMap<OpId, &TextEvent> = events.iter().map(|e| (e.id, e)).collect();
        let r = replay::<ReferenceText>(&events).unwrap();
        let has = |p: &dyn Fn(&TextEvent) -> bool| events.iter().any(p);
        undos += usize::from(has(&|e| matches!(e.op, TextOp::Undo { .. })));
        reverts += usize::from(has(&|e| matches!(e.op, TextOp::Revert { .. })));
        chains += usize::from(has(&|e| {
            matches!(&e.op, TextOp::Revert { targets }
                if targets.iter().any(|t| matches!(by_id[t].op, TextOp::Revert { .. })))
        }));
        multi += usize::from(has(
            &|e| matches!(&e.op, TextOp::Revert { targets } if targets.len() > 1),
        ));
        let closures: BTreeMap<OpId, BTreeSet<OpId>> = events
            .iter()
            .map(|e| (e.id, closure_of(&by_id, e.id)))
            .collect();
        concurrent += usize::from(events.iter().any(|c| {
            !is_primary(c)
                && events
                    .iter()
                    .any(|o| !closures[&c.id].contains(&o.id) && !closures[&o.id].contains(&c.id))
        }));
        cancelled += usize::from(r.control().iter().any(|c| c.effective_on.is_empty()));
    }
    for (name, n) in [
        ("undo", undos),
        ("revert", reverts),
        ("revert chain", chains),
        ("batch revert", multi),
        ("concurrent control op", concurrent),
        ("cancelled control op", cancelled),
    ] {
        assert!(n * 10 >= cases, "{name}: only {n} of {cases} histories");
    }
}
