//! Runs the Loro comparison over the shared fixtures and over generated
//! histories, and prints a Markdown report (work item W5,
//! `docs/work/1a.md`).

use deve_crdt::testkit::{Rng, TextHistoryConfig};
use deve_crdt::text::{ReferenceText, TextReplica, replay};
use deve_loro_diff::diff::{
    Difference, Kind, canonical_labels, compare, coverage, differs_at_delete_base, fmt_history,
    fmt_output, kind_of, loro_differs_from_plain_fugue, renumber, shrink, swap_probe,
};
use deve_loro_diff::fugue::fugue_visible;
use deve_loro_diff::{fixtures, history, loro_visible};
use deve_model::TextEvent;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

/// Differences shrunk per config and kind; the rest are only counted, to
/// bound the run time.
const SHRINK_CAP: usize = 40;

/// The random history shapes, with their fixed seed ranges.
fn configs() -> Vec<(&'static str, TextHistoryConfig, RangeInclusive<u64>)> {
    vec![
        ("default", TextHistoryConfig::default(), 1..=1000),
        (
            "small-ascii",
            TextHistoryConfig {
                replicas: 3,
                steps: 12,
                max_insert: 2,
                max_delete: 2,
                merge_percent: 35,
                delete_percent: 25,
                alphabet: &['a', 'b', 'c'],
            },
            1..=3000,
        ),
        (
            "wide",
            TextHistoryConfig {
                replicas: 5,
                steps: 40,
                max_insert: 4,
                max_delete: 3,
                merge_percent: 25,
                delete_percent: 30,
                ..TextHistoryConfig::default()
            },
            1..=500,
        ),
    ]
}

/// What a set of minimal histories is shrunk for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Target {
    /// Loro differs from FugueMax, keeping the kind.
    FugueMax(Kind),
    /// Loro differs from plain Fugue (unexplained by the Fugue hypothesis).
    PlainFugue,
}

/// One distinct minimal differing history.
struct Minimal {
    target: Target,
    events: Vec<TextEvent>,
    /// Where it was first found.
    first: String,
    /// How many shrunk differences led to it.
    hits: usize,
}

#[derive(Default)]
struct Tally {
    histories: usize,
    events: usize,
    with_concurrent_inserts: usize,
    concurrent_insert_pairs: usize,
    merges: usize,
    fugue_max_ne_plain: usize,
    differing: BTreeMap<Kind, usize>,
    loro_ne_plain: usize,
    shrunk: usize,
}

fn keep(target: Target) -> impl Fn(&[TextEvent]) -> bool {
    move |e: &[TextEvent]| match target {
        Target::FugueMax(kind) => kind_of(e) == Some(kind),
        Target::PlainFugue => loro_differs_from_plain_fugue(e),
    }
}

fn record(
    found: &mut BTreeMap<String, Minimal>,
    events: &[TextEvent],
    target: Target,
    origin: String,
) {
    let min = renumber(&shrink(events, keep(target)));
    // Canonical labels, unless that changed the outcome (it should not:
    // labels never affect order).
    let canon = canonical_labels(&min);
    let min = if keep(target)(&canon) { canon } else { min };
    let key = format!("{target:?}\n{}", fmt_history(&min));
    if let Some(m) = found.get_mut(&key) {
        m.hits += 1;
        return;
    }
    found.insert(
        key,
        Minimal {
            target,
            events: min,
            first: origin,
            hits: 1,
        },
    );
}

fn print_minimal(i: usize, m: &Minimal) {
    println!();
    println!(
        "### {} ({:?}, {} events; first found in {}; {} shrunk histories lead here)",
        i,
        m.target,
        m.events.len(),
        m.first,
        m.hits
    );
    println!();
    println!("```text");
    print!("{}", fmt_history(&m.events));
    let fm = replay::<ReferenceText>(&m.events).expect("valid").visible();
    let pf = fugue_visible(&m.events);
    println!("FugueMax:    {}", fmt_output(&fm));
    println!("plain Fugue: {}", fmt_output(&pf));
    match loro_visible(&m.events) {
        Ok(l) => println!("Loro:        {}", fmt_output(&l)),
        Err(e) => println!("Loro:        error: {e}"),
    }
    println!("```");
    let d: Option<Difference> = compare(&m.events).expect("valid");
    if let Some(d) = d {
        println!();
        println!("- Loro equals plain Fugue: {}.", d.loro == d.plain);
        if let Some(p) = swap_probe(&m.events, &d) {
            println!(
                "- Swap probe on {:?} / {:?}: FugueMax flips {}, Loro flips {}; {}.",
                p.pair.0,
                p.pair.1,
                p.fugue_flips,
                p.loro_flips,
                p.verdict()
            );
        }
        if d.kind == Kind::Content {
            match differs_at_delete_base(&m.events) {
                Some((op, kind)) => println!(
                    "- The parent version of delete {op:?} already differs ({kind:?}): the delete names a position in a version the two order differently."
                ),
                None => println!("- No delete's parent version differs."),
            }
        }
    }
}

fn main() {
    let mut found: BTreeMap<String, Minimal> = BTreeMap::new();

    println!("# Loro 1.18.0 versus FugueMax: tool report");
    println!();
    println!("## Shared fixtures and probes");
    println!();
    let all: Vec<_> = fixtures::fixtures()
        .into_iter()
        .chain(fixtures::probes())
        .collect();
    let mut fixture_diffs = 0;
    let mut fixture_ne_plain = 0;
    for f in &all {
        let d = compare(&f.events).expect("fixture is valid");
        if loro_differs_from_plain_fugue(&f.events) {
            fixture_ne_plain += 1;
            record(
                &mut found,
                &f.events,
                Target::PlainFugue,
                format!("fixture {:?}", f.name),
            );
        }
        match &d {
            None => println!("- same as FugueMax: {}", f.name),
            Some(d) => {
                fixture_diffs += 1;
                println!(
                    "- **{:?}**: {}: FugueMax {}, Loro {}, plain Fugue {}",
                    d.kind,
                    f.name,
                    fmt_output(&d.fugue),
                    fmt_output(&d.loro),
                    fmt_output(&d.plain)
                );
                let target = Target::FugueMax(d.kind);
                record(
                    &mut found,
                    &f.events,
                    target,
                    format!("fixture {:?}", f.name),
                );
            }
        }
    }
    println!();
    println!(
        "{} fixtures and probes compared: {} differ from FugueMax, {} from plain Fugue.",
        all.len(),
        fixture_diffs,
        fixture_ne_plain
    );

    println!();
    println!("## Random histories");
    println!();
    println!(
        "Source: `history::source` (the tool's own generator until W4's `testkit::text_history` lands)."
    );
    println!();
    println!(
        "| config | seeds | events | with concurrent inserts | concurrent insert pairs | merge events | FugueMax ≠ plain Fugue | Loro ≠ FugueMax: Order | Content | LoroFailed | Loro ≠ plain Fugue | shrunk |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut total = Tally::default();
    for (name, cfg, seeds) in configs() {
        let mut t = Tally::default();
        let mut shrunk: BTreeMap<Target, usize> = BTreeMap::new();
        for seed in seeds.clone() {
            let events = history::source(&mut Rng::new(seed), &cfg);
            let c = coverage(&events);
            t.histories += 1;
            t.events += c.events;
            t.merges += c.merges;
            t.concurrent_insert_pairs += c.concurrent_insert_pairs;
            t.with_concurrent_inserts += usize::from(c.concurrent_insert_pairs > 0);
            let fm = replay::<ReferenceText>(&events)
                .expect("generated history is valid")
                .visible();
            t.fugue_max_ne_plain += usize::from(fm != fugue_visible(&events));
            let mut targets = Vec::new();
            if let Some(d) = compare(&events).expect("generated history is valid") {
                *t.differing.entry(d.kind).or_default() += 1;
                targets.push(Target::FugueMax(d.kind));
            }
            if loro_differs_from_plain_fugue(&events) {
                t.loro_ne_plain += 1;
                targets.push(Target::PlainFugue);
            }
            for target in targets {
                let n = shrunk.entry(target).or_default();
                if *n < SHRINK_CAP {
                    *n += 1;
                    t.shrunk += 1;
                    record(&mut found, &events, target, format!("{name} seed {seed}"));
                }
            }
        }
        let k = |kind| t.differing.get(&kind).copied().unwrap_or(0);
        println!(
            "| {name} | {}..={} | {} | {} / {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            seeds.start(),
            seeds.end(),
            t.events,
            t.with_concurrent_inserts,
            t.histories,
            t.concurrent_insert_pairs,
            t.merges,
            t.fugue_max_ne_plain,
            k(Kind::Order),
            k(Kind::Content),
            k(Kind::LoroFailed),
            t.loro_ne_plain,
            t.shrunk
        );
        total.histories += t.histories;
        total.events += t.events;
        total.fugue_max_ne_plain += t.fugue_max_ne_plain;
        total.loro_ne_plain += t.loro_ne_plain;
        for (kind, n) in t.differing {
            *total.differing.entry(kind).or_default() += n;
        }
    }
    println!();
    println!(
        "Total: {} histories, {} events; Loro differs from FugueMax on {}, plain Fugue differs from FugueMax on {}, Loro differs from plain Fugue on {}.",
        total.histories,
        total.events,
        total.differing.values().sum::<usize>(),
        total.fugue_max_ne_plain,
        total.loro_ne_plain
    );
    println!(
        "Up to {SHRINK_CAP} differences per config and target are shrunk; the rest are counted only."
    );

    let mut sorted: Vec<&Minimal> = found.values().collect();
    sorted.sort_by_key(|m| (m.target, m.events.len(), fmt_history(&m.events)));
    println!();
    println!("## Distinct minimal differing histories: {}", sorted.len());
    for (i, m) in sorted.iter().enumerate() {
        print_minimal(i + 1, m);
    }
}
