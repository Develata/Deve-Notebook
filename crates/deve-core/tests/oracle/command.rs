//! Claude's independent command oracle (P5-6, step 1): the session checks,
//! grant selection with leases and the clock, `parents`, minimal `auth_deps`,
//! and `doc.create`/`dir.create`.
//!
//! Written from `docs/work/2-s2.md` §1.2, §1.3, §2.1, §2.5 and §2.6 and
//! `docs/work/2-p5.md` (6a) only, never from the builder. It works on an
//! explicit map of admitted ops: closures by depth-first search, grants and
//! revocations by a scan, the tree by direct replay. Its scope:
//! - every non-governance op is on `MAIN`;
//! - the tree history holds only `Move`s, applied in a topological order with
//!   ties by `OpId` (the differential builds a totally ordered tree history);
//! - every revocation is admitted (no parked revocation);
//! - G9 is not modelled: the differential builds small bodies.

use deve_model::{
    ActorId, BranchId, Caps, Frontier, IntentId, NodeId, NodeKind, NodeRef, Op, OpId, Payload,
    ProposalScope, RepoId, SignerKey, Target, TreeMove,
};
use std::collections::{BTreeMap, BTreeSet};

/// The admitted ops of one store, by ID.
#[derive(Default)]
pub struct World {
    pub ops: BTreeMap<OpId, Op>,
}

/// The oracle's decision for one command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    /// Row 5 or 8a: nothing recorded; the code's name.
    Unrecorded(&'static str),
    /// Row 8: a recorded refusal, by its full code string (`Code::name`).
    Refused(&'static str),
    /// The op to sign, with the grant chosen.
    Plan(Box<Op>),
}

/// A creation command as the oracle needs it.
pub struct Create<'a> {
    pub repo: RepoId,
    pub host_key: SignerKey,
    pub session_key: SignerKey,
    pub author: ActorId,
    pub branch: BranchId,
    pub base: &'a Frontier,
    pub intent: IntentId,
    pub parent: NodeId,
    pub name: &'a str,
    pub kind: NodeKind,
    /// The single clock reading, Unix milliseconds; `None` for no clock.
    pub now_ms: Option<u64>,
}

fn governance(op: &Op) -> bool {
    matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_))
}

impl World {
    pub fn insert(&mut self, id: OpId, op: Op) {
        assert!(
            governance(&op) || op.branch == BranchId::MAIN,
            "oracle scope: MAIN only"
        );
        self.ops.insert(id, op);
    }

    /// `closure_L` of one op, the op included.
    pub fn closure_l(&self, start: OpId) -> BTreeSet<OpId> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            if seen.insert(id) {
                let op = &self.ops[&id];
                stack.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
            }
        }
        seen
    }

    fn closure_all(&self, ids: impl IntoIterator<Item = OpId>) -> BTreeSet<OpId> {
        ids.into_iter().flat_map(|id| self.closure_l(id)).collect()
    }

    /// The tree's heads: tree ops that are no other tree op's parent.
    pub fn tree_heads(&self) -> BTreeSet<OpId> {
        let tree: Vec<(&OpId, &Op)> = self
            .ops
            .iter()
            .filter(|(_, o)| o.target == Target::Tree)
            .collect();
        let parents: BTreeSet<OpId> = tree
            .iter()
            .flat_map(|(_, o)| o.parents.iter().copied())
            .collect();
        tree.iter()
            .map(|(id, _)| **id)
            .filter(|id| !parents.contains(id))
            .collect()
    }

    /// Direct replay of every tree `Move`: each node's (parent, name, kind).
    /// A cyclic move is skipped.
    pub fn tree(&self) -> BTreeMap<NodeId, (NodeId, String, NodeKind)> {
        let mut left: BTreeMap<OpId, &Op> = self
            .ops
            .iter()
            .filter(|(_, o)| o.target == Target::Tree)
            .map(|(id, o)| (*id, o))
            .collect();
        let mut nodes: BTreeMap<NodeId, (NodeId, String, NodeKind)> = BTreeMap::new();
        while let Some(next) = left
            .iter()
            .find(|(_, o)| o.parents.iter().all(|p| !left.contains_key(p)))
            .map(|(id, _)| *id)
        {
            let op = left.remove(&next).unwrap();
            let Payload::Move(TreeMove {
                child,
                new_parent,
                name,
            }) = &op.payload
            else {
                panic!("oracle scope: Move only");
            };
            let (node, kind) = match child {
                NodeRef::New(kind) => (NodeId(next.0), *kind),
                NodeRef::Existing(id) => (*id, nodes[id].2),
            };
            let mut up = *new_parent;
            let mut cyclic = up == node;
            while let Some((p, _, _)) = nodes.get(&up) {
                if *p == node {
                    cyclic = true;
                    break;
                }
                up = *p;
            }
            if !cyclic {
                nodes.insert(node, (*new_parent, name.clone(), kind));
            }
        }
        assert!(left.is_empty(), "acyclic history");
        nodes
    }

    fn revoked(&self) -> BTreeSet<OpId> {
        self.ops
            .values()
            .filter_map(|o| match &o.payload {
                Payload::Revocation(r) => Some(r.grant),
                _ => None,
            })
            .collect()
    }

    /// S2 §1.2's bound author: the authors of the host key's admitted,
    /// unrevoked grants, when there is exactly one.
    pub fn bound_author(&self, host: SignerKey) -> Option<ActorId> {
        let revoked = self.revoked();
        let authors: BTreeSet<ActorId> = self
            .ops
            .iter()
            .filter(|(id, _)| !revoked.contains(id))
            .filter_map(|(_, op)| match &op.payload {
                Payload::Grant(g) if g.grantee == host => Some(g),
                _ => None,
            })
            .flat_map(|g| g.authors.iter().map(|a| a.actor))
            .collect();
        (authors.len() == 1).then(|| *authors.first().unwrap())
    }

    /// S2 §1.3 and §2.6's grant choice; `Err` is the refusal.
    pub fn select_grant(
        &self,
        host: SignerKey,
        author: ActorId,
        branch: BranchId,
        caps: u16,
        now_ms: Option<u64>,
    ) -> Result<OpId, Decision> {
        let revoked = self.revoked();
        // Near-candidates: before revoked and expired grants are excluded.
        let near: Vec<(OpId, u64)> = self
            .ops
            .iter()
            .filter_map(|(id, op)| match &op.payload {
                Payload::Grant(g) => Some((*id, g)),
                _ => None,
            })
            .filter(|(_, g)| {
                let branch_ok = if branch == BranchId::MAIN {
                    g.main
                } else {
                    match &g.proposals {
                        ProposalScope::None => false,
                        ProposalScope::Any => true,
                        ProposalScope::List(l) => l.contains(&branch),
                    }
                };
                g.grantee == host
                    && g.authors.iter().any(|a| a.actor == author)
                    && branch_ok
                    && g.caps.contains(caps)
            })
            .map(|(id, g)| (id, g.lease_term))
            .collect();
        let now_s = now_ms.map(|ms| ms / 1000);
        let mut clock_only = false;
        let mut cands = BTreeSet::new();
        for &(id, term) in &near {
            if revoked.contains(&id) {
                continue;
            }
            match (term, now_s) {
                (0, _) => {
                    cands.insert(id);
                }
                (t, Some(now)) if now < t => {
                    cands.insert(id);
                }
                (_, Some(_)) => {}
                (_, None) => clock_only = true,
            }
        }
        // Drop a candidate in another candidate's L past; take the least.
        let least = cands.iter().copied().find(|&g| {
            !cands
                .iter()
                .any(|&h| h != g && self.closure_l(h).contains(&g))
        });
        if let Some(g) = least {
            return Ok(g);
        }
        if clock_only {
            return Err(Decision::Unrecorded("ClockUnavailable"));
        }
        Err(Decision::Refused(
            if near.iter().any(|(id, _)| revoked.contains(id)) {
                "SigningRefused:Revoked"
            } else if near.iter().any(|&(_, t)| t != 0) {
                "SigningRefused:LeaseExpired"
            } else {
                "SigningRefused:NoGrant"
            },
        ))
    }

    fn placed(tree: &BTreeMap<NodeId, (NodeId, String, NodeKind)>, mut n: NodeId) -> bool {
        loop {
            if n == NodeId::ROOT {
                return true;
            }
            match tree.get(&n) {
                Some((p, _, _)) => n = *p,
                None => return false,
            }
        }
    }

    /// `doc.create` and `dir.create`, in S2's order.
    pub fn create(&self, c: &Create<'_>) -> Decision {
        // Row 5.
        if c.session_key != c.host_key {
            return Decision::Unrecorded("CommandNeedsHostSession");
        }
        if self.bound_author(c.host_key) != Some(c.author) {
            return Decision::Unrecorded("AuthorNotBound");
        }
        // Containment (S2 §2.1): every head admitted and visible on the branch.
        for h in c.base.iter() {
            match self.ops.get(h) {
                Some(op) if !governance(op) && op.branch == c.branch => {}
                _ => return Decision::Refused("UnknownBase"),
            }
        }
        // IDs resolve in B = view(closure_L(base), branch) (S2 §2.5, A2).
        let past = self.closure_all(c.base.iter().copied());
        let created_in_b = |n: NodeId| {
            let id = OpId(n.0);
            past.contains(&id)
                && matches!(
                    &self.ops[&id].payload,
                    Payload::Move(TreeMove {
                        child: NodeRef::New(_),
                        ..
                    })
                )
        };
        if c.parent != NodeId::ROOT && c.parent != NodeId::TRASH && !created_in_b(c.parent) {
            return Decision::Refused("NodeNotInBase");
        }
        // Preconditions in C.
        let tree = self.tree();
        if !Self::placed(&tree, c.parent) {
            return Decision::Refused("NodeNotPlaced:parent");
        }
        if c.parent != NodeId::ROOT && tree[&c.parent].2 != NodeKind::Dir {
            return Decision::Refused("NotADirectoryTarget:parent");
        }
        if tree.values().any(|(p, n, _)| *p == c.parent && n == c.name) {
            return Decision::Refused("NameExists");
        }
        let grant = match self.select_grant(c.host_key, c.author, c.branch, Caps::TREE, c.now_ms) {
            Ok(g) => g,
            Err(refusal) => return refusal,
        };
        // The Move is built on C's tree heads (S2 §2.5); `auth_deps` are the
        // grant unless the parents' L past already holds it (S2 §2.6).
        let parents = self.tree_heads();
        let auth_deps: BTreeSet<OpId> =
            if self.closure_all(parents.iter().copied()).contains(&grant) {
                BTreeSet::new()
            } else {
                [grant].into()
            };
        Decision::Plan(Box::new(Op {
            rules: 1,
            repo: c.repo,
            target: Target::Tree,
            branch: c.branch,
            signer: c.host_key,
            author: c.author,
            grant: Some(grant),
            intent: c.intent,
            parents: parents.into_iter().collect(),
            auth_deps: auth_deps.into_iter().collect(),
            payload: Payload::Move(TreeMove {
                child: NodeRef::New(c.kind),
                new_parent: c.parent,
                name: c.name.to_string(),
            }),
        }))
    }
}
