//! Prints the results. With a word, the scenarios whose names contain it, in
//! detail.

use adoption_model::cases::CASES;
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
    for case in CASES.iter().filter(|c| c.name.contains(&word)) {
        println!("\n## {}", case.name);
        for design in Design::CANDIDATES {
            for ids in [Ids::Rising, Ids::Falling] {
                let deps = Deps::Minimal;
                let mut scene = (case.run)(Setting { design, deps, ids });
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
