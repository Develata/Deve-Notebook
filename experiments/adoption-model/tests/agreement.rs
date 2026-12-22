//! DESIGN.md §2: on v1 histories the model equals the kernels, in every
//! output and in every refusal.
//!
//! The kernels are fed in several arrival orders. The model never sees an
//! order: it is asked for the set of ops applied so far.

use adoption_model::judge::{History, Reject};
use adoption_model::op::{Actor, Dag, Ix, Key, Kind, MAIN, Node, Op, Set};
use adoption_model::rights::everything;
use deve_crdt::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, TreeHistoryConfig, TreeUndoConfig, UNDO_KEYS,
    UndoTextModel, delivery_orders, random_delivery_order, text_undo_history, tree_undo_history,
};
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, VisibleChar};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeReplica};
use deve_crdt::{ControlState, ReplayError, UndoneOp};
use deve_model::{
    ActorId, CharId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, TextEvent,
    TextOp, TreeEvent, TreeMove, TreeOp,
};
use std::collections::BTreeMap;

const DOC: Dag = Dag::Text(None);

// ---- Translation, model to kernel ----

fn op_id(h: &History, i: Ix) -> OpId {
    OpId::from_u64(h.op(i).id)
}

fn frontier(h: &History, s: Set) -> Frontier {
    s.iter().map(|i| op_id(h, i)).collect()
}

fn intent_key(k: Key) -> IntentKey {
    IntentKey {
        author: ActorId::from_u64(k.author.0.into()),
        intent: IntentId::from_u64(k.intent.into()),
    }
}

fn node_id(h: &History, n: Node) -> NodeId {
    match n {
        Node::Root => NodeId::ROOT,
        Node::Trash => NodeId::TRASH,
        Node::Of(i) => NodeId(op_id(h, i).0),
    }
}

/// `Revert` targets are sorted by op ID on the wire. The model's are a set.
fn targets(h: &History, s: Set) -> Vec<OpId> {
    let mut ids: Vec<OpId> = s.iter().map(|i| op_id(h, i)).collect();
    ids.sort_unstable();
    ids
}

fn u32_of(n: usize) -> u32 {
    n.try_into().expect("a small number")
}

/// `op` is given apart from `h`, because it may be one that `h` refuses.
fn text_event(h: &History, op: &Op) -> TextEvent {
    let key = intent_key(op.key());
    TextEvent {
        id: OpId::from_u64(op.id),
        author: key.author,
        intent: key.intent,
        text_parents: frontier(h, op.parents),
        auth_deps: Frontier::root(),
        op: match &op.kind {
            Kind::Insert { pos, text } => TextOp::Insert {
                pos: u32_of(*pos),
                text: text.clone(),
            },
            Kind::Delete { pos, len } => TextOp::Delete {
                pos: u32_of(*pos),
                len: u32_of(*len),
            },
            Kind::Undo { key } => TextOp::Undo {
                target: intent_key(*key),
            },
            Kind::Revert { targets: t } => TextOp::Revert {
                targets: targets(h, *t),
            },
            other => panic!("not a text op: {other:?}"),
        },
    }
}

fn tree_event(h: &History, op: &Op) -> TreeEvent {
    let key = intent_key(op.key());
    TreeEvent {
        id: OpId::from_u64(op.id),
        author: key.author,
        intent: key.intent,
        parents: frontier(h, op.parents),
        op: match &op.kind {
            Kind::Move {
                child,
                parent,
                name,
            } => TreeOp::Move(TreeMove {
                child: match child {
                    None => NodeRef::New(NodeKind::Dir),
                    Some(n) => NodeRef::Existing(node_id(h, *n)),
                },
                new_parent: node_id(h, *parent),
                name: name.clone(),
            }),
            Kind::Undo { key } => TreeOp::Undo {
                target: intent_key(*key),
            },
            Kind::Revert { targets: t } => TreeOp::Revert {
                targets: targets(h, *t),
            },
            other => panic!("not a tree op: {other:?}"),
        },
    }
}

fn reject(e: &ReplayError) -> Reject {
    match e {
        ReplayError::EmptyOperation(_) => Reject::EmptyOperation,
        ReplayError::OutOfRange { .. } => Reject::OutOfRange,
        ReplayError::EmptyUndo(_) => Reject::EmptyUndo,
        ReplayError::InvalidRevert(_) => Reject::InvalidRevert,
        ReplayError::ReservedNode { .. } => Reject::ReservedNode,
        ReplayError::UnknownNode { .. } => Reject::UnknownNode,
        other => panic!("no counterpart in the model: {other}"),
    }
}

// ---- Translation, kernel to model ----

/// The index of every op of a generated history, by kernel ID.
type Names = BTreeMap<OpId, Ix>;

fn number(bytes: &[u8]) -> u64 {
    let last = bytes.last_chunk::<8>().expect("an ID has 8 bytes");
    u64::from_be_bytes(*last)
}

fn key_of(k: IntentKey) -> Key {
    Key {
        author: Actor(number(&k.author.0).try_into().expect("a small actor")),
        intent: number(&k.intent.0).try_into().expect("a small intent"),
    }
}

fn set_of(names: &Names, f: &Frontier) -> Set {
    f.iter().map(|id| names[id]).collect()
}

fn node_of(names: &Names, n: NodeId) -> Node {
    match n {
        NodeId::ROOT => Node::Root,
        NodeId::TRASH => Node::Trash,
        _ => Node::Of(names[&OpId(n.0)]),
    }
}

fn op(id: OpId, key: IntentKey, dag: Dag, parents: Set, kind: Kind) -> Op {
    let key = key_of(key);
    Op {
        id: number(&id.0),
        author: key.author,
        intent: key.intent,
        branch: MAIN,
        dag,
        parents,
        auth: Set::EMPTY,
        kind,
    }
}

fn model_of_text(events: &[TextEvent]) -> History {
    let (mut h, mut names) = (History::new(everything), Names::new());
    for e in events {
        let kind = match &e.op {
            TextOp::Insert { pos, text } => Kind::Insert {
                pos: *pos as usize,
                text: text.clone(),
            },
            TextOp::Delete { pos, len } => Kind::Delete {
                pos: *pos as usize,
                len: *len as usize,
            },
            TextOp::Undo { target } => Kind::Undo {
                key: key_of(*target),
            },
            TextOp::Revert { targets } => Kind::Revert {
                targets: targets.iter().map(|t| names[t]).collect(),
            },
        };
        let key = IntentKey {
            author: e.author,
            intent: e.intent,
        };
        let parents = set_of(&names, &e.text_parents);
        let i = h.push(op(e.id, key, DOC, parents, kind));
        names.insert(e.id, i.expect("a valid history"));
    }
    h
}

fn model_of_tree(events: &[TreeEvent]) -> History {
    let (mut h, mut names) = (History::new(everything), Names::new());
    for e in events {
        let kind = match &e.op {
            TreeOp::Move(m) => Kind::Move {
                child: match m.child {
                    NodeRef::New(_) => None,
                    NodeRef::Existing(n) => Some(node_of(&names, n)),
                },
                parent: node_of(&names, m.new_parent),
                name: m.name.clone(),
            },
            TreeOp::Undo { target } => Kind::Undo {
                key: key_of(*target),
            },
            TreeOp::Revert { targets } => Kind::Revert {
                targets: targets.iter().map(|t| names[t]).collect(),
            },
        };
        let key = IntentKey {
            author: e.author,
            intent: e.intent,
        };
        let parents = set_of(&names, &e.parents);
        let i = h.push(op(e.id, key, Dag::Tree, parents, kind));
        names.insert(e.id, i.expect("a valid history"));
    }
    h
}

// ---- The compared outputs ----

fn visible(h: &History, s: Set) -> Vec<VisibleChar> {
    let shown = h.visible(s, DOC).into_iter().map(|c| VisibleChar {
        id: CharId {
            op: op_id(h, c.op),
            offset: u32_of(c.k),
        },
        value: h.value(c),
        author: ActorId::from_u64(h.author(c).0.into()),
    });
    shown.collect()
}

fn undone(h: &History, s: Set) -> Vec<UndoneOp> {
    let state = h.state(s);
    let undoes = |u: Ix, o: Ix| matches!(h.op(u).kind, Kind::Undo { .. }) && h.covers(u).has(o);
    let mut out: Vec<UndoneOp> = state
        .undone
        .iter()
        .map(|o| UndoneOp {
            op: op_id(h, o),
            covered_by: targets(h, state.effective.filter(|u| undoes(u, o))),
        })
        .collect();
    out.sort_by_key(|u| u.op);
    out
}

fn control(h: &History, s: Set) -> Vec<ControlState> {
    let effective = h.state(s).effective;
    let mut out: Vec<ControlState> = s
        .filter(|c| h.op(c).is_control())
        .iter()
        .map(|c| ControlState {
            id: op_id(h, c),
            author: ActorId::from_u64(h.op(c).author.0.into()),
            effective_on: if effective.has(c) {
                targets(h, h.reach(c))
            } else {
                Vec::new()
            },
        })
        .collect();
    out.sort_by_key(|c| c.id);
    out
}

fn nodes(h: &History, s: Set) -> BTreeMap<NodeId, TreeEntry> {
    let tree = h.tree(s).into_iter().map(|(n, e)| {
        let parent = node_id(h, e.parent);
        let entry = TreeEntry {
            parent,
            name: e.name,
        };
        (node_id(h, n), entry)
    });
    tree.collect()
}

fn same_text<R: TextReplica>(h: &History, s: Set, replica: &R) {
    assert_eq!(visible(h, s), replica.visible(), "visible() at {s:?}");
    assert_eq!(undone(h, s), replica.undone(), "undone() at {s:?}");
    assert_eq!(control(h, s), replica.control(), "control() at {s:?}");
}

fn same_tree(h: &History, s: Set, replica: &MoveTree) {
    assert_eq!(nodes(h, s), replica.nodes(), "nodes() at {s:?}");
    assert_eq!(undone(h, s), replica.undone(), "undone() at {s:?}");
    assert_eq!(control(h, s), replica.control(), "control() at {s:?}");
}

/// P1(c) for the model's own shortcut: the order of `s` is the order of the
/// whole history restricted to `s`.
fn same_order(h: &History, s: Set) {
    assert_eq!(h.order_by_definition(s, DOC), h.full_order(s, DOC));
}

fn replay_text<R: TextReplica>(h: &History, events: &[TextEvent], order: &[usize]) {
    let (mut replica, mut s) = (R::default(), Set::EMPTY);
    for &i in order {
        replica.apply(&events[i]).expect("a valid history");
        s = s.with(i);
        same_text(h, s, &replica);
    }
}

fn replay_tree(h: &History, events: &[TreeEvent], order: &[usize]) {
    let (mut replica, mut s) = (MoveTree::default(), Set::EMPTY);
    for &i in order {
        replica.apply(&events[i]).expect("a valid history");
        s = s.with(i);
        same_tree(h, s, &replica);
    }
}

// ---- Random histories ----

/// At most this many steps, so that a history fits a `Set`.
const STEPS: usize = 40;

#[test]
fn random_text_histories_agree() {
    let mut rng = Rng::new(0xade_0001);
    let (mut controls, mut hidden) = (0, 0);
    for round in 0..400u64 {
        let text = TextHistoryConfig {
            replicas: 2 + (round % 3) as usize,
            steps: STEPS,
            ..TextHistoryConfig::default()
        };
        let cfg = TextUndoConfig {
            text,
            ..TextUndoConfig::default()
        };
        let events = text_undo_history(&mut rng, &cfg);
        let h = model_of_text(&events);
        for _ in 0..3 {
            let order = random_delivery_order(&events, &mut rng);
            replay_text::<ReferenceText>(&h, &events, &order);
            replay_text::<UndoTextModel>(&h, &events, &order);
            replay_text::<EgWalkerText>(&h, &events, &order);
            for n in 0..=order.len() {
                same_order(&h, order[..n].iter().copied().collect());
            }
        }
        controls += h.all().filter(|i| h.op(i).is_control()).len();
        hidden += h.full_order(h.all(), DOC).len() - h.visible(h.all(), DOC).len();
    }
    // The generator did not degenerate.
    assert!(controls > 400 && hidden > 400, "{controls} {hidden}");
}

#[test]
fn random_tree_histories_agree() {
    let mut rng = Rng::new(0xade_0002);
    let mut controls = 0;
    for round in 0..400u64 {
        let tree = TreeHistoryConfig {
            replicas: 2 + (round % 3) as usize,
            steps: STEPS,
            ..TreeHistoryConfig::default()
        };
        let cfg = TreeUndoConfig {
            tree,
            ..TreeUndoConfig::default()
        };
        let events = tree_undo_history(&mut rng, &cfg);
        let h = model_of_tree(&events);
        for _ in 0..3 {
            let order = random_delivery_order(&events, &mut rng);
            replay_tree(&h, &events, &order);
        }
        controls += h.all().filter(|i| h.op(i).is_control()).len();
    }
    assert!(controls > 400, "{controls}");
}

// ---- Every small history ----

/// Two keys of two authors. Control ops take the first, so they share a key
/// with primary ops and a judge that covers control ops is caught.
fn keys() -> [Key; 2] {
    [key_of(UNDO_KEYS[0]), key_of(UNDO_KEYS[2])]
}

/// Every set of parents that is an antichain.
fn antichains(h: &History) -> Vec<Set> {
    let subsets = (0..1u32 << h.len()).map(|bits| h.all().filter(|i| bits >> i & 1 == 1));
    subsets.filter(|&s| h.heads(s) == s).collect()
}

fn control_kinds(h: &History) -> Vec<Kind> {
    let undos = keys().map(|key| Kind::Undo { key });
    let sets = (0..1u32 << h.len()).map(|bits| h.all().filter(|i| bits >> i & 1 == 1));
    let reverts = sets.map(|targets| Kind::Revert { targets });
    undos.into_iter().chain(reverts).collect()
}

/// Every text op at a version of `len` visible characters, one step out of
/// range included.
fn text_kinds(h: &History, parents: Set) -> Vec<(Key, Kind)> {
    let len = h.visible(h.closure(parents), DOC).len();
    let mut primary = vec![Kind::Insert {
        pos: 0,
        text: String::new(),
    }];
    for pos in 0..=len + 1 {
        for text in ["x", "yz"] {
            let text = text.to_owned();
            primary.push(Kind::Insert { pos, text });
        }
        primary.extend((0..=len + 1 - pos).map(|len| Kind::Delete { pos, len }));
    }
    with_keys(primary, control_kinds(h))
}

fn tree_kinds(h: &History) -> Vec<(Key, Kind)> {
    // Every op as a node, so also names that no move created.
    let known = h.all().iter().map(Node::Of);
    let nodes: Vec<Node> = [Node::Root, Node::Trash].into_iter().chain(known).collect();
    let mut primary = Vec::new();
    for child in std::iter::once(None).chain(nodes.iter().copied().map(Some)) {
        for &parent in &nodes {
            let name = format!("n{}", h.len());
            primary.push(Kind::Move {
                child,
                parent,
                name,
            });
        }
    }
    with_keys(primary, control_kinds(h))
}

fn with_keys(primary: Vec<Kind>, control: Vec<Kind>) -> Vec<(Key, Kind)> {
    let [first, _] = keys();
    let primary = primary
        .into_iter()
        .flat_map(|kind| keys().map(|key| (key, kind.clone())));
    let control = control.into_iter().map(|kind| (first, kind));
    primary.chain(control).collect()
}

/// Calls `visit(history, op)` for every op that could extend every history
/// of fewer than `n` ops, and goes on with the ones the model admits.
/// `parents` × ID rank × `kinds` is the whole choice.
fn extend(
    h: &mut History,
    n: usize,
    dag: Dag,
    count: &mut usize,
    visit: &mut dyn FnMut(&mut History, Op) -> bool,
) {
    if h.len() == n {
        return;
    }
    for parents in antichains(h) {
        let kinds = match dag {
            Dag::Tree => tree_kinds(h),
            _ => text_kinds(h, parents),
        };
        for rank in 0..=h.len() {
            for (key, kind) in &kinds {
                *count += 1;
                assert!(*count < 20_000_000, "the enumeration is out of bounds");
                let op = Op {
                    id: h.id_at(rank),
                    author: key.author,
                    intent: key.intent,
                    branch: MAIN,
                    dag,
                    parents,
                    auth: Set::EMPTY,
                    kind: kind.clone(),
                };
                if visit(h, op) {
                    extend(h, n, dag, count, visit);
                    h.pop();
                }
            }
        }
    }
}

#[test]
fn every_text_history_of_three_ops_agrees() {
    let (mut count, mut rejects) = (0, BTreeMap::new());
    // The kernel state of every prefix of the history being extended.
    let mut stack = vec![ReferenceText::default()];
    let mut visit = |h: &mut History, op: Op| {
        stack.truncate(h.len() + 1);
        let event = text_event(h, &op);
        let mut replica = stack.last().expect("the empty state").clone();
        let kernel = replica.apply(&event).map_err(|e| reject(&e));
        let model = h.push(op).map(drop);
        assert_eq!(model, kernel, "{event:?}");
        if let Err(e) = model {
            *rejects.entry(e).or_insert(0) += 1;
            return false;
        }
        let events: Vec<TextEvent> = h.all().iter().map(|i| text_event(h, h.op(i))).collect();
        for order in delivery_orders(&events, 6) {
            replay_text::<EgWalkerText>(h, &events, &order);
            for n in 0..=order.len() {
                same_order(h, order[..n].iter().copied().collect());
            }
        }
        same_text(h, h.all(), &replica);
        stack.push(replica);
        true
    };
    extend(
        &mut History::new(everything),
        3,
        DOC,
        &mut count,
        &mut visit,
    );
    println!("{count} ops judged, refused: {rejects:?}");
    assert_eq!(rejects.len(), 4, "{rejects:?}");
}

#[test]
fn every_tree_history_of_three_ops_agrees() {
    let (mut count, mut rejects) = (0, BTreeMap::new());
    let mut stack = vec![MoveTree::default()];
    let mut visit = |h: &mut History, op: Op| {
        stack.truncate(h.len() + 1);
        let event = tree_event(h, &op);
        let mut replica = stack.last().expect("the empty state").clone();
        let kernel = replica.apply(&event).map_err(|e| reject(&e));
        let model = h.push(op).map(drop);
        assert_eq!(model, kernel, "{event:?}");
        if let Err(e) = model {
            *rejects.entry(e).or_insert(0) += 1;
            return false;
        }
        let events: Vec<TreeEvent> = h.all().iter().map(|i| tree_event(h, h.op(i))).collect();
        for order in delivery_orders(&events, 6) {
            replay_tree(h, &events, &order);
        }
        same_tree(h, h.all(), &replica);
        stack.push(replica);
        true
    };
    extend(
        &mut History::new(everything),
        3,
        Dag::Tree,
        &mut count,
        &mut visit,
    );
    println!("{count} ops judged, refused: {rejects:?}");
    assert_eq!(rejects.len(), 4, "{rejects:?}");
}

/// Three ops cannot make a cycle: two nodes and two moves are needed. So
/// every pair of moves, in every relation, over two given directories.
#[test]
fn every_pair_of_moves_over_two_directories_agrees() {
    let mut h = History::new(everything);
    for name in ["P", "Q"] {
        let id = h.id_at(h.len());
        let kind = Kind::Move {
            child: None,
            parent: Node::Root,
            name: name.into(),
        };
        let [first, _] = keys();
        h.push(Op {
            id,
            author: first.author,
            intent: 99,
            branch: MAIN,
            dag: Dag::Tree,
            parents: h.replay_heads(h.all()),
            auth: Set::EMPTY,
            kind,
        })
        .expect("a directory");
    }
    let into = |h: &History, i: Ix| match &h.op(i).kind {
        Kind::Move { child, parent, .. } => Some((child.unwrap_or(Node::Of(i)), *parent)),
        _ => None,
    };
    let (p, q) = (Node::Of(0), Node::Of(1));
    let (mut count, mut cycles) = (0, 0);
    let mut visit = |h: &mut History, op: Op| {
        // The new ops all know both directories.
        if h.len() == 4 || !h.closure(op.parents).has(1) || h.push(op).is_err() {
            return false;
        }
        let events: Vec<TreeEvent> = h.all().iter().map(|i| tree_event(h, h.op(i))).collect();
        for order in delivery_orders(&events, 2) {
            replay_tree(h, &events, &order);
        }
        let moves: Vec<_> = h.all().iter().filter_map(|i| into(h, i)).collect();
        cycles += usize::from(moves.contains(&(p, q)) && moves.contains(&(q, p)));
        true
    };
    extend(&mut h, 4, Dag::Tree, &mut count, &mut visit);
    println!("{count} ops judged, {cycles} histories that move P and Q into each other");
    assert!(cycles > 0);
}
