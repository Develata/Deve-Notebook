use deve_crdt::{
    ControlState, UndoneOp,
    testkit::UndoTextModel,
    text::{ReferenceText, TextReplica, VisibleChar},
    tree::{MoveTree, TreeEntry, TreeReplica},
};
use deve_model::{
    ActorId, CharId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, TextEvent,
    TextOp, TreeEvent, TreeMove, TreeOp,
};
use epoch_model::{Kind::*, replay::Hot, *};

fn id(i: Id) -> OpId {
    OpId::from_u64(i as u64 + 1)
}
fn actor(i: u8) -> ActorId {
    ActorId::from_u64(i.into())
}
fn key(a: u8, k: u8) -> IntentKey {
    IntentKey {
        author: actor(a),
        intent: IntentId::from_u64(k.into()),
    }
}
fn node(i: Id) -> NodeId {
    if i == ROOT {
        NodeId::ROOT
    } else {
        NodeId(id(i).0)
    }
}
fn targets(s: Set) -> Vec<OpId> {
    ids(s).map(id).collect()
}

fn check(log: &[Op], h: &Hot) {
    let mut a = ReferenceText::default();
    let mut b = UndoTextModel::default();
    let mut tree = MoveTree::default();
    for (i, o) in log.iter().enumerate() {
        if h.all & bit(i) == 0 || o.dag == Dag::Repo || o.proposal {
            continue;
        }
        let parents = ids(o.parents).map(id).collect::<Frontier>();
        let IntentKey { author, intent } = key(o.author, o.intent);
        if o.dag == Dag::Tree {
            let op = match o.kind {
                Move(n, p, t) => TreeOp::Move(TreeMove {
                    child: n.map_or(NodeRef::New(NodeKind::Dir), |x| NodeRef::Existing(node(x))),
                    new_parent: node(p),
                    name: t.into(),
                }),
                Undo(a, k) => TreeOp::Undo { target: key(a, k) },
                Revert(s) => TreeOp::Revert {
                    targets: targets(s),
                },
                _ => unreachable!(),
            };
            tree.apply(&TreeEvent {
                id: id(i),
                parents,
                author,
                intent,
                op,
            })
            .unwrap();
        } else {
            let op = match o.kind {
                Ins(p, s) => TextOp::Insert {
                    pos: p as u32,
                    text: s.into(),
                },
                Del(p, n) => TextOp::Delete {
                    pos: p as u32,
                    len: n as u32,
                },
                Undo(a, k) => TextOp::Undo { target: key(a, k) },
                Revert(s) => TextOp::Revert {
                    targets: targets(s),
                },
                _ => unreachable!(),
            };
            let e = TextEvent {
                id: id(i),
                text_parents: parents,
                auth_deps: Frontier::root(),
                author,
                intent,
                op,
            };
            a.apply(&e).unwrap();
            b.apply(&e).unwrap();
        }
    }
    let full = judge::observe(log, h.all, h.all, 0);
    assert_eq!(h.observe(h.all, 0), full, "{log:?}");
    let v = full.main;
    let undone = |d| {
        v.undone
            .iter()
            .filter(|(i, _)| log[**i].dag == d)
            .map(|(&i, &s)| UndoneOp {
                op: id(i),
                covered_by: targets(s),
            })
            .collect::<Vec<_>>()
    };
    let control = |d| {
        v.controls
            .iter()
            .filter(|(i, _)| log[**i].dag == d)
            .map(|(&i, &(a, s))| ControlState {
                id: id(i),
                author: actor(a),
                effective_on: targets(s),
            })
            .collect::<Vec<_>>()
    };
    let visible: Vec<_> = v
        .text
        .iter()
        .map(|&((i, k), value, a)| VisibleChar {
            id: CharId {
                op: id(i),
                offset: k as u32,
            },
            value,
            author: actor(a),
        })
        .collect();
    for (chars, u, c) in [
        (a.visible(), a.undone(), a.control()),
        (b.visible(), b.undone(), b.control()),
    ] {
        assert_eq!(visible, chars, "{log:?}");
        assert_eq!(undone(Dag::Text), u);
        assert_eq!(control(Dag::Text), c);
    }
    assert_eq!(
        tree.nodes(),
        v.tree
            .into_iter()
            .map(|(i, (p, n))| (
                node(i),
                TreeEntry {
                    parent: node(p),
                    name: n.into()
                }
            ))
            .collect()
    );
    assert_eq!(tree.undone(), undone(Dag::Tree));
    assert_eq!(tree.control(), control(Dag::Tree));
}

#[test]
fn replay_main_through_shrinkage_and_promotion() {
    let mut t = scenario::Trace::new(epoch::Rule::Main);
    let x = |kind, parents| Op::new(kind, parents).under(0).with(bit(0));
    let a = |kind, parents| Op::new(kind, parents).by(2, 1).under(1).with(bit(1));
    for op in [
        Op::new(Grant(1, true), 0),
        Op::new(Grant(2, true), 0),
        a(Ins(0, "ab"), 0),
        x(Del(1, 1), bit(2)),
        x(Undo(1, 1), bit(3)),
        x(Revert(bit(4)), bit(4)),
        x(Move(None, ROOT, "c"), 0),
        x(Undo(1, 1), bit(6)).tree(),
        x(Move(Some(6), ROOT, "m"), bit(7)),
        Op::new(Revoke(0), bit(0)),
        a(Move(Some(6), ROOT, "n"), bit(6)),
        a(Undo(1, 1), bit(3)),
        a(Anchor(bit(5) | bit(8), None), 0).with(bit(1) | bit(5) | bit(8)),
    ] {
        t.push(op);
        t.compare();
        let mut selected = Hot::default();
        for i in ids(t.main()) {
            selected.add(i, t.log[i]).unwrap();
        }
        check(&t.log, &selected);
    }
}

#[test]
fn v1() {
    // Exhaust every parent subset for three steps and a fixed alphabet.
    let mut seen = 0;
    for tree in [false, true] {
        let mut layer = vec![(vec![], Hot::default())];
        for _ in 0..3 {
            let mut next = vec![];
            for (log, h) in layer {
                for p in 0..=h.all {
                    let mut actions = if tree {
                        vec![
                            Move(None, ROOT, "a"),
                            Move(Some(0), ROOT, "b"),
                            Move(Some(0), 1, "c"),
                            Move(Some(1), 0, "d"),
                        ]
                    } else {
                        vec![Ins(0, "aλ"), Ins(1, "b"), Del(0, 1), Ins(2, "c")]
                    };
                    actions.extend([Undo(1, 1), Revert(bit(1))]);
                    for kind in actions {
                        let mut o = Op::new(kind, p);
                        if tree {
                            o = o.tree()
                        }
                        if log.len() == 2 {
                            o = o.by(2, 1)
                        }
                        let mut copy = h.clone();
                        if copy.push(o).is_ok() {
                            let mut l = log.clone();
                            l.push(o);
                            check(&l, &copy);
                            seen += 1;
                            assert!(seen < 4000 && next.len() < 4000);
                            next.push((l, copy));
                        }
                    }
                }
            }
            layer = next;
        }
    }
    assert_eq!(seen, 149);
    println!("v1 agreement: {seen} valid nonempty prefixes");
}
#[test]
fn skipped_move_and_competing_reverts() {
    let mut h = Hot::default();
    let mut log = vec![];
    for o in [
        Op::new(Move(None, ROOT, "p"), 0),
        Op::new(Move(None, ROOT, "q"), 0),
        Op::new(Move(Some(0), 1, "p"), 3).by(1, 2),
        Op::new(Move(Some(1), 0, "q"), 3),
        Op::new(Undo(1, 2), 12).tree().by(2, 1),
        Op::new(Revert(16), 16).tree(),
        Op::new(Revert(16), 16).tree(),
        Op::new(Revert(32), 96).tree(),
    ] {
        h.push(o).unwrap();
        log.push(o);
        check(&log, &h)
    }
}
#[test]
fn oracle_detects_corruption() {
    let log = [Op::new(Ins(0, "ab"), 0), Op::new(Del(0, 1), 1)];
    let mut h = Hot::default();
    for o in log {
        h.push(o).unwrap();
    }
    let expected = judge::observe(&log, 3, 3, 0);
    assert_eq!(h.observe(3, 0), expected);
    h.rows.get_mut(&1).unwrap().targets.clear();
    assert_ne!(h.observe(3, 0), expected);
}

#[test]
fn every_id_order_for_three_multiscalar_inserts() {
    for a in 0..3 {
        for b in 0..3 {
            if b == a {
                continue;
            }
            let ranks = [a, b, 3 - a - b];
            let mut h = Hot::default();
            let mut log = vec![];
            let mut reference = ReferenceText::default();
            for (slot, s) in ["xλ", "pq", "🦀z"].into_iter().enumerate() {
                let mut op = Op::new(Ins(usize::from(slot > 0), s), Set::from(slot > 0));
                op.rank = Some(ranks[slot]);
                let event = TextEvent {
                    id: id(op.order(slot)),
                    text_parents: ids(op.parents).map(|i| id(ranks[i].into())).collect(),
                    auth_deps: Frontier::root(),
                    author: actor(1),
                    intent: IntentId::from_u64(1),
                    op: TextOp::Insert {
                        pos: u32::from(slot > 0),
                        text: s.into(),
                    },
                };
                reference.apply(&event).unwrap();
                log.push(op);
                h.push(op).unwrap();
                let view = judge::observe(&log, h.all, h.all, 0);
                assert_eq!(h.observe(h.all, 0), view);
                let expected: Vec<_> = view
                    .main
                    .text
                    .iter()
                    .map(|&((i, k), value, a)| VisibleChar {
                        id: CharId {
                            op: id(log[i].order(i)),
                            offset: k as u32,
                        },
                        value,
                        author: actor(a),
                    })
                    .collect();
                assert_eq!(reference.visible(), expected);
            }
        }
    }
}
