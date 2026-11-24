//! A sanity check of the P3 oracle against the 76 frozen fixture rows
//! (`tests/common/fixtures.rs`, spec §F): built with L2's `tests/support/`
//! builders, delivered to the oracle alone, each row must reach its frozen
//! `expected` outcome and `recorded` flag.
//!
//! The oracle derives every outcome from the rows' fields, including the
//! stage 2–4 rows (rules 0 or 2, repository `R2`, `Kind::Reserved`, an
//! `Undo` of `ROOT`, an empty `Revert`, the root as grantee); the
//! `expected` column is read only to compare.

mod common;
mod oracle;
mod support;

use common::fixtures::{FIXTURES, Kind};
use deve_ledger::Response;
use oracle::model::{Copy, Sig, Universe};
use oracle::rng::Rng;
use oracle::run::Run;
use std::collections::{BTreeMap, HashSet};
use support::{World, key, repo};

fn universe() -> Universe {
    let world = World::build();
    let keys: HashSet<_> = ["R", "D1", "K", "S", "D2", "D4"]
        .iter()
        .map(|k| key(k))
        .collect();
    let mut u = Universe::new(repo("R1"), key("R"), keys);
    for f in FIXTURES {
        let s = world.get(f.id);
        let reserved = match f.kind {
            Kind::Reserved { tag } => Some(tag),
            _ => None,
        };
        u.push_signed(
            s.op.clone(),
            reserved,
            s.body.clone(),
            s.id,
            s.signature,
            s.signature,
            f.id,
        );
    }
    u
}

/// Delivers one valid copy of every row in `order` to a rules-1 oracle and
/// returns each row's outcome, spelled as the `expected` column spells it.
fn outcomes(u: &Universe, order: &[usize]) -> BTreeMap<&'static str, (String, bool)> {
    let mut run = Run::new(u, &[1]);
    let mut first: BTreeMap<usize, Response> = BTreeMap::new();
    for &i in order {
        let r = run.deliver(Copy {
            entry: i,
            sig: Sig::First,
        });
        first.insert(i, r);
    }
    let mut out = BTreeMap::new();
    for (i, e) in u.entries.iter().enumerate() {
        let got = match (run.state(&e.id), first[&i]) {
            (Some(s), _) => (s.to_string(), true),
            (None, Response::CopyRefused(deve_ledger::Error::UnsupportedRules(_))) => {
                ("unsupported".to_owned(), false)
            }
            (None, Response::Rejected(err)) => (err.to_string(), false),
            (None, other) => (format!("unexpected response {other}"), false),
        };
        out.insert(e.class, got);
    }
    out
}

#[test]
fn oracle_reproduces_every_frozen_row() {
    let u = universe();
    let table: Vec<usize> = (0..u.entries.len()).collect();
    let mut orders = vec![table.clone(), table.iter().rev().copied().collect()];
    let mut rng = Rng::new(75);
    for _ in 0..20 {
        let mut o = table.clone();
        rng.shuffle(&mut o);
        orders.push(o);
    }
    for (k, order) in orders.iter().enumerate() {
        let got = outcomes(&u, order);
        let mut wrong = Vec::new();
        for f in FIXTURES {
            let (state, recorded) = &got[f.id];
            if state != f.expected || *recorded != f.recorded {
                wrong.push(format!(
                    "{}: oracle {state} (recorded {recorded}), table {} (recorded {})",
                    f.id, f.expected, f.recorded
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "order {k}: the oracle and the frozen table disagree:\n{}",
            wrong.join("\n")
        );
    }
}
