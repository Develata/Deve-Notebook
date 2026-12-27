//! Project the successful child reports onto the P5-7 external contracts.
//! Large phase reports stay in cases. References are JSON Pointers into the same JSON document.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn by_case(cases: &[Value], select: impl Fn(&Value) -> Value) -> Value {
    cases
        .iter()
        .map(|c| (c["case"].as_str().unwrap().to_owned(), select(c)))
        .collect()
}

fn maximum(cases: &[Value], field: &str) -> Result<u64> {
    let mut max = 0;
    for c in cases {
        max = max.max(
            c[field]
                .as_u64()
                .with_context(|| format!("missing {field}"))?,
        );
    }
    Ok(max)
}

// Select only the workload windows. In particular the isolated trace replay,
// tree copy control and calibration replicas are outside the command contract.
fn command_peak(scenario: &str, c: &Value) -> Result<u64> {
    let windows: &[&str] = match (scenario, c["case"].as_str()) {
        ("charge", _) if c.get("nodes").is_some() => {
            &["/move", "/invisible_move", "/undo", "/rollback/trial"]
        }
        ("charge", _) => &["/commit"],
        ("hidden_order", _) => &["/refusal", "/merge"],
        ("diff", _) => &["/command"],
        ("peaks", Some("tree_restore")) => &["/trial"],
        ("peaks", Some("delete")) => &[
            "/delete/command",
            "/delete/receipt/reads",
            "/undo/command",
            "/undo/receipt/reads",
            "/redo/command",
            "/redo/receipt/reads",
            "/cold/load",
        ],
        ("peaks", _) => &["/command", "/receipt/reads"],
        _ => unreachable!(),
    };
    let mut max = 0;
    for path in windows {
        let peak = c
            .pointer(path)
            .and_then(|r| r["whole"]["peak_bytes"].as_u64())
            .with_context(|| format!("missing {} window {path}", c["case"]))?;
        max = max.max(peak);
    }
    ensure!(max > 0, "no command peak for {}", c["case"]);
    Ok(max)
}

pub(super) fn summarize(out: &mut Value, scenario: &str, cases: &[Value]) -> Result<()> {
    ensure!(!cases.is_empty(), "empty workload");
    let cache = &cases[0]["cache"];
    out["cache_config"] = json!({
        "redb_bytes":cache["redb_bytes"], "os_page_cache":cache["os_page_cache"],
        "shadow_oracle":cache["shadow_oracle"], "a3_counting":cache["a3_counting"],
    });
    out["budget_config"] = by_case(cases, |c| {
        let cache = &c["cache"];
        json!({"replica_budget":cache["replica_budget"], "view_budget":cache["view_budget"],
               "main_tree_exempt":cache["main_tree_exempt"]})
    });
    out["allocator_run_peak_including_setup"] = json!(maximum(cases, "allocator_run_peak_bytes")?);
    if matches!(scenario, "peaks" | "diff" | "hidden_order" | "charge") {
        let mut max = 0;
        for c in cases.iter().filter(|c| c["case"] != "traces") {
            let peak = command_peak(scenario, c)?;
            if scenario == "charge" {
                out["allocation_peaks"][c["case"].as_str().unwrap()] = json!(peak);
            }
            max = max.max(peak);
        }
        if scenario != "charge" {
            out["allocator_peak"] = json!(max);
        }
    }
    if matches!(scenario, "peaks" | "diff" | "keystroke" | "nv1" | "covers") {
        let source = if cfg!(target_os = "macos") {
            "ru_maxrss"
        } else {
            "VmHWM"
        };
        out["vmhwm"] = json!({"source":source, "bytes":maximum(cases, source)?});
    }
    // A child returns success only after all its scenario assertions pass.
    if matches!(scenario, "a3" | "peaks" | "diff" | "covers") {
        out["correctness"] = json!({"checks_passed":true, "cases_checked":cases.len()});
    }

    let trials = cases.len() as u64;
    let (description, unit, samples) = match scenario {
        "keystroke" | "nv1" => {
            let c = &cases[0];
            out["cache_config"]["judging_budget"] = cache["replica_budget"].clone();
            out["cache_config"]["view_budget"] = cache["view_budget"].clone();
            out["latency"] = c["latency"].clone();
            out["phase_timings"] = c["phase_timings"].clone();
            out["allocator_run_peak_scope"] = json!(
                "The measured process alone. Corpus setup ran in another process, so this peak does not include it."
            );
            out["cache_config"]["scope"] =
                json!("Run configuration only. Product defaults are separate.");
            super::nv1::baseline(out, c)?;
            for field in ["counts", "refusals", "diff", "staleness"] {
                out[field] = c[field].clone();
            }
            if scenario == "nv1" {
                out["phase_scope"] = c["phase_scope"].clone();
                (
                    "Spike 2 scheduled to command return and engine call alone",
                    "committed stale window command",
                    c["samples"].as_u64().context("missing stale count")?,
                )
            } else {
                out["references"] =
                    json!({"p95_ns":16_000_000,"memory_bytes":600_000_000,"binding":false});
                (
                    "Spike 2 from scheduled keystroke to viewer update",
                    "window keystroke",
                    c["samples"].as_u64().context("missing key count")?,
                )
            }
        }
        "a3" => {
            let appends = a3(out, cases);
            (
                "Warm, cold and deliberately stale appends followed by view reads",
                "append after warmup",
                appends,
            )
        }
        "charge" => {
            charge(out, cases);
            (
                "Calibrate hot and control-heavy replicas, branch updates and resident MAIN tree rollback",
                "isolated case",
                trials,
            )
        }
        "peaks" => {
            let restore = cases
                .iter()
                .find(|c| c["case"] == "tree_restore")
                .context("missing tree_restore")?;
            out["tree_rebuild_time"] = restore["trial"]["phases"]["TreeRebuild"]["ns"].clone();
            (
                "Commands through receipt delivery and detail paging, delete/undo/redo and failed Move restore",
                "isolated case",
                trials,
            )
        }
        "diff" => {
            let samples = diff(out, cases)?;
            (
                "Whole-draft diff v1, joint pressure, forced limits and available trace edits",
                "command or replayed edit per limit pair",
                samples,
            )
        }
        "hidden_order" => {
            // Evidence recorded before D93 times the hidden-order query,
            // which no longer exists: it is not read as a list's time.
            for c in cases {
                for mode in ["refusal", "merge"] {
                    ensure!(
                        c[mode]["phases"].get("OrderInSlot").is_none(),
                        "{}: recorded under the phase OrderInSlot, from before D93",
                        c["case"]
                    );
                }
            }
            out["timings"] = by_case(cases, |c| {
                let times = |r: &Value| {
                    json!({"command_ns":r["whole"]["ns"],
                    "since_ns":r["phases"]["Since"]["ns"], "named_ns":r["phases"]["SinceNamed"]["ns"]})
                };
                json!({"refusal":times(&c["refusal"]), "merge":times(&c["merge"])})
            });
            (
                "Refusal and merge with one hidden target; the list from the empty prefix (whole) or from one inside the base (tail)",
                "list since the base",
                // Each child asserts one list in each of its two commands.
                2 * trials,
            )
        }
        "covers" => (
            "D114. One intent undone repeatedly, in a line or on sibling branches. Reopen the tree or load one text after reopen.",
            "replica load",
            trials,
        ),
        "tables" => {
            let c = &cases[0];
            out["table_bytes"] = c["derived_bytes"].clone();
            out["pages_written"] = json!({"append":c["append_writes"]["pages_written"], "rebuild":c["writes"]["pages_written"]});
            out["rebuild_time"] = c["rebuild"]["whole"]["ns"].clone();
            (
                "Signed history, one append and a derived-table rebuild with answer comparison",
                "rebuild",
                trials,
            )
        }
        _ => unreachable!(),
    };
    out["samples"] = json!(samples);
    out["workload"] = json!({"description":description, "scale":out["scale"], "sample_unit":unit,
        "cases":cases.iter().map(|c| &c["case"]).collect::<Vec<_>>()});
    Ok(())
}

fn a3(out: &mut Value, cases: &[Value]) -> u64 {
    let sizes: BTreeSet<_> = cases
        .iter()
        .map(|c| c["history"].as_u64().unwrap())
        .collect();
    out["history_sizes"] = json!(sizes);
    out["counters"] = by_case(cases, |c| {
        json!({
            "view_replay":c["view_replay"],
            "violations":c["violations"], "hot_hits":c["hot_hits"], "view_hits":c["view_hits"],
            "stale_loads":c["stale_loads"], "judge_rows":c["judge_rows"], "trusted_replay":c["trusted_replay"],
            "command_scanned":c["command_scanned"], "command_fed":c["command_fed"],
            "view_scanned":c["view_scanned"], "view_fed":c["view_fed"]
        })
    });
    out["append_times"] = by_case(cases, |c| c["commands"]["elapsed_ns"].clone());
    out["verdict"] = json!("PASS");
    cases.iter().map(|c| c["appends"].as_u64().unwrap()).sum()
}

fn charge(out: &mut Value, cases: &[Value]) {
    let mut charges = json!({});
    let mut trees = json!({});
    let mut joint = json!({});
    for c in cases {
        let name = c["case"].as_str().unwrap();
        if c.get("nodes").is_some() {
            trees[name] = json!({"nodes":c["nodes"], "main":c["main"], "judging":c["judging"], "two_map_bytes":c["two_map_bytes"]});
            joint[name] = c["rollback"]["trial"]["whole"]["peak_bytes"].clone();
        } else {
            charges[name] = json!({"judging":c["judging"], "views":c["views"], "split":c["split"]});
        }
    }
    out["cache_charges"] = charges;
    out["tree_sizes"] = trees;
    out["joint_peak"] = joint;
    out["update_timings"] = by_case(cases, |c| {
        if c.get("nodes").is_some() {
            json!({"move":c["move"]["whole"]["ns"], "invisible_move":c["invisible_move"]["whole"]["ns"],
            "undo":c["undo"]["whole"]["ns"], "rollback":c["rollback"]["trial"]["whole"]["ns"]})
        } else {
            json!({"commit":c["commit"]["whole"]["ns"]})
        }
    });
}

fn diff(out: &mut Value, cases: &[Value]) -> Result<u64> {
    let grid = out["grid"].as_bool().context("missing diff grid flag")?;
    out["candidates"] = super::diff::summary(cases, grid)?;
    let mut traces = json!({});
    let mut phases = json!({});
    let mut samples = 0;
    for (i, c) in cases.iter().enumerate() {
        let name = c["case"].as_str().unwrap();
        if name == "traces" {
            out["trace_replays"] = c["replays"].clone();
            out["correctness"]["trace_end_content"] = json!("/trace_replays");
            let replays = c["replays"]
                .as_object()
                .context("missing replay evidence")?;
            let count = |basis: &str| replays.values().filter(|v| v["basis"] == basis).count();
            out["correctness"]["exact_replays"] = json!(count("end-content"));
            out["correctness"]["timing_only"] = json!(count("timing-only"));
            for pair in c["pairs"].as_array().unwrap() {
                samples += pair["edits"].as_u64().unwrap();
            }
            // Each pair has its own trace statistics and timing report.
            traces[name] = json!(format!("/cases/{i}/pairs"));
            phases[name] = traces[name].clone();
        } else {
            samples += 1;
            traces[name] = c["trace"].clone();
            phases[name] = json!(format!("/cases/{i}/command/phases"));
        }
    }
    out["diff_trace"] = traces;
    out["phase_timings"] = phases;
    Ok(samples)
}
