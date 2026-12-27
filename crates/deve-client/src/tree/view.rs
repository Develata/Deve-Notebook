//! The driver retains a cursor, never a second tree. Placements are
//! independent of reachability, even when an ancestor is unplaced.
use crate::{identity::Point, shell::Queued};
use deve_model::{
    NodeId, OpId,
    wire::{ChangeContent, Node, SnapshotContent, TreeChange},
};
use deve_protocol::client::{Content, Failure, Installable};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(super) enum Body {
    Snapshot(Vec<Vec<Node<'static>>>),
    Commit(Vec<Vec<TreeChange<'static>>>),
}

pub(crate) struct Frame {
    pub point: Arc<Point>,
    pub(super) body: Body,
    cost: usize,
}

impl Queued for Frame {
    fn bytes(&self) -> usize {
        self.cost
    }
}

impl Frame {
    pub fn take(
        done: &mut Installable,
        heads: Vec<OpId>,
        previous: Option<&Point>,
    ) -> Result<Self, Failure> {
        let mut cost = 1024 + heads.len() * size_of::<OpId>();
        let mut last = None;
        let mut charge = |id: NodeId, size| {
            if id.is_reserved() || last.is_some_and(|prior| id <= prior) {
                return Err(Failure::Protocol);
            }
            last = Some(id);
            cost += size;
            Ok(())
        };
        let body = match &mut done.content {
            Content::Snapshot(parts) => {
                let mut chunks = Vec::with_capacity(parts.len());
                for part in std::mem::take(parts) {
                    let SnapshotContent::Tree(nodes) = part else {
                        return Err(Failure::Protocol);
                    };
                    for n in &nodes {
                        charge(n.id, size_of::<Node>() + n.name.len())?;
                    }
                    chunks.push(nodes);
                }
                Body::Snapshot(chunks)
            }
            Content::Commit(parts) => {
                if previous.is_none() {
                    return Err(Failure::Protocol);
                }
                let mut chunks = Vec::with_capacity(parts.len());
                for part in std::mem::take(parts) {
                    let ChangeContent::Tree(changes) = part else {
                        return Err(Failure::Protocol);
                    };
                    for c in &changes {
                        let names: usize =
                            c.before.iter().chain(&c.after).map(|p| p.name.len()).sum();
                        charge(c.id, size_of::<TreeChange>() + names)?;
                    }
                    chunks.push(changes);
                }
                Body::Commit(chunks)
            }
        };
        let chunks = match &body {
            Body::Snapshot(v) => v.len(),
            Body::Commit(v) => v.len(),
        };
        cost += chunks * size_of::<Vec<()>>();
        let point = Point::after(
            previous,
            heads,
            done.version.fingerprint,
            done.cursor.clone(),
            0,
        )
        .ok_or(Failure::Protocol)?;
        Ok(Self { point, body, cost })
    }
}

#[derive(Default)]
pub(super) struct View {
    pub nodes: BTreeMap<NodeId, Node<'static>>,
    links: BTreeMap<NodeId, BTreeSet<NodeId>>,
}

impl View {
    pub fn children(&self, parent: NodeId) -> impl Iterator<Item = &Node<'static>> {
        self.links
            .get(&parent)
            .into_iter()
            .flatten()
            .map(|id| &self.nodes[id])
    }

    fn insert(&mut self, node: Node<'static>) {
        self.links.entry(node.parent).or_default().insert(node.id);
        self.nodes.insert(node.id, node);
    }

    pub fn install(&mut self, body: Body) -> Result<super::TreeEvent, Failure> {
        match body {
            Body::Snapshot(parts) => {
                *self = Self::default();
                for node in parts.into_iter().flatten() {
                    self.insert(node);
                }
                Ok(super::TreeEvent::Snapshot)
            }
            Body::Commit(parts) => {
                // Check every old placement before touching the first one.
                // A new parent can follow its children in this same commit.
                for c in parts.iter().flatten() {
                    match (&c.before, self.nodes.get(&c.id)) {
                        (None, None) => (),
                        (Some(p), Some(n))
                            if p.parent == n.parent && p.name == n.name && c.kind == n.kind => {}
                        _ => return Err(Failure::Protocol),
                    }
                }
                let mut changed = Vec::new();
                for c in parts.into_iter().flatten() {
                    changed.push(c.id);
                    if let Some(old) = self.nodes.remove(&c.id) {
                        let siblings = self.links.get_mut(&old.parent).unwrap();
                        siblings.remove(&c.id);
                        if siblings.is_empty() {
                            self.links.remove(&old.parent);
                        }
                    }
                    if let Some(p) = c.after {
                        self.insert(Node {
                            id: c.id,
                            kind: c.kind,
                            parent: p.parent,
                            name: p.name,
                        });
                    }
                }
                Ok(super::TreeEvent::Changed(changed))
            }
        }
    }
}
