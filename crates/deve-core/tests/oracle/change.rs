//! `tree.rename`, `tree.move`, `tree.delete`, `tree.restore`, `anchor.create`
//! and the two alias writes in Claude's command oracle (P5-6, step 4), from
//! `docs/work/2-s2.md` §2.1, §2.5, §2.6, §6 and §6.3, its errata (the command
//! contract (d), (e) and (g)), `docs/work/2-s1.md` §3 (tags `0x0011` to
//! `0x0013`) and `docs/work/1b-b5.md` §B.3 (anchors), never from the builder.
//! Where §2.5 is silent it takes the readings that step 4's record lists.
//!
//! It judges a decoded command, asked for the first time: field errors, an
//! earlier record of the request and a `Revert` in the history are not in it.

use super::{Call, Decision, Tree, World};
use deve_ledger::encode;
use deve_ledger::store::codec::Detail;
use deve_model::{
    Anchor, BranchId, Caps, Frontier, NodeId, NodeKind, NodeRef, Op, OpId, Payload, Target,
    TreeMove,
};
use std::collections::BTreeSet;

/// What a tree command asks of its node.
#[derive(Clone, Copy, Debug)]
pub enum Change<'a> {
    Rename(&'a str),
    Move(NodeId),
    Delete,
    Restore(NodeId),
}

pub struct TreeChange<'a> {
    pub call: Call<'a>,
    pub node: NodeId,
    pub change: Change<'a>,
    /// The longest body a frame may have (G9).
    pub body_limit: usize,
}

pub struct NewAnchor<'a> {
    pub call: Call<'a>,
    pub name: &'a str,
    pub message: &'a str,
    pub body_limit: usize,
}

/// An alias write: the name's expected branch, and its new one (`None` removes
/// the name). The call's branch and base are unused.
pub struct AliasWrite<'a> {
    pub call: Call<'a>,
    pub name: &'a str,
    pub expected: Option<BranchId>,
    pub to: Option<BranchId>,
}

/// The nodes above `n`, from its parent up, as far as the tree goes.
pub fn above(tree: &Tree, n: NodeId) -> Vec<NodeId> {
    let mut path = Vec::new();
    let mut at = n;
    while let Some((parent, _, _)) = tree.get(&at) {
        path.push(*parent);
        at = *parent;
    }
    path
}

fn below(tree: &Tree, n: NodeId) -> BTreeSet<NodeId> {
    let under = |m: &NodeId| above(tree, *m).contains(&n);
    tree.keys().copied().filter(under).collect()
}

/// The `Move`'s new parent and name, or "already achieved".
type Field = Option<(NodeId, String)>;

impl World {
    /// §2.5's row for the command: the code and the nodes it names, or what the
    /// `Move` carries.
    fn tree_row(
        b: &Tree,
        c: &Tree,
        n: NodeId,
        change: Change<'_>,
    ) -> Result<Field, (&'static str, Vec<NodeId>)> {
        let parent = |t: &Tree| t.get(&n).map(|(parent, _, _)| *parent);
        let name = |t: &Tree| t.get(&n).map(|(_, name, _)| name.clone());
        let placed = |code, m: NodeId| match Self::breaker(c, m) {
            Some(broken) => Err((code, vec![m, broken])),
            None => Ok(()),
        };
        // A placed directory, found by ID.
        let directory = |dst: NodeId| {
            placed("NodeNotPlaced:dst", dst)?;
            if dst != NodeId::ROOT && c[&dst].2 != NodeKind::Dir {
                return Err(("NotADirectoryTarget:dst", vec![dst]));
            }
            Ok(())
        };
        // Every other node of that name there, with the node itself.
        let free = |dst: NodeId, name: &str| {
            let holds = |(m, (p, held, _)): &(&NodeId, &(NodeId, String, NodeKind))| {
                **m != n && *p == dst && held == name
            };
            let mut nodes: Vec<NodeId> = c.iter().filter(holds).map(|(m, _)| *m).collect();
            if nodes.is_empty() {
                return Ok(());
            }
            nodes.push(n);
            Err(("NameExists", nodes))
        };
        // Itself or through an ancestor.
        let trashed = |t: &Tree| above(t, n).contains(&NodeId::TRASH);
        match change {
            Change::Rename(new) => {
                placed("NodeNotPlaced:node", n)?;
                let (dir, old, _) = &c[&n];
                if old == new {
                    return Ok(None);
                }
                if name(b).as_ref() != Some(old) {
                    return Err(("NodeChanged:name", vec![n]));
                }
                free(*dir, new)?;
                Ok(Some((*dir, new.to_string())))
            }
            Change::Move(NodeId::TRASH) | Change::Delete => {
                if trashed(c) {
                    return Ok(None);
                }
                if parent(c) != parent(b) {
                    return Err(("NodeChanged:parent", vec![n]));
                }
                if name(c) != name(b) {
                    return Err(("NodeChanged:name", vec![n]));
                }
                let mut gained: Vec<_> = below(c, n).difference(&below(b, n)).copied().collect();
                if !gained.is_empty() {
                    gained.push(n);
                    return Err(("DescendantsChanged", gained));
                }
                // No position on either side: there is no name to carry.
                let Some(name) = name(c) else {
                    return Err(("NodeNotPlaced:node", vec![n]));
                };
                Ok(Some((NodeId::TRASH, name)))
            }
            Change::Move(dst) => {
                placed("NodeNotPlaced:node", n)?;
                directory(dst)?;
                if parent(c) == Some(dst) {
                    return Ok(None);
                }
                if parent(c) != parent(b) {
                    return Err(("NodeChanged:parent", vec![n]));
                }
                if dst == n || above(c, dst).contains(&n) {
                    return Err(("WouldCreateCycle", vec![n, dst]));
                }
                let name = name(c).unwrap();
                free(dst, &name)?;
                Ok(Some((dst, name)))
            }
            Change::Restore(dst) => {
                if !trashed(b) {
                    return Err(("NotTrashedInBase", vec![n]));
                }
                if !trashed(c) {
                    if parent(c) != Some(dst) {
                        return Err(("NodeChanged:parent", vec![n]));
                    }
                    // D74: achieved needs a placed node, so a placed `dst`.
                    placed("NodeNotPlaced:dst", dst)?;
                    return Ok(None);
                }
                directory(dst)?;
                let name = name(c).unwrap();
                free(dst, &name)?;
                Ok(Some((dst, name)))
            }
        }
    }

    /// One tree command, in owner item 3 (d)'s order.
    pub fn change(&self, t: &TreeChange<'_>) -> Decision {
        let c = &t.call;
        let past = match self.admit(c) {
            Ok(past) => past,
            Err(refusal) => return *refusal,
        };
        let view_b = self.tree_view(Some(&past), c.branch);
        let tree_b = Self::replay(&view_b);
        let tree_c = self.tree(c.branch);
        let refuse = |code, nodes: Vec<NodeId>| {
            Decision::Refused(code, Self::positions(&tree_b, &tree_c, nodes))
        };
        let named = match t.change {
            Change::Move(dst) | Change::Restore(dst) => vec![t.node, dst],
            Change::Rename(_) | Change::Delete => vec![t.node],
        };
        for n in named {
            let reserved = [NodeId::ROOT, NodeId::TRASH].contains(&n);
            if !reserved && Self::created(&view_b, n).is_none() {
                return refuse("NodeNotInBase", vec![n]);
            }
        }
        let field = match Self::tree_row(&tree_b, &tree_c, t.node, t.change) {
            Ok(field) => field,
            Err((code, nodes)) => return refuse(code, nodes),
        };
        let grant = match self.select_grant(c.host_key, c.author, c.branch, Caps::TREE, c.now_ms) {
            Ok(g) => g,
            Err(refusal) => return *refusal,
        };
        let Some((new_parent, name)) = field else {
            return Decision::Plan(Vec::new(), Detail::AlreadyAchieved);
        };
        let parents: Frontier = self.tree_heads(c.branch).into_iter().collect();
        let auth_deps = self.auth_deps(&parents, &[grant].into());
        let payload = Payload::Move(TreeMove {
            child: NodeRef::Existing(t.node),
            new_parent,
            name,
        });
        let op = Self::op(c, Target::Tree, grant, parents, auth_deps, payload);
        Self::fits(&op, t.body_limit).unwrap_or(Decision::Plan(vec![op], Detail::None))
    }

    /// G9 on the one op of a command.
    pub fn fits(op: &Op, limit: usize) -> Option<Decision> {
        let bytes = encode(op).len();
        let detail = Detail::BaseNotRepresentable {
            dag: op.target,
            exact_parent_count: op.parents.len() as u64,
            required_bytes: bytes as u64,
            limit: limit as u64,
        };
        (bytes > limit).then_some(Decision::Refused("BaseNotRepresentable", detail))
    }

    pub fn anchor(&self, a: &NewAnchor<'_>) -> Decision {
        let c = &a.call;
        if let Err(refusal) = self.admit(c) {
            return *refusal;
        }
        let caps = Caps::ANCHOR;
        let grant = match self.select_grant(c.host_key, c.author, c.branch, caps, c.now_ms) {
            Ok(g) => g,
            Err(refusal) => return *refusal,
        };
        let witnesses: BTreeSet<OpId> = c.base.iter().copied().chain([grant]).collect();
        let parents = Frontier::root();
        let auth_deps = self.auth_deps(&parents, &witnesses);
        let payload = Payload::Anchor(Anchor {
            name: a.name.into(),
            message: a.message.into(),
            frontier: c.base.clone(),
        });
        let op = Self::op(c, Target::Repository, grant, parents, auth_deps, payload);
        if let Some(refusal) = Self::fits(&op, a.body_limit) {
            return refusal;
        }
        // B5 §B.3: the base is in the past and visible; it need not be an
        // antichain.
        let mut pairs = c
            .base
            .iter()
            .flat_map(|h| c.base.iter().map(move |l| (h, l)));
        if pairs.any(|(h, l)| h != l && self.closure_l(*h).contains(l)) {
            return Decision::Rejected("InvalidAnchor:NotAntichain", Box::new(op));
        }
        Decision::Plan(vec![op], Detail::None)
    }

    /// §6.3: the compare-and-set, then a valid grant on the branch the name
    /// points to, then on the new one; no capability is asked for.
    pub fn alias(&self, a: &AliasWrite<'_>) -> Decision {
        let c = &a.call;
        if let Err(refusal) = Self::session(c) {
            return *refusal;
        }
        let current = self.aliases.get(a.name).copied();
        if current != a.expected {
            return Decision::Refused("AliasChanged", Detail::None);
        }
        for on in current.into_iter().chain(a.to) {
            let Err(refusal) = self.select_grant(c.host_key, c.author, on, 0, c.now_ms) else {
                continue;
            };
            return match *refusal {
                Decision::Refused(code, detail) => {
                    let code = match code {
                        "SigningRefused:Revoked" => "AliasNotAuthorized:Revoked",
                        "SigningRefused:LeaseExpired" => "AliasNotAuthorized:LeaseExpired",
                        "SigningRefused:NoGrant" => "AliasNotAuthorized:NoGrant",
                        other => panic!("{other}"),
                    };
                    Decision::Refused(code, detail)
                }
                other => other,
            };
        }
        Decision::Plan(Vec::new(), Detail::None)
    }
}
