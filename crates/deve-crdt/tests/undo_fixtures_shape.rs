//! Well-formedness of the undo fixtures (`tests/common/undo_fixtures.rs`,
//! `tests/common/tree_undo_fixtures.rs`). No replica runs here; U1–U3 wire
//! the fixtures into their own tests.
//!
//! Checked: ids are unique and each list is a causal order; every `Undo`
//! outside a deliberate `EmptyUndo` fixture covers a primary op in its
//! past (the reading of "every intent key used"); every `Revert` outside a
//! deliberate `InvalidRevert` fixture lists sorted, distinct control ops in
//! its past; and each expected output is internally consistent: `control()`
//! names exactly the applied control ops with their authors, a cancelled
//! op reports nothing and an effective one its whole reach (rules v1),
//! effectiveness agrees with the `Revert`s that list each op, `undone()`
//! is what the effective `Undo`s cover, and every visible character or
//! listed node exists and is not hidden by an undone insert.

mod common;

use common::tree_undo_fixtures::{tree_undo_errors, tree_undo_fixtures};
use common::undo_fixtures::{text_undo_errors, text_undo_fixtures};
use deve_crdt::{ControlState, ReplayError, UndoneOp, causal_order};
use deve_model::{ActorId, IntentKey, NodeId, NodeRef, OpId, TextEvent, TextOp, TreeEvent, TreeOp};
use std::collections::{BTreeMap, BTreeSet};

/// What the checks need of an event, text or tree.
#[derive(Clone)]
struct Shape {
    id: OpId,
    author: ActorId,
    key: IntentKey,
    parents: Vec<OpId>,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Primary,
    Undo(IntentKey),
    Revert(Vec<OpId>),
}

fn text_shape(e: &TextEvent) -> Shape {
    let kind = match &e.op {
        TextOp::Insert { .. } | TextOp::Delete { .. } => Kind::Primary,
        TextOp::Undo { target } => Kind::Undo(*target),
        TextOp::Revert { targets } => Kind::Revert(targets.clone()),
    };
    shape(e.id, e.author, e.intent, e.text_parents.iter(), kind)
}

fn tree_shape(e: &TreeEvent) -> Shape {
    let kind = match &e.op {
        TreeOp::Move(_) => Kind::Primary,
        TreeOp::Undo { target } => Kind::Undo(*target),
        TreeOp::Revert { targets } => Kind::Revert(targets.clone()),
    };
    shape(e.id, e.author, e.intent, e.parents.iter(), kind)
}

fn shape<'a>(
    id: OpId,
    author: ActorId,
    intent: deve_model::IntentId,
    parents: impl Iterator<Item = &'a OpId>,
    kind: Kind,
) -> Shape {
    Shape {
        id,
        author,
        key: IntentKey { author, intent },
        parents: parents.copied().collect(),
        kind,
    }
}

/// An event list in list order, with pasts and reaches.
struct Graph {
    events: BTreeMap<OpId, Shape>,
    order: Vec<OpId>,
}

impl Graph {
    /// Builds the graph, asserting unique ids and that `list` is causal.
    fn new(name: &str, list: &[Shape]) -> Self {
        let mut events = BTreeMap::new();
        let mut order = Vec::new();
        for e in list {
            for p in &e.parents {
                assert!(
                    events.contains_key(p),
                    "{name}: {:?} before parent {p:?}",
                    e.id
                );
            }
            assert!(
                events.insert(e.id, e.clone()).is_none(),
                "{name}: duplicate {:?}",
                e.id
            );
            order.push(e.id);
        }
        Self { events, order }
    }

    /// `replay_past` of the given parents (closure, the parents included).
    fn past(&self, parents: &[OpId]) -> BTreeSet<OpId> {
        let mut seen = BTreeSet::new();
        let mut stack = parents.to_vec();
        while let Some(id) = stack.pop() {
            if seen.insert(id) {
                stack.extend(self.events[&id].parents.iter().copied());
            }
        }
        seen
    }

    /// Primary ops an `Undo` with `parents` and `target` covers.
    fn covers(&self, parents: &[OpId], target: IntentKey) -> BTreeSet<OpId> {
        self.past(parents)
            .into_iter()
            .filter(|id| {
                let e = &self.events[id];
                matches!(e.kind, Kind::Primary) && e.key == target
            })
            .collect()
    }

    /// Whether a `Revert` with `parents` and `targets` passes V1 (rules v1).
    fn revert_valid(&self, parents: &[OpId], targets: &[OpId]) -> bool {
        let past = self.past(parents);
        !targets.is_empty()
            && targets.windows(2).all(|w| w[0] < w[1])
            && targets.iter().all(|t| {
                past.contains(t)
                    && self
                        .events
                        .get(t)
                        .is_some_and(|e| !matches!(e.kind, Kind::Primary))
            })
    }

    /// `reach` of a control op (U9).
    fn reach(&self, id: OpId) -> BTreeSet<OpId> {
        let e = &self.events[&id];
        match &e.kind {
            Kind::Primary => unreachable!("reach of a primary op"),
            Kind::Undo(target) => self.covers(&e.parents, *target),
            Kind::Revert(targets) => targets.iter().flat_map(|&t| self.reach(t)).collect(),
        }
    }

    /// Asserts V1 shape for every control op of the list.
    fn assert_valid(&self, name: &str) {
        for e in self.events.values() {
            match &e.kind {
                Kind::Primary => {}
                Kind::Undo(target) => assert!(
                    !self.covers(&e.parents, *target).is_empty(),
                    "{name}: {:?} covers nothing",
                    e.id
                ),
                Kind::Revert(targets) => assert!(
                    self.revert_valid(&e.parents, targets),
                    "{name}: {:?} has an invalid target list",
                    e.id
                ),
            }
        }
    }

    /// Asserts that `control` and `undone` are consistent at the version of
    /// the first `n` listed events; returns the undone primary ops.
    fn assert_output(
        &self,
        name: &str,
        n: usize,
        control: &[ControlState],
        undone: &[UndoneOp],
    ) -> BTreeSet<OpId> {
        let prefix: BTreeSet<OpId> = self.order[..n].iter().copied().collect();
        let controls: Vec<OpId> = self.order[..n]
            .iter()
            .copied()
            .filter(|id| !matches!(self.events[id].kind, Kind::Primary))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let got: Vec<OpId> = control.iter().map(|c| c.id).collect();
        assert_eq!(got, controls, "{name} @{n}: control() ids");

        // Rules v1 effectiveness, latest first: a control op is effective
        // iff no effective Revert in the version lists it.
        let mut effective = BTreeMap::new();
        for id in self.order[..n].iter().rev() {
            if matches!(self.events[id].kind, Kind::Primary) {
                continue;
            }
            let cancelled = self.order[..n].iter().any(|r| {
                effective.get(r) == Some(&true)
                    && matches!(&self.events[r].kind, Kind::Revert(t) if t.contains(id))
            });
            effective.insert(*id, !cancelled);
        }
        for c in control {
            assert_eq!(c.author, self.events[&c.id].author, "{name} @{n}: author");
            let reach: Vec<OpId> = self.reach(c.id).into_iter().collect();
            let want = if effective[&c.id] { reach } else { Vec::new() };
            assert_eq!(c.effective_on, want, "{name} @{n}: {:?}", c.id);
        }

        let mut covered: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
        for c in control {
            if matches!(self.events[&c.id].kind, Kind::Undo(_)) {
                for o in &c.effective_on {
                    assert!(prefix.contains(o), "{name} @{n}: reach outside version");
                    covered.entry(*o).or_default().push(c.id);
                }
            }
        }
        let want: Vec<UndoneOp> = covered
            .iter()
            .map(|(&op, by)| UndoneOp {
                op,
                covered_by: by.clone(),
            })
            .collect();
        assert_eq!(undone, want, "{name} @{n}: undone()");
        covered.into_keys().collect()
    }
}

fn check_text(
    name: &str,
    events: &[TextEvent],
    n: usize,
    exp: &common::undo_fixtures::TextUndoOutput,
) {
    let shapes: Vec<Shape> = events.iter().map(text_shape).collect();
    let graph = Graph::new(name, &shapes);
    let undone_ops = graph.assert_output(name, n, &exp.control, &exp.undone);
    let mut seen = BTreeSet::new();
    for c in &exp.visible {
        assert!(seen.insert(c.id), "{name} @{n}: {:?} twice", c.id);
        let e = events[..n]
            .iter()
            .find(|e| e.id == c.id.op)
            .unwrap_or_else(|| panic!("{name} @{n}: {:?} not inserted", c.id));
        let TextOp::Insert { text, .. } = &e.op else {
            panic!("{name} @{n}: {:?} is not an insert", c.id);
        };
        let offset = usize::try_from(c.id.offset).expect("u32 fits usize");
        assert_eq!(
            text.chars().nth(offset),
            Some(c.value),
            "{name}: {:?}",
            c.id
        );
        assert_eq!(c.author, e.author, "{name}: author of {:?}", c.id);
        assert!(!undone_ops.contains(&c.id.op), "{name}: {:?} undone", c.id);
    }
}

fn check_tree(
    name: &str,
    events: &[TreeEvent],
    n: usize,
    exp: &common::tree_undo_fixtures::TreeUndoOutput,
) {
    let shapes: Vec<Shape> = events.iter().map(tree_shape).collect();
    let graph = Graph::new(name, &shapes);
    let undone_ops = graph.assert_output(name, n, &exp.control, &exp.undone);
    let created: BTreeSet<NodeId> = events[..n]
        .iter()
        .filter(|e| matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
        .map(|e| NodeId(e.id.0))
        .collect();
    for (node, entry) in &exp.nodes {
        assert!(
            created.contains(node),
            "{name} @{n}: {node:?} never created"
        );
        assert!(
            entry.parent.is_reserved() || created.contains(&entry.parent),
            "{name} @{n}: parent of {node:?}"
        );
        // Some move that is not undone placed it there.
        let placed = events[..n].iter().any(|e| {
            let TreeOp::Move(m) = &e.op else { return false };
            let child = match m.child {
                NodeRef::New(_) => NodeId(e.id.0),
                NodeRef::Existing(c) => c,
            };
            child == *node
                && m.new_parent == entry.parent
                && m.name == entry.name
                && !undone_ops.contains(&e.id)
        });
        assert!(placed, "{name} @{n}: no live move gives {node:?} {entry:?}");
    }
}

/// Every node a move names is created in its past (V4), for valid lists.
fn assert_v4(name: &str, events: &[TreeEvent]) {
    let shapes: Vec<Shape> = events.iter().map(tree_shape).collect();
    let graph = Graph::new(name, &shapes);
    for e in events {
        if let TreeOp::Move(m) = &e.op {
            let known = known_nodes(
                &graph,
                events,
                &e.parents.iter().copied().collect::<Vec<_>>(),
            );
            if let NodeRef::Existing(c) = m.child {
                assert!(known.contains(&c), "{name}: {:?} names unknown {c:?}", e.id);
            }
            assert!(
                m.new_parent.is_reserved() || known.contains(&m.new_parent),
                "{name}: {:?} has an unknown parent",
                e.id
            );
        }
    }
}

fn known_nodes(graph: &Graph, events: &[TreeEvent], parents: &[OpId]) -> BTreeSet<NodeId> {
    let past = graph.past(parents);
    events
        .iter()
        .filter(|e| past.contains(&e.id))
        .filter(|e| matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
        .map(|e| NodeId(e.id.0))
        .collect()
}

#[test]
fn text_undo_fixtures_are_well_formed() {
    let fixtures = text_undo_fixtures();
    let names: BTreeSet<&str> = fixtures.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names.len(), fixtures.len(), "fixture names are unique");
    assert_eq!(
        fixtures
            .iter()
            .filter(|f| f.name.starts_with("E18"))
            .count(),
        24,
        "E18 in every id order"
    );
    for f in &fixtures {
        assert!(causal_order(&f.events).is_ok(), "{}", f.name);
        let shapes: Vec<Shape> = f.events.iter().map(text_shape).collect();
        Graph::new(&f.name, &shapes).assert_valid(&f.name);
        check_text(&f.name, &f.events, f.events.len(), &f.expected);
        for cp in &f.checkpoints {
            assert!(cp.after <= f.events.len(), "{}", f.name);
            check_text(&f.name, &f.events, cp.after, &cp.expected);
        }
    }
}

#[test]
fn tree_undo_fixtures_are_well_formed() {
    for f in &tree_undo_fixtures() {
        assert!(causal_order(&f.events).is_ok(), "{}", f.name);
        let shapes: Vec<Shape> = f.events.iter().map(tree_shape).collect();
        Graph::new(&f.name, &shapes).assert_valid(&f.name);
        assert_v4(&f.name, &f.events);
        check_tree(&f.name, &f.events, f.events.len(), &f.expected);
        for cp in &f.checkpoints {
            assert!(cp.after <= f.events.len(), "{}", f.name);
            check_tree(&f.name, &f.events, cp.after, &cp.expected);
        }
    }
}

/// The probe's fault is the one its expected error names, and the
/// non-error probes are valid.
fn check_probe(name: &str, setup: &[Shape], probe: &Shape, expected: &Result<(), ReplayError>) {
    let graph = Graph::new(name, setup);
    graph.assert_valid(name);
    let missing = probe.parents.iter().find(|p| !graph.events.contains_key(p));
    let duplicate = graph.events.contains_key(&probe.id);
    match expected {
        Err(ReplayError::MissingParent { event, parent }) => {
            assert_eq!(*event, probe.id, "{name}");
            assert_eq!(missing, Some(parent), "{name}");
            return;
        }
        Err(ReplayError::DuplicateEvent(id)) => {
            assert!(duplicate && *id == probe.id, "{name}");
            return;
        }
        _ => assert!(missing.is_none() && !duplicate, "{name}: parents or id"),
    }
    match (&probe.kind, expected) {
        (Kind::Undo(t), Err(ReplayError::EmptyUndo(id))) => {
            assert_eq!(*id, probe.id, "{name}");
            assert!(graph.covers(&probe.parents, *t).is_empty(), "{name}");
        }
        (Kind::Undo(t), Ok(())) => assert!(!graph.covers(&probe.parents, *t).is_empty(), "{name}"),
        (Kind::Revert(t), Err(ReplayError::InvalidRevert(id))) => {
            assert_eq!(*id, probe.id, "{name}");
            assert!(!graph.revert_valid(&probe.parents, t), "{name}");
        }
        (Kind::Revert(t), Ok(())) => assert!(graph.revert_valid(&probe.parents, t), "{name}"),
        (Kind::Primary, Ok(()) | Err(ReplayError::UnknownNode { .. })) => {}
        _ => panic!("{name}: unexpected probe and result"),
    }
}

#[test]
fn text_undo_errors_are_well_formed() {
    for f in &text_undo_errors() {
        let setup: Vec<Shape> = f.setup.iter().map(text_shape).collect();
        check_probe(&f.name, &setup, &text_shape(&f.probe), &f.expected);
    }
}

#[test]
fn tree_undo_errors_are_well_formed() {
    for f in &tree_undo_errors() {
        let setup: Vec<Shape> = f.setup.iter().map(tree_shape).collect();
        assert_v4(&f.name, &f.setup);
        check_probe(&f.name, &setup, &tree_shape(&f.probe), &f.expected);
        if let TreeOp::Move(m) = &f.probe.op {
            let graph = Graph::new(&f.name, &setup);
            let parents: Vec<OpId> = f.probe.parents.iter().copied().collect();
            let known = known_nodes(&graph, &f.setup, &parents);
            let child = match m.child {
                NodeRef::New(_) => None,
                NodeRef::Existing(c) => Some(c),
            };
            let child_ok = child.is_none_or(|c| known.contains(&c));
            let parent_ok = m.new_parent.is_reserved() || known.contains(&m.new_parent);
            match f.expected {
                Ok(()) => assert!(child_ok && parent_ok, "{}", f.name),
                Err(ReplayError::UnknownNode { event, node }) => {
                    assert_eq!(event, f.probe.id, "{}", f.name);
                    // Exactly one fault, and it is the named node.
                    assert!(child_ok != parent_ok, "{}: one fault", f.name);
                    let bad = if child_ok {
                        m.new_parent
                    } else {
                        child.expect("child")
                    };
                    assert_eq!(node, bad, "{}", f.name);
                }
                _ => panic!("{}: unexpected move result", f.name),
            }
        }
    }
}
