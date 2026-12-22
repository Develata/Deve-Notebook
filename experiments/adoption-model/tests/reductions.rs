//! The check of DESIGN.md §7.1: the search with its reductions finds the same
//! failures in the same classes of histories as the search without them.

use adoption_model::commands::P;
use adoption_model::op::{Dag, Set};
use adoption_model::properties::{Property, check_all, check_new};
use adoption_model::review::Design;
use adoption_model::search::{
    Budget, EVERYTHING, SEEDS, SPIKE_4, Search, Seed, Step, UNDOS, class_of,
};
use adoption_model::trace::{Deps, Ids, Trace};
use std::collections::{BTreeSet, HashMap};

type Classes = HashMap<String, BTreeSet<Property>>;

/// The histories without reductions that one run may visit.
const CAP: usize = 20_000_000;

fn search<'a>(
    design: Design,
    seed: &Seed,
    visit: &'a mut dyn FnMut(&mut Trace, &[Step]),
) -> Search<'a> {
    Search {
        design,
        dag: seed.dag,
        editor: P,
        cap: CAP,
        histories: 0,
        refused: Default::default(),
        visit,
    }
}

/// Histories of one class must fail the same properties.
fn add(classes: &mut Classes, class: String, found: BTreeSet<Property>, steps: &[Step]) {
    if let Some(old) = classes.get(&class) {
        assert_eq!(*old, found, "one class, two results: {steps:?}");
    }
    classes.insert(class, found);
}

/// Per class, the properties that fail at some version. A version without
/// the last command's ops was checked with an earlier history of the path.
fn with_reductions(
    design: Design,
    deps: Deps,
    seed: &Seed,
    budget: Budget,
    n: usize,
) -> (Classes, usize) {
    let mut classes = Classes::new();
    let mut t = seed.trace(design, deps, Ids::Scripted);
    let held = [t.h.all(); 2];
    let at_seed: BTreeSet<Property> = check_all(&mut t, design).into_keys().collect();
    let mut failing = vec![at_seed];
    let mut visit = |t: &mut Trace, steps: &[Step]| {
        failing.truncate(steps.len());
        let new = steps.last().expect("a step").new;
        let mut found: BTreeSet<Property> = check_new(t, design, new).into_keys().collect();
        found.extend(failing.last().expect("the seed's").iter());
        failing.push(found.clone());
        add(&mut classes, class_of(t, steps), found, steps);
    };
    let mut search = search(design, seed, &mut visit);
    search.reduced(&mut t, &mut Vec::new(), held, budget, n);
    let histories = search.histories;
    (classes, histories)
}

/// The same from every order of steps, every ID rank and every version.
fn without_reductions(
    design: Design,
    deps: Deps,
    seed: &Seed,
    budget: Budget,
    n: usize,
) -> (Classes, usize) {
    let mut classes = Classes::new();
    let mut t = seed.trace(design, deps, Ids::Scripted);
    t.all_ranks = true;
    let held: [Set; 2] = [t.h.all(); 2];
    let mut visit = |t: &mut Trace, steps: &[Step]| {
        let found: BTreeSet<Property> = check_all(t, design).into_keys().collect();
        add(&mut classes, class_of(t, steps), found, steps);
    };
    let mut search = search(design, seed, &mut visit);
    search.unreduced(&mut t, &mut Vec::new(), held, budget, n);
    let histories = search.histories;
    (classes, histories)
}

fn agree(design: Design, deps: Deps, seed: &Seed, budget: Budget, n: usize) {
    let (reduced, few) = with_reductions(design, deps, seed, budget, n);
    let (all, many) = without_reductions(design, deps, seed, budget, n);
    let failing = all.values().filter(|f| !f.is_empty()).count();
    println!(
        "{design:?}, {deps:?}, {}, n = {n}: {few} histories for {many}, {} classes, {failing} fail",
        seed.name,
        all.len()
    );
    let missing = all.keys().find(|c| !reduced.contains_key(*c));
    assert!(missing.is_none(), "not searched: {missing:?}");
    let extra = reduced.keys().find(|c| !all.contains_key(*c));
    assert!(extra.is_none(), "not a history: {extra:?}");
    for (class, found) in &all {
        assert_eq!(&reduced[class], found, "{class}");
    }
}

fn on_text(design: Design, n: usize) {
    for seed in SEEDS.iter().filter(|s| s.dag != Dag::Tree) {
        agree(design, Deps::Full, seed, EVERYTHING, n);
    }
}

fn on_trees(design: Design, n: usize) {
    for seed in SEEDS.iter().filter(|s| s.dag == Dag::Tree) {
        agree(design, Deps::Full, seed, EVERYTHING, n);
    }
}

#[test]
fn one_command() {
    for design in [Design::R1, Design::R2]
        .into_iter()
        .chain(Design::CANDIDATES)
    {
        on_text(design, 1);
        on_trees(design, 1);
    }
}

/// One module per design, so that they run in parallel.
macro_rules! two_and_three_commands {
    ($($name:ident: $design:ident, $three:expr;)*) => {$(
        mod $name {
            use super::*;

            #[test]
            #[ignore = "a minute; run in release"]
            fn two_commands_on_text() {
                on_text(Design::$design, 2);
            }

            #[test]
            #[ignore = "minutes; run in release"]
            fn two_commands_on_trees() {
                on_trees(Design::$design, 2);
            }

            /// One seed, with the commands of spike 4.
            #[test]
            #[ignore = "minutes; run in release"]
            fn three_commands() {
                agree(Design::$design, Deps::Full, &SEEDS[$three], SPIKE_4, 3);
            }
        }
    )*};
}

// Seed 0 has two inserts, and seed 2 one delete of two parts. The copies of
// C3 are inserts and take ID ranks too, so it gets the smaller one.
two_and_three_commands! {
    r1: R1, 2;
    r2: R2, 0;
    c1: C1, 0;
    c1_ranges: C1Ranges, 0;
    c1_guarded: C1Guarded, 0;
    c2: C2, 0;
    c3: C3, 2;
    c4: C4, 0;
}

/// The undos of single intents, which only the release tiers have, for the
/// design that runs them: the uncover rule reads which undos came before.
#[test]
#[ignore = "a minute; run in release"]
fn undos_of_single_intents() {
    let undos = Budget {
        person: 0,
        withdraw: 0,
        decline: 0,
        restore: 0,
        ..UNDOS
    };
    agree(Design::C1Guarded, Deps::Full, &SEEDS[1], undos, 4);
    for seed in SEEDS {
        agree(Design::C1Guarded, Deps::Full, seed, UNDOS, 2);
    }
}

/// The two commands that only the added tier has.
#[test]
#[ignore = "a minute; run in release"]
fn undos_of_own_edits_and_refused_control_ops() {
    let added = Budget {
        undo_own: 1,
        decline_control: 1,
        ..EVERYTHING
    };
    for seed in SEEDS {
        agree(Design::C1Guarded, Deps::Full, seed, added, 2);
    }
    let fewer = Budget {
        agent: 0,
        decline: 0,
        restore: 0,
        ..added
    };
    agree(Design::C1Guarded, Deps::Full, &SEEDS[2], fewer, 3);
}

/// The smallest text seeds, so that the default run checks something, also
/// with minimal dependencies.
#[test]
fn two_commands_on_a_small_seed() {
    for design in [Design::R1, Design::R2]
        .into_iter()
        .chain(Design::CANDIDATES)
    {
        for deps in [Deps::Full, Deps::Minimal] {
            agree(design, deps, &SEEDS[2], EVERYTHING, 2);
            if design != Design::C3 {
                agree(design, deps, &SEEDS[5], EVERYTHING, 2);
            }
        }
    }
}
