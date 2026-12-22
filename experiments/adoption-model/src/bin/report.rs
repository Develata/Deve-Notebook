//! Prints the results. With `default`, writes those of the default tiers to
//! `results/default-*.md`. With another word, prints the scenarios whose
//! names contain it, in detail.

use adoption_model::cases::CASES;
use adoption_model::findings;
use adoption_model::properties::check_all;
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
    if word == "default" {
        return default_tiers();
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

/// All designs, or those that the arguments after `default` name.
fn default_tiers() {
    let named: Vec<String> = std::env::args().skip(2).collect();
    let all = [Design::R1, Design::R2]
        .into_iter()
        .chain(Design::CANDIDATES);
    let is_wanted = |d: &Design| named.is_empty() || named.iter().any(|n| n == d.name());
    for design in all.filter(is_wanted) {
        let start = std::time::Instant::now();
        let found = findings::default_tiers(design);
        let path = format!("results/default-{}.md", design.name());
        std::fs::write(&path, findings::text(design, &found)).expect("a file");
        println!("{path}: {:.1?}, {:?}", start.elapsed(), found.histories);
    }
}
