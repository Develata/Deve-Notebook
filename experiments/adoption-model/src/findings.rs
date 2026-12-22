//! What a search finds: per property and cause, how many histories fail and
//! the shortest of them, and how often the detectors report nothing real.

use crate::closing::{Clears, unapproved, unapproved_by, uncovers};
use crate::commands::{E, P};
use crate::judge::Fault;
use crate::op::{Actor, Kind, MAIN, Set};
use crate::properties::{
    ASKED, Alarms, BETWEEN, Property, SHOWN, alarms_new, causes_new, reports, shows_unseen,
};
use crate::review::Design;
use crate::rights::Caps;
use crate::search::{Budget, EVERYTHING, REVIEW, SEEDS, SPIKE_4, Search, Seed, Step, UNDOS};
use crate::story::{reading, story};
use crate::trace::{Deps, Ids, Trace};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Tier {
    pub name: &'static str,
    pub budget: Budget,
    pub n: usize,
    pub deps: Deps,
    /// Histories per seed, from `estimate.py`, which covers full
    /// dependencies only.
    pub estimate: Option<usize>,
    /// Who edits `MAIN`.
    pub editor: Actor,
}

/// The default tiers of DESIGN.md §7.
pub const DEFAULT: [Tier; 3] = [
    Tier {
        name: "everything",
        budget: EVERYTHING,
        n: 2,
        deps: Deps::Full,
        estimate: Some(2_085),
        editor: P,
    },
    Tier {
        name: "spike 4's commands",
        budget: SPIKE_4,
        n: 3,
        deps: Deps::Full,
        estimate: Some(14_275),
        editor: P,
    },
    Tier {
        name: "spike 4's commands, minimal dependencies",
        budget: SPIKE_4,
        n: 3,
        deps: Deps::Minimal,
        estimate: None,
        editor: P,
    },
];

/// The release tiers, for one design and its control.
pub const RELEASE: [Tier; 4] = [
    Tier {
        name: "everything, with 1 undo of an intent and 2 redos",
        budget: Budget {
            undo_one: 1,
            redo: 1,
            redo_one: 1,
            ..EVERYTHING
        },
        n: 4,
        deps: Deps::Full,
        estimate: Some(4_359_901),
        editor: P,
    },
    Tier {
        name: "spike 4's commands",
        budget: SPIKE_4,
        n: 5,
        deps: Deps::Full,
        estimate: Some(2_297_450),
        editor: P,
    },
    Tier {
        name: "everything but edits, with 2 restores and 1 redo",
        budget: Budget { redo: 1, ..REVIEW },
        n: 5,
        deps: Deps::Full,
        estimate: Some(1_950_292),
        editor: P,
    },
    Tier {
        name: "undos of single intents",
        budget: UNDOS,
        n: 5,
        deps: Deps::Full,
        estimate: Some(5_294_260),
        editor: P,
    },
];

/// What the other tiers lack: a person who holds no `ADOPT` undoes an edit
/// of their own, and a reviewer refuses a control op on the proposal.
pub const OWN: [Tier; 1] = [Tier {
    name: "everything, with 1 undo of an own edit and 1 declined control op",
    budget: Budget {
        undo_own: 1,
        decline_control: 1,
        ..EVERYTHING
    },
    n: 4,
    deps: Deps::Full,
    estimate: Some(2_327_063),
    editor: E,
}];

/// The uncover rule against P8(b), over the control ops on `MAIN` that need
/// no `ADOPT`. Only text that no approver signed for counts as unseen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rule {
    pub ops: usize,
    /// Unseen, and the rule names them.
    pub stopped: usize,
    /// Not unseen, and the rule names them.
    pub others: usize,
    /// Unseen, and the rule does not name them.
    pub missed: usize,
}

impl std::ops::AddAssign for Rule {
    fn add_assign(&mut self, o: Self) {
        self.ops += o.ops;
        self.stopped += o.stopped;
        self.others += o.others;
        self.missed += o.missed;
    }
}

impl Rule {
    fn look(&mut self, t: &Trace, design: Design, new: Set) {
        let is_plain = |o| {
            let op = t.h.op(o);
            op.is_control() && op.branch == MAIN && !t.h.needs(o).covers(Caps::ADOPT)
        };
        for o in new.filter(is_plain).iter() {
            let is_other = |c: &str| [ASKED, BETWEEN, SHOWN].iter().any(|end| c.ends_with(end));
            let mut causes = shows_unseen(t, design, o).into_iter();
            let is_unseen = causes.any(|c| c.starts_with("text") && !is_other(&c));
            self.ops += 1;
            match (uncovers(&t.h, o), is_unseen) {
                (true, true) => self.stopped += 1,
                (true, false) => self.others += 1,
                (false, true) => self.missed += 1,
                (false, false) => {}
            }
        }
    }
}

/// The shortest history with a cause: the fewest commands, then the fewest
/// ops, then the first one found.
pub struct Example {
    pub seed: &'static str,
    pub commands: Vec<&'static str>,
    pub story: Vec<String>,
    pub text: String,
    pub detail: String,
    size: (usize, usize),
}

#[derive(Default)]
pub struct Findings {
    pub histories: BTreeMap<&'static str, usize>,
    pub refused: Refused,
    /// Histories that fail by their last command, with the shortest.
    pub causes: BTreeMap<(Property, String), (usize, Example)>,
    pub alarms: Alarms,
    pub rule: Rule,
    /// Histories where, once every op is delivered, `MAIN` shows text that a
    /// proposal had deleted and that nobody signed for
    /// (`closing::unapproved`).
    pub unapproved: usize,
    /// Per pair of commands: histories of these two, and of them those that
    /// report interference at the end, really and falsely.
    pub pairs: BTreeMap<[&'static str; 2], [usize; 3]>,
}

impl Findings {
    /// Looks at the versions that the last command made possible.
    fn look(&mut self, t: &mut Trace, design: Design, seed: &'static str, steps: &[Step]) {
        let new = steps.last().expect("a step").new;
        self.alarms += alarms_new(t, design, new);
        self.rule.look(t, design, new);
        self.unapproved += usize::from(!unapproved(&t.review(design), t.h.all()).is_empty());
        if let [a, b] = steps {
            let mut pair = [a.command.name(), b.command.name()];
            pair.sort_unstable();
            let reports = reports(t, design, t.h.all());
            let count = self.pairs.entry(pair).or_default();
            count[0] += 1;
            count[1] += usize::from(reports.contains(&(true, true)));
            count[2] += usize::from(reports.contains(&(true, false)));
        }
        for (cause, detail) in causes_new(t, design, new) {
            let size = (steps.len(), t.h.len());
            let old = self.causes.get_mut(&cause);
            let is_shorter = old.as_ref().is_none_or(|(_, e)| e.size > size);
            let example = is_shorter.then(|| Example {
                seed,
                commands: steps.iter().map(|s| s.command.name()).collect(),
                story: story(t),
                text: reading(t, t.h.all()),
                detail,
                size,
            });
            match (old, example) {
                (Some((n, e)), example) => {
                    *n += 1;
                    if let Some(shorter) = example {
                        *e = shorter;
                    }
                }
                (None, Some(example)) => {
                    self.causes.insert(cause, (1, example));
                }
                (None, None) => unreachable!("the first is the shortest"),
            }
        }
    }

    pub fn merge(&mut self, other: Self) {
        for (k, n) in other.histories {
            *self.histories.entry(k).or_insert(0) += n;
        }
        for (k, n) in other.refused {
            *self.refused.entry(k).or_insert(0) += n;
        }
        for (k, (n, e)) in other.causes {
            match self.causes.get_mut(&k) {
                Some((sum, old)) => {
                    *sum += n;
                    if old.size > e.size {
                        *old = e;
                    }
                }
                None => {
                    self.causes.insert(k, (n, e));
                }
            }
        }
        self.alarms += other.alarms;
        self.rule += other.rule;
        self.unapproved += other.unapproved;
        for (k, counts) in other.pairs {
            let sum = self.pairs.entry(k).or_default();
            for (sum, n) in sum.iter_mut().zip(counts) {
                *sum += n;
            }
        }
    }
}

type Refused = BTreeMap<(&'static str, String), usize>;

/// One tier on one seed: `visit` sees every history. Returns how many there
/// are, and what was refused.
fn search(
    design: Design,
    seed: &'static Seed,
    tier: &Tier,
    cap: usize,
    visit: &mut dyn FnMut(&mut Trace, &[Step]),
) -> (usize, Refused) {
    let mut t = seed.trace(design, tier.deps, Ids::Scripted);
    let held: [Set; 2] = [t.h.all(); 2];
    let mut search = Search {
        design,
        dag: seed.dag,
        editor: tier.editor,
        cap,
        histories: 0,
        refused: BTreeMap::new(),
        visit,
    };
    search.reduced(&mut t, &mut Vec::new(), held, tier.budget, tier.n);
    (search.histories, search.refused)
}

/// What one tier finds on one seed.
pub fn explore(design: Design, seed: &'static Seed, tier: &Tier, cap: usize) -> Findings {
    let mut found = Findings::default();
    let mut visit = |t: &mut Trace, steps: &[Step]| found.look(t, design, seed.name, steps);
    let (histories, refused) = search(design, seed, tier, cap, &mut visit);
    found.histories.insert(tier.name, histories);
    found.refused = refused;
    found
}

/// The cap of DESIGN.md §7: 4 times the estimate where a review writes no
/// insert, and 10⁷ elsewhere.
pub fn cap(design: Design, tier: &Tier) -> usize {
    match (design, tier.estimate) {
        (Design::C1Ranges | Design::C1Guarded, Some(estimate)) => 4 * estimate,
        _ => 10_000_000,
    }
}

/// Runs `work` on every seed of every tier, with four threads. The results
/// come in a fixed order.
fn on_every_seed<T: Send>(
    tiers: &[Tier],
    work: impl Fn(&'static Seed, &Tier) -> T + Sync,
) -> Vec<T> {
    let jobs: Vec<(&'static Seed, &Tier)> = SEEDS
        .iter()
        .flat_map(|seed| tiers.iter().map(move |tier| (seed, tier)))
        .collect();
    let next = AtomicUsize::new(0);
    let done = Mutex::new(BTreeMap::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let i = next.fetch_add(1, Ordering::Relaxed)
                    && let Some((seed, tier)) = jobs.get(i)
                {
                    let found = work(seed, tier);
                    done.lock().expect("no panic").insert(i, found);
                }
            });
        }
    });
    let done = done.into_inner().expect("no panic");
    done.into_values().collect()
}

/// The tiers on every seed, as one.
pub fn tiers(design: Design, tiers: &[Tier]) -> Findings {
    let mut sum = Findings::default();
    for found in on_every_seed(tiers, |seed, tier| {
        explore(design, seed, tier, cap(design, tier))
    }) {
        sum.merge(found);
    }
    sum
}

/// What the clause of the detector on ops that reach `MAIN` later changes:
/// it reports an op that the signer knew on the proposal. Without the clause
/// first, then with it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Clause {
    /// Histories per cause of P7(b), by their last command.
    pub causes: BTreeMap<String, [usize; 2]>,
    /// True and false reports of one approving op at one version.
    pub real: [usize; 2],
    pub wrong: [usize; 2],
}

const WITHOUT_AND_WITH: [Option<Fault>; 2] = [Some(Fault::KnownOpsUnnoticed), None];

impl Clause {
    fn look(&mut self, t: &mut Trace, design: Design, new: Set) {
        for (i, fault) in WITHOUT_AND_WITH.into_iter().enumerate() {
            let old = t.h.swap_fault(fault);
            for v in t.versions().into_iter().filter(|v| v.meets(new)) {
                for (is_reported, is_real) in reports(t, design, v) {
                    let count = if is_real {
                        &mut self.real
                    } else {
                        &mut self.wrong
                    };
                    count[i] += usize::from(is_reported);
                }
            }
            for (property, cause) in causes_new(t, design, new).into_keys() {
                if property == Property::P7Interference {
                    self.causes.entry(cause).or_default()[i] += 1;
                }
            }
            t.h.swap_fault(old);
        }
    }
}

/// `results/detector-clause.md`.
pub fn clause_text(design: Design, tiers: &[Tier]) -> String {
    let count = |seed: &'static Seed, tier: &Tier| {
        let mut found = Clause::default();
        let mut visit = |t: &mut Trace, steps: &[Step]| {
            found.look(t, design, steps.last().expect("a step").new);
        };
        search(design, seed, tier, cap(design, tier), &mut visit);
        found
    };
    let mut sum = Clause::default();
    for found in on_every_seed(tiers, count) {
        for i in [0, 1] {
            sum.real[i] += found.real[i];
            sum.wrong[i] += found.wrong[i];
        }
        for (cause, [a, b]) in found.causes {
            let old = sum.causes.entry(cause).or_default();
            *old = [old[0] + a, old[1] + b];
        }
    }
    let mut out = CLAUSE_HEAD.replace("DESIGN", design.name());
    for (cause, [a, b]) in &sum.causes {
        out += &format!("| Histories, P7(b): {cause} | {a} | {b} |\n");
    }
    for (name, [a, b]) in [("True", sum.real), ("False", sum.wrong)] {
        out += &format!("| {name} reports | {a} | {b} |\n");
    }
    out
}

const CLAUSE_HEAD: &str = "\
# What one clause of the interference detector changes

Generated by `cargo run --release --bin report -- clause`, over the release tiers of DESIGN.

**The clause.** An op that touches what `z` approved is reported if it was not on `MAIN` at `past⁺(z)`. Without the clause it is reported only if `z` did not know it at all. The two differ where the signer knew the op on the proposal, and a later receipt brought it to `MAIN`.

A report is one approving op at one version. It is *true* if P7(b)'s *broken* holds there.

| | Without | With |
|---|---:|---:|
";

/// Per wording of the report, the histories where it fires once every op is
/// delivered: those where someone cancels a decline, and the others.
const WORDINGS: [(Clears, &str); 4] = [
    (Clears::Needed, "`z` needed `ADOPT` (the first wording)"),
    (
        Clears::NeededAndAdopts,
        "`z` needed `ADOPT`, and showed `c` or adopts its insert",
    ),
    (
        Clears::NeededAndAbout,
        "`z` needed `ADOPT`, and is about `c`",
    ),
    (
        Clears::HeldAndAbout,
        "the signer of `z` held `ADOPT`, and `z` is about `c` (**taken**)",
    ),
];

/// `results/unapproved-text.md`.
pub fn unapproved_text(designs: [Design; 2], tiers: &[Tier]) -> String {
    type Counts = [[usize; 2]; 4];
    let count = |design: Design, seed: &'static Seed, tier: &Tier| {
        let mut found = Counts::default();
        let mut visit = |t: &mut Trace, _: &[Step]| {
            let (review, v) = (t.review(design), t.h.all());
            let is_decline = |i| matches!(t.h.op(i).kind, Kind::Decline { .. });
            let has_declines = usize::from(!v.iter().any(is_decline));
            for (n, (wording, _)) in found.iter_mut().zip(WORDINGS) {
                n[has_declines] += usize::from(!unapproved_by(&review, v, wording).is_empty());
            }
        };
        search(design, seed, tier, cap(design, tier), &mut visit);
        found
    };
    let sums = designs.map(|design| {
        let mut sum = Counts::default();
        for found in on_every_seed(tiers, |seed, tier| count(design, seed, tier)) {
            for (sum, n) in sum.iter_mut().flatten().zip(found.into_iter().flatten()) {
                *sum += n;
            }
        }
        sum
    });
    let mut out = UNAPPROVED_HEAD.to_owned();
    for (i, (_, name)) in WORDINGS.iter().enumerate() {
        let [[a, b], [c, d]] = sums.map(|sum| sum[i]);
        out += &format!("| {name} | {} | {} | {c} | {d} |\n", a + b, c + d);
    }
    out
}

const UNAPPROVED_HEAD: &str = "\
# How often the report of unapproved text fires

Generated by `cargo run --release --bin report -- unapproved`, over the release tiers.

**The report** names a character `c` at a version `V` iff `MAIN` shows `c` at `V`, a proposal wrote `c` and has a `Delete` of `c` that is undone at `V`, that target is not declined, and no op `z` in `V` on `MAIN` *clears* it. `z` clears `c` only if `MAIN` shows `c` right after `z`, and as each row says. `z` is *about* `c` iff `MAIN` does not show `c` at `past(z)`, or `z` releases `c` (DESIGN.md §5.1).

**The counts** are histories where the report names something at the version that holds every op. The tiers of C1ru are also those of C1r with engines that refuse, by the same predicate, an undo or redo that would be the first to show `c` and whose signer has no `ADOPT`.

| | C1r | C1ru | of these, with a decline | without |
|---|---:|---:|---:|---:|
";

/// The interference detector as it is, against the one that sets aside what
/// the approving op itself adopts. Counts approving ops at versions.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Refinement {
    /// Reports before and after, where others broke what was approved.
    pub real: [usize; 2],
    /// The same where nobody did.
    pub wrong: [usize; 2],
    /// Real reports before that are none after.
    pub lost: usize,
    /// Real reports after that were none before.
    pub gained: usize,
    /// Histories of two receipts and nothing else.
    pub twice: usize,
    /// Those of them with a false report at the end, before and after.
    pub twice_wrong: [usize; 2],
}

impl std::ops::AddAssign for Refinement {
    fn add_assign(&mut self, o: Self) {
        for i in [0, 1] {
            self.real[i] += o.real[i];
            self.wrong[i] += o.wrong[i];
            self.twice_wrong[i] += o.twice_wrong[i];
        }
        self.twice += o.twice;
        self.lost += o.lost;
        self.gained += o.gained;
    }
}

impl Refinement {
    fn look(&mut self, t: &mut Trace, design: Design, steps: &[Step]) {
        let new = steps.last().expect("a step").new;
        let is_receipt = |s: &Step| matches!(s.command.name(), "adopt" | "merge");
        let is_twice = steps.len() == 2 && steps.iter().all(is_receipt);
        self.twice += usize::from(is_twice);
        for v in t.versions().into_iter().filter(|v| v.meets(new)) {
            let before = reports(t, design, v);
            let fault = t.h.swap_fault(Some(Fault::OwnOpsSetAside));
            let after = reports(t, design, v);
            t.h.swap_fault(fault);
            if is_twice && v == t.h.all() {
                for (count, reports) in self.twice_wrong.iter_mut().zip([&before, &after]) {
                    *count += usize::from(reports.contains(&(true, false)));
                }
            }
            for ((is, is_real), (was, _)) in after.into_iter().zip(before) {
                let count = if is_real {
                    self.lost += usize::from(was && !is);
                    self.gained += usize::from(is && !was);
                    &mut self.real
                } else {
                    &mut self.wrong
                };
                count[0] += usize::from(was);
                count[1] += usize::from(is);
            }
        }
    }
}

/// The comparison over the tiers.
pub fn refinement(design: Design, tiers: &[Tier]) -> Refinement {
    let count = |seed: &'static Seed, tier: &Tier| {
        let mut found = Refinement::default();
        let mut visit = |t: &mut Trace, steps: &[Step]| {
            found.look(t, design, steps);
        };
        search(design, seed, tier, cap(design, tier), &mut visit);
        found
    };
    let mut sum = Refinement::default();
    for found in on_every_seed(tiers, count) {
        sum += found;
    }
    sum
}

/// `results/false-alarms.md`. C3 is left out: its run takes minutes.
pub fn alarms_text(tiers: &[Tier]) -> String {
    let mut out = ALARMS_HEAD.to_owned();
    for design in Design::CANDIDATES.into_iter().filter(|d| *d != Design::C3) {
        let r = refinement(design, tiers);
        let row = [
            r.real[0],
            r.real[1],
            r.lost,
            r.gained,
            r.wrong[0],
            r.wrong[1],
            r.twice,
            r.twice_wrong[0],
            r.twice_wrong[1],
        ];
        let row = row.map(|n| n.to_string()).join(" | ");
        out += &format!("| {} | {row} |\n", design.name());
    }
    out
}

const ALARMS_HEAD: &str = "\
# One try against the false interference reports

Generated by `cargo run --release --bin report -- alarms`, over the default tiers.

**The try.** Judge the hunks of an approving op `z` on `MAIN(W)` without the ops that `z` adopts itself. Then a second receipt over the same ops is no interference.

**The result.** It is not taken. Two people who adopt the same proposal no longer see a report, but some true reports go too. In the shortest such history, `P` and `Q` adopt the same split replacement, and `P` types `m` between its new letters: `1m2`. The detector of DESIGN.md §5.1 reports this to `Q`, but only because `P`'s receipt had already removed the replaced run. A next try would also have to ask that the text `z` inserted is whole in `MAIN(W)`.

A report is one approving op at one version. It is *true* if P7(b)'s *broken* holds there. The last three columns count histories of two receipts and nothing else, and those of them with a false report at the end.

| | True, before | After | Lost | Gained | False, before | After | Two receipts | False, before | After |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
";

/// The results file. `which` is the argument of `report` that writes it.
pub fn text(design: Design, which: &str, found: &Findings) -> String {
    let mut out = format!("# {}, {which} tiers\n\n", design.name());
    out += &format!("Generated by `cargo run --release --bin report -- {which}`.\n\n");
    for (tier, n) in &found.histories {
        out += &format!("- {n} histories, {tier}\n");
    }
    for ((command, why), n) in &found.refused {
        out += &format!("- refused {n} times: {command}, `{why}`\n");
    }
    out += &format!("- {}\n", found.alarms);
    if which != "default" {
        let rule = found.rule;
        out += &format!(
            "- of {} control ops on `MAIN` without `ADOPT`, {} are the first to show text that no \
             approver signed for; the uncover rule names {} of them and {} others\n",
            rule.ops,
            rule.stopped + rule.missed,
            rule.stopped,
            rule.others
        );
        out += &format!(
            "- in {} histories `MAIN` ends with text that its proposal had deleted and that nobody \
             with `ADOPT` signed for\n",
            found.unapproved
        );
    }
    let reported = found.pairs.iter().filter(|(_, n)| n[1] + n[2] > 0);
    let row = |([a, b], [n, real, wrong]): (&[&str; 2], &[usize; 3])| {
        format!("| {a} + {b} | {n} | {real} | {wrong} |\n")
    };
    let rows: String = reported.map(row).collect();
    if !rows.is_empty() {
        out += "\n| Two commands | Histories | Interference, real | False |\n";
        out += "|---|---:|---:|---:|\n";
        out += &rows;
    }
    for ((property, cause), (n, e)) in &found.causes {
        out += &format!("\n## {}: {cause}\n\n", property.name());
        let commands = e.commands.join(", ");
        out += &format!("{n} histories. The shortest ({}): {commands}.\n\n", e.seed);
        for line in &e.story {
            out += &format!("    {line}\n");
        }
        out += &format!("\nAll of it shows `{}`. {}.\n", e.text, e.detail);
    }
    out
}
