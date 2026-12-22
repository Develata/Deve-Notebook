//! `doc.edit` against Claude's oracle (P5-6 step 3): random histories of
//! concurrent inserts, deletes and undos on two documents, trashed and
//! unplaced documents, and edits (splices and whole drafts, with and without
//! `--merge`) at stale, current and invalid bases; then owner item 6's ranges.

use super::*;
use deve_core::{At, Scope, SnapshotPage};
use deve_model::request::{EditInput, Splice};
use deve_model::{CharId, IntentKey};
use oracle::edit::{Edit, Input};
use oracle::text_rule::{Cut, Reason};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;

/// One edit, before its base is turned into a request.
pub(crate) struct Draft {
    pub(crate) on: BranchId,
    pub(crate) base: Frontier,
    pub(crate) doc: NodeId,
    pub(crate) merge: bool,
    pub(crate) input: DraftInput,
}

#[derive(Clone, Debug)]
pub(crate) enum DraftInput {
    Splices(Vec<(u32, u32, String)>),
    Whole(String),
}

/// The engine's limits, which the oracle must share.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) d_max: u32,
    pub(crate) w_max: u64,
    pub(crate) body: usize,
}

impl DraftInput {
    fn list(&self) -> Vec<(u32, u32, &str)> {
        match self {
            Self::Splices(v) => v.iter().map(|(p, n, t)| (*p, *n, t.as_str())).collect(),
            Self::Whole(_) => Vec::new(),
        }
    }
}

impl Case {
    /// The oracle's decision.
    pub(crate) fn decide(
        &self,
        held: &Held,
        author: ActorId,
        draft: &Draft,
        intent: IntentId,
        limits: Limits,
        now_ms: Option<u64>,
    ) -> Decision {
        self.decide_all(held, author, draft, intent, limits, now_ms)
            .0
    }

    /// With the splices after the diff and the slide.
    fn decide_all(
        &self,
        held: &Held,
        author: ActorId,
        draft: &Draft,
        intent: IntentId,
        limits: Limits,
        now_ms: Option<u64>,
    ) -> (Decision, Option<Vec<oracle::text_rule::Splice>>) {
        let list = draft.input.list();
        let mut splices = None;
        let edit = Edit {
            call: Self::call(held, author, draft.on, &draft.base, intent, now_ms),
            doc: draft.doc,
            merge: draft.merge,
            input: match &draft.input {
                DraftInput::Splices(_) => Input::Splices(&list),
                DraftInput::Whole(text) => Input::Whole {
                    text,
                    d_max: limits.d_max.into(),
                    w_max: limits.w_max,
                },
            },
            body_limit: limits.body,
        };
        let decision = self.world.edit(&edit, &mut splices);
        (decision, splices)
    }

    /// One edit, decided by the oracle and checked.
    pub(crate) fn edit_in(
        &mut self,
        held: &Held,
        author: ActorId,
        draft: &Draft,
        intent: IntentId,
        limits: Limits,
        now_ms: Option<u64>,
    ) -> (Decision, String) {
        let base = CommandBase {
            branch: draft.on,
            base: draft.base.clone(),
            intent,
        };
        let list = draft.input.list();
        let splice = |&(pos, len, text)| Splice { pos, len, text };
        let input = match &draft.input {
            DraftInput::Splices(_) => EditInput::Splices(list.iter().map(splice).collect()),
            DraftInput::Whole(text) => EditInput::Whole(text),
        };
        let command = Command::DocEdit {
            doc: draft.doc,
            base,
            merge: draft.merge,
            input,
        };
        let request = RequestV1::command(repo("R1"), author, command.clone()).unwrap();
        let (decision, splices) = self.decide_all(held, author, draft, intent, limits, now_ms);
        let what = format!(
            "edit {:?} on {:?}, base {:?}, merge {}, {:?}, now {now_ms:?}",
            draft.doc, draft.on, draft.base, draft.merge, draft.input
        );
        self.engine.test_arm_splices();
        let label = self.check(held, now_ms, &request, decision.clone(), &what);
        let splices = splices.map(|list| {
            let seen = |s: oracle::text_rule::Splice| {
                let [pos, len, last] = [s.starts.0, s.len, s.starts.1].map(|n| n as u32);
                (s.index, pos, len, last, s.text)
            };
            list.into_iter().map(seen).collect::<Vec<_>>()
        });
        let reached = splices.is_some();
        assert_eq!(self.engine.test_take_splices(), splices, "{what}: splices");
        if reached {
            // With the positions, B's text by character ID gives the targets.
            self.check_text_at(draft.on, draft.doc, Some(draft.base.clone()));
        }
        let made = self.world.ops.get(&OpId(draft.doc.0)).map(|op| &op.payload);
        if matches!(made, Some(Payload::Move(m)) if m.child == NodeRef::New(NodeKind::Doc)) {
            self.check_text(draft.on, draft.doc);
        }
        if let Decision::Plan(ops, _) = &decision {
            let ids: Vec<OpId> = ops.iter().map(|op| op_id(&encode(op))).collect();
            let all: BTreeSet<OpId> = draft.base.iter().copied().chain(ids.clone()).collect();
            let maximal = |h: &OpId| {
                let mut others = all.iter().filter(|o| *o != h);
                !others.any(|o| self.world.closure_l(*o).contains(h))
            };
            let want: Frontier = if ids.is_empty() {
                draft.base.clone()
            } else {
                all.iter().copied().filter(maximal).collect()
            };
            let got = self.engine.next_base(&command, ids).unwrap();
            assert_eq!(got.as_ref(), Some(&want), "{what}: next base");
            self.check_text_at(draft.on, draft.doc, Some(want));
        }
        (decision, label)
    }

    /// The engine's document at the tip: the oracle's characters by ID, each
    /// with its author, and the version.
    pub(crate) fn check_text(&mut self, on: BranchId, doc: NodeId) {
        self.check_text_at(on, doc, None);
    }

    /// The same at a version, or at the tip.
    fn check_text_at(&mut self, on: BranchId, doc: NodeId, version: Option<Frontier>) {
        let past = version
            .as_ref()
            .map(|v| self.world.closure_all(v.iter().copied()));
        let view = self.world.text_view(past.as_ref(), on, doc);
        let want = oracle::World::text(&view);
        let tip = version.is_none().then(|| self.world.doc_base(on, doc));
        let scope = Scope::Document(doc);
        let limit = NonZeroUsize::new(1 << 20).unwrap();
        let at = version.map_or(At::Tip, At::Frontier);
        let page = self.engine.view_get(on, &at, scope, None, limit).unwrap();
        assert!(page.next.is_none(), "one page");
        if let Some(tip) = tip {
            let tip = tip.into_iter().collect();
            assert_eq!(page.version, tip, "the version of {doc:?} on {on:?}");
        }
        let SnapshotPage::Document(page) = page.items else {
            panic!("a document page")
        };
        for run in &page.runs {
            assert_eq!(run.author, view[&run.op].author, "the author of {run:?}");
        }
        let ids = page.runs.iter().flat_map(|r| {
            let offsets = r.offset..r.offset + r.len;
            offsets.map(|offset| CharId { op: r.op, offset })
        });
        let (want_ids, want_text): (Vec<CharId>, String) = want.into_iter().unzip();
        assert_eq!(ids.collect::<Vec<_>>(), want_ids);
        assert_eq!(page.text, want_text);
    }

    pub(crate) fn peer_text(&mut self, doc: NodeId, parents: Frontier, payload: Payload) -> OpId {
        let intent = self.intent();
        let target = Target::Doc(doc);
        self.peer_op(target, parents, intent, &[OpId(doc.0)], payload)
    }

    /// A random text op by the peer, at the document's heads or at one op.
    pub(crate) fn random_text_op(&mut self, rng: &mut SplitMix64, doc: NodeId) {
        let view = self.world.text_view(None, BranchId::MAIN, doc);
        let all: Vec<OpId> = view.keys().copied().collect();
        let parents: Frontier = if all.is_empty() || rng.below(3) == 0 {
            oracle::World::heads(&view).into_iter().collect()
        } else {
            [*rng.pick(&all)].into()
        };
        let mut past = BTreeSet::new();
        let mut stack: Vec<OpId> = parents.iter().copied().collect();
        while let Some(id) = stack.pop() {
            if past.insert(id) {
                stack.extend(view[&id].parents.iter().copied());
            }
        }
        let at = self.world.text_view(Some(&past), BranchId::MAIN, doc);
        let len = oracle::World::text(&at).len();
        // The peer's ops have an intent each; a command's share one.
        let own: Vec<IntentKey> = at
            .values()
            .filter(|op| op.author == actor("P") && !matches!(op.payload, Payload::Undo { .. }))
            .map(|op| IntentKey {
                author: op.author,
                intent: op.intent,
            })
            .collect();
        let payload = match rng.below(8) {
            0 | 1 if !own.is_empty() => Payload::Undo {
                target: *rng.pick(&own),
            },
            2..=4 if len > 0 => {
                let pos = rng.below(len);
                let most = (len - pos).min(3);
                Payload::Delete {
                    pos: pos as u32,
                    len: 1 + rng.below(most) as u32,
                }
            }
            _ => Payload::Insert {
                pos: rng.below(len + 1) as u32,
                text: (*rng.pick(&["a", "b", "ab", "ba"])).into(),
            },
        };
        self.peer_text(doc, parents, payload);
    }
}

/// Longer than one body at the reduced limits.
const LONG: &str = "0123456789é0123456789é0123456789é0123456789é0123456789é0123456789";

fn random_input(rng: &mut SplitMix64, len: usize, text: &str) -> DraftInput {
    if rng.below(3) == 0 {
        // A draft near the base, so that the diff finds several hunks.
        let mut chars: Vec<char> = text.chars().collect();
        for _ in 0..rng.below(4) {
            let at = rng.below(chars.len() + 1);
            if rng.below(2) == 0 && at < chars.len() {
                chars.remove(at);
            } else {
                chars.insert(at, *rng.pick(&['a', 'b']));
            }
        }
        return DraftInput::Whole(chars.into_iter().collect());
    }
    let mut from = 0;
    let mut list = Vec::new();
    for _ in 0..1 + rng.below(3) {
        let pos = from + rng.below((len.max(from) - from).min(3) + 1);
        let most = (len.max(pos) - pos).min(3);
        let mut n = rng.below(most + 1);
        if rng.below(40) == 0 {
            n += 4;
        }
        let z = *rng.pick(&["", "x", "y", "xy", "\u{1f642}z", LONG]);
        list.push((pos as u32, n as u32, z.to_string()));
        from = pos + n;
    }
    DraftInput::Splices(list)
}

/// One scenario; returns every command's answer. `old` runs the old
/// comparison (B by replay) instead of checking it beside the list.
fn edit_scenario(
    seed_value: u64,
    seen: &mut BTreeMap<String, usize>,
    facets: &mut BTreeMap<&'static str, usize>,
    old: bool,
) -> Vec<String> {
    let mut rng = SplitMix64(0xed17_0000 + seed_value);
    let (d_max, w_max) = *rng.pick(&[(64, 10_000), (2, 10_000), (64, 6)]);
    let mut case = Case::with_limits(&[fixture("g1")], d_max, w_max);
    if old {
        case.engine.test_comparison(true, false);
    }
    case.admit(&fixture("g4"));
    // One session, held open across the grants' revocations.
    let mut grants = Vec::new();
    for _ in 0..1 + rng.below(2) {
        let caps = *rng.pick(&[Caps::ALL_V1, Caps::TEXT, Caps::TEXT, Caps::TREE]);
        let lease = *rng.pick(&[0, 0, 50]);
        grants.push(case.host_grant(&["P"], caps, lease));
    }
    if rng.below(16) == 0 {
        case.host_grant(&["E"], Caps::ALL_V1, 0);
    }
    let host = case.open(key("K"));
    let body = *rng.pick(&[1 << 20, 1 << 20, 345, 313]);
    case.limit_bodies(body);
    let limits = Limits { d_max, w_max, body };
    let dir = NodeId(
        case.peer_move(NodeRef::New(NodeKind::Dir), NodeId::ROOT, "dir")
            .0,
    );
    let docs = [(NodeId::ROOT, "one"), (dir, "two")]
        .map(|(parent, name)| NodeId(case.peer_move(NodeRef::New(NodeKind::Doc), parent, name).0));
    let mut bases: Vec<(NodeId, BranchId, Frontier)> = Vec::new();
    for step in 0..28 {
        for _ in 0..rng.below(3) {
            let doc = *rng.pick(&docs);
            case.random_text_op(&mut rng, doc);
        }
        if rng.below(10) == 0 {
            let n = *rng.pick(&[docs[0], docs[1], dir]);
            let tree = case.world.tree(BranchId::MAIN);
            if rng.below(4) == 0 {
                let made = &case.world.ops[&OpId(n.0)];
                let target = IntentKey {
                    author: made.author,
                    intent: made.intent,
                };
                let heads = case.world.tree_heads(BranchId::MAIN).into_iter().collect();
                let intent = case.intent();
                case.peer_op(Target::Tree, heads, intent, &[], Payload::Undo { target });
            } else {
                let home = if n == docs[1] { dir } else { NodeId::ROOT };
                let trashed = tree.get(&n).is_some_and(|(p, _, _)| *p == NodeId::TRASH);
                let to = if trashed { home } else { NodeId::TRASH };
                case.peer_move(NodeRef::Existing(n), to, "moved");
            }
        } else if rng.below(3) == 0 {
            // Bring every trashed node back, so that edits go through again.
            for (n, (p, _, _)) in case.world.tree(BranchId::MAIN) {
                if p == NodeId::TRASH {
                    let home = if n == docs[1] { dir } else { NodeId::ROOT };
                    case.peer_move(NodeRef::Existing(n), home, "back");
                }
            }
        }
        for doc in docs {
            for on in [BranchId::MAIN, branch("B")] {
                bases.push((doc, on, case.world.doc_base(on, doc).into_iter().collect()));
            }
        }
        let (mut doc, on, mut base) = {
            // Mostly a recent base.
            let last = if rng.below(4) == 0 { bases.len() } else { 12 };
            let from = bases.len() - last.min(bases.len());
            bases[from + rng.below(bases.len() - from)].clone()
        };
        let any: Vec<OpId> = case.world.ops.keys().copied().collect();
        match rng.below(40) {
            0 => base = [OpId([0x5a; 32])].into(),
            1 => base = Frontier::root(),
            2 | 3 => base = [*rng.pick(&any)].into(),
            4 => doc = dir,
            5..=8 if base.iter().all(|h| case.world.ops.contains_key(h)) => {
                // Besides its maxima, some of the ops below them.
                let below = case.world.closure_all(base.iter().copied());
                let below: Vec<OpId> = below
                    .into_iter()
                    .filter(|id| {
                        let op = &case.world.ops[id];
                        op.target != Target::Repository
                            && (op.branch == BranchId::MAIN || op.branch == on)
                    })
                    .collect();
                if !below.is_empty() {
                    let some = [*rng.pick(&below), *rng.pick(&below)];
                    base = base.iter().copied().chain(some).collect();
                }
            }
            _ => {}
        }
        let known = base.iter().all(|h| case.world.ops.contains_key(h));
        let text: String = if known {
            let past = case.world.closure_all(base.iter().copied());
            let view = case.world.text_view(Some(&past), on, doc);
            let text = oracle::World::text(&view).into_iter();
            text.map(|(_, c)| c).collect()
        } else {
            String::new()
        };
        let draft = Draft {
            on,
            base,
            doc,
            merge: rng.below(3) == 0,
            input: random_input(&mut rng, text.chars().count(), &text),
        };
        if rng.below(60) == 0 {
            case.revoke(*rng.pick(&grants));
        }
        let other = (rng.below(40) == 0).then(|| case.open(key("D2")));
        let held = other.as_ref().unwrap_or(&host);
        let author = held.author.unwrap_or(actor("P"));
        let now_ms = *rng.pick(&[None, Some(0), Some(0), Some(0), Some(60_000)]);
        let intent = case.intent();
        let ((decision, label), counts) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                deve_core::with_hook_counts(|| {
                    case.edit_in(held, author, &draft, intent, limits, now_ms)
                })
            }))
            .unwrap_or_else(|e| {
                eprintln!("edit seed {seed_value}, step {step}");
                std::panic::resume_unwind(e)
            });
        let mut reached = |f| *facets.entry(f).or_default() += 1;
        // D93: only a refusal or a whole text may ask for names.
        let whole = matches!(draft.input, DraftInput::Whole(_));
        if counts.diff_since > 0 {
            reached("a stale edit");
            match &decision {
                Decision::Plan(..) if whole => reached("a stale whole text committed"),
                Decision::Plan(_, Detail::Overlaps(_)) => reached("a stale --merge with overlaps"),
                Decision::Plan(..) => reached("stale splices committed"),
                Decision::Refused(..) => reached("a stale edit refused"),
                _ => {}
            }
            if on != BranchId::MAIN {
                reached("a stale edit on the proposal");
            }
            let other = |id: &OpId| {
                let target = case.world.ops.get(id).map(|op| op.target);
                target.is_some_and(|t| t != Target::Tree && t != Target::Doc(doc))
            };
            if draft.base.iter().any(other) {
                reached("a stale base with another document's op");
            }
        }
        if counts.diff_since_named > 0 {
            match &decision {
                Decision::Refused(..) => reached("names for a refusal"),
                _ if whole => reached("names for a whole text"),
                _ => panic!("seed {seed_value}, step {step}: names for {decision:?}"),
            }
        }
        match &decision {
            Decision::Plan(ops, detail) => {
                if matches!(detail, Detail::Overlaps(_)) {
                    reached("a merge with overlaps");
                }
                if matches!(draft.input, DraftInput::Whole(_)) && !ops.is_empty() {
                    reached("a whole draft committed");
                }
                let inserts = ops
                    .windows(2)
                    .filter(|w| w[1].parents == [op_id(&encode(&w[0]))].into());
                if body < 1 << 20
                    && inserts.clone().any(|w| {
                        matches!(
                            (&w[0].payload, &w[1].payload),
                            (Payload::Insert { pos: a, text }, Payload::Insert { pos: b, .. })
                                if *b as usize == *a as usize + text.chars().count()
                        )
                    })
                {
                    reached("a chunked insert");
                }
                if ops.iter().any(|op| op.parents.len() > 1) {
                    reached("several text parents");
                }
                if on != BranchId::MAIN && !ops.is_empty() {
                    reached("committed on the proposal");
                }
            }
            Decision::Refused(_, Detail::BaseConflict(c)) => {
                if let codec::Conflict::Ranges { hunks, .. } = &c.conflict {
                    if hunks.len() > 1 {
                        reached("a refusal with several hunks");
                    }
                    if hunks.iter().any(|h| !h.intruding.is_empty()) {
                        reached("an intruder");
                    }
                }
                if draft.merge && label == "BaseConflict:AmbiguousSlide" {
                    reached("--merge refused for a slide");
                }
            }
            _ => {}
        }
        *seen.entry(label).or_default() += 1;
    }
    for doc in docs {
        case.check_text(BranchId::MAIN, doc);
        case.check_text(branch("B"), doc);
    }
    std::mem::take(&mut case.answers)
}

/// The oracle's interpreter against the engine's views on denser histories
/// than the commands see: one document, most ops at old versions.
#[test]
fn text_views_against_oracle() {
    for seed_value in 0..24 {
        let mut rng = SplitMix64(0x7e47_0000 + seed_value);
        let mut case = Case::new();
        let made = case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, "doc");
        let doc = NodeId(made.0);
        for _ in 0..30 {
            case.random_text_op(&mut rng, doc);
            case.check_text(BranchId::MAIN, doc);
        }
    }
}

/// Two heads of the document at the base, one below the other only through
/// `auth_deps`: both are text parents (S2 §2.2: parents are own-DAG heads).
#[test]
fn parents_below_by_auth_deps() {
    let mut case = Case::new();
    case.host_grant(&["P"], Caps::ALL_V1, 0);
    let doc = case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, "doc");
    let doc = NodeId(doc.0);
    let insert = |pos, text: &str| Payload::Insert {
        pos,
        text: text.into(),
    };
    let t = case.peer_text(doc, Frontier::root(), insert(0, "ab"));
    let held = case.open(key("K"));
    let limits = Limits {
        d_max: 64,
        w_max: 10_000,
        body: 1 << 20,
    };
    let edit = |case: &mut Case, base: OpId, splice| {
        let draft = Draft {
            on: branch("B"),
            base: [base].into(),
            doc,
            merge: false,
            input: DraftInput::Splices(vec![splice]),
        };
        let intent = case.intent();
        let (decision, _) = case.edit_in(&held, actor("P"), &draft, intent, limits, None);
        let Decision::Plan(ops, _) = decision else {
            panic!("{decision:?}")
        };
        ops[0].clone()
    };
    let k = op_id(&encode(&edit(&mut case, t, (0, 0, "z".into()))));
    let intent = case.intent();
    let target = Target::Doc(doc);
    let witnesses = [OpId(doc.0), k];
    let m = case.peer_op(target, [t].into(), intent, &witnesses, insert(2, "M"));
    assert_eq!(case.world.ops[&m].auth_deps, [k].into());
    // A later op makes the base stale.
    case.peer_text(doc, [m].into(), insert(3, "X"));
    let op = edit(&mut case, m, (0, 1, String::new()));
    assert_eq!(op.parents, [k, m].into());
}

/// More heads at the base than are compared pair by pair: a chain through
/// `auth_deps`, so the base is one op, all siblings along `parents`. One more op
/// lies above the first of them.
#[test]
fn many_parents_at_one_base() {
    const N: usize = 100;
    let mut case = Case::new();
    case.host_grant(&["P"], Caps::ALL_V1, 0);
    let doc = case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, "doc");
    let doc = NodeId(doc.0);
    let insert = || Payload::Insert {
        pos: 1,
        text: "x".into(),
    };
    let t = case.peer_text(doc, Frontier::root(), {
        let text = "a".into();
        Payload::Insert { pos: 0, text }
    });
    let mut chain = vec![OpId(doc.0)];
    for _ in 0..N {
        let intent = case.intent();
        let last = [*chain.last().unwrap()];
        chain.push(case.peer_op(Target::Doc(doc), [t].into(), intent, &last, insert()));
    }
    let first = chain[1];
    let last = [*chain.last().unwrap()];
    let intent = case.intent();
    let above = case.peer_op(Target::Doc(doc), [first].into(), intent, &last, insert());
    // Two later ops make the base stale and lead to `first` and the others.
    let rest: Frontier = chain[2..].iter().copied().chain([above]).collect();
    case.peer_text(doc, rest.clone(), insert());
    case.peer_text(doc, [first].into(), insert());
    let held = case.open(key("K"));
    let draft = Draft {
        on: BranchId::MAIN,
        base: [above].into(),
        doc,
        merge: false,
        input: DraftInput::Splices(vec![(0, 0, "y".into())]),
    };
    let limits = Limits {
        d_max: 64,
        w_max: 10_000,
        body: 1 << 20,
    };
    let intent = case.intent();
    let before = case.engine.test_command_reads();
    let (decision, _) = case.edit_in(&held, actor("P"), &draft, intent, limits, None);
    let reads = case.engine.test_command_reads();
    let Decision::Plan(ops, _) = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(ops[0].parents, rest);
    // Linear: pair by pair the maxima alone take about N * N probes.
    let probes = reads.membership - before.membership;
    assert!(probes < 10 * N as u64, "{probes}");
    assert!(reads.bodies - before.bodies < 3 * N as u64);

    // A create in the root asks nothing of its base, however long.
    let before = case.engine.test_command_reads();
    let (on, root, base) = (BranchId::MAIN, NodeId::ROOT, chain.into_iter().collect());
    let (decision, _) = case.create_in(
        &held,
        actor("P"),
        on,
        base,
        root,
        "other",
        NodeKind::Doc,
        None,
    );
    assert!(matches!(decision, Decision::Plan(..)), "{decision:?}");
    let reads = case.engine.test_command_reads();
    let probes = reads.membership - before.membership;
    assert!(probes < 10, "{probes}");
}

/// One intent in several requests: ops already admitted come back as
/// duplicates (U13), beside a new one, and one undo takes all of an intent's.
#[test]
fn one_intent_in_several_requests() {
    let mut case = Case::new();
    case.host_grant(&["P"], Caps::ALL_V1, 0);
    let doc = case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, "doc");
    let doc = NodeId(doc.0);
    let text = "ab".into();
    let t = case.peer_text(doc, Frontier::root(), Payload::Insert { pos: 0, text });
    let held = case.open(key("K"));
    let limits = Limits {
        d_max: 64,
        w_max: 10_000,
        body: 1 << 20,
    };
    let splice = |p, n, z: &str| (p, n, z.to_string());
    let two = vec![splice(1, 0, "X"), splice(2, 0, "Y")];
    let three = [vec![splice(0, 0, "Z")], two.clone()].concat();
    let mut draft = Draft {
        on: BranchId::MAIN,
        base: [t].into(),
        doc,
        merge: true,
        input: DraftInput::Splices(two.clone()),
    };
    let intent = case.intent();
    let mut ops = Vec::new();
    for (list, admitted) in [(two.clone(), 2), (two.clone(), 0), (three, 1)] {
        draft.input = DraftInput::Splices(list);
        let before = case.world.ops.len();
        let (decision, _) = case.edit_in(&held, actor("P"), &draft, intent, limits, None);
        let Decision::Plan(built, _) = decision else {
            panic!("{decision:?}")
        };
        assert_eq!(case.world.ops.len() - before, admitted);
        ops = built;
    }
    assert_eq!(ops.len(), 3);
    let shown = |case: &Case| {
        let view = case.world.text_view(None, BranchId::MAIN, doc);
        oracle::World::text(&view).len()
    };
    assert_eq!(shown(&case), 5);
    let heads = case.world.doc_base(BranchId::MAIN, doc);
    let target = IntentKey {
        author: actor("P"),
        intent,
    };
    case.peer_text(doc, heads.into_iter().collect(), Payload::Undo { target });
    case.check_text(BranchId::MAIN, doc);
    assert_eq!(shown(&case), 2);
    // From a base that shows the undone characters.
    draft.base = ops.iter().map(|op| op_id(&encode(op))).collect();
    let over = vec![splice(1, 3, "W")];
    for (merge, list) in [(false, two), (false, over.clone()), (true, over)] {
        (draft.merge, draft.input) = (merge, DraftInput::Splices(list));
        let intent = case.intent();
        case.edit_in(&held, actor("P"), &draft, intent, limits, None);
    }
}

/// Two characters after one left origin with different right origins, which
/// random histories do not reach: the farther right origin comes first
/// (`1a-semantics.md` §2), whatever the IDs.
#[test]
fn right_siblings_by_right_origin() {
    let mut case = Case::new();
    let made = case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, "doc");
    let doc = NodeId(made.0);
    let insert = |pos, text: &str| Payload::Insert {
        pos,
        text: text.into(),
    };
    let end = case.peer_text(doc, Frontier::root(), insert(0, "e"));
    // Two left children of `e`, in the order of their IDs.
    let mut pair = ["1", "2"].map(|t| case.peer_text(doc, [end].into(), insert(0, t)));
    pair.sort();
    let [left, near] = pair;
    // Each follows `left`: one sees `e` next, the other sees `near`.
    case.peer_text(doc, [left].into(), insert(1, "F"));
    case.peer_text(doc, [left, near].into(), insert(1, "N"));
    case.check_text(BranchId::MAIN, doc);
    let view = case.world.text_view(None, BranchId::MAIN, doc);
    let text = oracle::World::text(&view).into_iter();
    let text: String = text.map(|(_, c)| c).collect();
    assert_eq!(&text[1..3], "FN");
}

#[test]
fn edit_against_oracle() {
    let (mut seen, mut facets) = (BTreeMap::new(), BTreeMap::new());
    for seed_value in 0..64 {
        edit_scenario(seed_value, &mut seen, &mut facets, false);
    }
    eprintln!("{seen:#?}\n{facets:#?}");
    for f in [
        "a merge with overlaps",
        "a whole draft committed",
        "a chunked insert",
        "several text parents",
        "committed on the proposal",
        "a refusal with several hunks",
        "an intruder",
        "--merge refused for a slide",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
    for code in [
        "committed, no op",
        "committed, no witness",
        "committed, grant witness",
        "CommandNeedsHostSession",
        "AuthorNotBound",
        "ClockUnavailable",
        "UnknownBase",
        "NodeNotInBase",
        "OutOfRange",
        "BaseConflict:MovedToTrash",
        "TargetTrashed",
        "TargetUnplaced",
        "BaseConflict:RunBroken",
        "BaseConflict:GapBroken",
        "BaseConflict:AmbiguousSlide",
        "SigningRefused:Revoked",
        "SigningRefused:LeaseExpired",
        "SigningRefused:NoGrant",
        "BaseNotRepresentable",
    ] {
        assert!(seen.contains_key(code), "{code} never reached");
    }
}

/// D93, step 2: on every scenario of [`edit_against_oracle`], the list
/// from C's replica gives the old comparison's answers, receipts, signed
/// ops and statuses, byte for byte; a committed edit sent as splices,
/// `--merge` included, never asks for names.
#[test]
fn edit_old_and_new_side_by_side() {
    let mut facets = BTreeMap::new();
    let mut commands = 0;
    for seed_value in 0..64 {
        let old = edit_scenario(seed_value, &mut BTreeMap::new(), &mut BTreeMap::new(), true);
        let new = edit_scenario(seed_value, &mut BTreeMap::new(), &mut facets, false);
        assert_eq!(old.len(), new.len(), "seed {seed_value}");
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert!(a == b, "seed {seed_value}, command {i}:\n{a}\n{b}");
        }
        commands += new.len();
    }
    eprintln!("{commands} commands\n{facets:#?}");
    for f in [
        "a stale edit",
        "stale splices committed",
        "a stale whole text committed",
        "a stale --merge with overlaps",
        "a stale edit refused",
        "a stale edit on the proposal",
        "a stale base with another document's op",
        "names for a refusal",
        "names for a whole text",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
}

/// The oracle's own ranges against owner item 6's vectors, which another
/// program computed from the full order.
#[test]
fn item6_ranges() {
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../docs/research/2026-12-15-p5-vectors/vectors_item6.json"
    ))
    .unwrap();
    let cases = v["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 6);
    for case in cases {
        let rows = case["full_order"].as_array().unwrap();
        let shown = |r: &serde_json::Value, i: usize| r[i].as_bool().unwrap();
        let numbered = || rows.iter().enumerate();
        let b: Vec<usize> = numbered()
            .filter(|(_, r)| shown(r, 3))
            .map(|(i, _)| i)
            .collect();
        let c: Vec<(usize, bool)> = numbered().map(|(i, r)| (i, shown(r, 4))).collect();
        let cut = Cut { b: &b, c: &c };
        let splices = case["splices"].as_array().unwrap().iter();
        let got: Vec<serde_json::Value> = (0..)
            .zip(splices)
            .flat_map(|(i, s)| {
                let n = |k: usize| s[k].as_u64().unwrap() as usize;
                let s = oracle::text_rule::Splice::at(i, n(0), n(1), s[2].as_str().unwrap());
                cut.ranges(&s)
            })
            .map(|r| {
                let reason = match r.reason {
                    Reason::RunBroken => 1,
                    Reason::GapBroken => 2,
                    Reason::AmbiguousSlide => 3,
                };
                serde_json::json!([r.splice, r.lo, r.hi, reason])
            })
            .collect();
        assert_eq!(
            &serde_json::Value::from(got),
            &case["ranges"],
            "{}",
            case["name"]
        );
    }
}
