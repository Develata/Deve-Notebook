//! What a search finds: per property and cause, how many histories fail and
//! the shortest of them, and how often the detectors report nothing real.

use crate::op::Set;
use crate::properties::{Alarms, Property, alarms_new, causes_new, interference_at};
use crate::review::Design;
use crate::search::{Budget, EVERYTHING, SEEDS, SPIKE_4, Search, Seed, Step};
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
}

/// The default tiers of DESIGN.md §7.
pub const DEFAULT: [Tier; 3] = [
    Tier {
        name: "everything",
        budget: EVERYTHING,
        n: 2,
        deps: Deps::Full,
        estimate: Some(2_085),
    },
    Tier {
        name: "spike 4's commands",
        budget: SPIKE_4,
        n: 3,
        deps: Deps::Full,
        estimate: Some(14_275),
    },
    Tier {
        name: "spike 4's commands, minimal dependencies",
        budget: SPIKE_4,
        n: 3,
        deps: Deps::Minimal,
        estimate: None,
    },
];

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
    pub refused: BTreeMap<(&'static str, String), usize>,
    /// Histories that fail by their last command, with the shortest.
    pub causes: BTreeMap<(Property, String), (usize, Example)>,
    pub alarms: Alarms,
    /// Per pair of commands: histories of these two, and of them those that
    /// report interference at the end, really and falsely.
    pub pairs: BTreeMap<[&'static str; 2], [usize; 3]>,
}

impl Findings {
    /// Looks at the versions that the last command made possible.
    fn look(&mut self, t: &mut Trace, design: Design, seed: &'static str, steps: &[Step]) {
        let new = steps.last().expect("a step").new;
        self.alarms += alarms_new(t, design, new);
        if let [a, b] = steps {
            let mut pair = [a.command.name(), b.command.name()];
            pair.sort_unstable();
            let (real, wrong) = interference_at(t, design, t.h.all());
            let count = self.pairs.entry(pair).or_default();
            count[0] += 1;
            count[1] += usize::from(real);
            count[2] += usize::from(wrong);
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
        for (k, counts) in other.pairs {
            let sum = self.pairs.entry(k).or_default();
            for (sum, n) in sum.iter_mut().zip(counts) {
                *sum += n;
            }
        }
    }
}

/// Runs one tier on one seed.
pub fn explore(design: Design, seed: &'static Seed, tier: &Tier, cap: usize) -> Findings {
    let mut found = Findings::default();
    let mut t = seed.trace(design, tier.deps, Ids::Scripted);
    let held: [Set; 2] = [t.h.all(); 2];
    let mut visit = |t: &mut Trace, steps: &[Step]| found.look(t, design, seed.name, steps);
    let mut search = Search {
        design,
        dag: seed.dag,
        cap,
        histories: 0,
        refused: BTreeMap::new(),
        visit: &mut visit,
    };
    search.reduced(&mut t, &mut Vec::new(), held, tier.budget, tier.n);
    let (histories, refused) = (search.histories, search.refused);
    found.histories.insert(tier.name, histories);
    found.refused = refused;
    found
}

/// The cap of DESIGN.md §7: 4 times the estimate where a review writes no
/// insert, and 10⁷ elsewhere.
pub fn cap(design: Design, tier: &Tier) -> usize {
    match (design, tier.estimate) {
        (Design::C1Ranges, Some(estimate)) => 4 * estimate,
        _ => 10_000_000,
    }
}

/// The default tiers on every seed, with four threads. The result does not
/// depend on which thread is first.
pub fn default_tiers(design: Design) -> Findings {
    let jobs: Vec<(&'static Seed, &Tier)> = SEEDS
        .iter()
        .flat_map(|seed| DEFAULT.iter().map(move |tier| (seed, tier)))
        .collect();
    let next = AtomicUsize::new(0);
    let done = Mutex::new(BTreeMap::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let i = next.fetch_add(1, Ordering::Relaxed)
                    && let Some((seed, tier)) = jobs.get(i)
                {
                    let found = explore(design, seed, tier, cap(design, tier));
                    done.lock().expect("no panic").insert(i, found);
                }
            });
        }
    });
    let mut sum = Findings::default();
    for found in done.into_inner().expect("no panic").into_values() {
        sum.merge(found);
    }
    sum
}

pub fn text(design: Design, found: &Findings) -> String {
    let mut out = format!("# {}, default tiers\n\n", design.name());
    out += "Generated by `cargo run --release --bin report -- default`.\n\n";
    for (tier, n) in &found.histories {
        out += &format!("- {n} histories, {tier}\n");
    }
    for ((command, why), n) in &found.refused {
        out += &format!("- refused {n} times: {command}, `{why}`\n");
    }
    out += &format!("- {}\n", found.alarms);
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
