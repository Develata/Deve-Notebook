//! Trials for Phase 3. Each prints what it saw; `RESULTS.md` holds the reading.

mod held;
mod swap;
mod sys;
mod watch;

use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = || PathBuf::from(args.get(1).expect("a directory"));
    match args.first().map(String::as_str) {
        Some("swap") => swap::run(&dir()),
        Some("names") => swap::names(&dir()),
        Some("lower") => swap::lower(&dir()),
        Some("held") => held::run(&dir()),
        Some("hold") => held::holder(&dir(), &args[2]),
        Some("watch") => watch::run(&dir(), &args[2], args.get(3).map(String::as_str)),
        Some("exchange") => sys::exchange(&dir(), &PathBuf::from(&args[2])),
        Some("burst") => watch::burst(&dir(), args[2].parse().expect("a count")),
        _ => {
            eprintln!(
                "projection-trials swap|names|lower|held DIR\n\
                 projection-trials watch DIR native|poll|poll-hash [FILE]\n\
                 projection-trials exchange A B\n\
                 projection-trials burst DIR COUNT"
            );
            std::process::exit(2);
        }
    }
}
