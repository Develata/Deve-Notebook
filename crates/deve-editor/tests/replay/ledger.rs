//! A small ledger for one text: FugueMax by its definition
//! (`docs/work/1a-semantics.md` §2) with undo and redo by visibility
//! (`docs/work/1b-undo.md` §3.1). Written to be read, not to be fast.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub type OpId = u64;
/// A version, as the set of its ops. It holds the past of each of them.
pub type Version = BTreeSet<OpId>;
/// The inserting op and the place in its text.
pub type CharId = (OpId, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

#[derive(Clone, Debug)]
struct Node {
    value: char,
    /// `None` for a child of the root.
    parent: Option<CharId>,
    side: Side,
    /// `None` is the end of the text.
    right_origin: Option<CharId>,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Insert { at: u32, text: String },
    Delete { at: u32, len: u32 },
    Undo { author: u8, step: u64 },
    Redo { undo: OpId },
}

#[derive(Clone, Debug)]
struct Op {
    author: u8,
    /// The user action it belongs to (the intent).
    step: u64,
    past: Version,
    kind: Kind,
    /// What a delete hides, fixed by its parent version.
    targets: BTreeSet<CharId>,
}

#[derive(Debug, Default)]
pub struct Ledger {
    ops: BTreeMap<OpId, Op>,
    nodes: BTreeMap<CharId, Node>,
    /// All characters ever inserted, in the one order.
    order: Vec<CharId>,
}

impl Ledger {
    /// Adds an op that its writer made on the version `past`.
    pub fn add(&mut self, id: OpId, author: u8, step: u64, past: &Version, kind: Kind) {
        let mut targets = BTreeSet::new();
        match &kind {
            Kind::Insert { at, text } => self.insert(id, past, *at as usize, text),
            Kind::Delete { at, len } => {
                let visible = self.visible(past);
                let (at, len) = (*at as usize, *len as usize);
                targets.extend(&visible[at..at + len]);
            }
            Kind::Undo { .. } | Kind::Redo { .. } => {}
        }
        let op = Op {
            author,
            step,
            past: past.clone(),
            kind,
            targets,
        };
        assert!(self.ops.insert(id, op).is_none(), "the op is new");
    }

    fn insert(&mut self, id: OpId, past: &Version, at: usize, text: &str) {
        let visible = self.visible(past);
        assert!(at <= visible.len());
        let left = at.checked_sub(1).map(|at| visible[at]);
        // The next node of the version behind the left origin, hidden or not.
        let from = left.map_or(0, |left| self.place(left) + 1);
        let mut behind = self.order[from..].iter().copied();
        let right = behind.find(|char| past.contains(&char.0));
        let has_right_child = self.nodes.iter().any(|(char, node)| {
            past.contains(&char.0) && node.parent == left && node.side == Side::Right
        });
        let (mut parent, mut side) = match has_right_child {
            false => (left, Side::Right),
            true => (right, Side::Left),
        };
        for (offset, value) in (0..).zip(text.chars()) {
            let char = (id, offset);
            let node = Node {
                value,
                parent,
                side,
                right_origin: right,
            };
            self.nodes.insert(char, node);
            let place = self
                .order
                .partition_point(|other| self.compare(*other, char) == Ordering::Less);
            self.order.insert(place, char);
            (parent, side) = (Some(char), Side::Right);
        }
    }

    fn place(&self, char: CharId) -> usize {
        self.order.iter().position(|other| *other == char).unwrap()
    }

    /// From a child of the root down to the character.
    fn path(&self, char: CharId) -> Vec<CharId> {
        let mut path: Vec<_> =
            std::iter::successors(Some(char), |char| self.nodes[char].parent).collect();
        path.reverse();
        path
    }

    /// The in-order traversal: left children, the node, right children.
    fn compare(&self, a: CharId, b: CharId) -> Ordering {
        let (path_a, path_b) = (self.path(a), self.path(b));
        let shared = path_a.iter().zip(&path_b).take_while(|(a, b)| a == b);
        let shared = shared.count();
        match (path_a.get(shared), path_b.get(shared)) {
            (None, None) => Ordering::Equal,
            (Some(a), None) => self.against_parent(*a),
            (None, Some(b)) => self.against_parent(*b).reverse(),
            (Some(a), Some(b)) => self.siblings(*a, *b),
        }
    }

    fn against_parent(&self, child: CharId) -> Ordering {
        match self.nodes[&child].side {
            Side::Left => Ordering::Less,
            Side::Right => Ordering::Greater,
        }
    }

    fn siblings(&self, a: CharId, b: CharId) -> Ordering {
        let (node_a, node_b) = (&self.nodes[&a], &self.nodes[&b]);
        match (node_a.side, node_b.side) {
            (Side::Left, Side::Right) => Ordering::Less,
            (Side::Right, Side::Left) => Ordering::Greater,
            (Side::Left, Side::Left) => a.cmp(&b),
            (Side::Right, Side::Right) => {
                // By right origin in reverse order; the end is behind all.
                let origins = match (node_a.right_origin, node_b.right_origin) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Less,
                    (Some(_), None) => Ordering::Greater,
                    (Some(a), Some(b)) => self.compare(b, a),
                };
                origins.then(a.cmp(&b))
            }
        }
    }

    fn undone(&self, id: OpId, version: &Version) -> bool {
        let op = &self.ops[&id];
        version.iter().any(|other| {
            let by = &self.ops[other];
            let hits = match by.kind {
                Kind::Undo { author, step } => {
                    matches!(op.kind, Kind::Insert { .. } | Kind::Delete { .. })
                        && (op.author, op.step) == (author, step)
                        && by.past.contains(&id)
                }
                Kind::Redo { undo } => undo == id,
                Kind::Insert { .. } | Kind::Delete { .. } => false,
            };
            hits && !self.undone(*other, version)
        })
    }

    /// The visible characters of a version, in order.
    pub fn visible(&self, version: &Version) -> Vec<CharId> {
        let undone: BTreeSet<_> = version
            .iter()
            .filter(|id| self.undone(**id, version))
            .collect();
        let mut hidden: BTreeSet<CharId> = BTreeSet::new();
        for id in version.iter().filter(|id| !undone.contains(id)) {
            hidden.extend(&self.ops[id].targets);
        }
        let shown = |char: &&CharId| {
            version.contains(&char.0) && !undone.contains(&char.0) && !hidden.contains(char)
        };
        self.order.iter().filter(shown).copied().collect()
    }

    pub fn value(&self, char: CharId) -> char {
        self.nodes[&char].value
    }

    /// All characters ever inserted, in the order that every version has.
    pub fn order(&self) -> &[CharId] {
        &self.order
    }

    /// The first character with this value.
    pub fn find(&self, value: char) -> Option<CharId> {
        let mut nodes = self.nodes.iter();
        nodes.find(|node| node.1.value == value).map(|node| *node.0)
    }

    pub fn text(&self, version: &Version) -> String {
        let visible = self.visible(version);
        visible.into_iter().map(|char| self.value(char)).collect()
    }

    /// The ops of one user action.
    pub fn ops_of(&self, author: u8, step: u64) -> impl Iterator<Item = OpId> {
        let all = self.ops.iter();
        all.filter(move |(_, op)| {
            (op.author, op.step) == (author, step)
                && matches!(op.kind, Kind::Insert { .. } | Kind::Delete { .. })
        })
        .map(|(id, _)| *id)
    }
}
