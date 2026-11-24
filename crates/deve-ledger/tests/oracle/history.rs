//! The P3 history generator: small histories over a few documents and the
//! tree, with grants, revocations, moves, text edits, undos, reverts,
//! anchors, invalid ops of every stage 7–11 class, stage 2–4 rejections,
//! unknown versions and undelivered ops, each delivered as one or more
//! copies (first, second valid, forged, truncated).
//!
//! **Steering.** To build deep histories the generator picks most
//! dependencies among ops that would be admitted if every deliverable op
//! arrived. It asks the oracle's own [`state_of`] for that; this steers
//! the shape of a history and is never a check. Every outcome a test
//! compares is decided by the oracle per delivery.
//!
//! **Single faults where the spec gives no order.** The spec orders
//! stages 1–12, stage 3's steps, stage 9's checks and the authorization
//! steps, but lists the three anchor rules of §B.3 without saying which is
//! reported first. The generator keeps every anchor to at most one of
//! them, and makes stage 2–4 faults one at a time.

use super::judge::{is_control, state_of, vis};
use super::model::{Copy, Sig, Universe};
use super::rng::Rng;
use deve_ledger::{Error, Level, Malformed, State, public_key, repo_id};
use deve_model::{
    ActorId, ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, IntentKey,
    NodeId, NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId, Revocation,
    RevocationReason, SignerKey, Target, TreeMove,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The root key's seed.
pub const ROOT_SEED: [u8; 32] = [0x01; 32];
/// The pinned descriptor's nonce.
pub const NONCE: [u8; 16] = [0x00; 16];
/// Device key seeds.
pub const DEVICE_SEEDS: [[u8; 32]; 3] = [[0x31; 32], [0x32; 32], [0x33; 32]];
/// The identity point: canonical and of small order (§A.5 check 1 fails).
pub const SMALL_ORDER_KEY: SignerKey = SignerKey([
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
]);
/// Proposal branch `B`.
pub const B: BranchId = BranchId([0x42; 16]);
/// Proposal branch `C`.
pub const C: BranchId = BranchId([0x43; 16]);
const NAMES: [&str; 6] = ["a.md", "b", "notes.md", "x", "Read Me.md", "é.md"];

/// An actor: its ASCII name zero-padded to 32 bytes.
pub fn actor(name: &str) -> ActorId {
    let mut b = [0u8; 32];
    b[..name.len()].copy_from_slice(name.as_bytes());
    ActorId(b)
}

/// The actors of every history.
pub fn actors() -> [ActorId; 3] {
    [actor("P"), actor("A"), actor("U")]
}

/// The pinned repository.
pub fn pinned() -> RepoId {
    repo_id(&public_key(&ROOT_SEED), &NONCE)
}

/// Another repository of the same root key.
pub fn other_repo() -> RepoId {
    repo_id(&public_key(&ROOT_SEED), &[0x01; 16])
}

/// The keys that pass §A.5 check 1.
pub fn valid_keys() -> HashSet<SignerKey> {
    std::iter::once(&ROOT_SEED)
        .chain(DEVICE_SEEDS.iter())
        .map(public_key)
        .collect()
}

/// The replica configuration of one delivery order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Config {
    /// Rules 1 only: rules-2 copies are copy-refused.
    Default,
    /// Rules 1 and a simulated rules 2 from the start
    /// (`Ledger::upgrade_simulated`): stage 8 is reachable.
    Simulated,
    /// Rules 1, upgraded to the simulated rules 2 after `after` deliveries;
    /// every rules-2 op is then delivered again (§A.7, "Upgrading").
    Upgrade {
        /// Deliveries before the upgrade.
        after: usize,
    },
}

impl Config {
    /// Which final stored set the configuration reaches: orders with the
    /// same class must end in the same state.
    pub fn class(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::Simulated | Self::Upgrade { .. } => 1,
        }
    }
}

/// One delivery order of a history.
pub struct Order {
    /// The replica's configuration.
    pub config: Config,
    /// The copies, in delivery order.
    pub copies: Vec<Copy>,
}

/// A generated history: its universe and the copies to deliver.
pub struct History {
    /// The seed it was generated from.
    pub seed: u64,
    /// Every op, delivered or not.
    pub universe: Universe,
    /// Every copy, in generation order.
    pub copies: Vec<Copy>,
}

impl History {
    /// Delivery order `k`: a fixed-seed shuffle of the copies, and a
    /// configuration chosen by `k`.
    pub fn order(&self, k: u64) -> Order {
        let mut rng = Rng::new(self.seed.wrapping_mul(0x0100_0000_01b3) ^ (k << 32) ^ k);
        let mut copies = self.copies.clone();
        rng.shuffle(&mut copies);
        let config = match k % 3 {
            0 => Config::Default,
            1 => Config::Simulated,
            _ => Config::Upgrade {
                after: rng.below(copies.len() + 1),
            },
        };
        if let Config::Upgrade { .. } = config {
            let mut again: Vec<Copy> = self
                .copies
                .iter()
                .filter(|c| Sig::First == c.sig || Sig::Second == c.sig)
                .filter(|c| self.universe.entries[c.entry].op.rules == 2)
                .copied()
                .collect();
            again.dedup_by_key(|c| c.entry);
            rng.shuffle(&mut again);
            copies.extend(again);
        }
        Order { config, copies }
    }
}

/// How an op's copies are delivered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Plan {
    /// One valid copy, possibly with extra copies.
    Normal,
    /// Never delivered.
    Ghost,
    /// Only forged copies: never stored.
    GhostForged,
}

struct Auth {
    seed: [u8; 32],
    signer: SignerKey,
    author: ActorId,
    grant: OpId,
    /// Whether to put the grant in the op's ledger past.
    link: bool,
}

/// Generates history `seed` with about `steps` random steps after the
/// bootstrap.
pub fn history(seed: u64, steps: usize) -> History {
    let mut g = Gen::new(seed);
    g.bootstrap();
    for _ in 0..steps {
        g.step();
    }
    History {
        seed,
        universe: g.u,
        copies: g.copies,
    }
}

struct Gen {
    rng: Rng,
    u: Universe,
    copies: Vec<Copy>,
    /// Ops with a valid copy and no stage 2–4 fault, under the simulated
    /// configuration: the steering set.
    deliverable: HashSet<OpId>,
    memo: HashMap<OpId, State>,
    next_intent: u64,
    intents: HashMap<ActorId, Vec<IntentId>>,
    devices: Vec<([u8; 32], SignerKey)>,
    root: SignerKey,
    repo_ops: Vec<OpId>,
    tree_ops: Vec<OpId>,
    text_ops: BTreeMap<OpId, Vec<OpId>>,
    docs: Vec<OpId>,
    dirs: Vec<OpId>,
    grants: Vec<OpId>,
    revocations: Vec<OpId>,
    /// Ops that are never stored, as dependencies.
    unstored: Vec<OpId>,
}

impl Gen {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            u: Universe::new(pinned(), public_key(&ROOT_SEED), valid_keys()),
            copies: Vec::new(),
            deliverable: HashSet::new(),
            memo: HashMap::new(),
            next_intent: 1,
            intents: HashMap::new(),
            devices: DEVICE_SEEDS.iter().map(|s| (*s, public_key(s))).collect(),
            root: public_key(&ROOT_SEED),
            repo_ops: Vec::new(),
            tree_ops: Vec::new(),
            text_ops: BTreeMap::new(),
            docs: Vec::new(),
            dirs: Vec::new(),
            grants: Vec::new(),
            revocations: Vec::new(),
            unstored: Vec::new(),
        }
    }

    // ---- bookkeeping -------------------------------------------------

    fn fresh_intent(&mut self) -> IntentId {
        self.next_intent += 1;
        IntentId::from_u64(self.next_intent)
    }

    fn intent_for(&mut self, author: ActorId) -> IntentId {
        if self.rng.chance(20)
            && let Some(list) = self.intents.get(&author)
            && !list.is_empty()
        {
            return *self.rng.pick(list);
        }
        let i = self.fresh_intent();
        self.intents.entry(author).or_default().push(i);
        i
    }

    /// The would-be state of a deliverable op (steering only).
    fn pot(&mut self, id: &OpId) -> Option<State> {
        if !self.deliverable.contains(id) {
            return None;
        }
        Some(state_of(&self.u, &self.deliverable, id, &mut self.memo))
    }

    fn good(&mut self, id: &OpId) -> bool {
        self.pot(id) == Some(State::Admitted)
    }

    /// Adds an op and its copies. `expect` is the stage 2–4 error the
    /// generator meant to make, checked against the oracle's derivation.
    fn add(
        &mut self,
        op: Op,
        reserved: Option<u8>,
        seed: Option<[u8; 32]>,
        class: &'static str,
        plan: Plan,
        expect: Option<Error>,
    ) -> OpId {
        let rules = op.rules;
        let before = self.u.entries.len();
        let i = self.u.push(op, reserved, seed.as_ref(), class);
        let e = &self.u.entries[i];
        let id = e.id;
        if i < before {
            // Built twice: the first entry and its copies stand.
            return id;
        }
        let statically = if rules == 0 {
            Some(Error::Malformed(Malformed::Rules))
        } else {
            e.static_fault
        };
        assert_eq!(
            statically, expect,
            "generator: {class} has another static fault"
        );
        let mut copies = Vec::new();
        match plan {
            Plan::Ghost => {}
            Plan::GhostForged => {
                copies.push(Sig::Forged);
                if self.rng.chance(40) {
                    copies.push(Sig::Forged);
                }
            }
            Plan::Normal => {
                copies.push(if self.rng.chance(25) {
                    Sig::Second
                } else {
                    Sig::First
                });
                for (p, sig) in [
                    (20, Sig::Forged),
                    (15, Sig::First),
                    (20, Sig::Second),
                    (6, Sig::Truncated),
                    (8, Sig::Forged),
                ] {
                    if self.rng.chance(p) {
                        copies.push(sig);
                    }
                }
            }
        }
        self.copies
            .extend(copies.iter().map(|&sig| Copy { entry: i, sig }));
        let stored = plan == Plan::Normal && statically.is_none() && (rules == 1 || rules == 2);
        if stored {
            self.deliverable.insert(id);
        } else {
            self.unstored.push(id);
        }
        id
    }

    /// Up to `n` distinct ops among the last eight of `pool` that would be
    /// admitted and, given `branch`, are visible on it.
    fn recent(&mut self, pool: &[OpId], branch: Option<BranchId>, n: usize) -> BTreeSet<OpId> {
        let tail: Vec<OpId> = pool.iter().rev().take(8).copied().collect();
        let mut cands = Vec::new();
        for id in tail {
            if self.good(&id) && branch.is_none_or(|b| vis(self.u.op(&id), b)) {
                cands.push(id);
            }
        }
        self.rng.shuffle(&mut cands);
        cands.into_iter().take(n).collect()
    }

    fn pick_good(&mut self, pool: &[OpId]) -> Option<OpId> {
        let mut cands: Vec<OpId> = Vec::new();
        for id in pool.iter().copied() {
            if self.good(&id) {
                cands.push(id);
            }
        }
        (!cands.is_empty()).then(|| *self.rng.pick(&cands))
    }

    fn branch(&mut self) -> BranchId {
        match self.rng.weighted(&[70, 20, 10]) {
            0 => BranchId::MAIN,
            1 => B,
            _ => C,
        }
    }

    fn name(&mut self) -> String {
        (*self.rng.pick(&NAMES)).to_owned()
    }

    /// `parents` and their replay pasts.
    fn rclosure(&self, parents: &BTreeSet<OpId>) -> BTreeSet<OpId> {
        let mut out = parents.clone();
        for p in parents {
            out.extend(self.u.replay_past(p).iter().copied());
        }
        out
    }

    fn rules(&mut self) -> u16 {
        match self.rng.weighted(&[93, 5, 2]) {
            0 => 1,
            1 => 2,
            _ => 3,
        }
    }

    // ---- authorization -----------------------------------------------

    fn covers(g: &Grant, branch: BranchId) -> bool {
        if branch == BranchId::MAIN {
            g.main
        } else {
            match &g.proposals {
                ProposalScope::None => false,
                ProposalScope::Any => true,
                ProposalScope::List(l) => l.contains(&branch),
            }
        }
    }

    fn grant_of(&self, id: &OpId) -> Grant {
        match &self.u.op(id).payload {
            Payload::Grant(g) => g.clone(),
            other => panic!("not a grant {other:?}"),
        }
    }

    fn seed_of(&self, key: &SignerKey) -> [u8; 32] {
        if *key == self.root {
            return ROOT_SEED;
        }
        self.devices
            .iter()
            .find(|(_, k)| k == key)
            .map(|(s, _)| *s)
            .expect("a device key")
    }

    /// A signer, author and grant for a content op on `branch` needing
    /// `need`. Mostly a grant that covers it; sometimes one of the
    /// authorization faults of §B.4.
    fn auth(&mut self, branch: BranchId, need: u16, author: Option<ActorId>, clean: bool) -> Auth {
        let mut cands = Vec::new();
        for g in self.grants.clone() {
            if self.good(&g) {
                cands.push(g);
            }
        }
        let fits: Vec<OpId> = cands
            .iter()
            .copied()
            .filter(|g| {
                let gr = self.grant_of(g);
                gr.grantee != self.root
                    && Self::covers(&gr, branch)
                    && gr.caps.contains(need)
                    && author.is_none_or(|a| gr.authors.iter().any(|e| e.actor == a))
            })
            .collect();
        let grant = if !fits.is_empty() && (clean || self.rng.chance(88)) {
            *self.rng.pick(&fits)
        } else if !cands.is_empty() {
            *self.rng.pick(&cands)
        } else {
            *self.rng.pick(&self.grants.clone())
        };
        let gr = self.grant_of(&grant);
        let grantee = gr.grantee;
        let mut a = Auth {
            seed: if grantee == self.root {
                self.devices[0].0
            } else {
                self.seed_of(&grantee)
            },
            signer: if grantee == self.root {
                self.devices[0].1
            } else {
                grantee
            },
            author: author.unwrap_or_else(|| self.rng.pick(&gr.authors).actor),
            grant,
            link: true,
        };
        if clean {
            return a;
        }
        match self.rng.weighted(&[80, 3, 3, 2, 3, 3, 6]) {
            0 => {}
            6 => {
                // Everything fits but the capability (step 6; with
                // `need = UNDO_ANY` this is the V3 edge rule's case).
                let short: Vec<OpId> = cands
                    .iter()
                    .copied()
                    .filter(|g| {
                        let gr = self.grant_of(g);
                        Self::covers(&gr, branch)
                            && !gr.caps.contains(need)
                            && gr.authors.iter().any(|e| e.actor == a.author)
                    })
                    .collect();
                if !short.is_empty() {
                    let g = *self.rng.pick(&short);
                    let grantee = self.grant_of(&g).grantee;
                    a.grant = g;
                    a.seed = self.seed_of(&grantee);
                    a.signer = grantee;
                }
            }
            1 => {
                let other = *self.rng.pick(&self.devices.clone());
                a.seed = other.0;
                a.signer = other.1;
            }
            2 => {
                let all = actors();
                a.author = *self.rng.pick(&all);
            }
            3 => {
                a.seed = ROOT_SEED;
                a.signer = self.root;
            }
            4 => a.link = false,
            _ => {
                let mut others: Vec<OpId> = self.repo_ops.clone();
                others.extend(self.tree_ops.iter().copied());
                others.retain(|o| !self.grants.contains(o));
                if let Some(x) = self.pick_good(&others) {
                    a.grant = x;
                }
            }
        }
        a
    }

    /// A revocation of the op's grant that would be admitted, added to the
    /// past sometimes (the `Revoked` case); otherwise left concurrent.
    fn maybe_revoked(&mut self, grant: &OpId, auth_deps: &mut BTreeSet<OpId>) {
        if !self.rng.chance(25) {
            return;
        }
        let revs: Vec<OpId> = self
            .revocations
            .iter()
            .copied()
            .filter(
                |r| matches!(&self.u.op(r).payload, Payload::Revocation(rv) if rv.grant == *grant),
            )
            .collect();
        if let Some(r) = self.pick_good(&revs) {
            auth_deps.insert(r);
        }
    }

    /// Sometimes adds a parent that breaks §B.3 rule 1 or 2, for every kind
    /// of DAG: an op of another DAG (`WrongParentDag`), or, for a text or
    /// tree op, an op of its own DAG not visible on its branch
    /// (`BranchViolation`).
    fn inject_parent(&mut self, target: Target, branch: BranchId, parents: &mut BTreeSet<OpId>) {
        match self.rng.weighted(&[94, 3, 3]) {
            1 => {
                let mut other: Vec<OpId> = Vec::new();
                for pool in [&self.repo_ops, &self.tree_ops] {
                    other.extend(pool.iter().copied());
                }
                for ops in self.text_ops.values() {
                    other.extend(ops.iter().copied());
                }
                other.retain(|o| self.u.op(o).target != target);
                if let Some(x) = self.recent(&other, None, 1).into_iter().next() {
                    parents.insert(x);
                }
            }
            2 if target != Target::Repository => {
                let mut off = Vec::new();
                for id in self.dag_pool(target) {
                    if self.good(&id) && !vis(self.u.op(&id), branch) {
                        off.push(id);
                    }
                }
                if let Some(o) = off.last() {
                    parents.insert(*o);
                }
            }
            _ => {}
        }
    }

    /// Builds, signs and adds a content (non-root) op.
    #[allow(clippy::too_many_arguments)]
    fn content(
        &mut self,
        target: Target,
        branch: BranchId,
        a: &Auth,
        payload: Payload,
        mut parents: BTreeSet<OpId>,
        mut auth_deps: BTreeSet<OpId>,
        link_doc: bool,
        class: &'static str,
    ) -> OpId {
        self.inject_parent(target, branch, &mut parents);
        let rules = self.rules();
        let closure = self
            .u
            .closure(parents.iter().chain(auth_deps.iter()).copied());
        if a.link && !closure.contains(&a.grant) {
            auth_deps.insert(a.grant);
        }
        if let Target::Doc(d) = target
            && link_doc
            && !closure.contains(&OpId(d.0))
        {
            auth_deps.insert(OpId(d.0));
        }
        self.maybe_revoked(&a.grant, &mut auth_deps);
        auth_deps.retain(|x| !parents.contains(x));
        let intent = if is_primary(&payload) {
            self.intent_for(a.author)
        } else {
            self.fresh_intent()
        };
        let op = Op {
            rules,
            repo: pinned(),
            target,
            branch,
            signer: a.signer,
            author: a.author,
            grant: Some(a.grant),
            intent,
            parents: parents.into_iter().collect(),
            auth_deps: auth_deps.into_iter().collect(),
            payload,
        };
        let id = self.add(op, None, Some(a.seed), class, Plan::Normal, None);
        self.file(id);
        id
    }

    /// Files an op in the generator's pools by its target.
    fn file(&mut self, id: OpId) {
        let op = self.u.op(&id).clone();
        match op.target {
            Target::Repository => self.repo_ops.push(id),
            Target::Tree => {
                self.tree_ops.push(id);
                if let Payload::Move(m) = &op.payload {
                    match m.child {
                        NodeRef::New(NodeKind::Doc) => self.docs.push(id),
                        NodeRef::New(NodeKind::Dir) => self.dirs.push(id),
                        NodeRef::Existing(_) => {}
                    }
                }
            }
            Target::Doc(d) => self.text_ops.entry(OpId(d.0)).or_default().push(id),
        }
    }

    // ---- bootstrap and steps -----------------------------------------

    fn bootstrap(&mut self) {
        let [p, a, u] = actors();
        let full = self.root_grant(
            0,
            vec![(p, ActorKind::Person), (u, ActorKind::Person)],
            true,
            ProposalScope::Any,
            Caps::ALL_V1,
            BTreeSet::new(),
            "grant",
        );
        self.root_grant(
            1,
            vec![(a, ActorKind::Agent)],
            false,
            ProposalScope::List(vec![B]),
            Caps::TEXT | Caps::TREE | Caps::UNDO_OWN,
            BTreeSet::new(),
            "grant",
        );
        let auth = Auth {
            seed: self.devices[0].0,
            signer: self.devices[0].1,
            author: p,
            grant: full,
            link: true,
        };
        let c0 = self.bootstrap_op(
            Target::Tree,
            &auth,
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: "notes.md".to_owned(),
            }),
            BTreeSet::new(),
            "move-new",
        );
        self.bootstrap_op(
            Target::Doc(NodeId(c0.0)),
            &auth,
            Payload::Insert {
                pos: 0,
                text: "hello".to_owned(),
            },
            BTreeSet::new(),
            "insert",
        );
        self.bootstrap_op(
            Target::Tree,
            &auth,
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Dir),
                new_parent: NodeId::ROOT,
                name: "d".to_owned(),
            }),
            [c0].into(),
            "move-new",
        );
    }

    fn bootstrap_op(
        &mut self,
        target: Target,
        a: &Auth,
        payload: Payload,
        parents: BTreeSet<OpId>,
        class: &'static str,
    ) -> OpId {
        let mut auth_deps = BTreeSet::new();
        let closure = self.u.closure(parents.iter().copied());
        if !closure.contains(&a.grant) {
            auth_deps.insert(a.grant);
        }
        if let Target::Doc(d) = target {
            auth_deps.insert(OpId(d.0));
        }
        let intent = self.intent_for(a.author);
        let op = Op {
            rules: 1,
            repo: pinned(),
            target,
            branch: BranchId::MAIN,
            signer: a.signer,
            author: a.author,
            grant: Some(a.grant),
            intent,
            parents: parents.into_iter().collect(),
            auth_deps: auth_deps.into_iter().collect(),
            payload,
        };
        let id = self.add(op, None, Some(a.seed), class, Plan::Normal, None);
        self.file(id);
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn root_grant(
        &mut self,
        device: usize,
        authors: Vec<(ActorId, ActorKind)>,
        main: bool,
        proposals: ProposalScope,
        caps: u16,
        parents: BTreeSet<OpId>,
        class: &'static str,
    ) -> OpId {
        let mut authors: Vec<AuthorEntry> = authors
            .into_iter()
            .map(|(actor, kind)| AuthorEntry {
                actor,
                kind,
                label: "who".to_owned(),
            })
            .collect();
        authors.sort_by_key(|e| e.actor);
        let grant = Grant {
            grantee: self.devices[device].1,
            authors,
            main,
            proposals,
            caps: Caps(caps),
            lease_term: 0,
            enrolment: None,
            label: "device".to_owned(),
        };
        let op = self.root_op(Payload::Grant(grant), parents, BTreeSet::new());
        let id = self.add(op, None, Some(ROOT_SEED), class, Plan::Normal, None);
        self.grants.push(id);
        self.file(id);
        id
    }

    fn root_op(
        &mut self,
        payload: Payload,
        parents: BTreeSet<OpId>,
        auth_deps: BTreeSet<OpId>,
    ) -> Op {
        Op {
            rules: 1,
            repo: pinned(),
            target: Target::Repository,
            branch: BranchId::MAIN,
            signer: self.root,
            author: ActorId::ROOT,
            grant: None,
            intent: self.fresh_intent(),
            parents: parents.into_iter().collect(),
            auth_deps: auth_deps.into_iter().collect(),
            payload,
        }
    }

    fn step(&mut self) {
        match self.rng.weighted(&[6, 4, 6, 4, 12, 6, 6, 5, 5, 6, 2, 3]) {
            0 => self.step_grant(),
            1 => self.step_revocation(),
            2 => self.step_move_new(),
            3 => self.step_move_existing(),
            4 => self.step_text(false),
            5 => self.step_text(true),
            6 => self.step_undo(),
            7 => self.step_revert(),
            8 => self.step_anchor(),
            9 => self.step_static(),
            10 => self.step_ghost(),
            _ => self.step_dependent(),
        }
    }

    fn step_grant(&mut self) {
        let all = actors();
        let mut authors = Vec::new();
        for a in all {
            if self.rng.chance(50) {
                let kind = *self.rng.pick(&[
                    ActorKind::Person,
                    ActorKind::Agent,
                    ActorKind::ExternalEditor,
                    ActorKind::Plugin,
                    ActorKind::Peer,
                ]);
                authors.push(AuthorEntry {
                    actor: a,
                    kind,
                    label: "who".to_owned(),
                });
            }
        }
        if authors.is_empty() {
            authors.push(AuthorEntry {
                actor: *self.rng.pick(&all),
                kind: ActorKind::Person,
                label: "who".to_owned(),
            });
        }
        authors.sort_by_key(|e| e.actor);
        let mut main = self.rng.chance(65);
        let proposals = match self.rng.below(3) {
            0 => ProposalScope::None,
            1 => ProposalScope::Any,
            _ => match self.rng.below(3) {
                0 => ProposalScope::List(vec![B]),
                1 => ProposalScope::List(vec![C]),
                _ => ProposalScope::List(vec![B, C]),
            },
        };
        if !main && proposals == ProposalScope::None {
            main = true;
        }
        let mut caps = 0u16;
        for bit in [
            Caps::TEXT,
            Caps::TREE,
            Caps::UNDO_OWN,
            Caps::UNDO_ANY,
            Caps::ANCHOR,
        ] {
            if self.rng.chance(55) {
                caps |= bit;
            }
        }
        if caps == 0 {
            caps = Caps::TEXT;
        }
        if caps & Caps::UNDO_ANY != 0 {
            caps |= Caps::UNDO_OWN;
        }
        let device = self.rng.below(self.devices.len());
        let grant = Grant {
            grantee: self.devices[device].1,
            authors,
            main,
            proposals,
            caps: Caps(caps),
            lease_term: if self.rng.chance(30) { 3600 } else { 0 },
            enrolment: self.rng.chance(20).then_some([0x07; 32]),
            label: "device".to_owned(),
        };
        let n = self.rng.below(3);
        let repo = self.repo_ops.clone();
        let mut parents = self.recent(&repo, None, n);
        let mut auth_deps = BTreeSet::new();
        if self.rng.chance(30) {
            let mut pool = self.tree_ops.clone();
            for ops in self.text_ops.values() {
                pool.extend(ops.iter().copied());
            }
            if let Some(x) = self.recent(&pool, None, 1).into_iter().next() {
                auth_deps.insert(x);
            }
        }
        self.inject_parent(Target::Repository, BranchId::MAIN, &mut parents);
        auth_deps.retain(|x| !parents.contains(x));
        let mut op = self.root_op(Payload::Grant(grant), parents, auth_deps);
        let (seed, class) = if self.rng.chance(8) {
            let d = *self.rng.pick(&self.devices.clone());
            op.signer = d.1;
            (d.0, "grant-by-device")
        } else {
            (ROOT_SEED, "grant")
        };
        let id = self.add(op, None, Some(seed), class, Plan::Normal, None);
        self.grants.push(id);
        self.file(id);
    }

    fn step_revocation(&mut self) {
        let Some(&g) = self.grants.last() else { return };
        let g = if self.rng.chance(70) {
            self.pick_good(&self.grants.clone()).unwrap_or(g)
        } else {
            *self.rng.pick(&self.grants.clone())
        };
        let n = self.rng.below(2);
        let repo = self.repo_ops.clone();
        let mut parents = self.recent(&repo, None, n);
        let mut auth_deps = BTreeSet::new();
        let mut named = g;
        let mut signer = (ROOT_SEED, self.root);
        let class = match self.rng.weighted(&[70, 10, 10, 10]) {
            0 | 3 => {
                if !self.u.closure(parents.iter().copied()).contains(&g) {
                    parents.insert(g);
                }
                if self.rng.chance(12) {
                    signer = *self.rng.pick(&self.devices.clone());
                    "revocation-by-device"
                } else {
                    "revocation"
                }
            }
            1 => {
                if self.u.closure(parents.iter().copied()).contains(&g) {
                    parents.clear();
                }
                "revocation-not-in-past"
            }
            _ => {
                let mut pool: Vec<OpId> = self.repo_ops.clone();
                pool.extend(self.tree_ops.iter().copied());
                pool.retain(|o| !self.grants.contains(o));
                let Some(x) = self.pick_good(&pool) else {
                    return;
                };
                if self.u.op(&x).target == Target::Repository {
                    parents.insert(x);
                } else {
                    auth_deps.insert(x);
                }
                named = x;
                "revocation-of-non-grant"
            }
        };
        self.inject_parent(Target::Repository, BranchId::MAIN, &mut parents);
        auth_deps.retain(|x| !parents.contains(x));
        let reason = if self.rng.chance(50) {
            RevocationReason::Revoked
        } else {
            RevocationReason::LeaseExpired
        };
        let mut op = self.root_op(
            Payload::Revocation(Revocation {
                grant: named,
                reason,
            }),
            parents,
            auth_deps,
        );
        op.signer = signer.1;
        let id = self.add(op, None, Some(signer.0), class, Plan::Normal, None);
        self.revocations.push(id);
        self.file(id);
    }

    /// Tree parents on `branch`, plus the creating moves in `need` (so the
    /// nodes are in the replay past).
    fn tree_parents(&mut self, branch: BranchId, need: &[OpId]) -> BTreeSet<OpId> {
        let n = self.rng.below(2);
        let pool = self.tree_ops.clone();
        let mut parents = self.recent(&pool, Some(branch), n);
        for c in need {
            if !self.rclosure(&parents).contains(c) {
                parents.insert(*c);
            }
        }
        parents
    }

    /// A node not in the replay past of `parents`, created by a move that
    /// would be admitted.
    fn node_outside(&mut self, parents: &BTreeSet<OpId>) -> Option<OpId> {
        let past = self.rclosure(parents);
        let mut pool: Vec<OpId> = self.docs.clone();
        pool.extend(self.dirs.iter().copied());
        pool.retain(|c| !past.contains(c));
        self.pick_good(&pool)
    }

    fn step_move_new(&mut self) {
        let branch = self.branch();
        let kind = if self.rng.chance(55) {
            NodeKind::Doc
        } else {
            NodeKind::Dir
        };
        let (parents, new_parent, class) = match self.rng.weighted(&[50, 20, 5, 10, 5, 10]) {
            0 => (self.tree_parents(branch, &[]), NodeId::ROOT, "move-new"),
            1 => match self.pick_good(&self.dirs.clone()) {
                Some(d) => (self.tree_parents(branch, &[d]), NodeId(d.0), "move-new"),
                None => (self.tree_parents(branch, &[]), NodeId::ROOT, "move-new"),
            },
            2 => (self.tree_parents(branch, &[]), NodeId::TRASH, "move-new"),
            3 => match self.pick_good(&self.docs.clone()) {
                Some(d) => (
                    self.tree_parents(branch, &[d]),
                    NodeId(d.0),
                    "move-under-doc",
                ),
                None => return,
            },
            4 => (
                self.tree_parents(branch, &[]),
                NodeId([0x5a; 32]),
                "move-unknown-parent",
            ),
            _ => {
                let parents = self.tree_parents(branch, &[]);
                match self.node_outside(&parents) {
                    Some(d) => (parents, NodeId(d.0), "move-parent-not-in-past"),
                    None => return,
                }
            }
        };
        let a = self.auth(branch, Caps::TREE, None, false);
        let name = self.name();
        self.content(
            Target::Tree,
            branch,
            &a,
            Payload::Move(TreeMove {
                child: NodeRef::New(kind),
                new_parent,
                name,
            }),
            parents,
            BTreeSet::new(),
            false,
            class,
        );
    }

    fn step_move_existing(&mut self) {
        let branch = self.branch();
        let mut nodes: Vec<OpId> = self.docs.clone();
        nodes.extend(self.dirs.iter().copied());
        let Some(x) = self.pick_good(&nodes) else {
            return;
        };
        let (child, mut need, class) = match self.rng.weighted(&[80, 10, 10]) {
            0 => (NodeId(x.0), vec![x], "move-existing"),
            1 => (NodeId([0x5a; 32]), vec![], "move-unknown-child"),
            _ => (NodeId(x.0), vec![], "move-child-not-in-past"),
        };
        let new_parent = match self.rng.weighted(&[50, 30, 10, 10]) {
            0 => NodeId::ROOT,
            1 => match self.pick_good(&self.dirs.clone()) {
                Some(d) => {
                    need.push(d);
                    NodeId(d.0)
                }
                None => NodeId::ROOT,
            },
            2 => NodeId::TRASH,
            _ => match self.pick_good(&self.docs.clone()) {
                Some(d) => {
                    need.push(d);
                    NodeId(d.0)
                }
                None => NodeId::ROOT,
            },
        };
        let mut parents = self.tree_parents(branch, &need);
        if class == "move-child-not-in-past" {
            let past = self.rclosure(&parents);
            if past.contains(&x) {
                parents = need.iter().copied().filter(|n| *n != x).collect();
                if self.rclosure(&parents).contains(&x) {
                    return;
                }
            }
        }
        let a = self.auth(branch, Caps::TREE, None, false);
        let name = self.name();
        self.content(
            Target::Tree,
            branch,
            &a,
            Payload::Move(TreeMove {
                child: NodeRef::Existing(child),
                new_parent,
                name,
            }),
            parents,
            BTreeSet::new(),
            false,
            class,
        );
    }

    /// A document, a branch for an op on it, and its parents: mostly good
    /// heads visible on the branch; sometimes a tree parent
    /// (`WrongParentDag`), a proposal parent under `MAIN`
    /// (`BranchViolation`), or no parent.
    fn text_base(&mut self) -> Option<(OpId, BranchId, BTreeSet<OpId>, &'static str)> {
        let doc = if self.rng.chance(4) {
            self.pick_good(&self.dirs.clone())?
        } else {
            self.pick_good(&self.docs.clone())?
        };
        let doc_branch = self.u.op(&doc).branch;
        let branch = if doc_branch != BranchId::MAIN && self.rng.chance(75) {
            doc_branch
        } else {
            self.branch()
        };
        let pool = self.text_ops.get(&doc).cloned().unwrap_or_default();
        let (parents, class) = match self.rng.weighted(&[80, 4, 6, 10]) {
            0 => {
                let n = 1 + self.rng.below(2);
                (self.recent(&pool, Some(branch), n), "")
            }
            1 => {
                let tree = self.tree_ops.clone();
                let mut p = self.recent(&pool, Some(branch), 1);
                p.extend(self.recent(&tree, None, 1));
                (p, "wrong-dag")
            }
            2 => {
                let mut p = self.recent(&pool, Some(branch), 1);
                let mut off = Vec::new();
                for id in pool.clone() {
                    if self.good(&id) && !vis(self.u.op(&id), branch) {
                        off.push(id);
                    }
                }
                if let Some(o) = off.last() {
                    p.insert(*o);
                }
                (p, "branch-violation")
            }
            _ => (BTreeSet::new(), ""),
        };
        Some((doc, branch, parents, class))
    }

    /// The visible length at `parents` of a document, if every op of the
    /// replay closure would be admitted.
    fn visible_len(&mut self, parents: &BTreeSet<OpId>) -> Option<usize> {
        let past = self.rclosure(parents);
        for p in &past {
            if !self.good(p) || !matches!(self.u.op(p).target, Target::Doc(_)) {
                return None;
            }
        }
        let ids: Vec<OpId> = past.into_iter().collect();
        Some(self.u.doc_output(&ids).visible.len())
    }

    fn step_text(&mut self, delete: bool) {
        let Some((doc, branch, parents, special)) = self.text_base() else {
            return;
        };
        let len = self.visible_len(&parents).unwrap_or(0);
        let in_range = self.rng.chance(88);
        let (payload, class) = if delete {
            if len >= 1 && in_range {
                let pos = self.rng.below(len);
                let l = 1 + self.rng.below((len - pos).min(3));
                (
                    Payload::Delete {
                        pos: pos as u32,
                        len: l as u32,
                    },
                    "delete",
                )
            } else {
                let pos = len.saturating_sub(self.rng.below(2));
                let l = len - pos + 1 + self.rng.below(2);
                (
                    Payload::Delete {
                        pos: pos as u32,
                        len: l as u32,
                    },
                    "delete-out-of-range",
                )
            }
        } else {
            let n = 1 + self.rng.below(3);
            let text: String = (0..n)
                .map(|_| *self.rng.pick(&['a', 'b', 'x', 'é']))
                .collect();
            if in_range {
                (
                    Payload::Insert {
                        pos: self.rng.below(len + 1) as u32,
                        text,
                    },
                    "insert",
                )
            } else {
                (
                    Payload::Insert {
                        pos: (len + 1 + self.rng.below(2)) as u32,
                        text,
                    },
                    "insert-out-of-range",
                )
            }
        };
        let class = match special {
            "wrong-dag" => "text-wrong-dag",
            "branch-violation" => "text-branch-violation",
            _ => class,
        };
        let link_doc = self.rng.chance(93);
        let class = if link_doc { class } else { "text-doc-unlinked" };
        let a = self.auth(branch, Caps::TEXT, None, false);
        self.content(
            Target::Doc(NodeId(doc.0)),
            branch,
            &a,
            payload,
            parents,
            BTreeSet::new(),
            link_doc,
            class,
        );
    }

    /// A DAG for a control op: a document's text or the tree, a branch, and
    /// parents that would be admitted.
    fn control_base(&mut self) -> Option<(Target, BranchId, BTreeSet<OpId>)> {
        if self.rng.chance(65) {
            let doc = self.pick_good(&self.docs.clone())?;
            let doc_branch = self.u.op(&doc).branch;
            let branch = if doc_branch != BranchId::MAIN {
                doc_branch
            } else {
                self.branch()
            };
            let pool = self.text_ops.get(&doc).cloned().unwrap_or_default();
            let n = 1 + self.rng.below(2);
            let parents = self.recent(&pool, Some(branch), n);
            Some((Target::Doc(NodeId(doc.0)), branch, parents))
        } else {
            let branch = self.branch();
            let pool = self.tree_ops.clone();
            let n = 1 + self.rng.below(2);
            let parents = self.recent(&pool, Some(branch), n);
            Some((Target::Tree, branch, parents))
        }
    }

    fn step_undo(&mut self) {
        let Some((target, branch, parents)) = self.control_base() else {
            return;
        };
        let past = self.rclosure(&parents);
        let mut keys = Vec::new();
        for p in past {
            let op = self.u.op(&p).clone();
            if is_primary(&op.payload) && self.good(&p) {
                keys.push(IntentKey {
                    author: op.author,
                    intent: op.intent,
                });
            }
        }
        let (key, class) = if !keys.is_empty() && self.rng.chance(80) {
            (*self.rng.pick(&keys), "undo")
        } else {
            let author = *self.rng.pick(&actors());
            (
                IntentKey {
                    author,
                    intent: self.fresh_intent(),
                },
                "undo-empty",
            )
        };
        let all = actors();
        let author = if self.rng.chance(55) {
            key.author
        } else {
            *self.rng.pick(&all)
        };
        let need = if author == key.author {
            Caps::UNDO_OWN
        } else {
            Caps::UNDO_ANY
        };
        let a = self.auth(branch, need, Some(author), false);
        let link_doc = self.rng.chance(95);
        self.content(
            target,
            branch,
            &a,
            Payload::Undo { target: key },
            parents,
            BTreeSet::new(),
            link_doc,
            class,
        );
    }

    /// The ops of a DAG.
    fn dag_pool(&self, target: Target) -> Vec<OpId> {
        match target {
            Target::Tree => self.tree_ops.clone(),
            Target::Doc(d) => self.text_ops.get(&OpId(d.0)).cloned().unwrap_or_default(),
            Target::Repository => self.repo_ops.clone(),
        }
    }

    /// A `Revert`, built around a control op `c` that would be admitted:
    /// mostly with `c` in its replay past; sometimes with `c` only in its
    /// ledger past (through `auth_deps`, the `rvL` shape), or naming a
    /// primary op or a control op of another DAG (`InvalidRevert`).
    fn step_revert(&mut self) {
        let mut all_ops: Vec<OpId> = self.tree_ops.clone();
        for ops in self.text_ops.values() {
            all_ops.extend(ops.iter().copied());
        }
        let mut controls = Vec::new();
        for p in &all_ops {
            if is_control(self.u.op(p)) && self.good(p) {
                controls.push(*p);
            }
        }
        let mut auth_deps = BTreeSet::new();
        let mode = self.rng.weighted(&[60, 20, 10, 10]);
        let (target, branch, parents, targets, class) = if mode <= 1 && !controls.is_empty() {
            let recent_controls = controls[controls.len().saturating_sub(6)..].to_vec();
            let c = *self.rng.pick(&recent_controls);
            let target = self.u.op(&c).target;
            let cb = self.u.op(&c).branch;
            let branch = if cb != BranchId::MAIN {
                cb
            } else {
                self.branch()
            };
            let pool = self.dag_pool(target);
            let n = self.rng.below(2);
            let mut parents = self.recent(&pool, Some(branch), n);
            if mode == 0 {
                // `c` in the replay past, with another control op sometimes.
                parents.insert(c);
                let past = self.rclosure(&parents);
                let more: Vec<OpId> = controls
                    .iter()
                    .copied()
                    .filter(|x| past.contains(x) && *x != c)
                    .collect();
                let mut t = vec![c];
                if !more.is_empty() && self.rng.chance(35) {
                    t.push(*self.rng.pick(&more));
                }
                t.sort();
                (target, branch, parents, t, "revert")
            } else {
                // `c` only in the ledger past.
                parents.retain(|p| *p != c && !self.u.replay_past(p).contains(&c));
                auth_deps.insert(c);
                (target, branch, parents, vec![c], "revert-ledger-past-only")
            }
        } else if mode == 2 {
            let Some((target, branch, parents)) = self.control_base() else {
                return;
            };
            let mut primaries = Vec::new();
            for p in self.rclosure(&parents) {
                if is_primary(&self.u.op(&p).payload) && self.good(&p) {
                    primaries.push(p);
                }
            }
            if primaries.is_empty() {
                return;
            }
            let t = *self.rng.pick(&primaries);
            (target, branch, parents, vec![t], "revert-of-primary")
        } else {
            let Some((target, branch, parents)) = self.control_base() else {
                return;
            };
            let other: Vec<OpId> = controls
                .iter()
                .copied()
                .filter(|c| self.u.op(c).target != target)
                .collect();
            if other.is_empty() {
                return;
            }
            let t = *self.rng.pick(&other);
            auth_deps.insert(t);
            (target, branch, parents, vec![t], "revert-other-dag")
        };
        let first_author = self.u.op(&targets[0]).author;
        let all = actors();
        let author = if self.rng.chance(55) {
            first_author
        } else {
            *self.rng.pick(&all)
        };
        let need = if targets.iter().all(|t| is_control(self.u.op(t))) {
            let lvl = targets
                .iter()
                .map(|t| {
                    if self.u.op(t).author == author {
                        self.u.level(t)
                    } else {
                        Level::UndoAny
                    }
                })
                .max()
                .expect("non-empty");
            match lvl {
                Level::UndoOwn => Caps::UNDO_OWN,
                Level::UndoAny => Caps::UNDO_ANY,
            }
        } else {
            Caps::UNDO_OWN
        };
        let a = self.auth(branch, need, Some(author), false);
        self.content(
            target,
            branch,
            &a,
            Payload::Revert { targets },
            parents,
            auth_deps,
            true,
            class,
        );
    }

    fn step_anchor(&mut self) {
        let branch = self.branch();
        let n = self.rng.below(2);
        let repo = self.repo_ops.clone();
        let parents = self.recent(&repo, None, n);
        let mut pool: Vec<OpId> = self.tree_ops.clone();
        for ops in self.text_ops.values() {
            pool.extend(ops.iter().copied());
        }
        let mut seen = Vec::new();
        let mut unseen = Vec::new();
        for p in pool {
            if !self.good(&p) {
                continue;
            }
            if vis(self.u.op(&p), branch) {
                seen.push(p);
            } else {
                unseen.push(p);
            }
        }
        let mut auth_deps = BTreeSet::new();
        let (frontier, class): (BTreeSet<OpId>, &'static str) =
            match self.rng.weighted(&[40, 15, 15, 15, 15]) {
                0 if !seen.is_empty() => {
                    let mut f = BTreeSet::from([*self.rng.pick(&seen)]);
                    if self.rng.chance(40) {
                        f.insert(*self.rng.pick(&seen));
                    }
                    auth_deps.extend(f.iter().copied());
                    (f, "anchor")
                }
                2 if !seen.is_empty() => (
                    BTreeSet::from([*self.rng.pick(&seen)]),
                    "anchor-not-in-past",
                ),
                3 if !unseen.is_empty() => {
                    let f = BTreeSet::from([*self.rng.pick(&unseen)]);
                    auth_deps.extend(f.iter().copied());
                    (f, "anchor-not-visible")
                }
                4 if !seen.is_empty() => {
                    let y = *self.rng.pick(&seen);
                    let below: Vec<OpId> = self
                        .u
                        .ledger_past(&y)
                        .iter()
                        .copied()
                        .filter(|x| seen.contains(x))
                        .collect();
                    // Half the time an `x` that `y` reaches only through
                    // `auth_deps`: comparable under ledger order, not under
                    // replay order.
                    let rp = self.u.replay_past(&y);
                    let via_auth: Vec<OpId> =
                        below.iter().copied().filter(|x| !rp.contains(x)).collect();
                    let pick = if !via_auth.is_empty() && self.rng.chance(50) {
                        via_auth.last().copied()
                    } else {
                        below.last().copied()
                    };
                    match pick.as_ref() {
                        Some(x) => {
                            auth_deps.insert(y);
                            (BTreeSet::from([*x, y]), "anchor-not-antichain")
                        }
                        None => return,
                    }
                }
                _ => (BTreeSet::new(), "anchor-empty"),
            };
        let a = self.auth(branch, Caps::ANCHOR, None, false);
        // At most one anchor fault (§B.3 lists the rules without an order).
        let mut deps_all: BTreeSet<OpId> =
            parents.iter().chain(auth_deps.iter()).copied().collect();
        if a.link {
            deps_all.insert(a.grant);
        }
        let lp = self.u.closure(deps_all);
        let f: Vec<OpId> = frontier.iter().copied().collect();
        let not_in_past = f.iter().any(|x| !lp.contains(x));
        let not_antichain = f.iter().any(|x| {
            f.iter()
                .any(|y| x != y && self.u.ledger_past(y).contains(x))
        });
        let not_visible = f.iter().any(|x| !vis(self.u.op(x), branch));
        if u8::from(not_in_past) + u8::from(not_antichain) + u8::from(not_visible) > 1 {
            return;
        }
        let name = if self.rng.chance(50) { "v1" } else { "review" }.to_owned();
        self.content(
            Target::Repository,
            branch,
            &a,
            Payload::Anchor(Anchor {
                name,
                message: String::new(),
                frontier: frontier.into_iter().collect::<Frontier>(),
            }),
            parents,
            auth_deps,
            false,
            class,
        );
    }

    /// A text op on a good document that would be admitted, as a template.
    fn template(&mut self) -> Option<(Op, [u8; 32])> {
        let doc = self.pick_good(&self.docs.clone())?;
        let pool = self.text_ops.get(&doc).cloned().unwrap_or_default();
        let parents = self.recent(&pool, Some(BranchId::MAIN), 1);
        if self.u.op(&doc).branch != BranchId::MAIN {
            return None;
        }
        let a = self.auth(BranchId::MAIN, Caps::TEXT, None, true);
        let mut auth_deps = BTreeSet::new();
        let closure = self.u.closure(parents.iter().copied());
        if !closure.contains(&a.grant) {
            auth_deps.insert(a.grant);
        }
        if !closure.contains(&doc) {
            auth_deps.insert(doc);
        }
        auth_deps.retain(|x| !parents.contains(x));
        let op = Op {
            rules: 1,
            repo: pinned(),
            target: Target::Doc(NodeId(doc.0)),
            branch: BranchId::MAIN,
            signer: a.signer,
            author: a.author,
            grant: Some(a.grant),
            intent: self.fresh_intent(),
            parents: parents.into_iter().collect(),
            auth_deps: auth_deps.into_iter().collect(),
            payload: Payload::Insert {
                pos: 0,
                text: "s".to_owned(),
            },
        };
        Some((op, a.seed))
    }

    /// One stage 2–4 fault, made on a template op.
    fn step_static(&mut self) {
        let Some((mut op, seed)) = self.template() else {
            return;
        };
        let mut seed = Some(seed);
        let mut reserved = None;
        let m = |d| Some(Error::Malformed(d));
        let grant_body = || Grant {
            grantee: public_key(&DEVICE_SEEDS[0]),
            authors: vec![AuthorEntry {
                actor: actor("P"),
                kind: ActorKind::Person,
                label: "who".to_owned(),
            }],
            main: true,
            proposals: ProposalScope::None,
            caps: Caps(Caps::TEXT),
            lease_term: 0,
            enrolment: None,
            label: "device".to_owned(),
        };
        let to_root = |op: &mut Op, root: SignerKey| {
            op.target = Target::Repository;
            op.signer = root;
            op.author = ActorId::ROOT;
            op.grant = None;
        };
        let (class, expect): (&'static str, Option<Error>) = match self.rng.below(17) {
            0 => {
                op.rules = 0;
                ("static-rules-0", m(Malformed::Rules))
            }
            1 => {
                op.repo = other_repo();
                ("static-wrong-repo", Some(Error::WrongRepository))
            }
            2 => {
                reserved = Some(*self.rng.pick(&[0x13, 0x20, 0x21, 0x22]));
                op.target = Target::Repository;
                let tag = reserved.expect("set");
                ("static-reserved-kind", Some(Error::ReservedKind(tag)))
            }
            3 => {
                op.signer = SMALL_ORDER_KEY;
                seed = None;
                ("static-small-order-signer", m(Malformed::Signer))
            }
            4 => {
                op.payload = Payload::Revert { targets: vec![] };
                ("static-empty-revert", Some(Error::InvalidRevert))
            }
            5 => {
                let t = OpId([0x77; 32]);
                op.payload = Payload::Revert {
                    targets: vec![t, t],
                };
                ("static-repeated-revert", Some(Error::InvalidRevert))
            }
            6 => {
                op.payload = Payload::Undo {
                    target: IntentKey {
                        author: ActorId::ROOT,
                        intent: IntentId::from_u64(1),
                    },
                };
                ("static-undo-root", m(Malformed::UndoTarget))
            }
            7 => {
                op.payload = if self.rng.chance(50) {
                    Payload::Insert {
                        pos: 0,
                        text: String::new(),
                    }
                } else {
                    Payload::Delete { pos: 0, len: 0 }
                };
                ("static-empty-op", Some(Error::EmptyOperation))
            }
            8 => {
                op.target = Target::Tree;
                op.parents = Frontier::root();
                op.payload = Payload::Move(TreeMove {
                    child: NodeRef::New(NodeKind::Dir),
                    new_parent: NodeId::ROOT,
                    name: (*self.rng.pick(&["", ".", "..", "a/b", "a\0"])).to_owned(),
                });
                ("static-invalid-name", Some(Error::InvalidName))
            }
            9 => {
                op.target = Target::Tree;
                op.parents = Frontier::root();
                op.payload = Payload::Move(TreeMove {
                    child: NodeRef::Existing(*self.rng.pick(&[NodeId::ROOT, NodeId::TRASH])),
                    new_parent: NodeId::ROOT,
                    name: "r".to_owned(),
                });
                ("static-reserved-node", Some(Error::ReservedNode))
            }
            10 => {
                match self.rng.below(3) {
                    0 => op.target = Target::Tree,
                    1 => op.author = ActorId::ROOT,
                    _ => op.grant = None,
                }
                ("static-combination", m(Malformed::Combination))
            }
            11 => {
                let Some(&p) = op.parents.iter().next() else {
                    return;
                };
                let mut ad: BTreeSet<OpId> = op.auth_deps.iter().copied().collect();
                ad.insert(p);
                op.auth_deps = ad.into_iter().collect();
                ("static-deps", m(Malformed::Deps))
            }
            12 => {
                to_root(&mut op, self.root);
                op.parents = Frontier::root();
                let mut g = grant_body();
                g.grantee = self.root;
                op.payload = Payload::Grant(g);
                seed = Some(ROOT_SEED);
                ("static-root-grantee", m(Malformed::Grantee))
            }
            13 => {
                to_root(&mut op, self.root);
                op.parents = Frontier::root();
                let mut g = grant_body();
                match self.rng.below(2) {
                    0 => g.authors.clear(),
                    _ => g.authors.insert(
                        0,
                        AuthorEntry {
                            actor: ActorId::ROOT,
                            kind: ActorKind::Person,
                            label: "r".to_owned(),
                        },
                    ),
                }
                op.payload = Payload::Grant(g);
                seed = Some(ROOT_SEED);
                ("static-grant-authors", m(Malformed::Authors))
            }
            14 => {
                to_root(&mut op, self.root);
                op.parents = Frontier::root();
                let mut g = grant_body();
                match self.rng.below(3) {
                    0 => g.main = false,
                    1 => g.proposals = ProposalScope::List(vec![]),
                    _ => g.proposals = ProposalScope::List(vec![BranchId::MAIN]),
                }
                op.payload = Payload::Grant(g);
                seed = Some(ROOT_SEED);
                ("static-grant-scope", m(Malformed::Scope))
            }
            15 => {
                to_root(&mut op, self.root);
                op.parents = Frontier::root();
                let mut g = grant_body();
                g.caps = Caps(if self.rng.chance(50) {
                    0
                } else {
                    Caps::TEXT | Caps::UNDO_ANY
                });
                op.payload = Payload::Grant(g);
                seed = Some(ROOT_SEED);
                ("static-grant-caps", m(Malformed::Caps))
            }
            _ => {
                op.target = Target::Repository;
                op.parents = Frontier::root();
                op.payload = Payload::Anchor(Anchor {
                    name: String::new(),
                    message: String::new(),
                    frontier: Frontier::root(),
                });
                ("static-anchor-name", m(Malformed::AnchorName))
            }
        };
        let id = self.add(op, reserved, seed, class, Plan::Normal, expect);
        let _ = id;
    }

    /// A valid op that is never delivered, or only as forged copies.
    fn step_ghost(&mut self) {
        let Some((op, seed)) = self.template() else {
            return;
        };
        let (plan, class) = if self.rng.chance(50) {
            (Plan::Ghost, "ghost")
        } else {
            (Plan::GhostForged, "ghost-forged")
        };
        let id = self.add(op, None, Some(seed), class, plan, None);
        let _ = id;
    }

    /// An op depending on an op that is never stored (undelivered, forged
    /// only, statically rejected, unsupported), sometimes also on one that
    /// would be rejected: stage 7's order then makes it `DependsOnRejected`
    /// whenever the rejected one is stored.
    fn step_dependent(&mut self) {
        let Some(&x) = self.unstored.last() else {
            return;
        };
        let x = if self.rng.chance(50) {
            x
        } else {
            *self.rng.pick(&self.unstored.clone())
        };
        let Some((mut op, seed)) = self.template() else {
            return;
        };
        let mut ad: BTreeSet<OpId> = op.auth_deps.iter().copied().collect();
        ad.insert(x);
        let mut class = "dependent-of-unstored";
        if self.rng.chance(35) {
            let mut rejected = Vec::new();
            for id in self.u.entries.iter().map(|e| e.id).collect::<Vec<_>>() {
                if matches!(self.pot(&id), Some(State::Rejected(_))) {
                    rejected.push(id);
                }
            }
            if let Some(r) = rejected.last() {
                ad.insert(*r);
                class = "dependent-of-unstored-and-rejected";
            }
        }
        ad.retain(|d| !op.parents.contains(d));
        op.auth_deps = ad.into_iter().collect();
        let id = self.add(op, None, Some(seed), class, Plan::Normal, None);
        self.file(id);
    }
}

/// Whether a payload is a primary op (undo spec §1).
fn is_primary(p: &Payload) -> bool {
    matches!(
        p,
        Payload::Insert { .. } | Payload::Delete { .. } | Payload::Move(_)
    )
}
