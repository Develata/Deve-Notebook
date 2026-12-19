//! Claude's direct text interpreter for the command oracle (P5-6, step 3):
//! FugueMax with `Undo`, from `docs/work/1a-semantics.md` §2 and
//! `docs/work/1b-undo.md` §3.1, recomputing every version from its definition.
//! It keeps the whole list order, hidden characters included, which S1 §3's
//! ranges need and no public replica gives. Its scope: no `Revert`.

use deve_model::{CharId, Op, OpId, Payload};
use std::collections::{BTreeMap, BTreeSet};

/// The text ops of one view, closed under `parents`.
pub type View<'a> = BTreeMap<OpId, &'a Op>;

struct Node {
    value: char,
    /// `None` is the root.
    parent: Option<CharId>,
    /// A right child's right origin, `Some(None)` for the end; a left child
    /// has none.
    right_origin: Option<Option<CharId>>,
}

pub struct Text {
    /// Every character in list order, with its visibility at the view.
    pub order: Vec<(CharId, bool)>,
    pub values: BTreeMap<CharId, char>,
}

impl Text {
    pub fn visible(&self) -> Vec<CharId> {
        let shown = self.order.iter().filter(|(_, v)| *v);
        shown.map(|(c, _)| *c).collect()
    }
}

struct Replay<'a> {
    view: &'a View<'a>,
    /// Each op's past over `parents`, itself included.
    pasts: BTreeMap<OpId, BTreeSet<OpId>>,
    /// Each applied delete's targets.
    targets: BTreeMap<OpId, BTreeSet<CharId>>,
    nodes: BTreeMap<CharId, Node>,
    order: Vec<CharId>,
}

impl Replay<'_> {
    fn version(&self, parents: impl IntoIterator<Item = OpId>) -> BTreeSet<OpId> {
        let pasts = parents.into_iter().flat_map(|p| &self.pasts[&p]);
        pasts.copied().collect()
    }

    /// The characters visible at `v`, in list order.
    fn visible(&self, v: &BTreeSet<OpId>) -> Vec<CharId> {
        // The primary ops of `v` that an `Undo` of `v` covers.
        let mut undone: BTreeSet<OpId> = BTreeSet::new();
        for u in v {
            match &self.view[u].payload {
                Payload::Undo { target } => {
                    undone.extend(self.pasts[u].iter().filter(|o| {
                        let op = self.view[*o];
                        let primary =
                            matches!(op.payload, Payload::Insert { .. } | Payload::Delete { .. });
                        primary && op.author == target.author && op.intent == target.intent
                    }));
                }
                Payload::Insert { .. } | Payload::Delete { .. } => {}
                other => panic!("oracle scope: {other:?}"),
            }
        }
        let active = |d: &OpId| v.contains(d) && !undone.contains(d);
        let deletes = self.targets.iter().filter(|(d, _)| active(d));
        let deleted: BTreeSet<&CharId> = deletes.flat_map(|(_, t)| t).collect();
        let shown = |c: &CharId| active(&c.op) && !deleted.contains(c);
        self.order.iter().copied().filter(shown).collect()
    }

    /// Depth first: left children, the node, right children.
    fn traverse(&self, at: Option<CharId>, out: &mut Vec<CharId>) {
        let children = |left: bool| {
            let here = self.nodes.iter().filter(move |(_, n)| n.parent == at);
            here.filter(move |(_, n)| n.right_origin.is_none() == left)
        };
        for (c, _) in children(true) {
            self.traverse(Some(*c), out);
        }
        out.extend(at);
        // By right origin, the farthest first, then by ID. A right origin is
        // older than its op, so the order so far holds it.
        let rank = |n: &Node| match n.right_origin.unwrap() {
            None => usize::MAX,
            Some(o) => self.order.iter().position(|c| *c == o).unwrap(),
        };
        let mut right: Vec<_> = children(false)
            .map(|(c, n)| (std::cmp::Reverse(rank(n)), *c))
            .collect();
        right.sort();
        for (_, c) in right {
            self.traverse(Some(c), out);
        }
    }

    fn insert(&mut self, id: OpId, pos: u32, text: &str, v: &BTreeSet<OpId>) {
        let left = pos.checked_sub(1).map(|i| self.visible(v)[i as usize]);
        let tree: Vec<CharId> = {
            let in_v = self.order.iter().filter(|c| v.contains(&c.op));
            in_v.copied().collect()
        };
        let after = left.map_or(0, |l| tree.iter().position(|c| *c == l).unwrap() + 1);
        let origin = tree.get(after).copied();
        let has_right_child = self
            .nodes
            .iter()
            .any(|(c, n)| v.contains(&c.op) && n.parent == left && n.right_origin.is_some());
        let mut at = if has_right_child {
            (Some(origin.unwrap()), None)
        } else {
            (left, Some(origin))
        };
        for (offset, value) in (0..).zip(text.chars()) {
            let c = CharId { op: id, offset };
            let (parent, right_origin) = at;
            self.nodes.insert(
                c,
                Node {
                    value,
                    parent,
                    right_origin,
                },
            );
            at = (Some(c), Some(origin));
        }
        let mut order = Vec::new();
        self.traverse(None, &mut order);
        self.order = order;
    }
}

/// Replays a view from its definition.
pub fn replay(view: &View<'_>) -> Text {
    let mut r = Replay {
        view,
        pasts: BTreeMap::new(),
        targets: BTreeMap::new(),
        nodes: BTreeMap::new(),
        order: Vec::new(),
    };
    while r.pasts.len() < view.len() {
        let (id, op) = view
            .iter()
            .find(|(id, op)| {
                !r.pasts.contains_key(*id) && op.parents.iter().all(|p| r.pasts.contains_key(p))
            })
            .expect("a view closed under parents");
        let mut v = r.version(op.parents.iter().copied());
        match &op.payload {
            Payload::Insert { pos, text } => r.insert(*id, *pos, text, &v),
            Payload::Delete { pos, len } => {
                let (lo, hi) = (*pos as usize, (*pos + *len) as usize);
                let hit = r.visible(&v)[lo..hi].iter().copied().collect();
                r.targets.insert(*id, hit);
            }
            _ => {}
        }
        v.insert(*id);
        r.pasts.insert(*id, v);
    }
    let all: BTreeSet<OpId> = view.keys().copied().collect();
    let shown: BTreeSet<CharId> = r.visible(&all).into_iter().collect();
    Text {
        order: r.order.iter().map(|c| (*c, shown.contains(c))).collect(),
        values: r.nodes.iter().map(|(c, n)| (*c, n.value)).collect(),
    }
}
