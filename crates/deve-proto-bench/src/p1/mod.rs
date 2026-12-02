//! Phase 2's P1 (`docs/work/2.md`): a discardable prototype of S1's
//! reachability index, measured on spike 2 and on adversarial inputs. The
//! method is fixed in `docs/research/2026-12-02-p1-reachability.md`.
//!
//! - [`trie`]: the persistent PATRICIA trie of the shared representation;
//! - [`index`]: chain assignment, S, and F's row count;
//! - [`input`]: the inputs;
//! - [`check`]: the correctness checks.
//!
//! `p1 --db <run.redb> --setup <setup.redb> --out <file> [--quick]
//! [--n7]` runs everything and writes the artifact.

pub mod check;
pub mod index;
pub mod input;
pub mod trie;

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use std::collections::HashMap;

use crate::args::Args;
use index::{Choice, Cost, Index, Policy};
use input::{Dag, Input, Kind, Rng};

/// One DAG's share of the cost, summed over both indexes.
#[derive(Default, Clone, Copy)]
struct DagCost {
    ops: u64,
    s_bytes: u64,
    s_rows: u64,
    f_rows: u64,
    multi_parent: u64,
}

impl DagCost {
    fn json(&self) -> Value {
        let n = self.ops.max(1) as f64;
        json!({
            "ops": self.ops,
            "s_bytes_mean": round(self.s_bytes as f64 / n),
            "s_rows_mean": round(self.s_rows as f64 / n),
            "f_rows_mean": round(self.f_rows as f64 / n),
            "ops_with_several_parents": self.multi_parent,
        })
    }
}

/// The cost by kind of DAG, and the documents with the highest S bytes
/// per op among those with at least 1,000 ops.
fn by_dag(per: &HashMap<Dag, DagCost>) -> Value {
    let mut kinds: [(&str, DagCost); 3] = [
        ("repository", DagCost::default()),
        ("tree", DagCost::default()),
        ("documents", DagCost::default()),
    ];
    for (d, c) in per {
        let k = match d {
            Dag::Repo => 0,
            Dag::Tree => 1,
            Dag::Doc(_) => 2,
        };
        let a = &mut kinds[k].1;
        a.ops += c.ops;
        a.s_bytes += c.s_bytes;
        a.s_rows += c.s_rows;
        a.f_rows += c.f_rows;
        a.multi_parent += c.multi_parent;
    }
    let mut docs: Vec<(u32, DagCost)> = per
        .iter()
        .filter_map(|(d, c)| match d {
            Dag::Doc(i) if c.ops >= 1000 => Some((*i, *c)),
            _ => None,
        })
        .collect();
    docs.sort_by(|a, b| {
        let ka = a.1.s_bytes as f64 / a.1.ops as f64;
        let kb = b.1.s_bytes as f64 / b.1.ops as f64;
        kb.total_cmp(&ka).then(a.0.cmp(&b.0))
    });
    let over = per
        .iter()
        .filter(|(d, c)| matches!(d, Dag::Doc(_)) && c.s_bytes > 256 * c.ops)
        .map(|(_, c)| c.ops)
        .collect::<Vec<_>>();
    json!({
        "kinds": kinds.iter().map(|(n, c)| json!({ "kind": n, "cost": c.json() })).collect::<Vec<_>>(),
        "documents_over_256_bytes_per_op": over.len(),
        "ops_in_documents_over_256": over.iter().sum::<u64>(),
        "top_documents_by_s_bytes": docs.iter().take(10).map(|(i, c)| json!({ "doc": i, "cost": c.json() })).collect::<Vec<_>>(),
    })
}

/// Mean and maximum of a series.
#[derive(Clone, Copy, Default)]
struct Agg {
    n: u64,
    sum: u128,
    max: u64,
}

impl Agg {
    fn add(&mut self, x: u64) {
        self.n += 1;
        self.sum += u128::from(x);
        self.max = self.max.max(x);
    }

    fn mean(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            self.sum as f64 / self.n as f64
        }
    }

    fn json(&self) -> Value {
        json!({ "n": self.n, "mean": round(self.mean()), "max": self.max })
    }
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Per-index series over the ops.
#[derive(Default)]
struct Series {
    s_rows: Agg,
    s_bytes: Agg,
    f_rows: Agg,
    f_bytes: Agg,
    steps: Agg,
    allocated: u64,
}

impl Series {
    fn add(&mut self, c: &Cost) {
        self.s_rows.add(u64::from(c.leaves));
        self.s_bytes.add(c.s_bytes());
        self.f_rows.add(u64::from(c.f_rows));
        self.f_bytes.add(c.f_bytes());
        self.steps.add(u64::from(c.steps));
        self.allocated += u64::from(c.allocated);
    }

    fn json(&self) -> Value {
        json!({
            "s_rows": self.s_rows.json(),
            "s_bytes": self.s_bytes.json(),
            "f_rows": self.f_rows.json(),
            "f_bytes": self.f_bytes.json(),
            "build_steps": self.steps.json(),
            "nodes_allocated": self.allocated,
        })
    }
}

/// Counts of ops with several children and several dependencies, kept
/// incrementally.
#[derive(Default)]
struct Shape {
    children: Vec<u32>,
    multi_children: u64,
    multi_deps: u64,
}

impl Shape {
    fn add(&mut self, deps: &[u32]) {
        self.children.push(0);
        if deps.len() > 1 {
            self.multi_deps += 1;
        }
        for &d in deps {
            let c = &mut self.children[d as usize];
            *c += 1;
            if *c == 2 {
                self.multi_children += 1;
            }
        }
    }
}

/// The simulated queries' counters.
#[derive(Default)]
struct QueryStats {
    per_admission: Agg,
    grant_probes: Agg,
    doc_probes: Agg,
    revocation_probes: Agg,
    revert_probes: Agg,
    visits_per_probe: Agg,
    anchors: Vec<Value>,
}

/// Per input, the lookups the anchor checks may execute literally. An
/// anchor whose checks would exceed what is left records the formula's
/// counts instead, marked as not executed.
const ANCHOR_BUDGET: u64 = 800_000_000;

/// Measures `input` under `policy` (method, "Counters" and "Recorded"), and
/// checks `samples` ops against a breadth-first search.
pub fn measure(input: &Input, samples: usize, seed: u64, policy: Policy) -> Result<Value> {
    let t0 = Instant::now();
    let n = input.nodes.len();
    let mut l = Index::with_policy(policy);
    let mut r = Index::with_policy(policy);
    let mut budget = ANCHOR_BUDGET;
    let (mut ls, mut rs) = (Series::default(), Series::default());
    let (mut sum_rows, mut sum_bytes, mut sum_f_rows, mut sum_f_bytes) = (
        Agg::default(),
        Agg::default(),
        Agg::default(),
        Agg::default(),
    );
    let (mut lshape, mut rshape) = (Shape::default(), Shape::default());
    let mut qs = QueryStats::default();
    // Per grant, each revoking chain's first revoking position (ledger index).
    let mut revs: std::collections::HashMap<u32, Vec<(u32, u32)>> = Default::default();
    let checkpoints: Vec<usize> = (1..=10).map(|q| (n * q / 10).max(1)).collect();
    let mut prefixes = Vec::new();
    let mut last_k = (0usize, 0usize, 0usize);
    // Sums at the previous checkpoint: S bytes, S rows, F rows.
    let mut last_sums = (0u128, 0u128, 0u128);
    let mut per_dag: HashMap<Dag, DagCost> = HashMap::new();
    for (i, node) in input.nodes.iter().enumerate() {
        let v = i as u32;
        let deps = node.deps();
        let cl = l.push(&deps, node.parents.len(), Choice::Policy);
        let cr = r.push(&node.parents, node.parents.len(), Choice::Policy);
        ls.add(&cl);
        rs.add(&cr);
        sum_rows.add(u64::from(cl.leaves + cr.leaves));
        sum_bytes.add(cl.s_bytes() + cr.s_bytes());
        sum_f_rows.add(u64::from(cl.f_rows + cr.f_rows));
        sum_f_bytes.add(cl.f_bytes() + cr.f_bytes());
        lshape.add(&deps);
        rshape.add(&node.parents);
        let dc = per_dag.entry(node.dag).or_default();
        dc.ops += 1;
        dc.s_bytes += cl.s_bytes() + cr.s_bytes();
        dc.s_rows += u64::from(cl.leaves + cr.leaves);
        dc.f_rows += u64::from(cl.f_rows + cr.f_rows);
        dc.multi_parent += u64::from(node.parents.len() > 1);

        // The admission's queries, on the ledger index unless noted.
        let mut queries = 0u64;
        let probe = |ix: &mut Index, deps: &[u32], g: u32, agg: &mut Agg, va: &mut Agg| {
            let v0 = ix.arena.visits;
            let (ok, p) = ix.in_past(deps, g);
            agg.add(p);
            if let Some(per) = (ix.arena.visits - v0).checked_div(p) {
                va.add(per);
            }
            ok
        };
        if let Some(g) = node.grant {
            queries += 1;
            if !probe(
                &mut l,
                &deps,
                g,
                &mut qs.grant_probes,
                &mut qs.visits_per_probe,
            ) {
                bail!("{}: op {v}'s grant is not in its past", input.name);
            }
            queries += 1;
            let first = revs.get(&g).cloned().unwrap_or_default();
            let (revoked, p) = l.revoked(&deps, &first);
            qs.revocation_probes.add(p);
            if revoked {
                bail!("{}: op {v}'s grant is revoked in its past", input.name);
            }
        }
        if let Some(m) = node.doc_move {
            queries += 1;
            if !probe(
                &mut l,
                &deps,
                m,
                &mut qs.doc_probes,
                &mut qs.visits_per_probe,
            ) {
                bail!("{}: op {v}'s creating move is not in its past", input.name);
            }
        }
        match &node.kind {
            Kind::Revocation(g) => {
                let e = revs.entry(*g).or_default();
                let (c, p) = (l.chain[i], l.pos[i]);
                match e.iter_mut().find(|x| x.0 == c) {
                    Some(x) => x.1 = x.1.min(p),
                    None => e.push((c, p)),
                }
            }
            Kind::Revert(targets) => {
                for &t in targets {
                    queries += 1;
                    if !probe(
                        &mut r,
                        &node.parents,
                        t,
                        &mut qs.revert_probes,
                        &mut qs.visits_per_probe,
                    ) {
                        bail!(
                            "{}: op {v}'s revert target is not in its replay past",
                            input.name
                        );
                    }
                }
            }
            Kind::Anchor(f) => {
                queries += 2;
                qs.anchors
                    .push(anchor_check(&mut l, &deps, f, &mut budget, &input.name, v)?);
            }
            _ => {}
        }
        qs.per_admission.add(queries);

        if checkpoints.contains(&(i + 1)) && prefixes.len() < 10 {
            let ops = i + 1;
            let (kl, kr) = (l.chains(), r.chains());
            let window = ops - last_k.0;
            prefixes.push(json!({
                "ops": ops,
                "ledger": {
                    "chains": kl,
                    "chains_per_1000_ops": round(kl as f64 * 1000.0 / ops as f64),
                    "new_chains_per_1000_ops_in_window": round((kl - last_k.1) as f64 * 1000.0 / window as f64),
                    "ops_with_several_deps": lshape.multi_deps,
                    "ops_with_several_children": lshape.multi_children,
                },
                "replay": {
                    "chains": kr,
                    "chains_per_1000_ops": round(kr as f64 * 1000.0 / ops as f64),
                    "new_chains_per_1000_ops_in_window": round((kr - last_k.2) as f64 * 1000.0 / window as f64),
                    "ops_with_several_parents": rshape.multi_deps,
                    "ops_with_several_children": rshape.multi_children,
                },
                "s_rows_sum": sum_rows.json(),
                "s_bytes_sum": sum_bytes.json(),
                "f_rows_sum": sum_f_rows.json(),
                "f_bytes_sum": sum_f_bytes.json(),
                "window_mean": {
                    "s_bytes": round((sum_bytes.sum - last_sums.0) as f64 / window as f64),
                    "s_rows": round((sum_rows.sum - last_sums.1) as f64 / window as f64),
                    "f_rows": round((sum_f_rows.sum - last_sums.2) as f64 / window as f64),
                },
            }));
            last_k = (ops, kl, kr);
            last_sums = (sum_bytes.sum, sum_rows.sum, sum_f_rows.sum);
        }
    }
    let build_secs = t0.elapsed().as_secs_f64();
    let oracle = oracle(input, &mut l, &mut r, samples, seed)?;
    let k = l.chains().max(r.chains()) as f64;
    let verdict = json!({
        "rows_mean": round(sum_rows.mean()),
        "rows_mean_limit": 4,
        "bytes_mean": round(sum_bytes.mean()),
        "bytes_mean_limit": 256,
        "rows_max": sum_rows.max,
        "bytes_max": sum_bytes.max,
        "pass": sum_rows.mean() <= 4.0 && sum_bytes.mean() <= 256.0,
    });
    Ok(json!({
        "input": input.name,
        "note": input.note,
        "policy": format!("{policy:?}"),
        "ops": n,
        "ledger": {
            "chains": l.chains(),
            "extensions": l.extensions,
            "series": ls.json(),
        },
        "replay": {
            "chains": r.chains(),
            "extensions": r.extensions,
            "series": rs.json(),
        },
        "sum": {
            "s_rows": sum_rows.json(),
            "s_bytes": sum_bytes.json(),
            "f_rows": sum_f_rows.json(),
            "f_bytes": sum_f_bytes.json(),
        },
        "criterion_s_sum": verdict,
        "by_dag": by_dag(&per_dag),
        "queries": {
            "logical_per_admission": qs.per_admission.json(),
            "grant_probes": qs.grant_probes.json(),
            "creating_move_probes": qs.doc_probes.json(),
            "revocation_probes": qs.revocation_probes.json(),
            "revert_probes": qs.revert_probes.json(),
            "trie_visits_per_probe": qs.visits_per_probe.json(),
            "log2_chains": round(k.log2()),
            "anchors": qs.anchors,
        },
        "prefixes": prefixes,
        "oracle": oracle,
        "seconds": { "build_and_queries": round(build_secs), "total": round(t0.elapsed().as_secs_f64()) },
    }))
}

/// An anchor's checks in D36's order, counted: `NotInPast` by one probe per
/// dependency per frontier op (at most `|F|·d`), then `NotAntichain`
/// literally (`|F|·(|F|−1)` lookups) and by scanning each frontier op's
/// table entries. Each part runs only if its worst case fits in `budget`,
/// which it then spends; a part that does not fit records its formula
/// count, marked as not executed.
fn anchor_check(
    l: &mut Index,
    deps: &[u32],
    f: &[u32],
    budget: &mut u64,
    name: &str,
    v: u32,
) -> Result<Value> {
    let t0 = Instant::now();
    let v0 = l.arena.visits;
    let fsz = f.len() as u64;
    let worst_past = fsz * deps.len() as u64;
    let not_in_past = if worst_past <= *budget {
        let mut probes = 0u64;
        for &x in f {
            let (ok, p) = l.in_past(deps, x);
            probes += p;
            if !ok {
                bail!("{name}: anchor {v}'s frontier op {x} is not in its past");
            }
        }
        *budget -= probes;
        json!({ "executed": true, "probes": probes, "worst_case": worst_past })
    } else {
        json!({ "executed": false, "worst_case": worst_past })
    };
    let literal_count = fsz * fsz.saturating_sub(1);
    let literal = if literal_count <= *budget {
        for &b in f {
            for &a in f {
                if a != b && l.lookup(b, l.chain[a as usize]) >= i64::from(l.pos[a as usize]) {
                    bail!("{name}: anchor {v}'s frontier is not an antichain");
                }
            }
        }
        *budget -= literal_count;
        json!({ "executed": true, "lookups": literal_count })
    } else {
        json!({ "executed": false, "lookups_by_formula": literal_count })
    };
    // The entry scan: two frontier ops on one chain are comparable; else,
    // each op's table entries are matched against the frontier's chains.
    let scan_count: u64 = f
        .iter()
        .map(|&b| u64::from(l.arena.size(l.trie[b as usize])))
        .sum();
    let scan = if scan_count <= *budget {
        let (antichain, scanned) = l.antichain_by_scan(f);
        if !antichain {
            bail!("{name}: anchor {v}'s frontier is not an antichain (scan)");
        }
        *budget -= scanned;
        json!({ "executed": true, "entries": scanned })
    } else {
        json!({ "executed": false, "entries": scan_count })
    };
    Ok(json!({
        "op": v,
        "frontier": f.len(),
        "deps": deps.len(),
        "not_in_past": not_in_past,
        "not_antichain_literal": literal,
        "not_antichain_entry_scan": scan,
        "trie_visits": l.arena.visits - v0,
        "seconds": round(t0.elapsed().as_secs_f64()),
    }))
}

/// Checks `samples` ops, evenly spaced, against a breadth-first search of
/// their past: every chain's table entry with the prefix invariant, in both
/// indexes, and membership of random ops.
fn oracle(input: &Input, l: &mut Index, r: &mut Index, samples: usize, seed: u64) -> Result<Value> {
    let n = input.nodes.len();
    if n == 0 || samples == 0 {
        return Ok(json!({ "samples": 0 }));
    }
    let mut rng = Rng(seed);
    let mut stamp = vec![0u32; n];
    let mut epoch = 0u32;
    let (mut lookups, mut members, mut failures) = (0u64, 0u64, 0u64);
    let visits = (l.arena.visits, r.arena.visits);
    let picks: Vec<usize> = (0..samples.min(n))
        .map(|j| {
            ((j as u64 * n as u64) / samples.min(n) as u64) as usize
                + (n / samples.min(n)).saturating_sub(1)
        })
        .map(|x| x.min(n - 1))
        .collect();
    for &v in &picks {
        for (ix, ledger) in [(&mut *l, true), (&mut *r, false)] {
            epoch += 1;
            let deps_of = |x: usize| -> Vec<u32> {
                if ledger {
                    input.nodes[x].deps()
                } else {
                    input.nodes[x].parents.clone()
                }
            };
            // Inclusive past.
            let mut stack = vec![v as u32];
            let mut past = Vec::new();
            while let Some(x) = stack.pop() {
                if stamp[x as usize] == epoch {
                    continue;
                }
                stamp[x as usize] = epoch;
                past.push(x);
                stack.extend(deps_of(x as usize));
            }
            let k = ix.chains();
            let mut max = vec![-1i64; k];
            let mut count = vec![0i64; k];
            for &x in &past {
                let c = ix.chain[x as usize] as usize;
                max[c] = max[c].max(i64::from(ix.pos[x as usize]));
                count[c] += 1;
            }
            for c in 0..k {
                lookups += 1;
                if ix.lookup(v as u32, c as u32) != max[c] || count[c] != max[c] + 1 {
                    failures += 1;
                }
            }
            let deps = deps_of(v);
            for _ in 0..64 {
                let g = if rng.below(2) == 0 && past.len() > 1 {
                    past[1 + rng.below(past.len() as u64 - 1) as usize]
                } else {
                    rng.below(n as u64) as u32
                };
                let truth = g as usize != v && stamp[g as usize] == epoch;
                members += 1;
                if ix.in_past(&deps, g).0 != truth {
                    failures += 1;
                }
            }
        }
    }
    l.arena.visits = visits.0;
    r.arena.visits = visits.1;
    if failures > 0 {
        bail!("{}: {failures} disagreements with the search", input.name);
    }
    Ok(json!({
        "samples": picks.len(),
        "table_entries_compared": lookups,
        "membership_compared": members,
        "failures": failures,
    }))
}

fn tally(t: &check::Tally) -> Value {
    json!({
        "dags": t.dags,
        "assignments": t.assignments,
        "table_lookups": t.lookups,
        "membership": t.membership,
        "revocations": t.revocations,
        "anchors": t.anchors,
        "failures": t.failures,
    })
}

/// The correctness checks of the method, with every mutant.
fn checks(quick: bool, n7: bool) -> Result<Value> {
    let threads = std::thread::available_parallelism().map_or(4, |x| x.get());
    let mut out = serde_json::Map::new();
    let t0 = Instant::now();
    let max_full = if quick { 4 } else { 5 };
    for n in 1..=max_full {
        let t = check::exhaustive(n, true, check::Variant::Correct, threads);
        if t.failures > 0 {
            bail!("exhaustive n={n}: {} failures", t.failures);
        }
        out.insert(format!("exhaustive_n{n}_all_queries"), tally(&t));
    }
    if !quick {
        let t = check::exhaustive(6, false, check::Variant::Correct, threads);
        if t.failures > 0 {
            bail!("exhaustive n=6: {} failures", t.failures);
        }
        out.insert("exhaustive_n6_table_and_membership".into(), tally(&t));
    }
    if n7 {
        let t = check::exhaustive(7, false, check::Variant::Correct, threads);
        if t.failures > 0 {
            bail!("exhaustive n=7: {} failures", t.failures);
        }
        out.insert("exhaustive_n7_table_and_membership".into(), tally(&t));
    }
    let trials = if quick { 500 } else { 20_000 };
    let t = check::random_histories(trials, 0x5eed_2026_1202, check::Variant::Correct);
    if t.failures > 0 {
        bail!("random histories: {} failures", t.failures);
    }
    out.insert("random_two_kind_histories".into(), tally(&t));
    let mut mutants = serde_json::Map::new();
    for m in check::Variant::MUTANTS {
        let ex = check::exhaustive(max_full, true, m, threads);
        let rnd = check::random_histories(trials.min(2000), 0x0bad_5eed, m);
        let caught = ex.failures > 0 || rnd.failures > 0;
        if !caught {
            bail!("mutant {m:?} was not caught");
        }
        mutants.insert(
            format!("{m:?}"),
            json!({
                "caught": caught,
                "exhaustive_failures": ex.failures,
                "exhaustive_n": max_full,
                "random_failures": rnd.failures,
            }),
        );
    }
    out.insert("mutants".into(), Value::Object(mutants));
    out.insert("seconds".into(), json!(round(t0.elapsed().as_secs_f64())));
    Ok(Value::Object(out))
}

/// `deve-proto-bench p1 ...`.
pub fn cmd(args: &[String]) -> Result<()> {
    let a = Args::parse(args, &["quick", "n7", "checks-only"])?;
    let quick = a.switch("quick");
    let out = PathBuf::from(a.get("out").context("--out <file>")?);
    if out.exists() {
        bail!("{} exists", out.display());
    }
    let samples: usize = a.num("samples", if quick { 20 } else { 300 })?;
    let mut doc = serde_json::Map::new();
    doc.insert(
        "schema".into(),
        json!("deve-proto-bench/p1-reachability/v1"),
    );
    doc.insert(
        "method".into(),
        json!("docs/research/2026-12-02-p1-reachability.md, Method"),
    );
    doc.insert(
        "build_commit".into(),
        json!(option_env!("DEVE_BUILD_COMMIT")),
    );
    doc.insert(
        "command".into(),
        json!(format!("deve-proto-bench p1 {}", args.join(" "))),
    );
    eprintln!("[p1] correctness checks");
    doc.insert("checks".into(), checks(quick, a.switch("n7"))?);
    let mut results = Vec::new();
    if !a.switch("checks-only") {
        let mut run = |inp: &Input| -> Result<()> {
            for policy in [Policy::Method, Policy::OwnDagOnly] {
                eprintln!(
                    "[p1] measuring {} ({} ops), {policy:?}",
                    inp.name,
                    inp.nodes.len()
                );
                let s = if inp.name.starts_with("I6") {
                    0
                } else {
                    samples
                };
                let m = measure(inp, s, 0x5eed_00c1, policy)?;
                eprintln!(
                    "[p1]   S rows {} bytes {} (sum, mean); F rows {}; {} s",
                    m["sum"]["s_rows"]["mean"],
                    m["sum"]["s_bytes"]["mean"],
                    m["sum"]["f_rows"]["mean"],
                    m["seconds"]["total"]
                );
                results.push(m);
            }
            Ok(())
        };
        if let (Some(db), Some(setup)) = (a.get("db"), a.get("setup")) {
            eprintln!("[p1] reading spike 2");
            let s2 = input::Spike2::read(db.as_ref(), setup.as_ref())?;
            doc.insert(
                "spike2".into(),
                json!({ "ops": s2.len(), "setup_ops": s2.setup_ops() }),
            );
            let inter = s2.interleaved(0x5eed_0001)?;
            run(&s2.log_blocked()?)?;
            drop(s2);
            run(&inter)?;
            run(&input::i1_anchors(&inter)?)?;
            run(&input::i2_periodic(&inter, 10_000)?)?;
            run(&input::i3_concurrent(&inter)?)?;
            run(&input::i4_cross_doc(&inter, 10, 0x5eed_0004)?)?;
        }
        let gov = if quick { 2_000 } else { 100_000 };
        run(&input::i5_governance_chain(gov)?)?;
        let sizes: &[usize] = if quick {
            &[8, 64, 512]
        } else {
            &[8, 64, 512, 4096, 10_000]
        };
        for &d in sizes {
            run(&input::i6_anchor(d, 3)?)?;
        }
    }
    doc.insert("inputs".into(), Value::Array(results));
    let text = serde_json::to_string_pretty(&Value::Object(doc))?;
    std::fs::write(&out, text + "\n").with_context(|| format!("writing {}", out.display()))?;
    eprintln!("[p1] wrote {}", out.display());
    Ok(())
}
