//! Big-endian PATRICIA union, ported from P1. On ties the first entry wins.
use super::super::{Result, StoreError};

pub(super) type Id = u64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Node<R = Id> {
    Leaf {
        key: u64,
        pos: u64,
    },
    Branch {
        prefix: u64,
        bit: u8,
        left: R,
        right: R,
        size: u64,
    },
}

impl<R> Node<R> {
    pub(super) fn size(self) -> u64 {
        match self {
            Self::Leaf { .. } => 1,
            Self::Branch { size, .. } => size,
        }
    }
}

pub(super) trait Nodes {
    fn node(&self, id: Id) -> Result<Node>;
}

pub(super) fn size(nodes: &impl Nodes, root: Option<Id>) -> Result<u64> {
    root.map_or(Ok(0), |id| Ok(nodes.node(id)?.size()))
}

pub(super) fn prefix(key: u64, bit: u8) -> u64 {
    key & !(u64::MAX >> (63 - bit))
}

pub(super) fn right_side(key: u64, bit: u8) -> bool {
    key & (1 << bit) != 0
}

pub(super) fn get(nodes: &impl Nodes, root: Option<Id>, key: u64) -> Result<Option<u64>> {
    get_with(root, key, |id| nodes.node(id).map(Some))
}

/// The caller can end a path when it has completed a frontier map.
/// A storage failure must always propagate through the outer Result.
pub(super) fn get_with(
    mut root: Option<Id>,
    key: u64,
    mut fetch: impl FnMut(Id) -> Result<Option<Node>>,
) -> Result<Option<u64>> {
    let mut above = 64;
    while let Some(id) = root {
        let Some(node) = fetch(id)? else { break };
        match node {
            Node::Leaf { key: found, pos } => return Ok((key == found).then_some(pos)),
            Node::Branch {
                prefix: p,
                bit,
                left,
                right,
                ..
            } => {
                if bit >= above {
                    return Err(StoreError::StoreCorrupt("reach trie bit order"));
                }
                if prefix(key, bit) != p {
                    break;
                }
                root = Some(if right_side(key, bit) { right } else { left });
                above = bit;
            }
        }
    }
    Ok(None)
}

/// Visits entries in key order until the visitor returns true.
pub(super) fn any_entry(
    nodes: &impl Nodes,
    root: Option<Id>,
    visit: &mut impl FnMut(u64, u64) -> bool,
) -> Result<bool> {
    // The product decoder requires children older than their parent.
    // Check bit ordering as well to bound recursion on damaged tables.
    fn visit_node(
        nodes: &impl Nodes,
        id: Id,
        above: u8,
        visit: &mut impl FnMut(u64, u64) -> bool,
    ) -> Result<bool> {
        match nodes.node(id)? {
            Node::Leaf { key, pos } => Ok(visit(key, pos)),
            Node::Branch {
                bit, left, right, ..
            } if bit < above => {
                Ok(visit_node(nodes, left, bit, visit)? || visit_node(nodes, right, bit, visit)?)
            }
            _ => Err(StoreError::StoreCorrupt("reach trie bit order")),
        }
    }
    root.map_or(Ok(false), |id| visit_node(nodes, id, 64, visit))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Link {
    Stored(Id),
    Draft(usize),
}

pub(super) trait WriteNodes: Nodes {
    type Op: Copy;
    fn allocate(&mut self, node: Node) -> Result<Id>;
    fn remember_leaf(&mut self, op: Self::Op, id: Id) -> Result<()>;
}

struct Draft<O> {
    node: Node<Link>,
    owner: Option<O>,
    stored: Option<Id>,
}

pub(super) struct Merge<O> {
    draft: Vec<Draft<O>>,
    #[cfg(test)]
    pub(super) skip_equal_regions: bool,
}

impl<O: Copy> Merge<O> {
    pub(super) fn new() -> Self {
        Self {
            draft: Vec::new(),
            #[cfg(test)]
            skip_equal_regions: false,
        }
    }

    fn stage(&mut self, node: Node<Link>, owner: Option<O>) -> Link {
        let id = self.draft.len();
        self.draft.push(Draft {
            node,
            owner,
            stored: None,
        });
        Link::Draft(id)
    }

    pub(super) fn leaf(&mut self, key: u64, pos: u64, owner: O) -> Link {
        self.stage(Node::Leaf { key, pos }, Some(owner))
    }

    fn read(&self, nodes: &impl Nodes, link: Link) -> Result<Node<Link>> {
        match link {
            Link::Draft(id) => Ok(self.draft[id].node),
            Link::Stored(id) => Ok(match nodes.node(id)? {
                Node::Leaf { key, pos } => Node::Leaf { key, pos },
                Node::Branch {
                    prefix,
                    bit,
                    left,
                    right,
                    size,
                } => Node::Branch {
                    prefix,
                    bit,
                    left: Link::Stored(left),
                    right: Link::Stored(right),
                    size,
                },
            }),
        }
    }

    fn branch(
        &mut self,
        nodes: &impl Nodes,
        prefix: u64,
        bit: u8,
        left: Link,
        right: Link,
    ) -> Result<Link> {
        let size = self
            .read(nodes, left)?
            .size()
            .checked_add(self.read(nodes, right)?.size())
            .ok_or(StoreError::CounterOverflow)?;
        Ok(self.stage(
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                size,
            },
            None,
        ))
    }

    fn join(&mut self, nodes: &impl Nodes, a: (u64, Link), b: (u64, Link)) -> Result<Link> {
        if a.0 == b.0 {
            return Err(StoreError::StoreCorrupt("reach trie join"));
        }
        let bit = (63 - (a.0 ^ b.0).leading_zeros()) as u8;
        let p = prefix(a.0, bit);
        let (left, right) = if right_side(a.0, bit) {
            (b.1, a.1)
        } else {
            (a.1, b.1)
        };
        self.branch(nodes, p, bit, left, right)
    }

    fn reuse_branch(
        &mut self,
        nodes: &impl Nodes,
        original: Link,
        node: Node<Link>,
        children: (Link, Link),
    ) -> Result<Link> {
        let Node::Branch {
            prefix,
            bit,
            left,
            right,
            ..
        } = node
        else {
            unreachable!("branch required")
        };
        if children == (left, right) {
            Ok(original)
        } else {
            self.branch(nodes, prefix, bit, children.0, children.1)
        }
    }

    pub(super) fn union(&mut self, nodes: &impl Nodes, a: Option<Link>, b: Link) -> Result<Link> {
        match a {
            Some(a) => self.merge(nodes, a, b, 64),
            None => Ok(b),
        }
    }

    fn merge(&mut self, nodes: &impl Nodes, a: Link, b: Link, above: u8) -> Result<Link> {
        if a == b {
            return Ok(a);
        }
        let na = self.read(nodes, a)?;
        let nb = self.read(nodes, b)?;
        match (na, nb) {
            (Node::Leaf { key, pos }, _) => self.insert(nodes, b, nb, (a, key, pos), false, above),
            (_, Node::Leaf { key, pos }) => self.insert(nodes, a, na, (b, key, pos), true, above),
            (
                Node::Branch {
                    prefix: p,
                    bit,
                    left,
                    right,
                    ..
                },
                Node::Branch {
                    prefix: q,
                    bit: other,
                    left: l,
                    right: r,
                    ..
                },
            ) => {
                // The wider input may survive unchanged through recursive calls
                // on the other side, but both current roots must fit this region.
                if bit >= above || other >= above {
                    return Err(StoreError::StoreCorrupt("reach trie bit order"));
                }
                if bit > other && prefix(q, bit) == p {
                    let children = if right_side(q, bit) {
                        (left, self.merge(nodes, right, b, bit)?)
                    } else {
                        (self.merge(nodes, left, b, bit)?, right)
                    };
                    self.reuse_branch(nodes, a, na, children)
                } else if other > bit && prefix(p, other) == q {
                    let children = if right_side(p, other) {
                        (l, self.merge(nodes, a, r, other)?)
                    } else {
                        (self.merge(nodes, a, l, other)?, r)
                    };
                    self.reuse_branch(nodes, b, nb, children)
                } else if bit == other && p == q {
                    #[cfg(test)]
                    if self.skip_equal_regions {
                        return Ok(a);
                    }
                    let children = (
                        self.merge(nodes, left, l, bit)?,
                        self.merge(nodes, right, r, bit)?,
                    );
                    if children == (left, right) {
                        Ok(a)
                    } else {
                        self.reuse_branch(nodes, b, nb, children)
                    }
                } else {
                    self.join(nodes, (p, a), (q, b))
                }
            }
        }
    }

    fn insert(
        &mut self,
        nodes: &impl Nodes,
        root: Link,
        node: Node<Link>,
        entry: (Link, u64, u64),
        ties_keep_root: bool,
        above: u8,
    ) -> Result<Link> {
        let (leaf, key, pos) = entry;
        match node {
            Node::Leaf { key: k, pos: p } if k == key => {
                Ok(if p > pos || (p == pos && ties_keep_root) {
                    root
                } else {
                    leaf
                })
            }
            Node::Leaf { key: k, .. } => self.join(nodes, (key, leaf), (k, root)),
            Node::Branch {
                prefix: p,
                bit,
                left,
                right,
                ..
            } => {
                if bit >= above {
                    return Err(StoreError::StoreCorrupt("reach trie bit order"));
                }
                if prefix(key, bit) != p {
                    return self.join(nodes, (key, leaf), (p, root));
                }
                let children = if right_side(key, bit) {
                    (
                        left,
                        self.insert(
                            nodes,
                            right,
                            self.read(nodes, right)?,
                            entry,
                            ties_keep_root,
                            bit,
                        )?,
                    )
                } else {
                    (
                        self.insert(
                            nodes,
                            left,
                            self.read(nodes, left)?,
                            entry,
                            ties_keep_root,
                            bit,
                        )?,
                        right,
                    )
                };
                self.reuse_branch(nodes, root, node, children)
            }
        }
    }

    /// Persist a final root in postorder; stored subtrees are already closed.
    pub(super) fn persist(
        &mut self,
        nodes: &mut impl WriteNodes<Op = O>,
        link: Link,
    ) -> Result<Id> {
        let id = match link {
            Link::Stored(id) => return Ok(id),
            Link::Draft(id) => id,
        };
        if let Some(stored) = self.draft[id].stored {
            return Ok(stored);
        }
        let node = match self.draft[id].node {
            Node::Leaf { key, pos } => Node::Leaf { key, pos },
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                size,
            } => Node::Branch {
                prefix,
                bit,
                size,
                left: self.persist(nodes, left)?,
                right: self.persist(nodes, right)?,
            },
        };
        let stored = nodes.allocate(node)?;
        if let Some(owner) = self.draft[id].owner {
            nodes.remember_leaf(owner, stored)?;
        }
        self.draft[id].stored = Some(stored);
        Ok(stored)
    }
}
