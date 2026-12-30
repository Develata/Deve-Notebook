//! `undo.intent` and `redo.ops` against Claude's oracle (P5-6 step 5): random
//! histories of two authors who share a few intents across documents, the tree
//! and a proposal branch, with concurrent undos, reverts and reverts of
//! reverts; then undos and redos at stale, current and invalid bases, under
//! grants that differ by branch, level, lease and revocation.

use super::change::{Ask, Facets, Outcomes, at, exactly, on_threads, random_scope};
use super::*;
use deve_model::IntentKey;
use oracle::control::{Control, ControlChange};
use std::collections::BTreeSet;

/// A control command's own fields, kept to send it again.
#[derive(Clone)]
enum Asked {
    Undo(IntentKey),
    Redo(BTreeSet<OpId>),
}

impl Asked {
    fn control(&self) -> Control<'_> {
        match self {
            Self::Undo(target) => Control::Undo(*target),
            Self::Redo(targets) => Control::Redo(targets),
        }
    }
}

type Past = BTreeSet<OpId>;

/// The intents that each author's ops share.
const SHARED: u64 = 4;

fn primary(op: &Op) -> bool {
    matches!(
        op.payload,
        Payload::Insert { .. } | Payload::Delete { .. } | Payload::Move(_)
    )
}

fn is_undo(op: &Op) -> bool {
    matches!(op.payload, Payload::Undo { .. })
}

fn key_of(op: &Op) -> IntentKey {
    IntentKey {
        author: op.author,
        intent: op.intent,
    }
}

impl Case {
    /// One control command, decided by the oracle and checked, with the next
    /// base, every document and the tree it leaves.
    fn control_in(
        &mut self,
        ask: &Ask<'_>,
        asked: &Asked,
        intent: IntentId,
        docs: &[NodeId],
    ) -> (Decision, String) {
        let base = CommandBase {
            branch: ask.on,
            base: ask.base.clone(),
            intent,
        };
        let control = asked.control();
        let command = match asked {
            Asked::Undo(target) => Command::UndoIntent {
                base,
                target_author: target.author,
                target_intent: target.intent,
            },
            Asked::Redo(targets) => Command::RedoOps {
                base,
                targets: targets.clone(),
            },
        };
        let request = RequestV1::command(repo("R1"), ask.author, command.clone()).unwrap();
        let decision = self.world.control(&ControlChange {
            call: Self::call(ask.held, ask.author, ask.on, &ask.base, intent, ask.now_ms),
            control,
            body_limit: self.body_limit,
        });
        let what = format!(
            "{control:?} on {:?}, base {:?}, now {:?}",
            ask.on, ask.base, ask.now_ms
        );
        let label = self.check(ask.held, ask.now_ms, &request, decision.clone(), &what);
        if let Decision::Plan(ops, _) = &decision {
            self.check_next_base(&command, &ask.base, ops, &what);
        }
        for on in [BranchId::MAIN, branch("B")] {
            self.check_tree(on);
            for &doc in docs {
                self.check_text(on, doc);
            }
        }
        (decision, label)
    }

    /// The ops of one DAG that `on` shows.
    fn dag(&self, on: BranchId, target: Target) -> BTreeMap<OpId, &Op> {
        match target {
            Target::Doc(doc) => self.world.text_view(None, on, doc),
            _ => {
                let ops = self.world.ops.iter();
                ops.filter(|(_, o)| o.target == Target::Tree && oracle::visible(o, on))
                    .map(|(id, o)| (*id, o))
                    .collect()
            }
        }
    }

    /// A random op of one author on one branch, in a shared intent: at the
    /// DAG's heads, or at one older op. A control op cancels something that
    /// its parents show.
    fn random_peer_op(&mut self, rng: &mut SplitMix64, nodes: &[NodeId], docs: &[NodeId]) {
        let on = *rng.pick(&[BranchId::MAIN, BranchId::MAIN, BranchId::MAIN, branch("B")]);
        let target = match rng.below(3) {
            0 => Target::Tree,
            _ => Target::Doc(*rng.pick(docs)),
        };
        let view = self.dag(on, target);
        let mut parents = oracle::World::heads(&view);
        if !view.is_empty() && rng.below(4) == 0 {
            let all: Vec<OpId> = view.keys().copied().collect();
            parents = [*rng.pick(&all)].into();
        }
        let mut past = Past::new();
        let mut stack: Vec<OpId> = parents.iter().copied().collect();
        while let Some(id) = stack.pop() {
            if past.insert(id) {
                stack.extend(view[&id].parents.iter().copied());
            }
        }
        let shown: BTreeMap<OpId, &Op> = past.iter().map(|id| (*id, view[id])).collect();
        let intents: Vec<IntentKey> = shown
            .values()
            .filter(|op| primary(op))
            .map(|op| key_of(op))
            .collect();
        let controls: Vec<OpId> = shown
            .iter()
            .filter(|(_, op)| !primary(op))
            .map(|(id, _)| *id)
            .collect();
        let payload = match rng.below(12) {
            0 | 1 if !intents.is_empty() => Payload::Undo {
                target: *rng.pick(&intents),
            },
            2..=4 if !controls.is_empty() => {
                let some = 1 + rng.below(2);
                let targets: BTreeSet<OpId> = (0..some).map(|_| *rng.pick(&controls)).collect();
                Payload::Revert {
                    targets: targets.into_iter().collect(),
                }
            }
            _ if target == Target::Tree => {
                let known: Vec<NodeId> = nodes
                    .iter()
                    .copied()
                    .filter(|n| past.contains(&OpId(n.0)))
                    .collect();
                if known.is_empty() {
                    return;
                }
                let node = *rng.pick(&known);
                // `nodes[..2]` are the directories.
                let dirs = known.iter().copied().filter(|n| nodes[..2].contains(n));
                let to: Vec<NodeId> = [NodeId::ROOT, NodeId::ROOT, NodeId::TRASH]
                    .into_iter()
                    .chain(dirs.filter(|d| *d != node))
                    .collect();
                Payload::Move(TreeMove {
                    child: NodeRef::Existing(node),
                    new_parent: *rng.pick(&to),
                    name: (*rng.pick(&["a", "b"])).into(),
                })
            }
            n => {
                let len = oracle::World::text(&shown).len();
                if n < 8 && len > 0 {
                    let pos = rng.below(len);
                    Payload::Delete {
                        pos: pos as u32,
                        len: 1 + rng.below((len - pos).min(3)) as u32,
                    }
                } else {
                    Payload::Insert {
                        pos: rng.below(len + 1) as u32,
                        text: (*rng.pick(&["a", "bc", "def"])).into(),
                    }
                }
            }
        };
        let parents = parents.into_iter().collect();
        let author = *rng.pick(&["P", "P", "E"]);
        let intent = IntentId::from_u64(1 + rng.below(SHARED as usize) as u64);
        // Now and then a `MAIN` op that has seen one of the proposal's: then
        // the closure of a `MAIN` base holds what `MAIN` does not show.
        let seen: Vec<OpId> = self
            .world
            .ops
            .iter()
            .filter(|(_, op)| on == BranchId::MAIN && op.branch == branch("B"))
            .map(|(id, _)| *id)
            .collect();
        let seen = (!seen.is_empty() && rng.below(4) == 0).then(|| *rng.pick(&seen));
        // Half of the deletes are replacements: undone, the text differs and its
        // length may not.
        let again = match payload {
            Payload::Delete { pos, len } if rng.below(2) == 0 => Some(Payload::Insert {
                pos,
                text: "xyz"[..len as usize].into(),
            }),
            _ => None,
        };
        let id = self.shared_op(target, on, parents, author, intent, seen, payload);
        if let Some(payload) = again {
            self.shared_op(target, on, [id].into(), author, intent, None, payload);
        }
    }

    /// An op by `D1` under the genesis grant, which names both authors, with
    /// one more op in its ledger past.
    #[allow(clippy::too_many_arguments)]
    fn shared_op(
        &mut self,
        target: Target,
        on: BranchId,
        parents: Frontier,
        author: &str,
        intent: IntentId,
        seen: Option<OpId>,
        payload: Payload,
    ) -> OpId {
        let doc = match target {
            Target::Doc(doc) => Some(OpId(doc.0)),
            _ => None,
        };
        let witnesses = doc.into_iter().chain(seen).chain([self.genesis]).collect();
        let auth_deps = self.world.auth_deps(&parents, &witnesses);
        let op = Op {
            rules: 1,
            repo: repo("R1"),
            target,
            branch: on,
            signer: key("D1"),
            author: actor(author),
            grant: Some(self.genesis),
            intent,
            parents,
            auth_deps,
            payload,
        };
        // The same author, intent, parents and payload give the same op.
        let id = op_id(&encode(&op));
        if self.world.ops.contains_key(&id) {
            return id;
        }
        self.deliver(op, "D1")
    }

    /// The oracle's `heads_L` of some documents' heads and the tree's.
    fn base_of(&self, on: BranchId, docs: &[NodeId]) -> Frontier {
        let mut all: Past = self.world.tree_heads(on);
        for &doc in docs {
            all.extend(oracle::World::heads(&self.world.text_view(None, on, doc)));
        }
        let below = |h: &OpId| {
            let mut others = all.iter().filter(|o| *o != h);
            others.any(|o| self.world.closure_l(*o).contains(h))
        };
        all.iter().copied().filter(|h| !below(h)).collect()
    }
}

/// Why `InvalidRevert`: the cause of one bad target.
fn bad_target(case: &Case, past: &Past, on: BranchId, id: OpId) -> Option<&'static str> {
    let Some(op) = case.world.ops.get(&id) else {
        return Some("redo of an unknown ID");
    };
    if op.target == Target::Repository {
        return Some("redo of a governance op");
    }
    if !oracle::visible(op, on) {
        return Some(match (is_undo(op), past.contains(&id)) {
            (true, true) => "redo of an undo another branch has, below the base",
            (true, false) => "redo of an undo another branch has",
            (false, _) => "redo of another op of another branch",
        });
    }
    if !past.contains(&id) {
        return Some("redo of an op only C has");
    }
    match &op.payload {
        Payload::Undo { .. } => None,
        Payload::Revert { .. } => Some("redo of a revert"),
        _ => Some("redo of a primary op"),
    }
}

fn control_scenario(seed_value: u64, seen: &mut Outcomes, facets: &mut Facets) {
    let mut rng = SplitMix64(0xc0de_0000 + seed_value);
    let mut case = Case::new();
    let mut grants = Vec::new();
    let own = Caps::ALL_V1 & !Caps::UNDO_ANY;
    for _ in 0..1 + rng.below(2) {
        let any = Caps::UNDO_OWN | Caps::UNDO_ANY;
        let caps = *rng.pick(&[Caps::ALL_V1, any, own, Caps::UNDO_OWN, Caps::TEXT]);
        let lease = *rng.pick(&[0, 0, 0, 50]);
        let (main, proposals) = random_scope(&mut rng);
        grants.push(case.scoped_grant("P", main, proposals, caps, lease));
    }
    let host = case.open(key("K"));
    case.limit_bodies(*rng.pick(&[1 << 20, 1 << 20, 1 << 20, 1 << 20, 320]));
    // Membership in the base: by probes, by the walk, or by both in turn.
    case.engine
        .test_set_probe_bound(*rng.pick(&[usize::MAX, 0, 1, 4]));

    // ROOT/{a/{doc x}, b, doc y, doc z}, made in the shared intents.
    let mut nodes: Vec<NodeId> = Vec::new();
    for (i, (parent, name, kind)) in [
        (None, "a", NodeKind::Dir),
        (None, "b", NodeKind::Dir),
        (Some(0), "x", NodeKind::Doc),
        (None, "y", NodeKind::Doc),
        (None, "z", NodeKind::Doc),
    ]
    .into_iter()
    .enumerate()
    {
        let payload = Payload::Move(TreeMove {
            child: NodeRef::New(kind),
            new_parent: parent.map_or(NodeId::ROOT, |i: usize| nodes[i]),
            name: name.into(),
        });
        let heads = case.world.tree_heads(BranchId::MAIN).into_iter().collect();
        let author = *rng.pick(&["P", "E"]);
        // Directories and the last document mostly keep their own intents.
        let intent = IntentId::from_u64(if i == 2 || i == 3 {
            i as u64
        } else {
            90 + i as u64
        });
        let id = case.shared_op(
            Target::Tree,
            BranchId::MAIN,
            heads,
            author,
            intent,
            None,
            payload,
        );
        nodes.push(NodeId(id.0));
    }
    let docs = &nodes[2..];

    let mut bases: Vec<(BranchId, Frontier)> = Vec::new();
    let mut last: Option<(BranchId, Frontier, Asked, IntentId)> = None;
    for step in 0..26 {
        for _ in 0..rng.below(4) {
            case.random_peer_op(&mut rng, &nodes, docs);
        }
        for on in [BranchId::MAIN, branch("B")] {
            let some: Vec<NodeId> = docs.iter().copied().filter(|_| rng.below(4) != 0).collect();
            bases.push((on, case.base_of(on, &some)));
        }
        let recent = if rng.below(4) == 0 { bases.len() } else { 4 };
        let from = bases.len() - recent.min(bases.len());
        let (mut on, mut base) = bases[from + rng.below(bases.len() - from)].clone();
        let any: Vec<OpId> = case.world.ops.keys().copied().collect();
        match rng.below(40) {
            0 => base = [OpId([0x5a; 32])].into(),
            1 => base = Frontier::root(),
            2 | 3 => base = [*rng.pick(&any)].into(),
            4 => base = base.iter().copied().chain([OpId([0x5a; 32])]).collect(),
            5 => base = base.iter().copied().chain([*rng.pick(&any)]).collect(),
            _ => {}
        }
        let known = base.iter().all(|h| case.world.ops.contains_key(h));
        let mut past = if known {
            case.world.closure_all(base.iter().copied())
        } else {
            Past::new()
        };
        let some_undo = |id: &OpId| {
            let op = case.world.ops.get(id);
            op.is_some_and(|op| is_undo(op) && oracle::visible(op, on))
        };
        let nothing = !past.iter().any(some_undo) && rng.below(5) != 0;
        let mut asked = if nothing || rng.below(2) == 0 {
            let author = actor(rng.pick::<&str>(&["P", "P", "E"]));
            let intent = match rng.below(10) {
                // Mostly a shared intent, sometimes one of a control op alone.
                0 => *rng.pick(
                    &case
                        .world
                        .ops
                        .values()
                        .map(|o| o.intent)
                        .collect::<Vec<_>>(),
                ),
                _ => IntentId::from_u64(1 + rng.below(SHARED as usize) as u64),
            };
            Asked::Undo(IntentKey { author, intent })
        } else {
            let all = |wanted: &dyn Fn(OpId, &Op) -> bool| -> Vec<OpId> {
                let ops = case.world.ops.iter();
                ops.filter(|(id, op)| wanted(**id, op))
                    .map(|(id, _)| *id)
                    .collect()
            };
            let good = all(&|id, op| past.contains(&id) && is_undo(op) && oracle::visible(op, on));
            let undos = all(&|_, op| is_undo(op));
            let reverts = all(&|_, op| matches!(op.payload, Payload::Revert { .. }));
            let mut targets = BTreeSet::new();
            for _ in 0..rng.below(6).min(3) {
                if !good.is_empty() {
                    targets.insert(*rng.pick(&good));
                }
            }
            match rng.below(20) {
                0 => targets.extend([OpId([0x5a; 32])]),
                1 => targets.extend([*rng.pick(&any)]),
                2 | 3 if !undos.is_empty() => targets.extend([*rng.pick(&undos)]),
                4 if !reverts.is_empty() => targets.extend([*rng.pick(&reverts)]),
                _ => {}
            }
            Asked::Redo(targets)
        };
        let mut intent = match rng.below(6) {
            0 => IntentId::from_u64(1 + rng.below(SHARED as usize) as u64),
            _ => case.intent(),
        };
        // The same command again, as a new request, or at a base with one more
        // op of its targets: then some of its ops are new and the rest not.
        let again = rng.below(10);
        if again < 2
            && let Some(last) = &last
        {
            (on, base, asked, intent) = last.clone();
            past = case.world.closure_all(base.iter().copied());
            if again == 1
                && let Asked::Undo(target) = &asked
            {
                let more = case.world.ops.iter().filter(|(id, op)| {
                    key_of(op) == *target
                        && primary(op)
                        && oracle::visible(op, on)
                        && !past.contains(id)
                });
                let more: Vec<OpId> = more.map(|(id, _)| *id).collect();
                if !more.is_empty() {
                    base = base.iter().copied().chain([*rng.pick(&more)]).collect();
                    past = case.world.closure_all(base.iter().copied());
                }
            }
        }
        if rng.below(60) == 0 {
            case.revoke(*rng.pick(&grants));
        }
        let now_ms = *rng.pick(&[None, Some(0), Some(0), Some(0), Some(60_000)]);
        let ask = Ask {
            held: &host,
            author: actor("P"),
            on,
            base,
            now_ms,
        };
        let held: Past = case.world.ops.keys().copied().collect();
        let before = case.world.tree(on);
        // What a builder that drops the bad heads of a base would answer.
        let good = |id: &&OpId| {
            let op = case.world.ops.get(id);
            op.is_some_and(|op| op.target != Target::Repository && oracle::visible(op, on))
        };
        let rest: Frontier = ask.base.iter().filter(good).copied().collect();
        let body_limit = case.body_limit;
        let change = |base| ControlChange {
            call: Case::call(&host, ask.author, on, base, intent, now_ms),
            control: asked.control(),
            body_limit,
        };
        let dropped =
            rest != ask.base && matches!(case.world.control(&change(&rest)), Decision::Plan(..));
        let own_level = |case: &Case| {
            let key = key("K");
            case.world
                .select_grant(key, ask.author, on, Caps::UNDO_OWN, now_ms)
                .is_ok()
        };
        let (decision, label) = at("control", seed_value, step, || {
            case.control_in(&ask, &asked, intent, docs)
        });
        let name = match asked {
            Asked::Undo(_) => "undo",
            Asked::Redo(_) => "redo",
        };
        let mut reached = |f| *facets.entry(f).or_default() += 1;
        let live = |tree: &oracle::Tree, d: NodeId| {
            oracle::change::above(tree, d).last() == Some(&NodeId::ROOT)
        };
        match &decision {
            Decision::Plan(ops, Detail::VisibleChanged(flags)) => {
                last = Some((on, ask.base.clone(), asked.clone(), intent));
                let after = case.world.tree(on);
                if ops.len() > 2 {
                    reached("three DAGs or more");
                }
                let grant = ops[0].grant.unwrap();
                let Payload::Grant(grant) = &case.world.ops[&grant].payload else {
                    panic!("a grant")
                };
                if !grant.caps.contains(Caps::TEXT) && !grant.caps.contains(Caps::TREE) {
                    reached("signed under the undo levels alone");
                }
                if flags.iter().any(|f| f.1) && flags.iter().any(|f| !f.1) {
                    reached("one DAG changed, another not");
                }
                if flags.iter().all(|f| !f.1) {
                    reached("no visible effect");
                }
                if on != BranchId::MAIN {
                    reached("committed on the proposal");
                }
                if ops.iter().any(|op| op.parents.len() > 1) {
                    reached("several heads");
                }
                let ids: Vec<OpId> = ops.iter().map(|op| op_id(&encode(op))).collect();
                if ids.iter().all(|id| held.contains(id)) {
                    reached("every op already admitted");
                } else if ids.iter().any(|id| held.contains(id)) {
                    let mut each = ids.iter().zip(flags);
                    if each.any(|(id, flag)| !held.contains(id) && flag.1) {
                        reached("an op already admitted beside one with an effect");
                    }
                }
                for ((op, id), flag) in ops.iter().zip(&ids).zip(flags) {
                    // Nothing covers a new op, so any other head is beside it.
                    let mut view = case.dag(on, op.target);
                    if !held.contains(id) && oracle::World::heads(&view).len() > 1 {
                        reached("concurrent with an op of C");
                    }
                    let Target::Doc(doc) = op.target else {
                        continue;
                    };
                    let len = oracle::World::text(&view).len();
                    view.remove(id);
                    if flag.1 && len == oracle::World::text(&view).len() {
                        reached("a document changed at the same length");
                    }
                    match (live(&before, doc), live(&after, doc)) {
                        (true, true) => {}
                        (true, false) => reached("a document live before only"),
                        (false, true) => reached("a document live after only"),
                        (false, false) => panic!("dead on both sides"),
                    }
                }
                if let Asked::Redo(targets) = &asked {
                    let own = targets.iter().filter(|t| {
                        let op = &case.world.ops[t];
                        let Payload::Undo { target } = op.payload else {
                            panic!("a redo of an undo")
                        };
                        op.author == ask.author && target.author == ask.author
                    });
                    let own = own.count();
                    if own > 0 && own < targets.len() {
                        reached("a redo over edges of both levels");
                    }
                    let authors: BTreeSet<ActorId> =
                        targets.iter().map(|t| case.world.ops[t].author).collect();
                    if authors.len() > 1 {
                        reached("a redo of both authors' undos");
                    }
                }
            }
            Decision::Refused("EmptyUndo", _) => {
                let Asked::Undo(target) = &asked else {
                    panic!("a redo")
                };
                let of =
                    |(id, op): (&OpId, &Op)| (key_of(op) == *target).then_some((*id, op.clone()));
                let ops: Vec<(OpId, Op)> = case.world.ops.iter().filter_map(of).collect();
                let mut prime = ops.iter().filter(|(_, op)| primary(op));
                if prime
                    .clone()
                    .any(|(id, op)| oracle::visible(op, on) && !past.contains(id))
                {
                    reached("undo of an intent only C has");
                }
                if prime.any(|(id, op)| !oracle::visible(op, on) && past.contains(id)) {
                    reached("undo of an intent another branch has, below the base");
                }
                let control = |(id, op): &(OpId, Op)| {
                    !primary(op) && oracle::visible(op, on) && past.contains(id)
                };
                if ops.iter().any(control) {
                    reached("undo of an intent with control ops only");
                }
            }
            Decision::Refused("InvalidRevert", _) => {
                let Asked::Redo(targets) = &asked else {
                    panic!("an undo")
                };
                if targets.is_empty() {
                    reached("redo of nothing");
                }
                for t in targets {
                    bad_target(&case, &past, on, *t).map(&mut reached);
                }
            }
            Decision::Refused(code, _)
                if code.starts_with("SigningRefused") && own_level(&case) =>
            {
                reached(match asked {
                    Asked::Undo(_) => "an undo refused for its level",
                    Asked::Redo(_) => "a redo refused for its level",
                });
            }
            Decision::Refused(code, _)
                if code.starts_with("BaseConflict") || code.starts_with("Target") =>
            {
                // `C` has the undo's tree op, so its tree is both `T₀` and
                // `T₁`. The node missing above the first dead document is one
                // that the undone intent made.
                if let Asked::Undo(target) = &asked
                    && *code == "TargetUnplaced"
                {
                    let (_, ops) = case.world.control_ops(&change(&ask.base)).unwrap();
                    let again = ops[0].0.is_none() && held.contains(&op_id(&encode(&ops[0].1)));
                    let mut dead = ops.iter().filter_map(|(dag, _)| *dag);
                    let dead = dead.find(|d| !live(&before, *d));
                    if again && let Some(doc) = dead {
                        let above = oracle::change::above(&before, doc);
                        let missing = OpId(above.last().unwrap_or(&doc).0);
                        if key_of(&case.world.ops[&missing]) == *target {
                            reached("the same undo of a creation again");
                        }
                    }
                }
            }
            Decision::Refused("UnknownBase", _) if dropped => {
                reached("a base that would do without its bad head");
            }
            _ => {}
        }
        *seen.entry((name, label)).or_default() += 1;
    }
}

#[test]
fn undo_and_redo_against_oracle() {
    let (seen, facets) = on_threads(160, control_scenario);
    eprintln!("{seen:#?}\n{facets:#?}");
    for f in [
        "three DAGs or more",
        "signed under the undo levels alone",
        "one DAG changed, another not",
        "no visible effect",
        "a document changed at the same length",
        "committed on the proposal",
        "several heads",
        "concurrent with an op of C",
        "every op already admitted",
        "an op already admitted beside one with an effect",
        "a document live before only",
        "a document live after only",
        "a redo over edges of both levels",
        "a redo of both authors' undos",
        "undo of an intent only C has",
        "undo of an intent another branch has, below the base",
        "undo of an intent with control ops only",
        "redo of nothing",
        "redo of an unknown ID",
        "redo of an undo another branch has",
        "redo of an undo another branch has, below the base",
        "redo of an op only C has",
        "redo of a revert",
        "redo of a primary op",
        "an undo refused for its level",
        "a redo refused for its level",
        "the same undo of a creation again",
        "a base that would do without its bad head",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
    for (method, own) in [("undo", "EmptyUndo"), ("redo", "InvalidRevert")] {
        let all = [
            "committed, no witness",
            "committed, grant witness",
            "UnknownBase",
            own,
            "ClockUnavailable",
            "SigningRefused:Revoked",
            "SigningRefused:LeaseExpired",
            "SigningRefused:NoGrant",
            "BaseNotRepresentable",
            "BaseConflict:MovedToTrash",
            "TargetTrashed",
            "TargetUnplaced",
        ];
        exactly(&seen, method, &all);
    }
}

/// D150. Concurrent insertions have the same text and intent number. Only
/// the author and character IDs tell which one survived the host's undo.
#[test]
fn host_names_person_or_agent_with_the_same_intent() {
    let own = Caps::UNDO_OWN;
    for (named, initial, level) in [("P", Caps::TEXT, own), ("A", own, own | Caps::UNDO_ANY)] {
        let mut case = Case::with_frames(&["g1", "c0", "t0"].map(fixture));
        let doc = NodeId(fixtures().id("c0").0);
        let on = branch("B");
        // Keep K for the host recorder. Give the fixture's Agent a distinct device.
        let mut grant = decode(&fixture("g2"));
        let Payload::Grant(g) = &mut grant.payload else {
            unreachable!()
        };
        g.grantee = key("D2");
        let grant = case.deliver(grant, "R");
        let mut edit = decode(&fixture("k1"));
        edit.signer = key("D2");
        edit.grant = Some(grant);
        edit.auth_deps = [grant].into();
        let agent = case.deliver(edit.clone(), "D2");
        let person = case.shared_op(
            Target::Doc(doc),
            on,
            edit.parents,
            "P",
            edit.intent,
            None,
            edit.payload,
        );
        // A grant for one's own edits cannot reach the agent's work.
        case.host_grant(&["P"], initial, 0);
        let host = case.open(key("K"));
        let ask = |base| Ask {
            held: &host,
            author: actor("P"),
            on,
            base,
            now_ms: Some(0),
        };
        let intent = IntentId::from_u64;
        let (target, other) = if named == "A" {
            (agent, person)
        } else {
            (person, agent)
        };
        let undo = Asked::Undo(key_of(&case.world.ops[&target]));
        let both = ask([agent, person].into());
        let stale = ask([other].into());
        assert_eq!(
            case.control_in(&stale, &undo, intent(40), &[doc]).1,
            "EmptyUndo"
        );
        assert_eq!(
            case.control_in(&both, &undo, intent(40), &[doc]).1,
            "SigningRefused:NoGrant"
        );

        let right = case.host_grant(&["P"], level, 0);
        let (plan, _) = case.control_in(&both, &undo, intent(40), &[doc]);
        let Decision::Plan(ops, _) = plan else {
            panic!("{plan:?}")
        };
        let visible = |case: &Case| oracle::World::text(&case.world.text_view(None, on, doc));
        let left = visible(&case);
        assert_eq!(left.len(), 3);
        assert_eq!((left[0].0.op, left[0].1), (other, 'z'));
        let u = op_id(&encode(&ops[0]));
        let redo = Asked::Redo([u].into());
        case.revoke(right);
        assert_eq!(
            case.control_in(&both, &redo, intent(41), &[doc]).1,
            "InvalidRevert"
        );
        let current = ask([u].into());
        assert_eq!(
            case.control_in(&current, &redo, intent(41), &[doc]).1,
            "SigningRefused:Revoked"
        );
        case.host_grant(&["P"], Caps::ALL_V1, 0);
        let (plan, _) = case.control_in(&current, &redo, intent(41), &[doc]);
        assert!(matches!(plan, Decision::Plan(..)));
        let restored = visible(&case);
        assert_eq!(restored.len(), 4);
        let ids: Past = restored[..2].iter().map(|(c, _)| c.op).collect();
        assert_eq!(ids, [agent, person].into());
    }
}

/// UN1 and RD1, whose bytes and outcome were fixed before any builder.
#[test]
fn control_vectors() {
    let mut case = store_s(&[]);
    let fixture = |n: &str| {
        (
            op_id(parse_frame(&fixture(n)).unwrap().body),
            decode(&fixture(n)),
        )
    };
    let (t0, text) = fixture("t0");
    let doc = NodeId(fixture("c0").0.0);
    let host = case.open(key("K"));
    let ask = Ask {
        held: &host,
        author: actor("P"),
        on: BranchId::MAIN,
        base: [t0].into(),
        now_ms: Some(0),
    };
    let empty = Asked::Redo(BTreeSet::new());
    let (_, label) = case.control_in(&ask, &empty, IntentId::from_u64(2009), &[doc]);
    assert_eq!(label, "InvalidRevert");
    let undo = Asked::Undo(key_of(&text));
    let (decision, _) = case.control_in(&ask, &undo, IntentId::from_u64(2008), &[doc]);
    let Decision::Plan(ops, detail) = decision else {
        panic!("{decision:?}")
    };
    let want = &p5_vectors()["commands"]["UN1"]["built_ops"][0]["body"];
    assert_eq!(
        ops.iter().map(encode).collect::<Vec<_>>(),
        [unhex(want.as_str().unwrap())]
    );
    assert_eq!(
        detail,
        Detail::VisibleChanged(vec![(Target::Doc(doc), true)])
    );
    assert!(case.world.text_view(None, BranchId::MAIN, doc).len() == 2);
}

/// S2 §2.9's case from undo fixture E12, and what comes of a redo that brings
/// the directory back: the oracle's answers, written out.
#[test]
fn unplaced_in_the_base_and_trashed_now() {
    let mut case = Case::new();
    case.host_grant(&["P"], Caps::ALL_V1, 0);
    let host = case.open(key("K"));
    let main = BranchId::MAIN;
    let intent = IntentId::from_u64;
    let tree = |case: &mut Case, n, payload| {
        let heads = case.world.tree_heads(main).into_iter().collect();
        case.shared_op(Target::Tree, main, heads, "P", intent(n), None, payload)
    };
    let new = |kind, parent, name: &str| {
        Payload::Move(TreeMove {
            child: NodeRef::New(kind),
            new_parent: parent,
            name: name.into(),
        })
    };
    let x = tree(&mut case, 1, new(NodeKind::Dir, NodeId::ROOT, "x"));
    let doc = tree(&mut case, 2, new(NodeKind::Doc, NodeId(x.0), "z"));
    let doc = NodeId(doc.0);
    let insert = Payload::Insert {
        pos: 0,
        text: "t".into(),
    };
    let none = Frontier::root();
    case.shared_op(Target::Doc(doc), main, none, "P", intent(3), None, insert);
    let of = |n| IntentKey {
        author: actor("P"),
        intent: intent(n),
    };
    let undo = tree(&mut case, 4, Payload::Undo { target: of(1) });
    let ask = |case: &Case| Ask {
        held: &host,
        author: actor("P"),
        on: main,
        base: case.base_of(main, &[doc]),
        now_ms: Some(0),
    };
    // Unplaced in `B` and in `C`; then trashed in `C`.
    let at_b = ask(&case);
    let text = Asked::Undo(of(3));
    let (_, label) = case.control_in(&at_b, &text, intent(5), &[doc]);
    assert_eq!(label, "TargetUnplaced");
    let revert = |targets: &[OpId]| Payload::Revert {
        targets: targets.to_vec(),
    };
    tree(&mut case, 6, revert(&[undo]));
    let trash = Payload::Move(TreeMove {
        child: NodeRef::Existing(NodeId(x.0)),
        new_parent: NodeId::TRASH,
        name: "x".into(),
    });
    let placed = ask(&case);
    tree(&mut case, 7, trash);
    let (_, label) = case.control_in(&at_b, &text, intent(5), &[doc]);
    assert_eq!(label, "TargetTrashed");
    let (_, label) = case.control_in(&placed, &text, intent(5), &[doc]);
    assert_eq!(label, "BaseConflict:MovedToTrash");
    // The tree alone is never judged for a document.
    let now = ask(&case);
    let (decision, _) = case.control_in(&now, &Asked::Undo(of(7)), intent(8), &[doc]);
    let Decision::Plan(_, detail) = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(detail, Detail::VisibleChanged(vec![(Target::Tree, true)]));
}

/// S2 §2.9: an intent that edited a document, then moved it to `TRASH`. Its
/// undo, and the redo of exactly that undo, with both flags written out.
#[test]
fn an_edit_and_its_trash_there_and_back() {
    let mut case = Case::new();
    case.host_grant(&["P"], Caps::ALL_V1, 0);
    let host = case.open(key("K"));
    let main = BranchId::MAIN;
    let intent = IntentId::from_u64;
    let created = Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Doc),
        new_parent: NodeId::ROOT,
        name: "d".into(),
    });
    let none = Frontier::root();
    let create = case.shared_op(
        Target::Tree,
        main,
        none.clone(),
        "P",
        intent(1),
        None,
        created,
    );
    let doc = NodeId(create.0);
    let insert = |text: &str| Payload::Insert {
        pos: 0,
        text: text.into(),
    };
    let text = Target::Doc(doc);
    let first = case.shared_op(text, main, none, "P", intent(1), None, insert("ab"));
    case.shared_op(
        text,
        main,
        [first].into(),
        "P",
        intent(2),
        None,
        insert("+"),
    );
    let trash = Payload::Move(TreeMove {
        child: NodeRef::Existing(doc),
        new_parent: NodeId::TRASH,
        name: "d".into(),
    });
    case.shared_op(
        Target::Tree,
        main,
        [create].into(),
        "P",
        intent(2),
        None,
        trash,
    );
    let target = IntentKey {
        author: actor("P"),
        intent: intent(2),
    };
    let shown = |case: &Case| -> String {
        let text = oracle::World::text(&case.world.text_view(None, main, doc));
        text.into_iter().map(|(_, c)| c).collect()
    };
    let mut asked = Asked::Undo(target);
    for (n, parent, after) in [(3, NodeId::ROOT, "ab"), (4, NodeId::TRASH, "+ab")] {
        let ask = Ask {
            held: &host,
            author: actor("P"),
            on: main,
            base: case.base_of(main, &[doc]),
            now_ms: Some(0),
        };
        let (decision, _) = case.control_in(&ask, &asked, intent(n), &[doc]);
        let Decision::Plan(ops, detail) = decision else {
            panic!("{decision:?}")
        };
        let both = vec![(Target::Tree, true), (text, true)];
        assert_eq!(detail, Detail::VisibleChanged(both));
        assert_eq!(case.world.tree(main)[&doc].0, parent);
        assert_eq!(shown(&case), after);
        asked = Asked::Redo(ops.iter().map(|op| op_id(&encode(op))).collect());
    }
}
