//! The tree commands but creation, `anchor.create` and the alias writes
//! against Claude's oracle (P5-6 step 4): random histories of concurrent
//! moves, renames, trashings and undos over a nested tree, then commands at
//! stale, current and invalid bases, under grants that differ by branch,
//! capability, lease and revocation.

use super::*;
use deve_core::{At, Node, Scope, SnapshotPage};
use deve_model::IntentKey;
use oracle::change::{AliasWrite, Change, NewAnchor, TreeChange, above};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// How often each method's outcome was reached.
pub(crate) type Outcomes = BTreeMap<(&'static str, String), usize>;
pub(crate) type Facets = BTreeMap<&'static str, usize>;

const PAGE: NonZeroUsize = NonZeroUsize::new(1 << 16).unwrap();

/// What a command needs besides its own fields.
pub(crate) struct Ask<'a> {
    pub(crate) held: &'a Held,
    pub(crate) author: ActorId,
    pub(crate) on: BranchId,
    pub(crate) base: Frontier,
    pub(crate) now_ms: Option<u64>,
}

impl Case {
    /// A grant to `K` for one author beside the genesis grant.
    pub(crate) fn scoped_grant(
        &mut self,
        author: &str,
        main: bool,
        proposals: ProposalScope,
        caps: u16,
        lease_term: u64,
    ) -> OpId {
        let payload = Payload::Grant(Grant {
            grantee: key("K"),
            authors: vec![AuthorEntry {
                actor: actor(author),
                kind: ActorKind::Person,
                label: author.into(),
            }],
            main,
            proposals,
            caps: Caps(caps),
            lease_term,
            enrolment: None,
            label: "host".into(),
        });
        self.governance([self.genesis].into(), Frontier::root(), payload)
    }

    /// One tree command, decided by the oracle and checked, with the tree and
    /// the next base it leaves.
    fn change_in(&mut self, ask: &Ask<'_>, node: NodeId, change: Change<'_>) -> (Decision, String) {
        let intent = self.intent();
        let base = CommandBase {
            branch: ask.on,
            base: ask.base.clone(),
            intent,
        };
        let command = match change {
            Change::Rename(name) => Command::TreeRename { node, base, name },
            Change::Move(dst) => Command::TreeMove { node, base, dst },
            Change::Delete => Command::TreeDelete { node, base },
            Change::Restore(dst) => Command::TreeRestore { node, base, dst },
        };
        let request = RequestV1::command(repo("R1"), ask.author, command.clone()).unwrap();
        let decision = self.world.change(&TreeChange {
            call: Self::call(ask.held, ask.author, ask.on, &ask.base, intent, ask.now_ms),
            node,
            change,
            body_limit: self.body_limit,
        });
        let what = format!(
            "{change:?} of {node:?} on {:?}, base {:?}, now {:?}",
            ask.on, ask.base, ask.now_ms
        );
        let label = self.check(ask.held, ask.now_ms, &request, decision.clone(), &what);
        if let Decision::Plan(ops, _) = &decision {
            self.check_next_base(&command, &ask.base, ops, &what);
        }
        self.check_tree(ask.on);
        (decision, label)
    }

    fn anchor_in(&mut self, ask: &Ask<'_>, name: &str, message: &str) -> (Decision, String) {
        let intent = self.intent();
        let command = Command::AnchorCreate {
            base: CommandBase {
                branch: ask.on,
                base: ask.base.clone(),
                intent,
            },
            name,
            message,
        };
        let request = RequestV1::command(repo("R1"), ask.author, command.clone()).unwrap();
        let decision = self.world.anchor(&NewAnchor {
            call: Self::call(ask.held, ask.author, ask.on, &ask.base, intent, ask.now_ms),
            name,
            message,
            body_limit: self.body_limit,
        });
        let what = format!(
            "anchor {name:?} on {:?}, base {:?}, now {:?}",
            ask.on, ask.base, ask.now_ms
        );
        let label = self.check(ask.held, ask.now_ms, &request, decision.clone(), &what);
        if let Decision::Plan(ops, _) = &decision {
            let next = self.engine.next_base(&command, ops.iter().map(id_of));
            assert_eq!(next.unwrap(), Some(ask.base.clone()), "{what}: next base");
        }
        self.check_tree(ask.on);
        (decision, label)
    }

    /// `to` is the new branch, or `None` to remove the name.
    fn alias_in(
        &mut self,
        ask: &Ask<'_>,
        name: &str,
        expected: Option<BranchId>,
        to: Option<BranchId>,
    ) -> (Decision, String) {
        let intent = self.intent();
        let command = match to {
            Some(to) => Command::BranchAliasPut {
                name,
                expected,
                to,
                intent,
            },
            None => Command::BranchAliasRemove {
                name,
                expected: expected.unwrap(),
                intent,
            },
        };
        let request = RequestV1::command(repo("R1"), ask.author, command.clone()).unwrap();
        let decision = self.world.alias(&AliasWrite {
            call: Self::call(ask.held, ask.author, ask.on, &ask.base, intent, ask.now_ms),
            name,
            expected,
            to,
        });
        let what = format!(
            "alias {name:?}, {expected:?} to {to:?}, now {:?}",
            ask.now_ms
        );
        let label = self.check(ask.held, ask.now_ms, &request, decision.clone(), &what);
        if let Decision::Plan(..) = &decision {
            match to {
                Some(to) => self.world.aliases.insert(name.into(), to),
                None => self.world.aliases.remove(name),
            };
            assert_eq!(self.engine.next_base(&command, []).unwrap(), None);
        }
        self.check_aliases();
        (decision, label)
    }

    /// The engine's whole alias table: the oracle's, and `main`.
    fn check_aliases(&self) {
        let mut want = self.world.aliases.clone();
        want.insert("main".into(), BranchId::MAIN);
        let (rows, next) = self.engine.branch_alias_list(None, PAGE).unwrap();
        assert!(next.is_none(), "one page");
        assert_eq!(rows, want.into_iter().collect::<Vec<_>>());
    }

    /// The engine's tree at the tip of a branch, with its version: the rows as
    /// given, each node once, in ID order.
    pub(crate) fn check_tree(&mut self, on: BranchId) {
        let page = self.engine.view_get(on, &At::Tip, Scope::Tree, None, PAGE);
        let page = page.unwrap();
        assert!(page.next.is_none(), "one page");
        let SnapshotPage::Tree(nodes) = page.items else {
            panic!("a tree page")
        };
        let row = |n: Node| (n.id, (n.parent, n.name, n.kind));
        let got: Vec<_> = nodes.into_iter().map(row).collect();
        let want: Vec<_> = self.world.tree(on).into_iter().collect();
        assert_eq!(got, want, "the tree of {on:?}");
        let heads: Frontier = self.world.tree_heads(on).into_iter().collect();
        assert_eq!(page.version, heads, "the version of {on:?}'s tree");
    }

    /// C8: `heads_L(B ∪ ops)`, or `B` as given without ops.
    pub(crate) fn check_next_base(
        &self,
        command: &Command<'_>,
        base: &Frontier,
        ops: &[Op],
        what: &str,
    ) {
        let ids: Vec<OpId> = ops.iter().map(id_of).collect();
        let want: Frontier = if ids.is_empty() {
            base.clone()
        } else {
            let all: BTreeSet<OpId> = base.iter().chain(&ids).copied().collect();
            let below = |h: &OpId| {
                let mut others = all.iter().filter(|o| *o != h);
                others.any(|o| self.world.closure_l(*o).contains(h))
            };
            all.iter().copied().filter(|h| !below(h)).collect()
        };
        let got = self.engine.next_base(command, ids).unwrap();
        assert_eq!(got, Some(want), "{what}: next base");
    }

    /// Moves `node` to `TRASH`, then into a new directory inside another new
    /// one, and undoes the creation of one of the two. Returns `on`'s heads
    /// before the way back, and the outer and the inner directory.
    fn restore_and_hide(
        &mut self,
        rng: &mut SplitMix64,
        on: BranchId,
        node: NodeId,
    ) -> (Frontier, [NodeId; 2]) {
        self.peer_move(NodeRef::Existing(node), NodeId::TRASH, "x");
        let new = NodeRef::New(NodeKind::Dir);
        let outer = self.peer_move(new, NodeId::ROOT, "outer");
        let inner = self.peer_move(new, NodeId(outer.0), "inner");
        let base = self.world.tree_heads(on).into_iter().collect();
        self.peer_move(NodeRef::Existing(node), NodeId(inner.0), "x");
        let made = &self.world.ops[rng.pick(&[outer, inner])];
        let target = IntentKey {
            author: made.author,
            intent: made.intent,
        };
        let heads = self.world.tree_heads(BranchId::MAIN).into_iter().collect();
        let intent = self.intent();
        self.peer_op(Target::Tree, heads, intent, &[], Payload::Undo { target });
        (base, [NodeId(outer.0), NodeId(inner.0)])
    }

    /// A peer's move, trashing or rename of a node, at the current heads or at
    /// an older op, or an undo of the intent of one of its moves.
    fn random_tree_op(&mut self, rng: &mut SplitMix64, nodes: &[NodeId], made: &[OpId]) {
        let on = BranchId::MAIN;
        let heads: Frontier = self.world.tree_heads(on).into_iter().collect();
        if rng.below(12) == 0 {
            // Mostly an earlier move; sometimes a creation, which leaves the
            // node, or its children's path, without a position.
            let moves: Vec<IntentKey> = self
                .world
                .ops
                .values()
                .filter(|op| {
                    op.target == Target::Tree
                        && op.branch == on
                        && op.author == actor("P")
                        && matches!(op.payload, Payload::Move(_))
                })
                .map(|op| IntentKey {
                    author: op.author,
                    intent: op.intent,
                })
                .collect();
            let target = *rng.pick(&moves);
            let intent = self.intent();
            self.peer_op(Target::Tree, heads, intent, &[], Payload::Undo { target });
            return;
        }
        let parents = if rng.below(3) == 0 {
            let old: Vec<OpId> = self
                .world
                .ops
                .iter()
                .filter(|(id, op)| {
                    op.target == Target::Tree && op.branch == on && !made.contains(id)
                })
                .map(|(id, _)| *id)
                .collect();
            if old.is_empty() {
                heads
            } else {
                [*rng.pick(&old)].into()
            }
        } else {
            heads
        };
        let n = *rng.pick(nodes);
        let (mut to, mut name) = match self.world.tree(on).get(&n) {
            Some((p, name, _)) => (*p, name.clone()),
            None => (NodeId::ROOT, "a".into()),
        };
        match rng.below(6) {
            0 | 1 => to = NodeId::TRASH,
            2 | 3 => to = *rng.pick(&[&[NodeId::ROOT], nodes].concat()),
            _ => name = (*rng.pick(&NAMES)).into(),
        }
        let dir = |n: &NodeId| match &self.world.ops.get(&OpId(n.0))?.payload {
            Payload::Move(m) => Some(m.child == NodeRef::New(NodeKind::Dir)),
            _ => None,
        };
        // A peer's client moves only into directories it knows.
        let past = self.world.closure_all(parents.iter().copied());
        let unknown = !to.is_reserved() && !past.contains(&OpId(to.0));
        if to == n || unknown || dir(&to) == Some(false) {
            to = NodeId::ROOT;
        }
        let intent = self.intent();
        self.peer_move_on(parents, intent, NodeRef::Existing(n), to, &name);
    }
}

const NAMES: [&str; 4] = ["a", "b", "c", "d"];

fn id_of(op: &Op) -> OpId {
    op_id(&encode(op))
}

/// Runs one step, naming the seed if it fails.
pub(crate) fn at<T>(which: &str, seed_value: u64, step: usize, run: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|e| {
        eprintln!("{which} seed {seed_value}, step {step}");
        resume_unwind(e)
    })
}

/// The branches a host grant covers: mostly every one, sometimes one only.
pub(crate) fn random_scope(rng: &mut SplitMix64) -> (bool, ProposalScope) {
    match rng.below(6) {
        0 => (true, ProposalScope::None),
        1 => (false, ProposalScope::List(vec![branch("B")])),
        _ => (true, ProposalScope::Any),
    }
}

/// The other branch of the random histories.
fn other(on: BranchId) -> BranchId {
    if on == BranchId::MAIN {
        branch("B")
    } else {
        BranchId::MAIN
    }
}

impl Case {
    /// Whether the host may sign on the other branch with `caps`, after a
    /// refusal on this one.
    fn allowed_elsewhere(&self, ask: &Ask<'_>, caps: u16) -> bool {
        let (key, on) = (key("K"), other(ask.on));
        self.world
            .select_grant(key, ask.author, on, caps, ask.now_ms)
            .is_ok()
    }
}

fn tree_scenario(seed_value: u64, seen: &mut Outcomes, facets: &mut Facets) {
    let mut rng = SplitMix64(0x7ee0_0000 + seed_value);
    let mut case = Case::new();
    let mut grants = Vec::new();
    for _ in 0..1 + rng.below(2) {
        let caps = *rng.pick(&[Caps::ALL_V1, Caps::TREE, Caps::TREE, Caps::TEXT]);
        let lease = *rng.pick(&[0, 0, 50]);
        let (main, proposals) = random_scope(&mut rng);
        grants.push(case.scoped_grant("P", main, proposals, caps, lease));
    }
    let host = case.open(key("K"));
    case.limit_bodies(*rng.pick(&[1 << 20, 1 << 20, 1 << 20, 330]));

    // ROOT/{a/{b/{doc c}, doc d}, c, doc b}
    let mut nodes: Vec<NodeId> = Vec::new();
    for (parent, name, kind) in [
        (None, "a", NodeKind::Dir),
        (Some(0), "b", NodeKind::Dir),
        (None, "c", NodeKind::Dir),
        (Some(1), "c", NodeKind::Doc),
        (Some(0), "d", NodeKind::Doc),
        (None, "b", NodeKind::Doc),
    ] {
        let parent = parent.map_or(NodeId::ROOT, |i: usize| nodes[i]);
        nodes.push(NodeId(case.peer_move(NodeRef::New(kind), parent, name).0));
    }
    // Every node exists at the last creation, so it may be an old version.
    let made: Vec<OpId> = nodes[..nodes.len() - 1].iter().map(|n| OpId(n.0)).collect();
    let mut bases: Vec<(BranchId, Frontier)> = Vec::new();
    for step in 0..28 {
        for _ in 0..rng.below(3) {
            case.random_tree_op(&mut rng, &nodes, &made);
        }
        if rng.below(5) == 0 {
            // Bring what is trashed back, so that commands go through again.
            for (n, (p, name, _)) in case.world.tree(BranchId::MAIN) {
                if p == NodeId::TRASH {
                    case.peer_move(NodeRef::Existing(n), NodeId::ROOT, &name);
                }
            }
        }
        for on in [BranchId::MAIN, branch("B")] {
            bases.push((on, case.world.tree_heads(on).into_iter().collect()));
        }
        let last = if rng.below(4) == 0 { bases.len() } else { 6 };
        let from = bases.len() - last.min(bases.len());
        let (on, mut base) = bases[from + rng.below(bases.len() - from)].clone();
        let any: Vec<OpId> = case.world.ops.keys().copied().collect();
        match rng.below(40) {
            0 => base = [OpId([0x5a; 32])].into(),
            1 => base = Frontier::root(),
            2 => base = [*rng.pick(&any)].into(),
            3 => base = [OpId(rng.pick(&nodes).0)].into(),
            4..=6 => {
                // Besides its maxima, some of the ops below them.
                let below: Vec<OpId> = case
                    .world
                    .closure_all(base.iter().copied())
                    .into_iter()
                    .filter(|id| case.world.ops[id].target == Target::Tree)
                    .collect();
                let some = *rng.pick(&below);
                base = base.iter().copied().chain([some]).collect();
            }
            _ => {}
        }
        let mut node = *rng.pick(&nodes);
        let mut dst = *rng.pick(&[&[NodeId::ROOT, NodeId::ROOT], nodes.as_slice()].concat());
        let mut method = rng.below(5);
        if method == 4 && base.iter().all(|h| case.world.ops.contains_key(h)) {
            // Mostly a node that `B` shows in `TRASH`.
            let past = case.world.closure_all(base.iter().copied());
            let tree = case.world.tree_at(&past, on);
            let trashed = tree.keys().copied();
            let trashed: Vec<NodeId> = trashed
                .filter(|n| above(&tree, *n).contains(&NodeId::TRASH))
                .collect();
            if !trashed.is_empty() && rng.below(5) != 0 {
                node = *rng.pick(&trashed);
            }
        }
        match rng.below(40) {
            0 => node = NodeId([0x5a; 32]),
            1 => dst = NodeId([0x5a; 32]),
            2 | 3 => dst = NodeId::TRASH,
            _ => {}
        }
        let mut way_back = None;
        if rng.below(40) == 0 {
            // A case that these seeds do not reach by random ops alone.
            node = *rng.pick(&nodes);
            way_back = Some(case.world.tree(BranchId::MAIN).remove(&node));
            let (before, [outer, inner]) = case.restore_and_hide(&mut rng, on, node);
            (base, method) = (before, 4);
            dst = *rng.pick(&[outer, inner, inner]);
        }
        let (name, change) = match method {
            0 => ("rename", Change::Rename(rng.pick(&NAMES))),
            1 | 2 if dst == NodeId::TRASH => ("move to TRASH", Change::Move(dst)),
            1 | 2 => ("move", Change::Move(dst)),
            3 if rng.below(3) == 0 => ("move to TRASH", Change::Move(NodeId::TRASH)),
            3 => ("delete", Change::Delete),
            _ => ("restore", Change::Restore(dst)),
        };
        if rng.below(60) == 0 {
            case.revoke(*rng.pick(&grants));
        }
        let now_ms = *rng.pick(&[None, Some(0), Some(0), Some(0), Some(60_000)]);
        let tree = case.world.tree(on);
        let ask = Ask {
            held: &host,
            author: actor("P"),
            on,
            base,
            now_ms,
        };
        let (decision, label) = at("tree", seed_value, step, || {
            case.change_in(&ask, node, change)
        });
        let mut reached = |f| *facets.entry(f).or_default() += 1;
        match &decision {
            Decision::Plan(ops, _) if !ops.is_empty() => {
                if ops[0].parents.len() > 1 {
                    reached("several tree heads");
                }
                if on != BranchId::MAIN {
                    reached("committed on the proposal");
                }
                let heads: Frontier = ops[0].parents.iter().copied().collect();
                let past = case.world.closure_all(ask.base.iter().copied());
                if !heads.iter().all(|h| past.contains(h)) {
                    reached("committed at a stale base");
                }
                if name == "delete" && tree[&node].0 != NodeId::ROOT {
                    reached("a nested node deleted");
                }
                if name == "restore" && tree[&node].0 != NodeId::TRASH {
                    reached("restored out of a trashed directory");
                }
            }
            Decision::Refused("NameExists", Detail::TreePositions(v)) if v.len() > 2 => {
                reached("NameExists, several holders");
            }
            Decision::Refused(code, _) if code.starts_with("NodeNotPlaced") => {
                let named = if *code == "NodeNotPlaced:dst" {
                    dst
                } else {
                    node
                };
                if name == "restore" && tree.get(&node).is_some_and(|(p, _, _)| *p == dst) {
                    // Out of `TRASH` in `C`, in `dst`, and still hidden.
                    let path = above(&tree, node);
                    if !path.contains(&NodeId::TRASH) {
                        reached(if path.last() == Some(&dst) {
                            "restored into a directory without a position"
                        } else {
                            "restored below a directory without a position"
                        });
                    }
                }
                match tree.get(&named) {
                    None if named == NodeId::TRASH => {}
                    None => reached("a named node without a position"),
                    Some((p, _, _)) if *p == NodeId::TRASH => {}
                    Some(_) => reached("a path broken above the named node"),
                }
            }
            Decision::Plan(_, Detail::AlreadyAchieved)
                if name == "delete" && tree[&node].0 != NodeId::TRASH =>
            {
                reached("deleted with an ancestor");
            }
            Decision::Refused(code, _)
                if code.starts_with("SigningRefused")
                    && case.allowed_elsewhere(&ask, Caps::TREE) =>
            {
                reached("refused on this branch, allowed on the other");
            }
            _ => {}
        }
        *seen.entry((name, label)).or_default() += 1;
        if let Some(was) = way_back {
            // Back on `MAIN`, to `ROOT` if it had no position, so that the
            // rest of the history does not lose the node.
            let (parent, name) = was.map_or((NodeId::ROOT, "a".into()), |(p, name, _)| (p, name));
            case.peer_move(NodeRef::Existing(node), parent, &name);
        }
    }
    case.check_tree(BranchId::MAIN);
    case.check_tree(branch("B"));
}

/// Runs the seeds on four threads: a store spends most of its time in `fsync`.
pub(crate) fn on_threads(
    seeds: u64,
    scenario: fn(u64, &mut Outcomes, &mut Facets),
) -> (Outcomes, Facets) {
    let (mut seen, mut facets) = (Outcomes::new(), Facets::new());
    std::thread::scope(|scope| {
        let work = |k| {
            move || {
                let (mut seen, mut facets) = (Outcomes::new(), Facets::new());
                for seed_value in (k..seeds).step_by(4) {
                    scenario(seed_value, &mut seen, &mut facets);
                }
                (seen, facets)
            }
        };
        let threads: Vec<_> = (0..4).map(|k| scope.spawn(work(k))).collect();
        for t in threads {
            let (s, f) = t.join().unwrap();
            s.into_iter()
                .for_each(|(k, n)| *seen.entry(k).or_default() += n);
            f.into_iter()
                .for_each(|(k, n)| *facets.entry(k).or_default() += n);
        }
    });
    (seen, facets)
}

/// Every outcome of each method is among `all`, and each was reached.
pub(crate) fn exactly(seen: &Outcomes, method: &'static str, all: &[&str]) {
    let got: BTreeSet<&str> = seen
        .keys()
        .filter(|(m, _)| *m == method)
        .map(|(_, l)| l.as_str())
        .collect();
    assert_eq!(got, all.iter().copied().collect(), "{method}");
}

#[test]
fn tree_commands_against_oracle() {
    let (seen, facets) = on_threads(160, tree_scenario);
    eprintln!("{seen:#?}\n{facets:#?}");
    for f in [
        "several tree heads",
        "committed on the proposal",
        "committed at a stale base",
        "a nested node deleted",
        "restored out of a trashed directory",
        "restored into a directory without a position",
        "restored below a directory without a position",
        "NameExists, several holders",
        "a named node without a position",
        "a path broken above the named node",
        "deleted with an ancestor",
        "refused on this branch, allowed on the other",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
    let common = [
        "committed, no op",
        "committed, no witness",
        "committed, grant witness",
        "UnknownBase",
        "NodeNotInBase",
        "ClockUnavailable",
        "SigningRefused:Revoked",
        "SigningRefused:LeaseExpired",
        "SigningRefused:NoGrant",
        "BaseNotRepresentable",
    ];
    let delete: &[&str] = &[
        "NodeNotPlaced:node",
        "NodeChanged:parent",
        "NodeChanged:name",
        "DescendantsChanged",
    ];
    for (method, own) in [
        (
            "rename",
            &["NodeNotPlaced:node", "NodeChanged:name", "NameExists"][..],
        ),
        (
            "move",
            &[
                "NodeNotPlaced:node",
                "NodeNotPlaced:dst",
                "NotADirectoryTarget:dst",
                "NodeChanged:parent",
                "WouldCreateCycle",
                "NameExists",
            ],
        ),
        ("delete", delete),
        ("move to TRASH", delete),
        (
            "restore",
            &[
                "NotTrashedInBase",
                "NodeChanged:parent",
                "NodeNotPlaced:dst",
                "NotADirectoryTarget:dst",
                "NameExists",
            ],
        ),
    ] {
        exactly(&seen, method, &[&common, own].concat());
    }
}

fn anchor_scenario(seed_value: u64, seen: &mut Outcomes, facets: &mut Facets) {
    let mut rng = SplitMix64(0xa4c0_0000 + seed_value);
    let mut case = Case::new();
    let mut grants = Vec::new();
    for _ in 0..1 + rng.below(2) {
        let caps = *rng.pick(&[Caps::ALL_V1, Caps::ANCHOR, Caps::ANCHOR, Caps::TREE]);
        let lease = *rng.pick(&[0, 0, 50]);
        let (main, proposals) = random_scope(&mut rng);
        grants.push(case.scoped_grant("P", main, proposals, caps, lease));
    }
    // A tree op on the proposal, by the host if a grant lets it.
    let host = case.open(key("K"));
    case.limit_bodies(*rng.pick(&[1 << 20, 1 << 20, 420]));
    let doc = NodeId(
        case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, "doc")
            .0,
    );
    let on_b = Ask {
        held: &host,
        author: actor("P"),
        on: branch("B"),
        base: case.world.tree_heads(branch("B")).into_iter().collect(),
        now_ms: Some(0),
    };
    case.change_in(&on_b, doc, Change::Rename("proposed"));
    for step in 0..16 {
        for _ in 0..rng.below(3) {
            case.random_text_op(&mut rng, doc);
        }
        if rng.below(4) == 0 {
            case.random_tree_op(&mut rng, &[doc], &[]);
        }
        if rng.below(24) == 0 {
            case.revoke(*rng.pick(&grants));
        }
        let on = *rng.pick(&[BranchId::MAIN, BranchId::MAIN, branch("B")]);
        let mut base: Frontier = case.world.doc_base(on, doc).into_iter().collect();
        let of = |governance: bool| {
            let ops = case.world.ops.iter();
            ops.filter(|(_, op)| (op.target == Target::Repository) == governance)
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
        };
        let (governance, content) = (of(true), of(false));
        match rng.below(10) {
            0 => base = Frontier::root(),
            1 => base = [OpId([0x5a; 32])].into(),
            2 => {
                base = base
                    .iter()
                    .copied()
                    .chain([*rng.pick(&governance)])
                    .collect()
            }
            3..=5 => {
                // Often a head below another one.
                let some = (0..1 + rng.below(3)).map(|_| *rng.pick(&content));
                base = some.collect();
            }
            _ => {}
        }
        let ask = Ask {
            held: &host,
            author: actor("P"),
            on,
            base,
            now_ms: *rng.pick(&[None, Some(0), Some(0), Some(60_000)]),
        };
        let message = *rng.pick(&["", "a note\nwith é"]);
        let (decision, label) = at("anchor", seed_value, step, || {
            case.anchor_in(&ask, "v1", message)
        });
        if let Decision::Plan(ops, _) = &decision {
            let mut reached = |f| *facets.entry(f).or_default() += 1;
            if ask.base.is_empty() {
                reached("an empty base");
            }
            if ask.base.len() > 1 {
                reached("several heads");
            }
            if on != BranchId::MAIN {
                reached("on the proposal");
            }
            if !ops[0].auth_deps.contains(&ops[0].grant.unwrap()) {
                reached("the grant is below the base");
            }
            let of_a_doc = |d| matches!(case.world.ops[d].target, Target::Doc(_));
            if ops[0].auth_deps.iter().any(of_a_doc) {
                reached("a document's op as a witness");
            }
        }
        if let Decision::Refused(code, _) = &decision
            && code.starts_with("SigningRefused")
            && case.allowed_elsewhere(&ask, Caps::ANCHOR)
        {
            *facets
                .entry("refused on this branch, allowed on the other")
                .or_default() += 1;
        }
        *seen.entry(("anchor", label)).or_default() += 1;
    }
}

#[test]
fn anchors_against_oracle() {
    let (mut seen, mut facets) = (Outcomes::new(), Facets::new());
    for seed_value in 0..48 {
        anchor_scenario(seed_value, &mut seen, &mut facets);
    }
    eprintln!("{seen:#?}\n{facets:#?}");
    for f in [
        "an empty base",
        "several heads",
        "on the proposal",
        "the grant is below the base",
        "a document's op as a witness",
        "refused on this branch, allowed on the other",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
    exactly(
        &seen,
        "anchor",
        &[
            "committed, grant witness",
            "committed, content witness",
            "UnknownBase",
            "InvalidAnchor:NotAntichain",
            "ClockUnavailable",
            "SigningRefused:Revoked",
            "SigningRefused:LeaseExpired",
            "SigningRefused:NoGrant",
            "BaseNotRepresentable",
        ],
    );
}

fn alias_scenario(seed_value: u64, seen: &mut Outcomes, facets: &mut Facets) {
    let mut rng = SplitMix64(0xa11a_0000 + seed_value);
    let mut case = Case::new();
    let branches = ["MAIN", "B", "C"].map(branch);
    let mut grants = Vec::new();
    for _ in 0..2 + rng.below(3) {
        let main = rng.below(2) == 0;
        // A grant that covers no branch is not valid.
        let proposals = match rng.below(4) {
            0 if main => ProposalScope::None,
            1 => ProposalScope::Any,
            2 => ProposalScope::List(vec![branch("B")]),
            _ => ProposalScope::List(vec![branch("C")]),
        };
        // No capability is asked for, so each of them alone will do.
        let caps = *rng.pick(&[Caps::TEXT, Caps::TREE, Caps::ANCHOR, Caps::ALL_V1]);
        let lease = *rng.pick(&[0, 0, 50]);
        grants.push(case.scoped_grant("P", main, proposals, caps, lease));
    }
    let host = case.open(key("K"));
    for step in 0..24 {
        if rng.below(16) == 0 {
            case.revoke(*rng.pick(&grants));
        }
        let name = *rng.pick(&["draft", "draft", "", "Main", "é/.."]);
        let current = case.world.aliases.get(name).copied();
        let expected = if rng.below(5) == 0 {
            *rng.pick(&[
                None,
                Some(branches[0]),
                Some(branches[1]),
                Some(branches[2]),
            ])
        } else {
            current
        };
        let to = match expected {
            Some(_) if rng.below(3) == 0 => None,
            _ => Some(*rng.pick(&branches)),
        };
        let ask = Ask {
            held: &host,
            author: actor("P"),
            on: BranchId::MAIN,
            base: Frontier::root(),
            now_ms: *rng.pick(&[None, Some(0), Some(0), Some(60_000)]),
        };
        let (decision, label) = at("alias", seed_value, step, || {
            case.alias_in(&ask, name, expected, to)
        });
        let method = if to.is_some() { "put" } else { "remove" };
        if let Decision::Refused(code, _) = &decision
            && code.starts_with("AliasNotAuthorized")
            && let (Some(now), Some(to)) = (current, to)
        {
            // Which branch refused, and whether the other would have too,
            // with another answer. A clock that gives no time is no refusal.
            let of = |on| {
                let grant = case
                    .world
                    .select_grant(key("K"), actor("P"), on, 0, ask.now_ms);
                match grant.err().map(|refusal| *refusal) {
                    Some(Decision::Refused(code, _) | Decision::Unrecorded(code)) => Some(code),
                    Some(other) => panic!("{other:?}"),
                    None => None,
                }
            };
            let refused = |code| code != "ClockUnavailable";
            let mut reached = |f| *facets.entry(f).or_default() += 1;
            match (of(now), of(to)) {
                (None, Some(_)) => reached("only the new branch refuses"),
                (Some(_), None) => reached("only the current branch refuses"),
                (Some(a), Some(b)) if a != b && refused(b) => reached("the two refuse differently"),
                _ => {}
            }
        }
        *seen.entry((method, label)).or_default() += 1;
    }
    // The table is no derived state (S1 C5): a rebuild leaves it alone.
    case.engine.rebuild_derived().unwrap();
    case.check_aliases();
}

#[test]
fn aliases_against_oracle() {
    let (mut seen, mut facets) = (Outcomes::new(), Facets::new());
    // At seed 64 the current branch refuses where the new one lacks the clock.
    for seed_value in 0..65 {
        alias_scenario(seed_value, &mut seen, &mut facets);
    }
    eprintln!("{seen:#?}\n{facets:#?}");
    for f in [
        "only the new branch refuses",
        "only the current branch refuses",
        "the two refuse differently",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
    // A revoked or expired grant stays a near-candidate, so the one author who
    // put an alias always has one on its branch: only [`an_alias_another_put`]
    // reaches `NoGrant` there.
    let remove = [
        "committed, no op",
        "AliasChanged",
        "ClockUnavailable",
        "AliasNotAuthorized:Revoked",
        "AliasNotAuthorized:LeaseExpired",
    ];
    exactly(&seen, "remove", &remove);
    let put = [&remove[..], &["AliasNotAuthorized:NoGrant"]].concat();
    exactly(&seen, "put", &put);
}

/// `P` points a name at `B`; then the host's author is `E`, whose only grant
/// covers `C`. `E` may neither remove the name nor re-point it to `C`: the
/// branch it points to now refuses first, with no near-candidate.
#[test]
fn an_alias_another_put() {
    let mut case = Case::new();
    let (b, c) = (branch("B"), branch("C"));
    let grant = case.scoped_grant("P", false, ProposalScope::Any, Caps::TEXT, 0);
    let host = case.open(key("K"));
    let ask = |held, name| Ask {
        held,
        author: actor(name),
        on: BranchId::MAIN,
        base: Frontier::root(),
        now_ms: Some(0),
    };
    case.alias_in(&ask(&host, "P"), "draft", None, Some(b));
    case.revoke(grant);
    case.scoped_grant("E", false, ProposalScope::List(vec![c]), Caps::TEXT, 0);
    let host = case.open(key("K"));
    for to in [None, Some(c)] {
        let (d, _) = case.alias_in(&ask(&host, "E"), "draft", Some(b), to);
        let Decision::Refused(
            "AliasNotAuthorized:NoGrant",
            Detail::SigningRefused { candidates, .. },
        ) = d
        else {
            panic!("{d:?}")
        };
        assert!(candidates.is_empty());
    }
}
