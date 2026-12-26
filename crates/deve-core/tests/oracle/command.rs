//! Claude's independent command oracle (P5-6, steps 1, 3 and 4): the session
//! checks, grant selection with leases and the clock, `parents`, minimal
//! `auth_deps`, `doc.create`/`dir.create` with their recorded details,
//! `doc.edit` ([`edit`]), the other tree commands, anchors and aliases
//! ([`change`]), and undo and redo ([`control`]).
//!
//! Written from `docs/work/2-s2.md` §1.2, §1.3, §2.1, §2.5 and §2.6,
//! `docs/work/2-s1.md` §3 (detail tags `0x0002`, `0x0012`, `0x0013`),
//! `docs/work/1b-b5.md` §B.3 (visibility) and `docs/work/1a-semantics.md` §3
//! (the tree's sorted replay), never from the builder. It works on an explicit
//! map of admitted ops: closures by depth-first search, grants and revocations
//! by a scan, each tree by a sorted replay of its view. Its scope: every op it
//! holds is admitted, so a parked revocation never reaches it.

pub mod change;
pub mod control;
pub mod edit;
mod fugue;
pub mod text_rule;

use deve_ledger::store::codec::{Candidate, Detail, Position, SigningReason, TreePositions};
use deve_ledger::{encode, op_id};
use deve_model::{
    ActorId, ActorKind, BranchId, Caps, Frontier, IntentId, NodeId, NodeKind, NodeRef, Op, OpId,
    Payload, ProposalScope, RepoId, SignerKey, Target, TreeMove,
};
use std::collections::{BTreeMap, BTreeSet};

/// A tree: each placed or trashed node's (parent, name, kind).
pub type Tree = BTreeMap<NodeId, (NodeId, String, NodeKind)>;

/// The admitted ops of one store, by ID, and its aliases but `main`.
#[derive(Default)]
pub struct World {
    pub ops: BTreeMap<OpId, Op>,
    pub aliases: BTreeMap<String, BranchId>,
}

/// The oracle's decision for one command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    /// Row 5 or 8a: nothing recorded; the code's name.
    Unrecorded(&'static str),
    /// Row 8: a recorded refusal, by its full code string, and its detail.
    Refused(&'static str, Detail),
    /// One op signed, then refused by B5 in the trial: its code.
    Rejected(&'static str, Box<Op>),
    /// The ops to sign, in build order, and the receipt's detail.
    Plan(Vec<Op>, Detail),
}

/// What every command carries.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    pub repo: RepoId,
    pub host_key: SignerKey,
    pub session_key: SignerKey,
    /// [`World::session_author`] when the session opened.
    pub session_author: Option<ActorId>,
    pub author: ActorId,
    pub branch: BranchId,
    pub base: &'a Frontier,
    pub intent: IntentId,
    /// The single clock reading, Unix milliseconds; `None` for no clock.
    pub now_ms: Option<u64>,
}

/// A creation command.
pub struct Create<'a> {
    pub call: Call<'a>,
    pub parent: NodeId,
    pub name: &'a str,
    pub kind: NodeKind,
    /// The longest body a frame may have (G9).
    pub body_limit: usize,
}

/// B5 §B.3: only text and tree ops have a branch view; a proposal sees
/// `MAIN` too.
pub fn visible(op: &Op, branch: BranchId) -> bool {
    matches!(op.target, Target::Tree | Target::Doc(_))
        && (op.branch == branch || (branch != BranchId::MAIN && op.branch == BranchId::MAIN))
}

impl World {
    pub fn insert(&mut self, id: OpId, op: Op) {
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

    pub fn closure_all(&self, ids: impl IntoIterator<Item = OpId>) -> BTreeSet<OpId> {
        ids.into_iter().flat_map(|id| self.closure_l(id)).collect()
    }

    /// The tree ops of `view(set, branch)`.
    fn tree_view(&self, set: Option<&BTreeSet<OpId>>, branch: BranchId) -> BTreeMap<OpId, &Op> {
        self.ops
            .iter()
            .filter(|(id, o)| {
                o.target == Target::Tree && visible(o, branch) && set.is_none_or(|s| s.contains(id))
            })
            .map(|(id, o)| (*id, o))
            .collect()
    }

    /// The current tree's heads on `branch`: its tree ops that are no other
    /// such op's parent.
    pub fn tree_heads(&self, branch: BranchId) -> BTreeSet<OpId> {
        let view = self.tree_view(None, branch);
        let parents: BTreeSet<OpId> = view
            .values()
            .flat_map(|o| o.parents.iter().copied())
            .collect();
        view.keys()
            .copied()
            .filter(|id| !parents.contains(id))
            .collect()
    }

    /// The tree of `view(past, branch)`.
    pub fn tree_at(&self, past: &BTreeSet<OpId>, branch: BranchId) -> Tree {
        Self::replay(&self.tree_view(Some(past), branch))
    }

    /// The current tree on `branch`.
    pub fn tree(&self, branch: BranchId) -> Tree {
        Self::replay(&self.tree_view(None, branch))
    }

    /// 1a §3's sorted replay: the moves in increasing `(lamport, OpId)`,
    /// `lamport(e) = 1 + max lamport(parents)`; a move that would put a node
    /// under itself or a descendant is skipped, and so is one that an effective
    /// `Undo` of the view covers ([`control::undone`]).
    pub fn replay(view: &BTreeMap<OpId, &Op>) -> Tree {
        fn lamport(id: OpId, view: &BTreeMap<OpId, &Op>, memo: &mut BTreeMap<OpId, u64>) -> u64 {
            if let Some(&l) = memo.get(&id) {
                return l;
            }
            let l = 1 + view[&id]
                .parents
                .iter()
                .map(|p| lamport(*p, view, memo))
                .max()
                .unwrap_or(0);
            memo.insert(id, l);
            l
        }
        let mut memo = BTreeMap::new();
        let mut order: Vec<(u64, OpId)> = view
            .keys()
            .map(|&id| (lamport(id, view, &mut memo), id))
            .collect();
        order.sort_unstable();
        let undone = control::undone(view, &view.keys().copied().collect());
        let mut nodes = Tree::new();
        for (_, id) in order {
            let (child, new_parent, name) = match &view[&id].payload {
                Payload::Move(TreeMove {
                    child,
                    new_parent,
                    name,
                }) => (child, new_parent, name),
                Payload::Undo { .. } | Payload::Revert { .. } => continue,
                other => panic!("oracle scope: {other:?}"),
            };
            if undone.contains(&id) {
                continue;
            }
            let (node, kind) = match child {
                NodeRef::New(kind) => (NodeId(id.0), *kind),
                NodeRef::Existing(n) => (*n, Self::created(view, *n).unwrap()),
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
        nodes
    }

    /// The kind of the node whose creating move is in `view`.
    fn created(view: &BTreeMap<OpId, &Op>, n: NodeId) -> Option<NodeKind> {
        match &view.get(&OpId(n.0))?.payload {
            Payload::Move(TreeMove {
                child: NodeRef::New(kind),
                ..
            }) => Some(*kind),
            _ => None,
        }
    }

    /// S2 §2.6: the witnesses that neither the parents' L past nor another
    /// witness's holds.
    pub fn auth_deps(&self, parents: &Frontier, witnesses: &BTreeSet<OpId>) -> Frontier {
        let past = self.closure_all(parents.iter().copied());
        let free = |w: &OpId| {
            let mut others = witnesses.iter().filter(|o| *o != w);
            !past.contains(w) && !others.any(|o| self.closure_l(*o).contains(w))
        };
        witnesses.iter().copied().filter(free).collect()
    }

    /// The admitted revocations of `grant`, by ID.
    fn revocations(&self, grant: OpId) -> Vec<OpId> {
        self.ops
            .iter()
            .filter(|(_, o)| matches!(&o.payload, Payload::Revocation(r) if r.grant == grant))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Whom the host key's admitted, unrevoked grants name as external
    /// editors, and whom as anything else.
    pub fn named_authors(&self, host: SignerKey) -> [BTreeSet<ActorId>; 2] {
        let entries = || {
            self.ops
                .iter()
                .filter_map(|(id, op)| match &op.payload {
                    Payload::Grant(g) if g.grantee == host && self.revocations(*id).is_empty() => {
                        Some(g)
                    }
                    _ => None,
                })
                .flat_map(|g| &g.authors)
        };
        [true, false].map(|editor| {
            entries()
                .filter(|a| (a.kind == ActorKind::ExternalEditor) == editor)
                .map(|a| a.actor)
                .collect()
        })
    }

    /// S2 §1.2's bound author with D121 (4): the only actor that is named as
    /// something other than an external editor, and never as one.
    pub fn bound_author(&self, host: SignerKey) -> Option<ActorId> {
        let [editors, others] = self.named_authors(host);
        let one = (others.len() == 1).then(|| *others.first().unwrap());
        one.filter(|a| !editors.contains(a))
    }

    /// The author a session opened now has for its lifetime (S2 §1.2): the
    /// default binding's, and none for another key.
    pub fn session_author(&self, host: SignerKey, session: SignerKey) -> Option<ActorId> {
        (session == host).then(|| self.bound_author(host)).flatten()
    }

    /// S2 §1.3 and §2.6's grant choice; `Err` is the refusal, with S1 §3's
    /// tag `0x0013` detail.
    pub fn select_grant(
        &self,
        host: SignerKey,
        author: ActorId,
        branch: BranchId,
        caps: u16,
        now_ms: Option<u64>,
    ) -> Result<OpId, Box<Decision>> {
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
            if !self.revocations(id).is_empty() {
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
            return Err(Box::new(Decision::Unrecorded("ClockUnavailable")));
        }
        let (code, reason) = if near.iter().any(|(id, _)| !self.revocations(*id).is_empty()) {
            ("SigningRefused:Revoked", SigningReason::Revoked)
        } else if near.iter().any(|&(_, t)| t != 0) {
            ("SigningRefused:LeaseExpired", SigningReason::LeaseExpired)
        } else {
            ("SigningRefused:NoGrant", SigningReason::NoGrant)
        };
        let candidates = near
            .iter()
            .map(|&(grant, term)| Candidate {
                grant,
                expires_at: (term != 0).then_some(term),
                revocations: self.revocations(grant),
            })
            .collect();
        Err(Box::new(Decision::Refused(
            code,
            Detail::SigningRefused { reason, candidates },
        )))
    }

    /// S2 §2.5: the node on `n`'s path to `ROOT` that breaks it in `tree`,
    /// either the one whose parent is `TRASH` or one with no position; `None`
    /// when `n` is placed.
    fn breaker(tree: &Tree, n: NodeId) -> Option<NodeId> {
        if n == NodeId::ROOT {
            return None;
        }
        let mut cur = n;
        loop {
            match tree.get(&cur) {
                None => return Some(cur),
                Some((p, _, _)) if *p == NodeId::TRASH => return Some(cur),
                Some((p, _, _)) if *p == NodeId::ROOT => return None,
                Some((p, _, _)) => cur = *p,
            }
        }
    }

    /// S1 §3's tag `0x0012`: each named node once, by ID, with its positions
    /// in `B` and `C`.
    fn positions(b: &Tree, c: &Tree, nodes: impl IntoIterator<Item = NodeId>) -> Detail {
        let at = |t: &Tree, n: &NodeId| {
            t.get(n).map(|(parent, name, _)| Position {
                parent: *parent,
                name: name.clone(),
            })
        };
        let nodes: BTreeSet<NodeId> = nodes.into_iter().collect();
        Detail::TreePositions(
            nodes
                .iter()
                .map(|n| TreePositions {
                    node: *n,
                    base: at(b, n),
                    current: at(c, n),
                })
                .collect(),
        )
    }

    /// Row 5: the host's own session, bound to the author.
    fn session(c: &Call<'_>) -> Result<(), Box<Decision>> {
        if c.session_key != c.host_key {
            return Err(Box::new(Decision::Unrecorded("CommandNeedsHostSession")));
        }
        if c.session_author != Some(c.author) {
            return Err(Box::new(Decision::Unrecorded("AuthorNotBound")));
        }
        Ok(())
    }

    /// The session, then containment (S2 §2.1): every head admitted and visible
    /// on the branch, checked before any filtering. `Ok` is `closure_L(base)`.
    fn admit(&self, c: &Call<'_>) -> Result<BTreeSet<OpId>, Box<Decision>> {
        Self::session(c)?;
        let contained = |h: &OpId| self.ops.get(h).is_some_and(|op| visible(op, c.branch));
        if !c.base.iter().all(contained) {
            return Err(Box::new(Decision::Refused("UnknownBase", Detail::None)));
        }
        Ok(self.closure_all(c.base.iter().copied()))
    }

    /// The op of one command, on `target`.
    fn op(
        c: &Call<'_>,
        target: Target,
        grant: OpId,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Op {
        Op {
            rules: 1,
            repo: c.repo,
            target,
            branch: c.branch,
            signer: c.host_key,
            author: c.author,
            grant: Some(grant),
            intent: c.intent,
            parents,
            auth_deps,
            payload,
        }
    }

    /// `doc.create` and `dir.create`, in S2's order.
    pub fn create(&self, create: &Create<'_>) -> Decision {
        let c = &create.call;
        let parent = create.parent;
        let past = match self.admit(c) {
            Ok(past) => past,
            Err(refusal) => return *refusal,
        };
        // B = view(closure_L(base), branch); IDs resolve in B (S2 §2.5, A2).
        let view_b = self.tree_view(Some(&past), c.branch);
        let tree_b = Self::replay(&view_b);
        let tree_c = self.tree(c.branch);
        let refuse = |code, nodes: Vec<NodeId>| {
            Decision::Refused(code, Self::positions(&tree_b, &tree_c, nodes))
        };
        let reserved = [NodeId::ROOT, NodeId::TRASH].contains(&parent);
        if !reserved && Self::created(&view_b, parent).is_none() {
            return refuse("NodeNotInBase", vec![parent]);
        }
        // Preconditions in C.
        if let Some(breaker) = Self::breaker(&tree_c, parent) {
            return refuse("NodeNotPlaced:parent", vec![parent, breaker]);
        }
        if parent != NodeId::ROOT && tree_c[&parent].2 != NodeKind::Dir {
            return refuse("NotADirectoryTarget:parent", vec![parent]);
        }
        let holders: Vec<NodeId> = tree_c
            .iter()
            .filter(|(_, (p, n, _))| *p == parent && n == create.name)
            .map(|(id, _)| *id)
            .collect();
        if !holders.is_empty() {
            return refuse("NameExists", holders);
        }
        let grant = match self.select_grant(c.host_key, c.author, c.branch, Caps::TREE, c.now_ms) {
            Ok(g) => g,
            Err(refusal) => return *refusal,
        };
        // The Move is built on C's tree heads (S2 §2.5).
        let parents: Frontier = self.tree_heads(c.branch).into_iter().collect();
        let auth_deps = self.auth_deps(&parents, &[grant].into());
        let payload = Payload::Move(TreeMove {
            child: NodeRef::New(create.kind),
            new_parent: parent,
            name: create.name.to_string(),
        });
        let op = Self::op(c, Target::Tree, grant, parents, auth_deps, payload);
        let node = NodeId(op_id(&encode(&op)).0);
        Self::fits(&op, create.body_limit)
            .unwrap_or(Decision::Plan(vec![op], Detail::Created(node)))
    }
}
