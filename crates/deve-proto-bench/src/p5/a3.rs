use super::{
    fixture::*,
    run::{Case, Report, measure},
};
use crate::p2d::a3::a3;
use anyhow::{Context, Result, ensure};
use deve_core::{At, Scope};
use deve_model::request::EditInput;
use serde_json::{Value, json};

// (case, judge scan/feed, command scan/feed, read scan/feed). Populate on S1.
const PINS: &[(&str, [u64; 6])] = &[];

pub(super) fn cases(smoke: bool) -> Vec<String> {
    let sizes = if smoke {
        [3, 5, 8]
    } else {
        [1000, 10000, 100000]
    };
    ["warm", "cold", "stale"]
        .into_iter()
        .flat_map(|mode| sizes.map(|n| format!("{mode}-{n}")))
        .collect()
}
pub(super) fn run(case: Case) -> Result<Value> {
    let (mode, n) = case.name.split_once('-').unwrap();
    let n = n.parse::<usize>()?;
    let (warmup, count) = (case.size(100, 1), case.size(1000, 3));
    let mut s = Setup::new(case, true)?;
    s.store.set_a3_counting(false);
    let mut head = s.history(n)?;
    s.flush()?;
    s.store.set_a3_counting(true);
    let mut h = s.open(case, None)?;
    let scope = Scope::Document(h.doc);
    let mut timings = Report::default();
    let mut reads = Report::default();
    let mut totals = [0; 6];
    let mut checks = [0u64; 8];
    let (mut hot, mut hits, mut stale) = (0, 0, 0);
    h.read(MAIN, &At::Tip)?;
    // Reuse one fixed B. Retaining 1,000 different fixed replicas would dwarf the workload.
    let saved = At::Frontier([head].into());
    for i in 0..warmup + count {
        let len = n + i;
        h.e.test_take_a3_counters();
        h.e.take_view_work();
        let before = h.e.test_command_reads();
        let old = head;
        if mode == "stale" {
            // A missed publication keeps a live, provably old entry. A fixed
            // snapshot alone would leave the live entry advanced.
            h.e.test_skip_next_commit_info();
        }
        let cmd = h.edit(head, false, EditInput::Splices(vec![splice(len, 0, "x")]));
        let (id, report) = h.committed(cmd)?;
        head = id;
        let after = h.e.test_command_reads();

        let (answer, read) = measure(|| -> Result<bool> {
            let mut old_proof = false;
            if mode == "warm" && i == 0 && case.mutant == Some("warmup-read") {
                // First fixed snapshot is cold. The measured appends stay warm.
                h.read(MAIN, &saved)?;
            }
            if mode == "stale" {
                h.read(MAIN, &saved)?;
                if case.mutant == Some("drop-stale") && i + 1 == warmup + count {
                    // Drop the live entry before the final tip read. A cold
                    // load does the same scan but has no stale proof.
                    h.e.rebuild_derived()?;
                }
                if let Some((_, proof, _)) = h.e.test_cache_state(MAIN, scope) {
                    ensure!(proof == [old].into(), "entry already advanced");
                    old_proof = true;
                }
            }
            h.read(MAIN, &At::Tip)?;
            Ok(old_proof)
        });
        let old_proof = answer?;
        let c = h.e.test_take_a3_counters();
        let v = h.e.take_view_work();
        if mode == "stale" && i < warmup {
            ensure!(old_proof, "no stale live entry during warmup");
        }
        if mode == "stale" && i >= warmup {
            // ViewWork counts cold and stale materializations together.
            // Only a tip load with a witnessed old proof is a stale load.
            if old_proof {
                stale += v.loads;
            }
            let measured = i + 1 - warmup;
            ensure!(
                stale == measured as u64,
                "stale loads {stale} != measured appends {measured}"
            );
        }
        let scan = after.scanned - before.scanned;
        let fed = after.fed - before.fed;
        let rows = len as u64;
        let cold = mode == "cold";
        let expected = if cold { rows } else { 0 };
        if mode == "warm" {
            ensure!(
                case.mutant != Some("forced-cold") || c.trusted_replay > 0,
                "mutant failed to exercise replay"
            );
            ensure!(
                c.trusted_replay == 0
                    && c.replica_load_frames == 0
                    && v.scanned == 0
                    && scan == 0
                    && report.counts().load_frame == 0,
                "warm replay/log read at append {i} (warmup={warmup})"
            );
        }
        for (total, value) in checks.iter_mut().zip(crate::p2d::a3::violations(&c)) {
            *total += value;
        }
        a3(&c, expected, c.hot_hits).context("A3 judging gate")?;
        ensure!(c.judgments.len() == 1, "expected one judgment");
        if i < warmup {
            continue;
        }
        if mode == "warm" {
            ensure!(c.hot_hits >= 1 && v.hits >= 1, "missing warm cache hit");
        } else if cold {
            ensure!(
                (scan, fed) == (rows, rows)
                    && v.loads == 1
                    && (v.scanned, v.fed) == (rows + 1, rows + 1),
                "cold size: {scan}/{fed} {v:?}"
            );
        } else if mode == "stale" {
            ensure!(
                v.loads == 1 && v.hits == 1 && (v.scanned, v.fed) == (rows + 1, rows + 1),
                "stale size: {v:?}"
            );
            ensure!(
                (scan, fed) == (rows + 1, rows + 1),
                "stale command scan/feed {scan}/{fed}"
            );
        }
        hot += c.hot_hits;
        hits += v.hits;
        for (total, value) in totals.iter_mut().zip([
            c.replica_load_frames,
            c.trusted_replay,
            scan,
            fed,
            v.scanned,
            v.fed,
        ]) {
            *total += value;
        }
        timings.merge(&report);
        reads.merge(&read);
    }
    if let Some((_, expected)) = PINS.iter().find(|(name, _)| *name == case.name) {
        ensure!(*expected == totals, "A3 pin mismatch");
    }
    let [
        stage_reruns,
        walk_visits,
        stored_row_predicates,
        kernel_replay,
        kernel_past_walk_steps,
        kernel_judgments,
        judgment_kernel_walk_steps,
        judgment_kernel_oracle_steps,
    ] = checks;
    Ok(
        json!({"violations":{"stage_reruns":stage_reruns,"walk_visits":walk_visits,
            "stored_row_predicates":stored_row_predicates,"kernel_replay":kernel_replay,
            "kernel_past_walk_steps":kernel_past_walk_steps,"kernel_judgments":kernel_judgments,
            "judgment_kernel_walk_steps":judgment_kernel_walk_steps,"judgment_kernel_oracle_steps":judgment_kernel_oracle_steps},
            "mode":mode,"history":n,"warmup":warmup,"appends":count,"hot_hits":hot,"view_hits":hits,
        "stale_loads":stale,"judge_rows":totals[0],"trusted_replay":totals[1],"command_scanned":totals[2],"command_fed":totals[3],
        "view_scanned":totals[4],"view_fed":totals[5],"pin":(case.pin&&mode!="warm").then_some(totals),
        "commands":timings.value(),"reads":reads.value()}),
    )
}
