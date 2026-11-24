//! The oracle's judgement, written from `docs/work/1b-b5.md` r9 (§A.6,
//! §A.7, §B.1–§B.4) and `docs/work/1b-undo.md` (§1, §2, §5).
//!
//! - [`static_fault`]: stages 3 and 4 for the fault classes the generators
//!   make, derived from the op's fields;
//! - [`evaluate`]: stage 7 for every stored op, **from scratch** over the
//!   stored set: a recursion on the dependency DAG, with no state carried
//!   from earlier deliveries;
//! - [`Universe::verdict`]: stages 8–11 of an op whose direct dependencies
//!   are all admitted. It depends only on the op and its past (§A.7,
//!   "fixed by the body bytes and the past"), so it is memoized by `OpId`;
//!   stage 11 replays the op's replay past into a fresh `deve-crdt`
//!   replica and applies the op.
//!
//! Nothing here reads the ledger: no decoder, judge, view or store of
//! `deve-ledger` is called. Only its public outcome types are used, so that
//! predictions compare with `==`.

use super::model::{Entry, Universe};
use deve_crdt::ReplayError;
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use deve_ledger::{
    AnchorFault, DocSnapshot, Error, Level, Malformed, Rejection, State, TreeSnapshot, Unauthorized,
};
use deve_model::{
    ActorId, BranchId, Caps, NodeId, NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId,
    SignerKey, Target, TextEvent, TextOp, TreeEvent, TreeOp,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// Memoized pure functions of the universe's content.
#[derive(Default)]
pub struct Caches {
    ledger_past: HashMap<OpId, Rc<BTreeSet<OpId>>>,
    replay_past: HashMap<OpId, Rc<BTreeSet<OpId>>>,
    verdict: HashMap<OpId, State>,
}

/// `vis(p, b)` (§B.3): `p` on `MAIN`, or `b` is a proposal and `p` is on
/// `b`.
pub fn vis(p: &Op, b: BranchId) -> bool {
    p.branch == BranchId::MAIN || p.branch == b
}

/// Whether an op is a text or tree op (it has a branch view, §B.3).
pub fn has_view(op: &Op) -> bool {
    matches!(op.target, Target::Doc(_) | Target::Tree)
}

/// Whether a payload is a control op (undo spec §1).
pub fn is_control(op: &Op) -> bool {
    matches!(op.payload, Payload::Undo { .. } | Payload::Revert { .. })
}

/// The direct dependencies: `parents ∪ auth_deps`.
pub fn deps(op: &Op) -> impl Iterator<Item = OpId> + '_ {
    op.parents.iter().chain(op.auth_deps.iter()).copied()
}

/// A tree name under G9's character rules (the 255-byte bound is a decode
/// rule, and no generator exceeds it).
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0')
}

/// Stages 3 and 4 of a body whose rules version stage 2 accepted, in the
/// spec's order (§A.7 stage 3, steps 2–5, then stage 4). Only the faults
/// the generators make are modelled at step 2 (decode): an invalid signer
/// or grantee key, a reserved payload tag, out-of-order `Revert` targets,
/// out-of-order grant authors or proposals, and unknown capability bits.
pub fn static_fault(
    e: &Entry,
    pinned: &RepoId,
    root_key: &SignerKey,
    valid_keys: &HashSet<SignerKey>,
) -> Option<Error> {
    let op = &e.op;
    let m = |d| Some(Error::Malformed(d));
    // Step 2, canonical decode in byte order: the envelope, then the payload.
    if !valid_keys.contains(&op.signer) {
        return m(Malformed::Signer);
    }
    if let Some(tag) = e.reserved {
        return Some(Error::ReservedKind(tag));
    }
    match &op.payload {
        Payload::Revert { targets } if targets.windows(2).any(|w| w[0] >= w[1]) => {
            return Some(Error::InvalidRevert);
        }
        Payload::Grant(g) => {
            if !valid_keys.contains(&g.grantee) {
                return m(Malformed::Grantee);
            }
            if g.authors.windows(2).any(|w| w[0].actor >= w[1].actor) {
                return m(Malformed::Authors);
            }
            if let ProposalScope::List(l) = &g.proposals
                && l.windows(2).any(|w| w[0] >= w[1])
            {
                return m(Malformed::Proposals);
            }
            if g.caps.0 & !Caps::ALL_V1 != 0 {
                return m(Malformed::Caps);
            }
        }
        _ => {}
    }
    // Step 3, the combinations of §A.6.
    let root_kind = matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_));
    let target_ok = matches!(
        (&op.payload, op.target),
        (
            Payload::Insert { .. } | Payload::Delete { .. },
            Target::Doc(_)
        ) | (Payload::Move(_), Target::Tree)
            | (
                Payload::Undo { .. } | Payload::Revert { .. },
                Target::Doc(_) | Target::Tree
            )
            | (
                Payload::Anchor(_) | Payload::Grant(_) | Payload::Revocation(_),
                Target::Repository
            )
    );
    let envelope_ok = if root_kind {
        op.grant.is_none() && op.author == ActorId::ROOT && op.branch == BranchId::MAIN
    } else {
        op.grant.is_some() && op.author != ActorId::ROOT
    };
    if !(target_ok && envelope_ok) {
        return m(Malformed::Combination);
    }
    // Step 4, disjoint dependency sets.
    if op.parents.iter().any(|p| op.auth_deps.contains(p)) {
        return m(Malformed::Deps);
    }
    // Step 5, the payload predicates.
    match &op.payload {
        Payload::Insert { text, .. } if text.is_empty() => return Some(Error::EmptyOperation),
        Payload::Delete { len: 0, .. } => return Some(Error::EmptyOperation),
        Payload::Move(mv) => {
            if !valid_name(&mv.name) {
                return Some(Error::InvalidName);
            }
            let child = match mv.child {
                NodeRef::Existing(n) => n,
                NodeRef::New(_) => NodeId(e.id.0),
            };
            if child.is_reserved() {
                return Some(Error::ReservedNode);
            }
        }
        Payload::Undo { target } if target.author == ActorId::ROOT => {
            return m(Malformed::UndoTarget);
        }
        Payload::Revert { targets } if targets.is_empty() => return Some(Error::InvalidRevert),
        Payload::Anchor(a) if a.name.is_empty() => return m(Malformed::AnchorName),
        Payload::Grant(g) => {
            if g.authors.is_empty() || g.authors.iter().any(|a| a.actor == ActorId::ROOT) {
                return m(Malformed::Authors);
            }
            let list_bad = matches!(&g.proposals, ProposalScope::List(l)
                if l.is_empty() || l.contains(&BranchId::MAIN));
            if list_bad || (!g.main && g.proposals == ProposalScope::None) {
                return m(Malformed::Scope);
            }
            let caps = g.caps;
            if caps.0 == 0 || (caps.contains(Caps::UNDO_ANY) && !caps.contains(Caps::UNDO_OWN)) {
                return m(Malformed::Caps);
            }
        }
        _ => {}
    }
    // Stage 4, the repository binding.
    if op.repo != *pinned {
        return Some(Error::WrongRepository);
    }
    if let Payload::Grant(g) = &op.payload
        && g.grantee == *root_key
    {
        return m(Malformed::Grantee);
    }
    None
}

impl Universe {
    /// `ledger_past(id)`: the closure of `parents ∪ auth_deps`, without
    /// `id`. IDs outside the universe have no dependencies.
    pub fn ledger_past(&self, id: &OpId) -> Rc<BTreeSet<OpId>> {
        self.past(id, true)
    }

    /// `replay_past(id)`: the closure of the own-DAG parents alone.
    pub fn replay_past(&self, id: &OpId) -> Rc<BTreeSet<OpId>> {
        self.past(id, false)
    }

    fn past(&self, id: &OpId, ledger: bool) -> Rc<BTreeSet<OpId>> {
        {
            let c = self.caches.borrow();
            let map = if ledger {
                &c.ledger_past
            } else {
                &c.replay_past
            };
            if let Some(p) = map.get(id) {
                return Rc::clone(p);
            }
        }
        let mut out = BTreeSet::new();
        if let Some(e) = self.get(id) {
            let direct: Vec<OpId> = if ledger {
                deps(&e.op).collect()
            } else {
                e.op.parents.iter().copied().collect()
            };
            for d in direct {
                out.insert(d);
                out.extend(self.past(&d, ledger).iter().copied());
            }
        }
        let out = Rc::new(out);
        let mut c = self.caches.borrow_mut();
        let map = if ledger {
            &mut c.ledger_past
        } else {
            &mut c.replay_past
        };
        map.insert(*id, Rc::clone(&out));
        out
    }

    /// The closure of a set of dependencies: the set and their ledger
    /// pasts.
    pub fn closure(&self, ids: impl IntoIterator<Item = OpId>) -> BTreeSet<OpId> {
        let mut out = BTreeSet::new();
        for id in ids {
            out.insert(id);
            out.extend(self.ledger_past(&id).iter().copied());
        }
        out
    }

    /// The kind of node `id` creates, if it is a creating move.
    pub fn creates(&self, id: &OpId) -> Option<NodeKind> {
        match &self.get(id)?.op.payload {
            Payload::Move(m) => match m.child {
                NodeRef::New(k) => Some(k),
                NodeRef::Existing(_) => None,
            },
            _ => None,
        }
    }

    /// `level(c)` of a control op (undo spec V3): an `Undo` is `undo-own`
    /// when it targets its own author, else `undo-any`; a `Revert` is the
    /// highest `edge(author, t)` over its targets.
    /// **Precondition:** `c` is a control op whose targets are control ops
    /// in the universe.
    pub fn level(&self, c: &OpId) -> Level {
        let op = self.op(c);
        match &op.payload {
            Payload::Undo { target } => {
                if target.author == op.author {
                    Level::UndoOwn
                } else {
                    Level::UndoAny
                }
            }
            Payload::Revert { targets } => targets
                .iter()
                .map(|t| self.edge(op.author, t))
                .max()
                .expect("a Revert has targets past stage 3"),
            other => panic!("oracle: level of a non-control op {other:?}"),
        }
    }

    /// `edge(a, t)`: `level(t)` if `t` was written by `a`, else `undo-any`.
    fn edge(&self, a: ActorId, t: &OpId) -> Level {
        if self.op(t).author == a {
            self.level(t)
        } else {
            Level::UndoAny
        }
    }

    /// Stages 8–11 of `id`. **Precondition:** every direct dependency of
    /// `id` is admitted, so its whole ledger past is (stage 7, by
    /// induction).
    pub fn verdict(&self, id: &OpId) -> State {
        if let Some(s) = self.caches.borrow().verdict.get(id) {
            return *s;
        }
        let s = match self.judge(id) {
            Ok(()) => State::Admitted,
            Err(r) => State::Rejected(r),
        };
        self.caches.borrow_mut().verdict.insert(*id, s);
        s
    }

    fn judge(&self, id: &OpId) -> Result<(), Rejection> {
        let op = self.op(id);
        // Stage 8: no direct dependency of a higher rules version.
        if deps(op).any(|d| self.op(&d).rules > op.rules) {
            return Err(Rejection::RulesVersionRegression);
        }
        // Stage 9, in order (§B.3 rules 1–3, then the payload references).
        let lp = self.ledger_past(id);
        let rp = self.replay_past(id);
        if op.parents.iter().any(|p| self.op(p).target != op.target) {
            return Err(Rejection::WrongParentDag);
        }
        if has_view(op) && op.parents.iter().any(|p| !vis(self.op(p), op.branch)) {
            return Err(Rejection::BranchViolation);
        }
        if let Target::Doc(d) = op.target {
            let c = OpId(d.0);
            let exists = lp.contains(&c)
                && self.creates(&c) == Some(NodeKind::Doc)
                && vis(self.op(&c), op.branch);
            if !exists {
                return Err(Rejection::UnknownDocument);
            }
        }
        match &op.payload {
            Payload::Revert { targets } => {
                let shape_ok = targets.iter().all(|t| {
                    rp.contains(t) && is_control(self.op(t)) && self.op(t).target == op.target
                });
                if !shape_ok {
                    return Err(Rejection::InvalidRevert);
                }
            }
            Payload::Revocation(r) => {
                let names_grant =
                    lp.contains(&r.grant) && matches!(self.op(&r.grant).payload, Payload::Grant(_));
                if !names_grant {
                    return Err(Rejection::InvalidRevocation);
                }
            }
            Payload::Anchor(a) => {
                let f: Vec<OpId> = a.frontier.iter().copied().collect();
                if f.iter().any(|x| !lp.contains(x)) {
                    return Err(Rejection::InvalidAnchor(AnchorFault::NotInPast));
                }
                let comparable = f
                    .iter()
                    .any(|x| f.iter().any(|y| x != y && self.ledger_past(y).contains(x)));
                if comparable {
                    return Err(Rejection::InvalidAnchor(AnchorFault::NotAntichain));
                }
                if f.iter()
                    .any(|x| has_view(self.op(x)) && !vis(self.op(x), op.branch))
                {
                    return Err(Rejection::InvalidAnchor(AnchorFault::NotVisible));
                }
            }
            _ => {}
        }
        // Stage 10.
        if let Some(u) = self.authorize(id, &lp) {
            return Err(Rejection::Unauthorized(u));
        }
        // Stage 11 (stage 12 cannot fire within the kernel's limits).
        self.kernel(id, &rp)
    }

    /// Stage 10 (§B.4): the root checks, then steps 1–7 in order.
    fn authorize(&self, id: &OpId, lp: &BTreeSet<OpId>) -> Option<Unauthorized> {
        let op = self.op(id);
        if matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_)) {
            return (op.signer != self.root_key).then_some(Unauthorized::RootOnly);
        }
        if op.signer == self.root_key {
            return Some(Unauthorized::RootCannotWrite);
        }
        let g = op.grant.expect("stage 3: a non-root kind names a grant");
        if !lp.contains(&g) {
            return Some(Unauthorized::GrantNotInPast);
        }
        let Payload::Grant(grant) = &self.op(&g).payload else {
            return Some(Unauthorized::NotAGrant);
        };
        if grant.grantee != op.signer {
            return Some(Unauthorized::SignerMismatch);
        }
        if !grant.authors.iter().any(|a| a.actor == op.author) {
            return Some(Unauthorized::AuthorNotGranted);
        }
        let covered = if op.branch == BranchId::MAIN {
            grant.main
        } else {
            match &grant.proposals {
                ProposalScope::None => false,
                ProposalScope::Any => true,
                ProposalScope::List(l) => l.contains(&op.branch),
            }
        };
        if !covered {
            return Some(Unauthorized::BranchNotGranted);
        }
        if !grant.caps.contains(self.required(id)) {
            return Some(Unauthorized::CapabilityNotGranted);
        }
        let revoked = lp.iter().any(|r| {
            matches!(self.get(r).map(|e| &e.op.payload),
                Some(Payload::Revocation(rv)) if rv.grant == g)
        });
        revoked.then_some(Unauthorized::Revoked)
    }

    /// `required(o)` per §B.1, as capability bits.
    fn required(&self, id: &OpId) -> u16 {
        match &self.op(id).payload {
            Payload::Insert { .. } | Payload::Delete { .. } => Caps::TEXT,
            Payload::Move(_) => Caps::TREE,
            Payload::Anchor(_) => Caps::ANCHOR,
            Payload::Undo { .. } | Payload::Revert { .. } => match self.level(id) {
                Level::UndoOwn => Caps::UNDO_OWN,
                Level::UndoAny => Caps::UNDO_ANY,
            },
            Payload::Grant(_) | Payload::Revocation(_) => unreachable!("root kinds"),
        }
    }

    /// Stage 11 through `deve-crdt`: replay the op's replay past into a
    /// fresh replica, then apply the op. `NotADirectory` is checked after
    /// `UnknownNode`, from the node kinds of the creating moves (the kernel
    /// ignores kinds).
    fn kernel(&self, id: &OpId, rp: &BTreeSet<OpId>) -> Result<(), Rejection> {
        let op = self.op(id);
        match op.target {
            Target::Repository => Ok(()),
            Target::Doc(_) => {
                let past: Vec<TextEvent> = rp.iter().map(|p| self.text_event(p)).collect();
                let mut r: EgWalkerText =
                    deve_crdt::text::replay(&past).expect("oracle: the replay past replays");
                match r.apply(&self.text_event(id)) {
                    Ok(()) => Ok(()),
                    Err(ReplayError::OutOfRange { .. }) => Err(Rejection::OutOfRange),
                    Err(ReplayError::EmptyUndo(_)) => Err(Rejection::EmptyUndo),
                    Err(other) => panic!("oracle: text kernel error {other:?} after stage 10"),
                }
            }
            Target::Tree => {
                let past: Vec<TreeEvent> = rp.iter().map(|p| self.tree_event(p)).collect();
                let mut t: MoveTree =
                    deve_crdt::tree::replay(&past).expect("oracle: the replay past replays");
                match t.apply(&self.tree_event(id)) {
                    Ok(()) => {}
                    Err(ReplayError::UnknownNode { .. }) => return Err(Rejection::UnknownNode),
                    Err(ReplayError::EmptyUndo(_)) => return Err(Rejection::EmptyUndo),
                    Err(other) => panic!("oracle: tree kernel error {other:?} after stage 10"),
                }
                if let Payload::Move(m) = &op.payload
                    && !m.new_parent.is_reserved()
                    && self.creates(&OpId(m.new_parent.0)) == Some(NodeKind::Doc)
                {
                    return Err(Rejection::NotADirectory);
                }
                Ok(())
            }
        }
    }

    /// The kernel event of a text op.
    pub fn text_event(&self, id: &OpId) -> TextEvent {
        let op = self.op(id);
        let text_op = match &op.payload {
            Payload::Insert { pos, text } => TextOp::Insert {
                pos: *pos,
                text: text.clone(),
            },
            Payload::Delete { pos, len } => TextOp::Delete {
                pos: *pos,
                len: *len,
            },
            Payload::Undo { target } => TextOp::Undo { target: *target },
            Payload::Revert { targets } => TextOp::Revert {
                targets: targets.clone(),
            },
            other => panic!("oracle: not a text payload {other:?}"),
        };
        TextEvent {
            id: *id,
            author: op.author,
            intent: op.intent,
            text_parents: op.parents.clone(),
            auth_deps: op.auth_deps.clone(),
            op: text_op,
        }
    }

    /// The kernel event of a tree op.
    pub fn tree_event(&self, id: &OpId) -> TreeEvent {
        let op = self.op(id);
        let tree_op = match &op.payload {
            Payload::Move(m) => TreeOp::Move(m.clone()),
            Payload::Undo { target } => TreeOp::Undo { target: *target },
            Payload::Revert { targets } => TreeOp::Revert {
                targets: targets.clone(),
            },
            other => panic!("oracle: not a tree payload {other:?}"),
        };
        TreeEvent {
            id: *id,
            author: op.author,
            intent: op.intent,
            parents: op.parents.clone(),
            op: tree_op,
        }
    }

    /// The kernel output of a document whose admitted ops are `ids`.
    pub fn doc_output(&self, ids: &[OpId]) -> DocSnapshot {
        let events: Vec<TextEvent> = ids.iter().map(|i| self.text_event(i)).collect();
        let r: EgWalkerText =
            deve_crdt::text::replay(&events).expect("oracle: admitted ops replay");
        DocSnapshot {
            visible: r.visible(),
            undone: r.undone(),
            control: r.control(),
        }
    }

    /// The kernel output of the tree whose admitted ops are `ids`.
    pub fn tree_output(&self, ids: &[OpId]) -> TreeSnapshot {
        let events: Vec<TreeEvent> = ids.iter().map(|i| self.tree_event(i)).collect();
        let t: MoveTree = deve_crdt::tree::replay(&events).expect("oracle: admitted ops replay");
        TreeSnapshot {
            nodes: t.nodes(),
            undone: t.undone(),
            control: t.control(),
        }
    }
}

/// Stage 7 and the verdicts, from scratch over the stored set (§A.7, "the
/// result is a function of the stored set alone" within the limits): an
/// op's state is fixed by its dependencies' states, in stage 7's order (a
/// recorded rejection, then a hold, then any dependency not admitted), and
/// otherwise by its verdict. A dependency that is not stored (never
/// delivered, copy-refused, or rejected at stages 2–4) counts as not
/// admitted. OpIds are hashes, so the dependency graph is acyclic and the
/// recursion is well founded.
pub fn evaluate(u: &Universe, stored: &HashSet<OpId>) -> HashMap<OpId, State> {
    let mut memo = HashMap::new();
    for id in stored {
        state_of(u, stored, id, &mut memo);
    }
    memo
}

/// One op's state under [`evaluate`], with a caller-held memo.
pub fn state_of(
    u: &Universe,
    stored: &HashSet<OpId>,
    id: &OpId,
    memo: &mut HashMap<OpId, State>,
) -> State {
    if let Some(s) = memo.get(id) {
        return *s;
    }
    let (mut rejected, mut held, mut missing) = (false, false, false);
    let op = u.op(id).clone();
    for d in deps(&op) {
        match stored.contains(&d).then(|| state_of(u, stored, &d, memo)) {
            Some(State::Rejected(_)) => rejected = true,
            Some(State::Held(_)) => held = true,
            Some(State::Admitted) => {}
            Some(State::Parked) | None => missing = true,
        }
    }
    let s = if rejected {
        State::Rejected(Rejection::DependsOnRejected)
    } else if held {
        State::Held(deve_ledger::Hold::DependsOnHeld)
    } else if missing {
        State::Parked
    } else {
        u.verdict(id)
    };
    memo.insert(*id, s);
    s
}
