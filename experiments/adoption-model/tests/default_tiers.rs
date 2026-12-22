//! The default tiers of DESIGN.md §7.

mod deliveries;
mod kernels;

use adoption_model::commands::P;
use adoption_model::findings::{DEFAULT, text, tiers};
use adoption_model::op::Set;
use adoption_model::review::Design;
use adoption_model::search::{Budget, EVERYTHING, SEEDS, SPIKE_4, Search, Step};
use adoption_model::trace::{Deps, Ids, Trace};
use deliveries::every_delivery_agrees;
use std::collections::BTreeMap;

/// `results/default-*.md` is what the model says today. After a change on
/// purpose: `cargo run --release --bin report -- default`.
#[track_caller]
fn is_as_recorded(design: Design, recorded: &str) {
    let now = text(design, "default", &tiers(design, &DEFAULT));
    for (now, then) in now.lines().zip(recorded.lines()) {
        assert_eq!(now, then, "{design:?}");
    }
    assert_eq!(now, recorded, "{design:?}");
}

#[test]
fn the_tiers_end_as_recorded() {
    is_as_recorded(Design::R1, include_str!("../results/default-r1.md"));
    is_as_recorded(Design::R2, include_str!("../results/default-r2.md"));
    is_as_recorded(Design::C1, include_str!("../results/default-C1.md"));
    is_as_recorded(Design::C1Ranges, include_str!("../results/default-C1r.md"));
    is_as_recorded(
        Design::C1Guarded,
        include_str!("../results/default-C1ru.md"),
    );
    is_as_recorded(Design::C2, include_str!("../results/default-C2.md"));
    is_as_recorded(Design::C4, include_str!("../results/default-C4.md"));
}

/// The copies of C3 are inserts and take ID ranks too, so it has about 70
/// times as many histories.
#[test]
#[ignore = "minutes; run in release"]
fn the_tiers_of_c3_end_as_recorded() {
    is_as_recorded(Design::C3, include_str!("../results/default-C3.md"));
}

/// P1(b): in every causal delivery order, for every history of `n` commands.
/// Returns how many histories v1 can express, and how many there are.
fn kernels_agree(design: Design, deps: Deps, budget: Budget, n: usize) -> (usize, usize) {
    let (mut checked, mut all) = (0, 0);
    for seed in SEEDS {
        let mut t = seed.trace(design, deps, Ids::Scripted);
        let held: [Set; 2] = [t.h.all(); 2];
        let mut visit = |t: &mut Trace, _: &[Step]| {
            checked += usize::from(every_delivery_agrees(&t.h).is_some());
            all += 1;
        };
        let mut search = Search {
            design,
            dag: seed.dag,
            editor: P,
            cap: 10_000_000,
            histories: 0,
            refused: BTreeMap::new(),
            visit: &mut visit,
        };
        search.reduced(&mut t, &mut Vec::new(), held, budget, n);
    }
    println!("{design:?}, {deps:?}, n = {n}: {checked} of {all} histories");
    (checked, all)
}

/// C1 with declines of ranges and C3 are apart: v1 has nothing for a decline
/// of a range, nor for an undo that covers copies.
const IN_V1: [Design; 5] = [Design::R1, Design::R2, Design::C1, Design::C2, Design::C4];

#[test]
fn the_v1_kernels_agree_on_every_pair_of_commands() {
    for design in IN_V1 {
        let (checked, all) = kernels_agree(design, Deps::Full, EVERYTHING, 2);
        assert_eq!(checked, all);
    }
    for (design, n) in [
        (Design::C1Ranges, 2),
        (Design::C1Guarded, 2),
        (Design::C3, 1),
    ] {
        let (checked, _) = kernels_agree(design, Deps::Full, EVERYTHING, n);
        assert!(checked > 0);
    }
}

/// The other two tiers, and C3 at `n = 2`.
#[test]
#[ignore = "run in release"]
fn the_v1_kernels_agree_on_the_default_tiers() {
    for deps in [Deps::Full, Deps::Minimal] {
        for design in IN_V1 {
            let (checked, all) = kernels_agree(design, deps, SPIKE_4, 3);
            assert_eq!(checked, all);
        }
        for design in [Design::C1Ranges, Design::C1Guarded] {
            let (checked, _) = kernels_agree(design, deps, SPIKE_4, 3);
            assert!(checked > 0);
        }
        let (checked, _) = kernels_agree(Design::C3, deps, EVERYTHING, 2);
        assert!(checked > 0);
    }
}
