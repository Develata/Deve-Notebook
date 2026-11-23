//! The frozen fixture rows (`tests/common/fixtures.rs`) are well-formed:
//! unique IDs, every reference resolves to a row or a reserved symbol, every
//! intent is numbered, and the counts match `docs/work/1b-b5.md` §F.

mod common;

use common::fixtures::{Child, FIXTURES, INTENTS, Kind, Target};
use std::collections::{BTreeMap, BTreeSet};

const NODE_SYMBOLS: &[&str] = &["ROOT", "TRASH", "zz"];

#[test]
fn ids_are_unique_and_75() {
    let ids: BTreeSet<_> = FIXTURES.iter().map(|f| f.id).collect();
    assert_eq!(ids.len(), FIXTURES.len());
    assert_eq!(FIXTURES.len(), 75);
}

#[test]
fn every_reference_resolves() {
    let ids: BTreeSet<_> = FIXTURES.iter().map(|f| f.id).collect();
    let row = |n: &str| assert!(ids.contains(n), "unknown fixture {n}");
    let node = |n: &str| {
        assert!(
            ids.contains(n) || NODE_SYMBOLS.contains(&n),
            "unknown node {n}"
        )
    };
    for f in FIXTURES {
        f.parents.iter().chain(f.auth_deps).for_each(|n| row(n));
        if let Some(g) = f.grant {
            row(g);
        }
        if let Target::Doc(d) = f.target {
            node(d);
        }
        match &f.kind {
            Kind::Move { child, parent, .. } => {
                if let Child::Existing(c) = child {
                    node(c);
                }
                node(parent);
            }
            Kind::Revert { targets } => targets.iter().for_each(|n| row(n)),
            Kind::Anchor { frontier, .. } => frontier.iter().for_each(|n| row(n)),
            Kind::Revocation { grant, .. } => row(grant),
            _ => {}
        }
    }
}

#[test]
fn every_intent_is_numbered_once() {
    let numbers: BTreeMap<_, _> = INTENTS.iter().copied().collect();
    assert_eq!(numbers.len(), INTENTS.len(), "duplicate intent name");
    let values: BTreeSet<_> = INTENTS.iter().map(|(_, n)| *n).collect();
    assert_eq!(values, (1..=INTENTS.len() as u64).collect());
    for f in FIXTURES {
        assert!(
            numbers.contains_key(f.intent),
            "intent {} not numbered",
            f.intent
        );
        if let Kind::Undo { intent, .. } = f.kind {
            assert!(
                numbers.contains_key(intent),
                "undo target {intent} not numbered"
            );
        }
    }
}

#[test]
fn outcome_counts_match_the_spec_table() {
    let count = |e: &str| FIXTURES.iter().filter(|f| f.expected == e).count();
    assert_eq!(count("admitted"), 36);
    assert_eq!(count("parked"), 6);
    assert_eq!(count("unsupported"), 2);
    let unrecorded = FIXTURES
        .iter()
        .filter(|f| !f.recorded && f.expected != "unsupported")
        .count();
    assert_eq!(unrecorded, 6);
}
