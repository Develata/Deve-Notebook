//! The properties of DESIGN.md §5.2, each as a check of one version `v` of
//! one history. This is the only module that reads ghosts.
//!
//! P1(b) compares with the v1 kernels, so it is a test
//! (`tests/controls.rs`), not a check here. P8(a) is a table of commands.

use crate::commands::{AGENT, P, adopt, merge_in_full};
use crate::interference::{Alarm, alarms, beside};
use crate::judge::{Shown, State, Tree};
use crate::op::{Branch, CharId, Dag, Ix, Kind, MAIN, Node, Piece, Set};
use crate::review::{Design, Review, Status};
use crate::rights::Caps;
use crate::trace::{Ids, Role, Trace, Want};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Property {
    /// A view is closed and holds its documents' creating moves.
    P1Closed,
    /// Two characters keep their order in every version.
    P1Order,
    /// Every label is visible at most once.
    P2Once,
    P3Insert,
    P3Delete,
    P3Move,
    /// At the undo, the base is back.
    P4Base,
    /// Later, only someone who saw the undo brings agent text back.
    P4Later,
    P5Approver,
    /// `adopt` settles every pending piece and keeps every decline.
    P6Adopt,
    /// `merge in full` brings every piece back.
    P6Merge,
    /// What the newest approvals want happens, or a dispute is reported.
    P6Dispute,
    /// The approver's replica shows what the signed op says it showed.
    P7Signed,
    /// A concurrent edit inside an approved change is reported.
    P7Interference,
    /// Only `ADOPT` shows a proposal's unseen content.
    P8Unseen,
    P9ProposalOrder,
}

impl Property {
    /// As in DESIGN.md §5.2.
    pub fn name(self) -> &'static str {
        match self {
            Self::P1Closed => "P1(a)",
            Self::P1Order => "P1(c)",
            Self::P2Once => "P2",
            Self::P3Insert => "P3 insert",
            Self::P3Delete => "P3 delete",
            Self::P3Move => "P3 move",
            Self::P4Base => "P4(a)",
            Self::P4Later => "P4(b)",
            Self::P5Approver => "P5",
            Self::P6Adopt => "P6(a)",
            Self::P6Dispute => "P6(b)",
            Self::P6Merge => "P6(c)",
            Self::P7Signed => "P7(a)",
            Self::P7Interference => "P7(b)",
            Self::P8Unseen => "P8(b)",
            Self::P9ProposalOrder => "P9",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Failure {
    pub property: Property,
    pub cause: String,
    pub detail: String,
}

/// What went wrong, in words that do not depend on positions or on op
/// numbers, and the detail. Failures with one cause are counted together.
type Causes = Vec<(String, String)>;

/// Every failure of the history `t` at the version `v`.
pub fn check(t: &mut Trace, design: Design, v: Set) -> Vec<Failure> {
    let mut found = Vec::new();
    let mut add = |property, causes: Causes| {
        found.extend(causes.into_iter().map(|(cause, detail)| Failure {
            property,
            cause,
            detail,
        }));
    };
    let now = Now::new(t, design, v);
    add(Property::P1Closed, now.p1_closed());
    add(Property::P1Order, now.p1_order());
    add(Property::P2Once, now.p2_once());
    add(Property::P3Insert, now.p3_insert());
    add(Property::P3Delete, now.p3_delete());
    add(Property::P3Move, now.p3_move());
    add(Property::P4Base, now.p4_base());
    add(Property::P4Later, now.p4_later());
    add(Property::P5Approver, now.p5_approver());
    add(Property::P6Dispute, now.p6_dispute());
    add(Property::P7Signed, now.p7_signed());
    add(Property::P7Interference, now.p7_interference());
    add(Property::P8Unseen, now.p8_unseen());
    add(Property::P9ProposalOrder, now.p9_proposal_order());
    for source in t.proposals() {
        add(Property::P6Adopt, p6_adopt(t, design, v, source));
        add(Property::P6Merge, p6_merge(t, design, v, source));
    }
    found
}

/// The properties that fail at some version, with the first detail of each.
pub fn check_all(t: &mut Trace, design: Design) -> BTreeMap<Property, String> {
    let versions = t.versions();
    let found = causes_at(t, design, &versions).into_iter();
    found
        .map(|((property, _), detail)| (property, detail))
        .collect()
}

/// The same for the versions that hold an op of `new`. The others are
/// versions of the history without `new`.
pub fn check_new(t: &mut Trace, design: Design, new: Set) -> BTreeMap<Property, String> {
    let found = causes_new(t, design, new).into_iter();
    found
        .map(|((property, _), detail)| (property, detail))
        .collect()
}

/// The same by property and cause.
pub fn causes_new(t: &mut Trace, design: Design, new: Set) -> BTreeMap<(Property, String), String> {
    let mut versions = t.versions();
    versions.retain(|v| v.meets(new));
    causes_at(t, design, &versions)
}

/// How often the detectors report, and how often nothing real is behind it.
/// A false alarm is no failure (DESIGN.md §5.2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Alarms {
    /// Pairs of an approving op and a version.
    pub interference: usize,
    /// Of those: every approved change is whole.
    pub false_interference: usize,
    /// Pairs of a piece and a version.
    pub disputes: usize,
    /// Of those: the newest wants agree, and what they want is so.
    pub false_disputes: usize,
    /// Versions at which a person's move goes otherwise because of a review,
    /// and only the interference report says so.
    pub moves_reported: usize,
}

impl std::ops::AddAssign for Alarms {
    fn add_assign(&mut self, o: Self) {
        self.interference += o.interference;
        self.false_interference += o.false_interference;
        self.disputes += o.disputes;
        self.false_disputes += o.false_disputes;
        self.moves_reported += o.moves_reported;
    }
}

impl std::fmt::Display for Alarms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "interference reported {} times, {} of them false; disputes {}, {} of them false; \
             {} times only a report tells that a person's move lost",
            self.interference,
            self.false_interference,
            self.disputes,
            self.false_disputes,
            self.moves_reported
        )
    }
}

/// The reports at the versions that hold an op of `new`.
pub fn alarms_new(t: &Trace, design: Design, new: Set) -> Alarms {
    let mut sum = Alarms::default();
    if !design.has_detectors() {
        return sum;
    }
    for v in t.versions().into_iter().filter(|v| v.meets(new)) {
        let now = Now::new(t, design, v);
        for z in now.review.approving(v).iter() {
            if !alarms(&now.review, z, v).is_empty() {
                sum.interference += 1;
                sum.false_interference += usize::from(now.broken_by_others(z).is_empty());
            }
        }
        let wants = now.wants();
        for (&p, &(kept, refused)) in &wants {
            if now.review.disputed(p, v) {
                sum.disputes += 1;
                let is_so = now.is_as_wanted(p, kept, refused);
                sum.false_disputes += usize::from(is_so);
            }
        }
        sum.moves_reported += now.lost_moves().iter().filter(|(.., told)| *told).count();
    }
    sum
}

/// What `o` alone shows on `MAIN` against P8(b), by cause.
pub fn shows_unseen(t: &Trace, design: Design, o: Ix) -> Vec<String> {
    let found = Now::new(t, design, t.h.past_plus(o)).p8_unseen();
    found.into_iter().map(|(cause, _)| cause).collect()
}

/// The ends of the causes of P8(b) where an approver did sign for the
/// content, although no command of theirs left it on `MAIN`.
pub const ASKED: &str = ", restored by an approver under an undo";
pub const BETWEEN: &str = ", shown only between two ops of an approver's command";
/// The end of the causes of P8(b) where no approver signed for the text, but
/// `MAIN` had shown it before: two ops that did not know each other did.
pub const SHOWN: &str = ", which MAIN had shown before";

/// Per approving op of `v`: whether interference is reported for it at `v`,
/// and whether others broke what it approved.
pub fn reports(t: &Trace, design: Design, v: Set) -> Vec<(bool, bool)> {
    let now = Now::new(t, design, v);
    let approving = now.review.approving(v).iter();
    let report = |z: Ix| {
        let is_reported = !alarms(&now.review, z, v).is_empty();
        (is_reported, !now.broken_by_others(z).is_empty())
    };
    approving.map(report).collect()
}

fn causes_at(
    t: &mut Trace,
    design: Design,
    versions: &[Set],
) -> BTreeMap<(Property, String), String> {
    // The probes of P6 write ops. They must not use up a script of IDs.
    let ids = t.swap_ids(Ids::Rising);
    let mut found = BTreeMap::new();
    for &v in versions {
        for failure in check(t, design, v) {
            let detail = format!("at {v:?}: {}", failure.detail);
            found
                .entry((failure.property, failure.cause))
                .or_insert(detail);
        }
    }
    t.swap_ids(ids);
    found
}

/// One version, with what several properties read.
struct Now<'a> {
    t: &'a Trace,
    review: Review<'a>,
    v: Set,
    /// `view(v, MAIN)`.
    view: Set,
    state: State,
    /// The primary ops that are undone in `view`.
    undone: Set,
    main: Shown,
    /// How often each label is visible.
    labels: BTreeMap<CharId, usize>,
}

impl<'a> Now<'a> {
    fn new(t: &'a Trace, design: Design, v: Set) -> Self {
        let view = t.h.view(v, MAIN);
        let main = t.h.shown(view);
        Self {
            t,
            review: t.review(design),
            v,
            view,
            state: t.h.state(view),
            undone: t.h.state(view).undone,
            labels: labels(t, &main),
            main,
        }
    }

    /// What kind of op `i` is, for the name of a cause.
    fn kind(&self, i: Ix) -> &'static str {
        match self.t.role(i) {
            _ if self.t.h.op(i).link.is_some() => "a copy",
            Role::Base => "the base",
            Role::Agent => "the agent",
            Role::Review => "a review edit",
            Role::Control => "a control op",
            Role::Person => "a person",
        }
    }

    /// The kinds of the visible characters with this label, sorted.
    fn shown_by(&self, label: CharId) -> String {
        let chars = self.main.text.values().flatten();
        let with_it = chars.filter(|c| self.t.label(**c) == label);
        let mut kinds: Vec<_> = with_it.map(|c| self.kind(c.op)).collect();
        kinds.sort_unstable();
        kinds.join(" and ")
    }

    fn is_human(&self, i: Ix) -> bool {
        matches!(self.t.role(i), Role::Base | Role::Person)
    }

    /// Whether the op is on `MAIN` because of a review: a proposal's op, or
    /// a copy.
    fn is_adopted(&self, i: Ix) -> bool {
        self.t.h.op(i).branch != MAIN
            || self.t.h.op(i).link.is_some()
            || matches!(self.t.role(i), Role::Agent | Role::Review)
    }

    /// The person's effective primary ops on `MAIN`.
    fn persons(&self) -> Set {
        (self.view - self.undone)
            .filter(|i| self.t.h.op(i).is_primary() && self.t.role(i) == Role::Person)
    }

    /// The approving ops of `v` that saw `m`.
    fn approving_after(&self, m: Ix) -> Set {
        let approving = self.review.approving(self.v);
        approving.filter(|z| self.t.h.past(z).has(m))
    }

    /// `X_m`: what reviews put on `MAIN` without anyone who saw `m`
    /// releasing or keeping it.
    fn unseen_with(&self, m: Ix) -> Set {
        let seers = self.approving_after(m);
        let decided = |z: Ix, p: Piece| self.review.releases(z, p) || self.review.keeps(z, p);
        let copied = |z: Ix, x: Ix| {
            let seen = self.t.h.past_plus(z);
            let state = self.t.h.state(self.t.h.view(seen, MAIN));
            seen.has(x) && !state.undone.has(x)
        };
        let ops = self.view.filter(|x| self.is_adopted(x));
        ops.filter(|x| {
            if self.t.h.op(x).link.is_some() {
                return !seers.iter().any(|z| copied(z, x));
            }
            let mut pieces = self.review.pieces(x);
            !pieces.any(|p| seers.iter().any(|z| decided(z, p)))
        })
    }

    /// The agent's pieces in `v` that are on a proposal.
    fn agents_pieces(&self) -> Vec<Piece> {
        let ops = self.v.filter(|i| self.t.h.op(i).author == AGENT);
        ops.iter().flat_map(|i| self.review.pieces(i)).collect()
    }

    // ---- P1 ----

    fn p1_closed(&self) -> Causes {
        let mut found = Vec::new();
        for branch in self.t.proposals().into_iter().chain([MAIN]) {
            let view = self.t.h.view(self.v, branch);
            for i in view.iter() {
                let is_there = |m| self.t.h.creates(view, m);
                let created = self.t.h.creating_move(i).filter(|m| !is_there(m));
                let needs = self.t.h.op(i).parents | created;
                if !needs.within(view) {
                    let what = format!("{branch:?} shows {i} without {:?}", needs - view);
                    found.push(("a view is not closed".into(), what));
                }
            }
        }
        found
    }

    fn p1_order(&self) -> Causes {
        let mut found = Vec::new();
        for &dag in self.main.text.keys() {
            if self.t.h.order_by_definition(self.v, dag) != self.t.h.full_order(self.v, dag) {
                let what = format!("{dag:?} orders its characters differently later");
                found.push(("the order changes".into(), what));
            }
        }
        found
    }

    // ---- P2 ----

    fn p2_once(&self) -> Causes {
        let twice = self.labels.iter().filter(|(_, n)| **n > 1);
        twice
            .map(|(&label, n)| {
                let carriers = self.carriers(label).iter();
                let roles: Vec<String> = carriers
                    .map(|i| format!("{i} ({:?})", self.t.role(i)))
                    .collect();
                let (value, roles) = (self.t.h.value(label), roles.join(", "));
                let what = format!("{value:?} {n} times, by {roles}");
                (format!("text of {}", self.shown_by(label)), what)
            })
            .collect()
    }

    /// The ops of `v` that carry `label`.
    fn carriers(&self, label: CharId) -> Set {
        let carries = |i: Ix| self.t.h.chars(i).any(|c| self.t.label(c) == label);
        self.v.filter(carries)
    }

    // ---- P3 ----

    fn p3_insert(&self) -> Causes {
        let mut found = Vec::new();
        for m in self.persons().iter() {
            let unseen = self.unseen_with(m);
            for c in self.t.h.chars(m) {
                let hiding = self.t.h.deletes_of(c, self.view - self.undone, self.state);
                for d in (hiding & unseen).iter().filter(|&d| !self.is_human(d)) {
                    let what = format!("{:?} of {m} is hidden by {d}", self.t.h.value(c));
                    found.push((format!("hidden by {}", self.kind(d)), what));
                }
            }
        }
        found
    }

    fn p3_delete(&self) -> Causes {
        let mut found = Vec::new();
        for m in self.persons().iter() {
            let seers = self.approving_after(m);
            for &c in self.t.h.targets(m) {
                let label = self.t.label(c);
                let shown_by = |z: Ix| {
                    let shown = self.t.h.main(self.t.h.past_plus(z));
                    labels(self.t, &shown).contains_key(&label)
                };
                if self.labels.contains_key(&label) && !seers.iter().any(shown_by) {
                    let what = format!("{:?}, which {m} deleted, is back", self.t.h.value(c));
                    found.push((format!("back as text of {}", self.shown_by(label)), what));
                }
            }
        }
        found
    }

    fn p3_move(&self) -> Causes {
        let silent = self.lost_moves().into_iter().filter(|(.., told)| !told);
        silent.map(|(cause, what, _)| (cause, what)).collect()
    }

    /// Persons' moves that a review overrides unseen, and whether
    /// interference is reported on their nodes.
    fn lost_moves(&self) -> Vec<(String, String, bool)> {
        let mut found = Vec::new();
        for m in self.persons().iter() {
            let Some(node) = self.t.h.child(m) else {
                continue;
            };
            // A move that closed a cycle where it was signed did nothing. If it
            // does nothing here either, nothing of it is lost.
            let signed_at = self.t.h.view(self.t.h.past_plus(m), MAIN);
            let places = |view: Set| self.t.h.placed_by(view, node) == Some(m);
            if !places(signed_at) && !places(self.view) {
                continue;
            }
            // What `m`'s author had on `MAIN` is no surprise.
            let had = self.t.h.view(self.t.h.past(m), MAIN);
            let unseen = self.unseen_with(m) - had;
            // An undo must not go with the ops it covers, or it would count
            // as a change of its own.
            let without = self.t.h.tree(self.view - unseen);
            let (with, without) = (self.main.tree.get(&node), without.get(&node));
            let approving = self.review.approving(self.v);
            let is_reported = |z| alarms(&self.review, z, self.v).contains(&Alarm::Node(node));
            if with != without {
                let what = format!("{m} left {node:?} at {without:?}, now {with:?}");
                let by = self.t.h.placed_by(self.view, node);
                let cause = by.map_or("the node is gone".into(), |i| {
                    format!("the node is where {} puts it", self.kind(i))
                });
                found.push((cause, what, approving.iter().any(is_reported)));
            }
        }
        found
    }

    // ---- P4 ----

    fn p4_base(&self) -> Causes {
        let mut found = Vec::new();
        for (known, undo) in self.t.undos_of_agent() {
            if self.v != known | undo {
                continue;
            }
            let agents = self.agents_ops_on_main(known);
            for i in (agents - self.undone).iter() {
                let what = format!("the agent's op {i} is not undone");
                found.push(("an op of the agent is left".into(), what));
            }
            // Each character of a human op is visible once, unless a human
            // op hides it.
            let active = self.view - self.undone;
            let human = active.filter(|i| self.is_human(i));
            for c in self
                .view
                .filter(|i| self.is_human(i))
                .iter()
                .flat_map(|i| self.t.h.chars(i))
            {
                let hidden =
                    !human.has(c.op) || !self.t.h.deletes_of(c, human, self.state).is_empty();
                let label = self.t.label(c);
                let times = self.labels.get(&label).copied().unwrap_or(0);
                if times != usize::from(!hidden) {
                    let value = self.t.h.value(c);
                    let cause = match times {
                        0 => format!("text of {} is not back", self.kind(c.op)),
                        _ => format!("text of {} is back", self.shown_by(label)),
                    };
                    let what = format!("{value:?} of {} is visible {times} times", c.op);
                    found.push((cause, what));
                }
            }
            // The human ops alone give the tree.
            let alone = self.t.h.tree(human);
            for node in alone.keys() {
                if self.main.tree.get(node) != alone.get(node) {
                    let what = format!("{node:?} is at {:?}", self.main.tree.get(node));
                    found.push(("a node is not back".into(), what));
                }
            }
        }
        found
    }

    /// `N`: the agent's primary ops on `MAIN` at `known`, copies included.
    fn agents_ops_on_main(&self, known: Set) -> Set {
        let agents = |i: Ix| self.t.h.op(i).is_primary() && self.t.role(i) == Role::Agent;
        self.t.h.view(known, MAIN).filter(agents)
    }

    fn p4_later(&self) -> Causes {
        let mut found = Vec::new();
        for (known, undo) in self.t.undos_of_agent() {
            if !(known | undo).within(self.v) {
                continue;
            }
            let after = self.v.filter(|o| undo.within(self.t.h.past(o)));
            let agents = self.agents_ops_on_main(known);
            for label in agents
                .iter()
                .flat_map(|i| self.t.h.chars(i))
                .map(|c| self.t.label(c))
            {
                if !self.labels.contains_key(&label) {
                    continue;
                }
                let carriers = self.carriers(label);
                let brings_back = |o: Ix| {
                    carriers.has(o)
                        || self.t.h.adopted(o).meets(carriers)
                        || self.t.h.reach(o).meets(carriers)
                            && !matches!(
                                self.t.h.op(o).kind,
                                Kind::Undo { .. } | Kind::Decline { .. }
                            )
                };
                if !after.iter().any(brings_back) {
                    let what = format!("{:?} outlived the undo {undo:?}", self.t.h.value(label));
                    found.push((format!("text of {} is there", self.shown_by(label)), what));
                }
            }
        }
        found
    }

    // ---- P5 ----

    fn p5_approver(&self) -> Causes {
        let mut found = Vec::new();
        for p in self.agents_pieces() {
            if !self.review.acts(p, self.v) {
                continue;
            }
            let approvers = self.review.approvers(p, self.v);
            let may = |&who| self.t.h.held(who, MAIN).covers(Caps::ADOPT);
            if approvers.who.is_empty() || !approvers.who.iter().all(may) {
                let what = format!("{p:?} acts by {approvers:?}");
                found.push(("no approver with ADOPT".into(), what));
            }
            // An approver of the piece as it is wanted it, at least once.
            let kept_by = |who| {
                let own = self.v.filter(|z| self.t.h.op(z).author == who);
                own.iter()
                    .any(|z| self.t.choice(z).contains(&(p, Want::Keep)))
            };
            for who in approvers.who.iter().filter(|_| !approvers.joint) {
                if !kept_by(*who) {
                    let what = format!("{who:?} approves {p:?} without keeping it");
                    found.push(("an approver who refused the piece".into(), what));
                }
            }
        }
        for i in self.view.iter() {
            let branch = self.t.h.op(i).branch;
            let mut receipts = self.t.h.receipts(self.v).iter();
            if branch != MAIN && !receipts.any(|r| self.t.h.source(r) == Some(branch)) {
                let what = format!("{i} is on MAIN without a receipt from {branch:?}");
                found.push(("no receipt".into(), what));
            }
        }
        found
    }

    // ---- P6(b) ----

    /// Per piece, whether the newest wants (`M'` of DESIGN.md §5.2) hold a
    /// keep and a refusal.
    fn wants(&self) -> BTreeMap<Piece, (bool, bool)> {
        let mut wants: BTreeMap<Piece, Set> = BTreeMap::new();
        for z in self.v.iter() {
            // With minimal dependencies, `v` may lack an op that was judged.
            for &(p, _) in self.t.choice(z).iter().filter(|(p, _)| self.v.has(p.op)) {
                let deciding = wants.entry(p).or_default();
                *deciding = deciding.with(z);
            }
        }
        let newest = |(p, deciding): (Piece, Set)| {
            let newest = self.t.h.heads(deciding);
            let want = |w: Want| newest.iter().any(|z| self.t.choice(z).contains(&(p, w)));
            (p, (want(Want::Keep), want(Want::Refuse)))
        };
        wants.into_iter().map(newest).collect()
    }

    /// Whether the wants agree and `p` is as they say.
    fn is_as_wanted(&self, p: Piece, kept: bool, refused: bool) -> bool {
        let acts = self.review.acts(p, self.v);
        match (kept, refused) {
            (true, false) => acts || self.review.is_undone(p, self.v),
            (false, true) => !acts,
            _ => false,
        }
    }

    fn p6_dispute(&self) -> Causes {
        let mut found = Vec::new();
        for (p, (kept, refused)) in self.wants() {
            if !self.is_as_wanted(p, kept, refused) && !self.review.disputed(p, self.v) {
                let wanted = match (kept, refused) {
                    (true, true) => "both kept and refused",
                    (true, false) => "kept",
                    _ => "refused",
                };
                let is = if self.review.acts(p, self.v) {
                    "acts"
                } else {
                    "does not act"
                };
                let cause = format!("{wanted}, and it {is}");
                found.push((cause, format!("{p:?} is {wanted} and {is}, silently")));
            }
        }
        found
    }

    // ---- P7 ----

    /// Only at the version where the command ran.
    fn p7_signed(&self) -> Causes {
        let approving = self.review.approving(self.v).iter();
        let signed = approving.filter(|&z| self.v == self.t.read_by(z) | self.signed_with(z));
        let differs = signed.filter(|&z| self.main != self.t.h.main(self.t.h.past_plus(z)));
        differs
            .map(|z| {
                let what = format!("{z} was signed over {}", self.text());
                ("another text was signed".into(), what)
            })
            .collect()
    }

    /// `Z(z)`, with what the same command wrote before it.
    fn signed_with(&self, z: Ix) -> Set {
        let own = self.t.h.past_plus(z);
        own.filter(|o| self.t.same_command(o, z))
    }

    fn p7_interference(&self) -> Causes {
        let mut found = Vec::new();
        for z in self.review.approving(self.v).iter() {
            let broken = self.broken_by_others(z);
            if !broken.is_empty() && alarms(&self.review, z, self.v).is_empty() {
                let of_z = |(cause, what)| (cause, format!("{z}: {what}"));
                found.extend(broken.into_iter().map(of_z));
            }
        }
        found
    }

    /// The approved changes of `z` that are broken in `W ∪ Z(z)`.
    fn broken_by_others(&self, z: Ix) -> Causes {
        let batch = self.review.batch(z);
        let now = beside(&self.review, batch, self.v) | batch;
        let shown = self.t.h.main(self.t.h.past_plus(z));
        let before = self.t.h.main(self.t.h.past(z) - batch);
        let now_shown = self.t.h.main(now);
        let mut broken = broken_text(self.t, now, &before, &shown, &now_shown);
        broken.extend(broken_nodes(&before.tree, &shown.tree, &now_shown.tree));
        broken
    }

    // ---- P8(b) ----

    fn p8_unseen(&self) -> Causes {
        let newest = self.v.iter().filter(|&o| self.v == self.t.h.past_plus(o));
        let mut found = Vec::new();
        for o in newest {
            let before = self.t.h.main(self.t.h.past(o));
            if self.t.h.op(o).branch != MAIN || self.t.h.needs(o).covers(Caps::ADOPT) {
                continue;
            }
            // What a command shows is what it leaves, not what lies between
            // two of its ops. The command of `o` itself has shown nothing.
            let past = self.t.h.past(o);
            let is_last = |z: Ix| !past.iter().any(|l| l > z && self.t.same_command(l, z));
            let approving = self.review.approving(past);
            let approving = approving.filter(|z| !self.t.same_command(z, o));
            let main_at = |z: Ix| self.t.h.main(self.t.h.past_plus(z));
            let approved: Vec<Shown> = approving.filter(is_last).iter().map(main_at).collect();
            let excuse = |shows: &dyn Fn(&Shown) -> bool| {
                if approving.iter().any(|z| shows(&main_at(z))) {
                    BETWEEN
                } else if approving.iter().any(|z| shows(&self.asked_by(z))) {
                    ASKED
                } else {
                    ""
                }
            };
            let old = labels(self.t, &before);
            for label in self.labels.keys() {
                let from_proposal = self.t.h.op(label.op).branch != MAIN;
                let seen = |s: &Shown| labels(self.t, s).contains_key(label);
                if from_proposal && !old.contains_key(label) && !approved.iter().any(seen) {
                    let what = format!("{o} shows {:?} without ADOPT", self.t.h.value(*label));
                    let mut why = excuse(&seen);
                    let shown_at = |v: Set| seen(&self.t.h.main(v));
                    let is_shown =
                        |z| shown_at(self.t.h.past(z)) || shown_at(self.t.h.past_plus(z));
                    if why.is_empty() && past.iter().any(is_shown) {
                        why = SHOWN;
                    }
                    let cause = format!("text of {}{why}", self.shown_by(*label));
                    found.push((cause, what));
                }
            }
            for (node, entry) in &self.main.tree {
                let by = self.t.h.placed_by(self.view, *node).expect("a node");
                let by_proposal = self.t.h.op(by).branch != MAIN || self.t.h.op(by).link.is_some();
                let is_new =
                    self.t.role(o) == Role::Control && before.tree.get(node) != Some(entry);
                let seen = |s: &Shown| s.tree.get(node) == Some(entry);
                if by_proposal && is_new && !approved.iter().any(seen) {
                    let what = format!("{o} puts {node:?} at {entry:?} without ADOPT");
                    let cause = format!("a place that {} gave{}", self.kind(by), excuse(&seen));
                    found.push((cause, what));
                }
            }
        }
        found
    }

    /// What `z` would have shown on `MAIN` if no undo without `ADOPT` had
    /// stood there.
    fn asked_by(&self, z: Ix) -> Shown {
        let h = &self.t.h;
        let is_plain_undo = |c: Ix| {
            h.op(c).branch == MAIN && h.op(c).is_control() && !h.needs(c).covers(Caps::ADOPT)
        };
        h.shown(h.view(h.past_plus(z), MAIN).filter(|c| !is_plain_undo(c)))
    }

    // ---- P9 ----

    fn p9_proposal_order(&self) -> Causes {
        let mut found = Vec::new();
        for branch in self.t.proposals() {
            for (dag, chars) in &self.main.text {
                let order = self.proposed_order(branch, *dag);
                let place = |c: &CharId| {
                    let retyped = self.t.role(c.op) == Role::Person;
                    let label = self.t.label(*c);
                    let at = order.iter().position(|l| *l == label);
                    // P2 reports what is visible twice.
                    at.filter(|_| !retyped && self.labels[&label] == 1)
                        .map(|at| (at, label))
                };
                let places: Vec<(usize, CharId)> = chars.iter().filter_map(place).collect();
                for pair in places.windows(2).filter(|pair| pair[0].0 > pair[1].0) {
                    let [a, b] = [pair[0].1, pair[1].1];
                    let cause = format!("{} before {}", self.shown_by(a), self.shown_by(b));
                    let (a, b) = (self.t.h.value(a), self.t.h.value(b));
                    found.push((cause, format!("{a:?} is before {b:?} in {}", self.text())));
                }
            }
        }
        found
    }

    /// The labels that ops of `branch` carry once, in the full order of its
    /// view.
    fn proposed_order(&self, branch: Branch, dag: Dag) -> Vec<CharId> {
        let mut order = self.t.h.full_order(self.t.h.view(self.v, branch), dag);
        order.retain(|c| self.t.h.op(c.op).branch == branch);
        let labels: Vec<CharId> = order.iter().map(|&c| self.t.label(c)).collect();
        let once = |l: &&CharId| labels.iter().filter(|o| o == l).count() == 1;
        labels.iter().filter(once).copied().collect()
    }

    fn text(&self) -> String {
        let docs = self.main.text.values();
        docs.map(|chars| self.t.h.string(chars))
            .collect::<Vec<_>>()
            .join("|")
    }
}

fn labels(t: &Trace, shown: &Shown) -> BTreeMap<CharId, usize> {
    let mut count = BTreeMap::new();
    for &c in shown.text.values().flatten() {
        *count.entry(t.label(c)).or_insert(0) += 1;
    }
    count
}

// ---- P6(a) and (c): commands that must work at every version ----

/// Runs `adopt` with nothing refused, looks at the result and takes it back.
fn p6_adopt(t: &mut Trace, design: Design, v: Set, source: Branch) -> Causes {
    let before = statuses(t, design, v, source);
    if !before.values().any(|s| *s == Status::Pending) {
        return Vec::new();
    }
    let mark = t.mark();
    let found = match adopt(t, design, P, v, source, &[]) {
        Err(e) => vec![(
            format!("refused as {e:?}"),
            format!("adopt is refused: {e:?}"),
        )],
        Ok(new) => {
            let after = statuses(t, design, v | new, source);
            let wrong = before.iter().filter(|(p, old)| {
                let new = &after[p];
                *new == Status::Pending
                    || matches!(old, Status::Declined(_)) && !matches!(new, Status::Declined(_))
            });
            wrong
                .map(|(p, old)| {
                    let what = format!("{p:?} was {old:?}, is {:?} after adopt", after[p]);
                    ("a piece keeps the wrong status".into(), what)
                })
                .collect()
        }
    };
    t.roll_back(mark);
    found
}

/// The same for `merge in full`: afterwards every piece acts or is undone.
fn p6_merge(t: &mut Trace, design: Design, v: Set, source: Branch) -> Causes {
    if statuses(t, design, v, source).is_empty() {
        return Vec::new();
    }
    let mark = t.mark();
    let found = match merge_in_full(t, design, P, v, source) {
        Err(e) => vec![(
            format!("refused as {e:?}"),
            format!("merge in full is refused: {e:?}"),
        )],
        Ok(new) => {
            let now = Now::new(t, design, v | new);
            let pieces = now.agents_pieces().into_iter();
            let on_source = pieces.filter(|p| t.h.op(p.op).branch == source);
            let missing = on_source
                .filter(|&p| !now.review.acts(p, now.v) && !now.review.is_undone(p, now.v));
            missing
                .map(|p| {
                    let kind = match t.h.op(p.op).kind {
                        Kind::Insert { .. } => "an insert",
                        Kind::Delete { .. } => "a delete",
                        Kind::Move { .. } => "a move",
                        _ => "a control op",
                    };
                    let what = format!("{p:?} does not act after a merge in full: {}", now.text());
                    (format!("{kind} does not act"), what)
                })
                .collect()
        }
    };
    t.roll_back(mark);
    found
}

fn statuses(t: &Trace, design: Design, v: Set, source: Branch) -> BTreeMap<Piece, Status> {
    let review = t.review(design);
    let agents = |i: Ix| t.h.op(i).author == AGENT && t.h.op(i).branch == source;
    let pieces = v.filter(agents).iter().flat_map(|i| review.pieces(i));
    pieces.map(|p| (p, review.status(p, v))).collect()
}

// ---- P7(b): what "broken" means ----

/// Maximal runs of `list` that `keep` picks, with the elements around each.
fn runs(
    list: &[CharId],
    keep: impl Fn(&CharId) -> bool,
) -> Vec<(Option<CharId>, Vec<CharId>, Option<CharId>)> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < list.len() {
        let len = list[i..].iter().take_while(|c| keep(c)).count();
        if len > 0 {
            let before = i.checked_sub(1).map(|b| list[b]);
            found.push((
                before,
                list[i..i + len].to_vec(),
                list.get(i + len).copied(),
            ));
        }
        i += len + 1;
    }
    found
}

fn broken_text(t: &Trace, v: Set, before: &Shown, shown: &Shown, now: &Shown) -> Causes {
    let mut found = Vec::new();
    let none = Vec::new();
    let docs: BTreeSet<&Dag> = shown.text.keys().collect();
    for dag in docs {
        let old = before.text.get(dag).unwrap_or(&none);
        let approved = &shown.text[dag];
        let current = now.text.get(dag).unwrap_or(&none);
        for (left, run, right) in runs(approved, |c| !old.contains(c)) {
            let is_run_whole = {
                let at = current.iter().position(|c| *c == run[0]);
                at.is_some_and(|at| current[at..].starts_with(&run))
            };
            // Where the run went in: do its neighbours touch in `old`?
            let place = |c: CharId| old.iter().position(|&o| o == c);
            let after_left = left.map_or(Some(0), |c| place(c).map(|at| at + 1));
            let is_replacement = after_left != right.map_or(Some(old.len()), place);
            let whole: Vec<CharId> = left.into_iter().chain(run).chain(right).collect();
            let at = whole
                .first()
                .and_then(|f| current.iter().position(|c| c == f));
            let intact = at.is_some_and(|at| {
                current[at..].starts_with(&whole)
                    && (left.is_some() || at == 0)
                    && (right.is_some() || at + whole.len() == current.len())
            });
            if !intact {
                let of = if is_replacement {
                    "a replacement"
                } else {
                    "an insertion"
                };
                let is_there = |c: Option<CharId>| c.is_none_or(|c| current.contains(&c));
                let cause = if !is_run_whole {
                    format!("the new text of {of} is not whole")
                } else if is_there(left) && is_there(right) {
                    format!("other text directly beside the new text of {of}")
                } else {
                    format!("a neighbour of {of} is gone")
                };
                let (want, is) = (t.h.string(&whole), t.h.string(current));
                let what = format!("inserted {want:?} is not whole in {is:?}");
                found.push((cause, what));
            }
        }
        let full = t.h.full_order(t.h.view(v, MAIN), *dag);
        for (_, run, _) in runs(old, |c| !approved.contains(c)) {
            let place = |c: &CharId| full.iter().position(|f| f == c).expect("known text");
            let within = &full[place(&run[0])..=place(run.last().expect("a run"))];
            let stray = within
                .iter()
                .filter(|c| current.contains(c) && !approved.contains(c));
            let stray: Vec<CharId> = stray.copied().collect();
            if !stray.is_empty() {
                let (gone, left) = (t.h.string(&run), t.h.string(&stray));
                let what = format!("deleted {gone:?} leaves {left:?}");
                found.push(("text is left where a run was deleted".into(), what));
            }
        }
    }
    found
}

fn broken_nodes(before: &Tree, shown: &Tree, now: &Tree) -> Causes {
    let mut found = Vec::new();
    for (node, entry) in shown {
        if before.get(node) == Some(entry) {
            continue;
        }
        // The node and its ancestors, as approved.
        let mut at = *node;
        while let Some(approved) = shown.get(&at) {
            if now.get(&at) != Some(approved) {
                let what = format!("{at:?} above {node:?} is at {:?}", now.get(&at));
                found.push(("a placed node is elsewhere".into(), what));
            }
            at = approved.parent;
        }
    }
    let gone = before
        .keys()
        .filter(|n| !shown.contains_key(n) && now.contains_key(n));
    let what = |n: &Node| {
        (
            "a node is there again".into(),
            format!("{n:?} is placed again"),
        )
    };
    found.extend(gone.map(what));
    found
}
