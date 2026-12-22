//! Prints the results. With `default`, writes those of the default tiers to
//! `results/default-*.md`, and with `release` or `own` those of the release
//! tiers.
//! With `alarms` or `clause`, compares two interference detectors, with
//! `unapproved` the wordings of a report, and with `refusals` two forms of
//! refusing a control op. With another word, prints the scenarios whose names
//! contain it, in detail.

use adoption_model::cases::CASES;
use adoption_model::findings::{self, DEFAULT, OWN, RELEASE, Tier};
use adoption_model::properties::check_all;
use adoption_model::refusals;
use adoption_model::results;
use adoption_model::review::Design;
use adoption_model::scenarios::Setting;
use adoption_model::story::story;
use adoption_model::trace::{Deps, Ids};

fn main() {
    let Some(word) = std::env::args().nth(1) else {
        print!("{}", results::scenarios());
        return;
    };
    match word.as_str() {
        "default" => return tiers(&word, &DEFAULT, None),
        // One design and its control. DESIGN.md §7 says why only these.
        "release" => return tiers(&word, &RELEASE, Some([Design::C1Guarded, Design::C1Ranges])),
        "own" => return tiers(&word, &OWN, Some([Design::C1Guarded, Design::C1Ranges])),
        "clause" => {
            let text = findings::clause_text(Design::C1Guarded, &RELEASE);
            std::fs::write("results/detector-clause.md", text).expect("a file");
            return;
        }
        "unapproved" => {
            let designs = [Design::C1Ranges, Design::C1Guarded];
            let text = findings::unapproved_text(designs, &RELEASE);
            std::fs::write("results/unapproved-text.md", text).expect("a file");
            return;
        }
        "refusals" => {
            std::fs::write("results/control-refusals.md", refusals::text()).expect("a file");
            return;
        }
        "alarms" => {
            let text = findings::alarms_text(&DEFAULT);
            std::fs::write("results/false-alarms.md", text).expect("a file");
            return;
        }
        _ => {}
    }
    for case in CASES.iter().filter(|c| c.name.contains(&word)) {
        println!("\n## {}", case.name);
        for design in Design::CANDIDATES {
            for ids in [Ids::Rising, Ids::Falling] {
                let deps = Deps::Minimal;
                let mut scene = (case.run)(Setting::new(design, deps, ids));
                println!("{design:?} {ids:?}: {}", scene.texts.join(" / "));
                for line in story(&scene.t) {
                    println!("    {line}");
                }
                for (property, detail) in check_all(&mut scene.t, design) {
                    println!("    {property:?} {detail}");
                }
            }
        }
    }
}

/// Writes `results/<which>-*.md` for all designs, for `only` two of them, or
/// for those that the arguments after `which` name.
fn tiers(which: &str, tiers: &[Tier], only: Option<[Design; 2]>) {
    let named: Vec<String> = std::env::args().skip(2).collect();
    let all = [Design::R1, Design::R2]
        .into_iter()
        .chain(Design::CANDIDATES);
    let is_named = |d: &Design| named.is_empty() || named.iter().any(|n| n == d.name());
    let is_wanted = |d: &Design| is_named(d) && only.is_none_or(|o| o.contains(d));
    for design in all.filter(is_wanted) {
        let start = std::time::Instant::now();
        let found = findings::tiers(design, tiers);
        let path = format!("results/{which}-{}.md", design.name());
        std::fs::write(&path, findings::text(design, which, &found)).expect("a file");
        println!("{path}: {:.1?}, {:?}", start.elapsed(), found.histories);
    }
}
