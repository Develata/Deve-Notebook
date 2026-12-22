//! The candidates in the scenarios of DESIGN.md §6.

mod deliveries;
mod kernels;

use adoption_model::cases::CASES;
use adoption_model::results;
use adoption_model::review::Design;
use adoption_model::scenarios::Setting;
use deliveries::every_delivery_agrees;

/// `results/scenarios.md` is what the model says today. After a change on
/// purpose: `cargo run --bin report`, into that file.
#[test]
fn the_scenarios_end_as_recorded() {
    let recorded = include_str!("../results/scenarios.md");
    let now = results::scenarios();
    for (now, then) in now.lines().zip(recorded.lines()) {
        assert_eq!(now, then);
    }
    assert_eq!(now, recorded);
}

/// P1(b), wherever v1 can say what the history says.
#[test]
fn the_v1_kernels_agree_in_every_delivery_order() {
    for design in Design::CANDIDATES {
        let (mut checked, mut delivered) = (0, 0);
        for case in CASES {
            for setting in Setting::all(design) {
                let scene = (case.run)(setting);
                if let Some(ops) = every_delivery_agrees(&scene.t.h) {
                    checked += 1;
                    delivered += ops;
                }
            }
        }
        let all = CASES.len() * 4;
        println!("{design:?}: {checked} of {all} histories, {delivered} deliveries");
        let expected = match design {
            Design::C1 | Design::C2 | Design::C4 => checked == all,
            // A decline of a range, an undo that covers copies: no v1 equal.
            _ => checked > 0,
        };
        assert!(expected, "{design:?}: {checked} of {all}");
    }
}
