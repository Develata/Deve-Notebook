//! **P3, arrival order** (`docs/work/1b-b5.md`, "Tests and acceptance";
//! L3.5 of `docs/work/1b-b5-impl.md`): the binding test of §A.7's
//! order-independence claim, within the replica limits.
//!
//! For generated histories (`oracle::history`) and many delivery orders
//! each, the ledger and the oracle (`oracle::run`) receive the same copies.
//! After **every** delivery the test checks:
//!
//! - the exact `Response`;
//! - the whole `Snapshot`: every stored op's state, reason, kept signature
//!   and retained level, no held document, every DAG's kernel output, and
//!   the supported versions;
//! - `ops()` in arrival order, each `OpId` once, agreeing with `state()`,
//!   `kept_signature()` and the snapshot;
//! - that a refused or duplicate copy left the snapshot unchanged, and
//!   that an upgrade changed only the supported set.
//!
//! Orders of one configuration class end in the same states and kernel
//! outputs; only the kept signatures may differ, by which valid copy came
//! first.
//!
//! The default run (4 shards, 40 histories, 12 orders each, about 38,000
//! deliveries) takes seconds in debug; `p3_heavy` (ignored) runs 240 more
//! histories with 30 orders each. `p3_coverage` prints what the default run
//! exercises (`-- --nocapture`) and asserts every outcome class occurs.

mod oracle;

use deve_ledger::{Descriptor, Ledger, OpSnapshot, Response, Snapshot, State, public_key};
use deve_model::{OpId, Payload};
use oracle::history::{self, Config, History};
use oracle::model::{Copy, Sig, Universe};
use oracle::run::Run;
use std::collections::{BTreeMap, HashSet};

/// Random steps after the bootstrap.
const STEPS: usize = 44;
/// Histories in the default run.
const HISTORIES: u64 = 40;
/// Orders per history in the default run.
const ORDERS: u64 = 12;

fn ledger(config: Config) -> Ledger {
    let d = Descriptor {
        root_key: public_key(&history::ROOT_SEED),
        nonce: history::NONCE,
    };
    let mut l = Ledger::new(history::pinned(), &d, &[1]).expect("the descriptor hashes to the pin");
    if config == Config::Simulated {
        l.upgrade_simulated(&[2]).expect("simulated rules 2");
    }
    l
}

fn versions(config: Config) -> &'static [u16] {
    match config {
        Config::Simulated => &[1, 2],
        Config::Default | Config::Upgrade { .. } => &[1],
    }
}

fn short(s: &OpSnapshot) -> String {
    format!(
        "{} (level {:?}, signature {:02x}{:02x}…)",
        s.state, s.level, s.signature[0], s.signature[1]
    )
}

/// The first difference between the ledger's snapshot and the oracle's.
fn diff(actual: &Snapshot, predicted: &Snapshot) -> String {
    for (id, p) in &predicted.ops {
        match actual.ops.get(id) {
            None => return format!("{id:?}: oracle {}, not stored by the ledger", short(p)),
            Some(a) if a != p => {
                return format!("{id:?}: ledger {}, oracle {}", short(a), short(p));
            }
            _ => {}
        }
    }
    for (id, a) in &actual.ops {
        if !predicted.ops.contains_key(id) {
            return format!("{id:?}: ledger {}, not stored by the oracle", short(a));
        }
    }
    if actual.held != predicted.held {
        return format!(
            "held: ledger {:?}, oracle {:?}",
            actual.held, predicted.held
        );
    }
    if actual.docs != predicted.docs {
        return format!(
            "documents: ledger {:?}, oracle {:?}",
            actual.docs, predicted.docs
        );
    }
    if actual.tree != predicted.tree {
        return format!(
            "tree: ledger {:?}, oracle {:?}",
            actual.tree, predicted.tree
        );
    }
    format!(
        "supported: ledger {:?}, oracle {:?}",
        actual.supported, predicted.supported
    )
}

/// Counts of what the runs exercised.
#[derive(Default)]
struct Stats {
    deliveries: usize,
    responses: BTreeMap<String, usize>,
    /// Final states by generator class, summed over orders.
    finals: BTreeMap<(&'static str, String), usize>,
    /// Ops generated, by class (each history counted once).
    generated: BTreeMap<&'static str, usize>,
    /// Admitted ops whose grant has an admitted revocation concurrent with
    /// them: neither is in the other's ledger past (§B.4, "Concurrent
    /// revocation is accepted").
    concurrent_revocations: usize,
    /// Stored ops whose kept signature is the second valid one.
    second_kept: usize,
    /// Valid copies of a stored op with another signature than the kept one.
    other_valid_duplicates: usize,
}

impl Stats {
    fn delivery(&mut self, u: &Universe, c: Copy, kept: Option<[u8; 64]>, r: &Response) {
        let e = &u.entries[c.entry];
        if matches!(r, Response::Duplicate(_))
            && matches!(c.sig, Sig::First | Sig::Second)
            && kept != Some(e.signature(c.sig))
        {
            self.other_valid_duplicates += 1;
        }
        self.deliveries += 1;
        *self.responses.entry(r.to_string()).or_default() += 1;
    }

    fn finish(&mut self, u: &Universe, run: &Run<'_>) {
        for id in run.arrival() {
            let e = u.get(id).expect("stored ops are in the universe");
            let state = run.state(id).expect("stored");
            *self.finals.entry((e.class, state.to_string())).or_default() += 1;
            if run.kept(id) == Some(e.second) && e.second != e.first {
                self.second_kept += 1;
            }
            let Some(g) = e.op.grant else { continue };
            if state != State::Admitted {
                continue;
            }
            let lp = u.ledger_past(id);
            let concurrent = run.arrival().iter().any(|r| {
                run.state(r) == Some(State::Admitted)
                    && matches!(&u.op(r).payload, Payload::Revocation(rv) if rv.grant == g)
                    && !lp.contains(r)
                    && !u.ledger_past(r).contains(id)
            });
            if concurrent {
                self.concurrent_revocations += 1;
            }
        }
    }
}

/// One order of one history through the ledger and the oracle. Returns the
/// configuration class and the final snapshot with signatures blanked.
fn check_order(h: &History, k: u64, stats: &mut Stats) -> (u8, Snapshot) {
    let order = h.order(k);
    let u = &h.universe;
    let mut l = ledger(order.config);
    let mut run = Run::new(u, versions(order.config));
    let mut before = l.snapshot();
    let n = order.copies.len();
    for step in 0..=n {
        if let Config::Upgrade { after } = order.config
            && step == after
        {
            l.upgrade_simulated(&[2]).expect("simulated rules 2");
            run.upgrade(&[2]);
            let upgraded = l.snapshot();
            let mut expected = before.clone();
            expected.supported = vec![1, 2];
            assert!(
                upgraded == expected,
                "history {} order {k}: an upgrade changes only the supported set: {}",
                h.seed,
                diff(&upgraded, &expected)
            );
            before = upgraded;
        }
        if step == n {
            break;
        }
        let c = order.copies[step];
        let e = &u.entries[c.entry];
        let ctx = || {
            format!(
                "history {} order {k} ({:?}) delivery {step}: {:?} copy of {} {:?}",
                h.seed, order.config, c.sig, e.class, e.id
            )
        };
        let kept = run.kept(&e.id);
        let expected = run.deliver(c);
        let actual = l.deliver(&u.frame(c));
        assert_eq!(actual, expected, "{}: response", ctx());
        let snap = l.snapshot();
        let predicted = run.snapshot();
        assert!(snap == predicted, "{}: {}", ctx(), diff(&snap, &predicted));
        let ops: Vec<(OpId, State)> = l.ops().collect();
        let ids: Vec<OpId> = ops.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, run.arrival(), "{}: arrival order", ctx());
        let distinct: HashSet<&OpId> = ids.iter().collect();
        assert_eq!(distinct.len(), ids.len(), "{}: an OpId listed twice", ctx());
        for (id, s) in &ops {
            assert_eq!(l.state(id), Some(*s), "{}: state() of {id:?}", ctx());
            assert_eq!(snap.ops[id].state, *s, "{}: snapshot of {id:?}", ctx());
            assert_eq!(
                l.kept_signature(id).copied(),
                run.kept(id),
                "{}: kept signature of {id:?}",
                ctx()
            );
        }
        if !matches!(expected, Response::New(_)) {
            assert!(
                snap == before,
                "{}: a refused or duplicate copy changed the ledger",
                ctx()
            );
        }
        stats.delivery(u, c, kept, &expected);
        before = snap;
    }
    stats.finish(u, &run);
    for op in before.ops.values_mut() {
        op.signature = [0; 64];
    }
    (order.config.class(), before)
}

/// Every order of one history, and the cross-order comparison.
fn check_history(seed: u64, orders: u64, stats: &mut Stats) {
    let h = history::history(seed, STEPS);
    let mut finals: BTreeMap<u8, (u64, Snapshot)> = BTreeMap::new();
    for k in 0..orders {
        let (class, last) = check_order(&h, k, stats);
        match finals.get(&class) {
            None => {
                finals.insert(class, (k, last));
            }
            Some((k0, first)) => assert!(
                *first == last,
                "history {seed}: orders {k0} and {k} end differently: {}",
                diff(&last, first)
            ),
        }
    }
}

fn shard(i: u64, shards: u64) {
    let mut stats = Stats::default();
    let mut seed = i;
    while seed < HISTORIES {
        check_history(seed, ORDERS, &mut stats);
        seed += shards;
    }
    assert!(stats.deliveries > 0);
}

#[test]
fn p3_shard_0() {
    shard(0, 4);
}

#[test]
fn p3_shard_1() {
    shard(1, 4);
}

#[test]
fn p3_shard_2() {
    shard(2, 4);
}

#[test]
fn p3_shard_3() {
    shard(3, 4);
}

/// The heavier run: `cargo test --test p3_arrival_order -- --ignored`.
#[test]
#[ignore = "heavy: 240 histories with 30 orders each"]
fn p3_heavy() {
    let mut stats = Stats::default();
    for seed in 1000..1240 {
        check_history(seed, 30, &mut stats);
    }
    println!("p3_heavy: {} deliveries", stats.deliveries);
}

/// An order through the oracle alone, for [`p3_coverage`].
fn oracle_only(h: &History, k: u64, stats: &mut Stats) {
    let order = h.order(k);
    let u = &h.universe;
    let mut run = Run::new(u, versions(order.config));
    for (step, c) in order.copies.iter().enumerate() {
        if let Config::Upgrade { after } = order.config
            && step == after
        {
            run.upgrade(&[2]);
        }
        let kept = run.kept(&u.entries[c.entry].id);
        let r = run.deliver(*c);
        stats.delivery(u, *c, kept, &r);
    }
    stats.finish(u, &run);
}

/// What the default run exercises, from the oracle alone (the shards show
/// the ledger agrees with it after every delivery): every outcome class,
/// every response kind, and the targeted recipes.
#[test]
fn p3_coverage() {
    let mut stats = Stats::default();
    for seed in 0..HISTORIES {
        let h = history::history(seed, STEPS);
        for e in &h.universe.entries {
            *stats.generated.entry(e.class).or_default() += 1;
        }
        for k in 0..ORDERS {
            oracle_only(&h, k, &mut stats);
        }
    }
    let mut by_state: BTreeMap<&str, usize> = BTreeMap::new();
    for ((_, state), n) in &stats.finals {
        *by_state.entry(state.as_str()).or_default() += n;
    }
    println!("deliveries: {}", stats.deliveries);
    println!("ops generated, by class ({HISTORIES} histories):");
    for (c, n) in &stats.generated {
        println!("  {c}: {n}");
    }
    println!("responses:");
    for (r, n) in &stats.responses {
        println!("  {r}: {n}");
    }
    println!("final states of stored ops, summed over {ORDERS} orders per history:");
    for (s, n) in &by_state {
        println!("  {s}: {n}");
    }
    println!("final states by class:");
    for ((class, state), n) in &stats.finals {
        println!("  {class} -> {state}: {n}");
    }
    println!(
        "recipes: admitted under a concurrent revocation {}, second signature kept {}, \
         valid duplicates with another signature {}",
        stats.concurrent_revocations, stats.second_kept, stats.other_valid_duplicates
    );
    for s in [
        "admitted",
        "parked",
        "DependsOnRejected",
        "RulesVersionRegression",
        "WrongParentDag",
        "BranchViolation",
        "UnknownDocument",
        "InvalidRevert",
        "InvalidRevocation",
        "InvalidAnchor:NotInPast",
        "InvalidAnchor:NotAntichain",
        "InvalidAnchor:NotVisible",
        "Unauthorized:RootOnly",
        "Unauthorized:RootCannotWrite",
        "Unauthorized:GrantNotInPast",
        "Unauthorized:NotAGrant",
        "Unauthorized:SignerMismatch",
        "Unauthorized:AuthorNotGranted",
        "Unauthorized:BranchNotGranted",
        "Unauthorized:CapabilityNotGranted",
        "Unauthorized:Revoked",
        "OutOfRange",
        "EmptyUndo",
        "UnknownNode",
        "NotADirectory",
    ] {
        assert!(
            by_state.get(s).copied().unwrap_or(0) > 0,
            "no final state {s}"
        );
    }
    for r in [
        "new:admitted",
        "new:parked",
        "new:DependsOnRejected",
        "duplicate:admitted",
        "duplicate:parked",
        "duplicate:DependsOnRejected",
        "copy-refused:BadSignature",
        "copy-refused:UnsupportedRules",
        "copy-refused:Malformed{framing}",
        "rejected:Malformed{rules}",
        "rejected:WrongRepository",
        "rejected:ReservedKind",
        "rejected:Malformed{signer}",
        "rejected:InvalidRevert",
        "rejected:Malformed{undo-target}",
        "rejected:EmptyOperation",
        "rejected:InvalidName",
        "rejected:ReservedNode",
        "rejected:Malformed{combination}",
        "rejected:Malformed{deps}",
        "rejected:Malformed{grantee}",
        "rejected:Malformed{authors}",
        "rejected:Malformed{scope}",
        "rejected:Malformed{caps}",
        "rejected:Malformed{anchor-name}",
    ] {
        assert!(
            stats.responses.get(r).copied().unwrap_or(0) > 0,
            "no response {r}"
        );
    }
    for (class, state) in [
        ("revert", "admitted"),
        ("revert-ledger-past-only", "InvalidRevert"),
        ("anchor-not-antichain", "InvalidAnchor:NotAntichain"),
        ("dependent-of-unstored-and-rejected", "DependsOnRejected"),
        ("dependent-of-unstored", "parked"),
        ("text-branch-violation", "BranchViolation"),
        ("text-doc-unlinked", "UnknownDocument"),
    ] {
        let n = stats
            .finals
            .get(&(class, state.to_owned()))
            .copied()
            .unwrap_or(0);
        assert!(n > 0, "no {class} op ending {state}");
    }
    for class in ["ghost", "ghost-forged"] {
        assert!(
            stats.generated.get(class).copied().unwrap_or(0) > 0,
            "no {class} op"
        );
    }
    assert!(stats.concurrent_revocations > 0);
    assert!(stats.second_kept > 0);
    assert!(stats.other_valid_duplicates > 0);
}
