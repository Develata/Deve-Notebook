use super::{
    fixture::*,
    run::{Case, Report, measure},
};
use crate::p2d::a3::a3;
use anyhow::{Context, Result, ensure};
use deve_core::{At, Scope};
use deve_ledger::store::{ViewBatchCounts, ViewReplay};
use deve_model::request::EditInput;
use serde_json::{Value, json};

fn check_view(source: &str, work: ViewBatchCounts, batches: u64, fed: u64) -> Result<()> {
    ensure!(
        (work.completed, work.fed) == (batches, fed),
        "A3 {source} coverage: {work:?}, expected {batches} batches and {fed} events"
    );
    ensure!(
        (work.predicates, work.judgments, work.past_walk_steps) == (0, 0, 0),
        "A3 {source} history validity: {work:?}"
    );
    Ok(())
}

fn view_counts(counts: ViewBatchCounts) -> Value {
    json!({
        "completed": counts.completed,
        "fed": counts.fed,
        "predicates": counts.predicates,
        "judgments": counts.judgments,
        "past_walk_steps": counts.past_walk_steps,
        "stored_cover_steps": counts.stored_cover_steps
    })
}

// Log rows over the measured appends: the judging replica's scan and feed, the
// command's, the read's. Derived before any run, as follows, and never adjusted
// to one. A change needs its reason in docs/work/2-p5.md.
//
// Append i, from 0 with the warm-up included, starts on a text log of r = n + i
// rows, one for each op, and leaves r + 1. The tree log is one row.
//
// - cold (budget 0): nothing is kept but the MAIN tree, which the budget exempts.
//   The judging replica and the command's view each replay the r rows, and the
//   read after the commit replays r + 1.
// - stale (no budget limit, the publication after each commit skipped): the
//   judging replica stays and replays nothing. The command trusts no view of
//   the cache, whose commit is not the last, so it loads the text and the tree,
//   r + 1. The read after the commit finds the text's entry one version behind
//   and replays the text alone, r + 1.
//
// The measured appends are i = w, …, w + c - 1, so with S = Σ (n + i)
// = c·n + c·w + c(c - 1)/2 the sums are S or S + c. At c = 1,000 and w = 100,
// S = 1,000·n + 599,500. Warm replays nothing.
const PINS: [(&str, [u64; 6]); 6] = [
    (
        "cold-1000",
        [
            1_599_500, 1_599_500, 1_599_500, 1_599_500, 1_600_500, 1_600_500,
        ],
    ),
    (
        "cold-10000",
        [
            10_599_500, 10_599_500, 10_599_500, 10_599_500, 10_600_500, 10_600_500,
        ],
    ),
    (
        "cold-100000",
        [
            100_599_500,
            100_599_500,
            100_599_500,
            100_599_500,
            100_600_500,
            100_600_500,
        ],
    ),
    (
        "stale-1000",
        [0, 0, 1_600_500, 1_600_500, 1_600_500, 1_600_500],
    ),
    (
        "stale-10000",
        [0, 0, 10_600_500, 10_600_500, 10_600_500, 10_600_500],
    ),
    (
        "stale-100000",
        [0, 0, 100_600_500, 100_600_500, 100_600_500, 100_600_500],
    ),
];

fn derived(mode: &str, n: u64, warmup: u64, count: u64) -> [u64; 6] {
    let rows = count * n + count * warmup + count * (count - 1) / 2;
    let more = rows + count;
    match mode {
        "cold" => [rows, rows, rows, rows, more, more],
        "stale" => [0, 0, more, more, more, more],
        _ => [0; 6],
    }
}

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
    // The fixture is ready. Include the first cache fill in the validity
    // gate even though the append totals start after warm-up.
    s.store.take_a3_counters();
    s.store.set_a3_counting(true);
    let mut h = s.open(case, None)?;
    let scope = Scope::Document(h.doc);
    let mut timings = Report::default();
    let mut reads = Report::default();
    let mut totals = [0; 6];
    let mut checks = [0u64; 8];
    let mut views = ViewReplay::default();
    let (mut hot, mut hits, mut stale) = (0, 0, 0);
    h.read(MAIN, &At::Tip)?;
    {
        let initial = h.e.test_take_a3_counters();
        let v = h.e.take_view_work();
        let seen = initial.view_replay;
        ensure!(
            crate::p2d::a3::violations(&initial) == [0; 8],
            "A3 initial judging gate"
        );
        ensure!(
            v.loads > 0 && v.fed >= n as u64,
            "missing initial history: {v:?}"
        );
        check_view("read_load", seen.read_load, v.loads, v.fed)?;
        check_view("command_load", seen.command_load, 0, 0)?;
        check_view("view_update", seen.view_update, 0, 0)?;
    }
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

        // The saved snapshot contributes to the counters, but only the
        // tip read belongs in the read latency and allocation window.
        let mut old_proof = false;
        if mode == "warm" && i == 0 && case.mutant == Some("warmup-read") {
            h.read(MAIN, &saved)?;
        }
        if mode == "stale" {
            h.read(MAIN, &saved)?;
            if case.mutant == Some("drop-stale") && i + 1 == warmup + count {
                // A cold load does the same scan but has no stale proof.
                h.e.rebuild_derived()?;
            }
            if let Some((_, proof, _)) = h.e.test_cache_state(MAIN, scope) {
                ensure!(proof == [old].into(), "entry already advanced");
                old_proof = true;
            }
        }
        let (answer, read) = measure(|| h.read(MAIN, &At::Tip));
        answer?;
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
        // Check even the warm-up, including the first saved-snapshot read.
        // Positive coverage comes from independent command/cache accounting.
        let work = c.view_replay;
        check_view(
            "command_load",
            work.command_load,
            after.materializations - before.materializations,
            fed,
        )?;
        check_view("read_load", work.read_load, v.loads, v.fed)?;
        let updated = u64::from(mode == "warm");
        ensure!(v.updates == updated, "unexpected view updates: {v:?}");
        check_view("view_update", work.view_update, v.updates, updated)?;
        if i < warmup {
            continue;
        }
        views.command_load += work.command_load;
        views.read_load += work.read_load;
        views.view_update += work.view_update;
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
    // A smoke has other sizes, so it checks the derivation itself.
    let mut pin = derived(mode, n as u64, warmup as u64, count as u64);
    if !case.smoke && mode != "warm" {
        let row = PINS.iter().find(|(name, _)| *name == case.name);
        pin = row.context("no pin")?.1;
    }
    if case.mutant == Some("wrong-pin") && mode == "stale" {
        pin[5] += 1;
    }
    ensure!(pin == totals, "A3 counts {totals:?}, pinned {pin:?}");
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
            "view_replay":{"command_load":view_counts(views.command_load),
                "read_load":view_counts(views.read_load),"view_update":view_counts(views.view_update)},
            "mode":mode,"history":n,"warmup":warmup,"appends":count,"hot_hits":hot,"view_hits":hits,
        "stale_loads":stale,"judge_rows":totals[0],"trusted_replay":totals[1],"command_scanned":totals[2],"command_fed":totals[3],
        "view_scanned":totals[4],"view_fed":totals[5],"pin":pin,
        "commands":timings.value(),"reads":reads.value()}),
    )
}

#[test]
fn pins_are_the_derived_counts() {
    let full: Vec<_> = cases(false)
        .into_iter()
        .filter(|name| !name.starts_with("warm"))
        .collect();
    assert_eq!(full, PINS.map(|(name, _)| name));
    for (name, pin) in PINS {
        let (mode, n) = name.split_once('-').unwrap();
        let n: u64 = n.parse().unwrap();
        assert_eq!(pin, derived(mode, n, 100, 1000), "{name}");
        // The closed form against the sum it stands for.
        let rows: u64 = (100..1100).map(|i| n + i).sum();
        assert_eq!(pin[4], rows + 1000, "{name}");
    }
}
