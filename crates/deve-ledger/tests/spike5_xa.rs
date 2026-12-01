//! Roadmap Phase 1b, spike 5's format case (the 1a `Xa` case), in one
//! place: the same old buffer reaches two nodes in different arrival orders;
//! both admit the same ops, the edited character is the specified character
//! ID of the old buffer, and the text is `Xa` (`docs/work/1b-b5.md` §F,
//! S5-1).
//!
//! Rows (§F): `t0` inserts "ab" (the old buffer); `tX` inserts "X" on top of
//! it; the grant `g7` names `tX` in `auth_deps`; `e1` deletes position 1 of
//! its replay version `{t0}`, under `g7`; `e1b` is `e1` with `c0` added to
//! `auth_deps`.
//!
//! **The premise is checked, not assumed:** the pasts are computed here by
//! walking the stored ops' own `parents` and `auth_deps`, on every ledger.

mod common;
mod harness;
mod support;

use deve_crdt::text::TextReplica;
use deve_ledger::{Ledger, State};
use deve_model::{CharId, Frontier, NodeId, Op, OpId, Payload};
use harness::{frame, ledger, node};
use std::collections::{BTreeMap, BTreeSet};
use support::World;

/// The closure of `start` under `next`, over the ops stored in `l`; `start`
/// itself is not included unless reached again.
fn closure(l: &Ledger, start: &Frontier, next: impl Fn(&Op) -> Vec<OpId>) -> BTreeSet<OpId> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<OpId> = start.iter().copied().collect();
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            let op = l.op(&id).expect("every dependency is stored");
            stack.extend(next(op));
        }
    }
    seen
}

/// Both dependency sets.
fn both(op: &Op) -> Vec<OpId> {
    op.parents
        .iter()
        .chain(op.auth_deps.iter())
        .copied()
        .collect()
}

/// Own-DAG parents only.
fn parents(op: &Op) -> Vec<OpId> {
    op.parents.iter().copied().collect()
}

/// `ledger_past(o)`: the closure of `o`'s dependencies under both sets.
fn ledger_past(l: &Ledger, o: &Op) -> BTreeSet<OpId> {
    let deps: Frontier = both(o).into_iter().collect();
    closure(l, &deps, both)
}

/// `replay_past(o)`: the closure of `o`'s own-DAG parents (its
/// `text_parents`) under own-DAG parents.
fn replay_past(l: &Ledger, o: &Op) -> BTreeSet<OpId> {
    closure(l, &o.parents, parents)
}

/// Delivers `rows` in order to a fresh ledger pinned to `R1`.
fn node_with(world: &World, rows: &[&str]) -> Ledger {
    let mut l = ledger(&[1]);
    for r in rows {
        l.deliver(&frame(world.get(r)));
    }
    l
}

/// Every stored op with its state.
fn states(l: &Ledger) -> BTreeMap<OpId, State> {
    l.ops().collect()
}

/// The visible characters of document `c0`, as IDs.
fn visible_ids(l: &Ledger, doc: &NodeId) -> Vec<CharId> {
    l.text_replica(doc)
        .expect("c0 has admitted ops")
        .visible()
        .into_iter()
        .map(|c| c.id)
        .collect()
}

/// Every character the admitted inserts of `doc` created.
fn inserted_ids(l: &Ledger, doc: &NodeId) -> BTreeSet<CharId> {
    l.ops()
        .filter(|(_, s)| *s == State::Admitted)
        .filter_map(|(id, _)| {
            let op = l.op(&id)?;
            match (&op.target, &op.payload) {
                (deve_model::Target::Doc(d), Payload::Insert { text, .. }) if d == doc => {
                    Some((id, text.chars().count()))
                }
                _ => None,
            }
        })
        .flat_map(|(op, n)| {
            (0..n).map(move |i| CharId {
                op,
                offset: i as u32,
            })
        })
        .collect()
}

/// The roadmap's case. Per arrival order, on a fresh ledger:
///
/// - the premise: `tX ∈ ledger_past(e)` (and `tX ∈ ledger_past(g7)`, the
///   roadmap's "ancestors of the grant"), and `tX ∉ replay_past(e)`, whose
///   only member is `t0`, for `e` in `{e1, e1b}`;
/// - every op is admitted, and every node stores the same ops in the same
///   states, with equal snapshots;
/// - the deleted character is `CharId (t0, 1)`, the old buffer's `b`, which
///   is the character at position 1 of the replay version `{t0}`;
/// - the text is `Xa`.
///
/// The first two orders are the two topological orders of these seven ops
/// (the chain `g1 → c0 → t0 → tX → g7`, then `e1` and `e1b` either way).
/// The others arrive out of causal order, so the deletes park and the
/// fixpoint admits them.
#[test]
fn same_old_buffer_two_orders_same_character() {
    let world = World::build();
    let doc = node(&world, "c0");
    let t0 = world.id("t0");
    let tx = world.id("tX");
    let b = CharId { op: t0, offset: 1 };

    // The old buffer: on `{t0}` alone, "ab", and position 1 is `(t0, 1)`.
    let old = node_with(&world, &["g1", "c0", "t0"]);
    assert_eq!(old.text(&doc).as_deref(), Some("ab"));
    assert_eq!(visible_ids(&old, &doc)[1], b);

    // e1 and e1b are the same op but for `auth_deps`, and both delete
    // position 1 of the version their parents name.
    let (e1, e1b) = (&world.get("e1").op, &world.get("e1b").op);
    assert_ne!(e1.auth_deps, e1b.auth_deps);
    assert_ne!(world.id("e1"), world.id("e1b"));
    let mut same = e1b.clone();
    same.auth_deps = e1.auth_deps.clone();
    assert_eq!(&same, e1, "e1b differs from e1 only in auth_deps");
    assert_eq!(e1.payload, Payload::Delete { pos: 1, len: 1 });
    assert_eq!(e1.parents.iter().copied().collect::<Vec<_>>(), [t0]);

    let all = ["g1", "c0", "t0", "tX", "g7", "e1", "e1b"];
    let orders: [[&str; 7]; 4] = [
        ["g1", "c0", "t0", "tX", "g7", "e1", "e1b"],
        ["g1", "c0", "t0", "tX", "g7", "e1b", "e1"],
        ["e1b", "e1", "g7", "tX", "t0", "c0", "g1"],
        ["g1", "c0", "t0", "e1", "e1b", "tX", "g7"],
    ];
    let mut reference: Option<Ledger> = None;
    for order in orders {
        let l = node_with(&world, &order);
        // The premise, on this ledger's stored ops.
        for e in ["e1", "e1b"] {
            let op = l.op(&world.id(e)).unwrap();
            let lp = ledger_past(&l, op);
            let rp = replay_past(&l, op);
            assert!(lp.contains(&tx), "{order:?}: tX in ledger_past({e})");
            assert!(lp.contains(&world.id("g7")), "{order:?}: {e}'s grant");
            assert!(!rp.contains(&tx), "{order:?}: tX not in replay_past({e})");
            assert_eq!(rp, BTreeSet::from([t0]), "{order:?}: replay_past({e})");
        }
        let g7 = l.op(&world.id("g7")).unwrap();
        assert!(ledger_past(&l, g7).contains(&tx), "{order:?}: tX before g7");

        // Same admitted set.
        let s = states(&l);
        assert_eq!(s.len(), all.len(), "{order:?}");
        for r in all {
            assert_eq!(
                s.get(&world.id(r)),
                Some(&State::Admitted),
                "{order:?}: {r}"
            );
        }
        // The deleted character and the text.
        let visible = visible_ids(&l, &doc);
        let deleted: Vec<CharId> = inserted_ids(&l, &doc)
            .into_iter()
            .filter(|c| !visible.contains(c))
            .collect();
        assert_eq!(deleted, [b], "{order:?}");
        assert_eq!(
            visible,
            [CharId { op: tx, offset: 0 }, CharId { op: t0, offset: 0 }]
        );
        assert_eq!(l.text(&doc).as_deref(), Some("Xa"), "{order:?}");

        match &reference {
            None => reference = Some(l),
            Some(r) => {
                assert_eq!(states(r), s, "{order:?}");
                assert_eq!(r.snapshot(), l.snapshot(), "{order:?}");
            }
        }
    }
}

/// `e1` alone and `e1b` alone, each in two arrival orders: four nodes, the
/// same character deleted, and `Xa` on each. The two deletes are different
/// ops (different `OpId`s) with the same effect.
#[test]
fn delete_variants_each_delete_the_same_character() {
    let world = World::build();
    let doc = node(&world, "c0");
    let b = CharId {
        op: world.id("t0"),
        offset: 1,
    };
    for e in ["e1", "e1b"] {
        let causal = ["g1", "c0", "t0", "tX", "g7", e];
        let late = [e, "g7", "g1", "tX", "c0", "t0"];
        let mut snapshots = Vec::new();
        for order in [&causal, &late] {
            let l = node_with(&world, order);
            assert!(l.ops().all(|(_, s)| s == State::Admitted), "{e} {order:?}");
            assert_eq!(l.ops().count(), 6);
            let visible = visible_ids(&l, &doc);
            let deleted: Vec<CharId> = inserted_ids(&l, &doc)
                .into_iter()
                .filter(|c| !visible.contains(c))
                .collect();
            assert_eq!(deleted, [b], "{e} {order:?}");
            assert_eq!(l.text(&doc).as_deref(), Some("Xa"), "{e} {order:?}");
            snapshots.push(l.snapshot());
        }
        assert_eq!(snapshots[0], snapshots[1], "{e}");
    }
}
