//! What a search finds: per property, the shortest failing histories, one for
//! each set of commands that is enough to make it fail, and how often the
//! detectors report nothing real.

use crate::op::Set;
use crate::properties::{Alarms, Property, alarms_new, check_new};
use crate::review::Design;
use crate::search::{Budget, EVERYTHING, SEEDS, SPIKE_4, Search, Seed, Step};
use crate::story::{reading, story};
use crate::trace::{Ids, Trace};
use std::collections::BTreeMap;

pub struct Tier {
    pub name: &'static str,
    pub budget: Budget,
    pub n: usize,
    /// Histories per seed, from `estimate.py`.
    pub estimate: usize,
}

/// The default tiers of DESIGN.md §7.
pub const DEFAULT: [Tier; 2] = [
    Tier {
        name: "everything",
        budget: EVERYTHING,
        n: 2,
        estimate: 2_085,
    },
    Tier {
        name: "spike 4's commands",
        budget: SPIKE_4,
        n: 3,
        estimate: 14_275,
    },
];

/// The kinds of the commands of a history, sorted.
type Kinds = Vec<&'static str>;

pub struct Example {
    pub seed: &'static str,
    pub story: Vec<String>,
    pub text: String,
    pub detail: String,
    ops: usize,
}

#[derive(Default)]
pub struct Findings {
    pub histories: BTreeMap<&'static str, usize>,
    pub refused: BTreeMap<(&'static str, String), usize>,
    /// Per property: histories that fail it by their last command.
    pub failing: BTreeMap<Property, usize>,
    examples: BTreeMap<(Property, Kinds), Example>,
    pub alarms: Alarms,
}

impl Findings {
    /// Looks at the versions that the last command made possible.
    fn look(&mut self, t: &mut Trace, design: Design, seed: &'static str, steps: &[Step]) {
        let new = steps.last().expect("a step").new;
        self.alarms += alarms_new(t, design, new);
        for (property, detail) in check_new(t, design, new) {
            *self.failing.entry(property).or_insert(0) += 1;
            let mut kinds: Kinds = steps.iter().map(|s| s.command.name()).collect();
            kinds.sort_unstable();
            let ops = t.h.len();
            let known = self.examples.get(&(property, kinds.clone()));
            if known.is_none_or(|e| e.ops > ops) {
                let example = Example {
                    seed,
                    story: story(t),
                    text: reading(t, t.h.all()),
                    detail,
                    ops,
                };
                self.examples.insert((property, kinds), example);
            }
        }
    }

    /// Per property, the sets of commands that make it fail and of which no
    /// smaller set does, each with its shortest history.
    pub fn smallest(&self) -> Vec<(Property, &Kinds, &Example)> {
        let is_within = |small: &Kinds, big: &Kinds| {
            let count = |k: &Kinds, x: &str| k.iter().filter(|o| **o == x).count();
            small.len() < big.len() && small.iter().all(|x| count(small, x) <= count(big, x))
        };
        let all = self.examples.iter();
        let minimal = all.filter(|((p, kinds), _)| {
            let mut others = self.examples.keys();
            !others.any(|(q, other)| p == q && is_within(other, kinds))
        });
        minimal.map(|((p, kinds), e)| (*p, kinds, e)).collect()
    }

    pub fn merge(&mut self, other: Self) {
        for (k, n) in other.histories {
            *self.histories.entry(k).or_insert(0) += n;
        }
        for (k, n) in other.refused {
            *self.refused.entry(k).or_insert(0) += n;
        }
        for (k, n) in other.failing {
            *self.failing.entry(k).or_insert(0) += n;
        }
        for (k, e) in other.examples {
            if self.examples.get(&k).is_none_or(|old| old.ops > e.ops) {
                self.examples.insert(k, e);
            }
        }
        self.alarms += other.alarms;
    }
}

/// Runs one tier on one seed.
pub fn explore(design: Design, seed: &'static Seed, tier: &Tier, cap: usize) -> Findings {
    let mut found = Findings::default();
    let mut t = seed.trace(design, Ids::Scripted);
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
    match design {
        Design::C1Ranges => 4 * tier.estimate,
        _ => 10_000_000,
    }
}

/// The default tiers on every seed.
pub fn default_tiers(design: Design) -> Findings {
    let mut found = Findings::default();
    for seed in SEEDS {
        for tier in &DEFAULT {
            found.merge(explore(design, seed, tier, cap(design, tier)));
        }
    }
    found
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
    for (property, n) in &found.failing {
        out += &format!("\n## {}: {n} histories\n", property.name());
        for (p, kinds, e) in found.smallest() {
            if p != *property {
                continue;
            }
            out += &format!("\n**{}** ({})\n\n", kinds.join(" + "), e.seed);
            for line in &e.story {
                out += &format!("    {line}\n");
            }
            out += &format!("\nAll of it shows `{}`. {}.\n", e.text, e.detail);
        }
    }
    out
}
