use super::{
    fixture::*,
    run::{Case, measure},
};
use crate::{convert::convert, p2d::distribution, trace::TraceFile};
use anyhow::{Context, Result, ensure};
use deve_core::{
    At,
    diff::{DiffLimits, StopReason, Trace, diff_v1},
};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_ledger::store::ReceiptState;
use deve_model::request::EditInput;
use serde_json::{Value, json};

const SHAPES: [&str; 10] = [
    "precheck", "sparse", "blocks", "snake", "one", "forced_d", "forced_w", "joint", "largest",
    "control",
];
fn pairs(grid: bool, smoke: bool) -> Vec<(u32, u64)> {
    if !grid {
        return vec![(3000, 10_000_000)];
    }
    let (ds, ws) = if smoke {
        ([16, 48, 160], [100, 1_000, 10_000])
    } else {
        ([1000, 3000, 10000], [1_000_000, 10_000_000, 100_000_000])
    };
    ds.into_iter().flat_map(|d| ws.map(|w| (d, w))).collect()
}
pub(super) fn cases(grid: bool, smoke: bool) -> Vec<String> {
    let mut names = Vec::new();
    for (d, w) in pairs(grid, smoke) {
        if grid {
            names.push(format!("shifted-{d}-{w}"));
        }
        for shape in SHAPES {
            // The plain smoke invocation covers the fixed shapes.
            if smoke && grid && shape != "joint" {
                continue;
            }
            if shape.starts_with("forced") && (d, w) != (3000, 10_000_000) {
                continue;
            }
            names.push(format!("{shape}-{d}-{w}"));
        }
    }
    names.push("traces".into());
    names
}

fn evidence(t: &Trace) -> Value {
    json!({"reason":format!("{:?}",t.reason),"d":t.d,"d_stop":t.d_stop,"k_stop":t.k_stop,"W":t.w})
}

// a^n -> b^k a^n c^k. Neither end trims. At d=k+t, diagonal t-k,
// t=0..k-1, down reaches (t,k). The competing right predecessor
// already exhausted a (or is absent at t=0). Thus n-t matches are
// charged afresh. Length difference 2k prevents success in these rounds.
fn shifted(k: usize, w: u64) -> (String, String) {
    let n = (w as usize).div_ceil(k) + k;
    let base = "a".repeat(n);
    let draft = format!("{}{base}{}", "b".repeat(k), "c".repeat(k));
    (base, draft)
}

pub(super) fn run(case: Case) -> Result<Value> {
    if case.name == "traces" {
        return traces(case);
    }
    let mut it = case.name.split('-');
    let shape = it.next().unwrap();
    let mut d = it.next().unwrap().parse::<u32>()?;
    let mut w = it.next().unwrap().parse::<u64>()?;
    if shape == "forced_d" {
        d = 2;
    }
    if shape == "forced_w" {
        w = 2;
    }
    let cap = shape == "shifted" && case.mutant == Some("cap-w");
    let limits = DiffLimits::for_tests(d, w - u64::from(cap));
    let legal = case.size(16_777_216 - 187, 128);
    let large = case.size(16_000_000, 96);
    let replace = |n| ("a".repeat(n), "b".repeat(n));
    let (base, draft) = match shape {
        "shifted" => shifted(case.size(128, 4), w),
        "precheck" => ("a".repeat(case.size(32 << 20, d as usize + 10)), "b".into()),
        "sparse" | "snake" => {
            let mid = "z".repeat(if shape == "sparse" { legal - 2 } else { large });
            (format!("a{mid}b"), format!("c{mid}d"))
        }
        "blocks" => {
            let n = case.size(1_000_000, 24);
            let (a, b) = replace(n);
            (format!("{a}{b}"), format!("{b}{a}"))
        }
        "one" => ("a".into(), "b".repeat(case.size(d as usize + 1, 32))),
        "joint" => replace(large),
        "largest" => replace(legal),
        "control" => replace(case.size(1_600_000, 48)),
        "forced_d" | "forced_w" => replace(12),
        _ => unreachable!(),
    };
    // The command discards Trace. Recompute it separately with the identical
    // Unicode input and limits, before creating the store or timing the command.
    let trace = diff_v1(base.as_str(), &draft, limits)?.trace;
    match shape {
        "shifted" => ensure!(
            trace.w == w && trace.reason == StopReason::WMax,
            "D_max={d} W_max={w}: shifted reached W={} ({:?})",
            trace.w,
            trace.reason
        ),
        "forced_d" => ensure!(trace.reason == StopReason::DMax),
        "forced_w" => ensure!(trace.reason == StopReason::WMax),
        "precheck" => ensure!(trace.reason == StopReason::Precheck),
        _ => {}
    }
    let mut s = Setup::new(case, false)?;
    let b = s.string(&base)?;
    let len = base.len();
    drop(base);
    // C is distinct and hot. The suffix is outside the replaced interval.
    s.text(ins(len, "!"))?;
    let mut h = s.open(case, Some(limits))?;
    h.read(MAIN, &At::Tip)?;
    let cmd = h.edit(b, true, EditInput::Whole(&draft));
    let (r, report) = h.command(cmd)?;
    ensure!(
        r.state == ReceiptState::Committed && report.counts().diff_calls == 1,
        "diff: {:?}",
        r.state
    );
    ensure!(h.e.test_command_reads().fed > 0, "base not replayed");
    let rounds = (u64::from(d) + 1) * (u64::from(d) + 2) / 2;
    // All synthetic cases are ASCII. Both ends differ whenever the
    // middles are materialized, so each byte becomes one four-byte scalar.
    let working = report.diff_working_peak();
    ensure!(
        working.is_some() == (trace.reason != StopReason::Precheck),
        "diff phase coverage disagrees with trace for {shape}"
    );
    let bound = 4 * (w.min(rounds) + (len + draft.len()) as u64);
    let exceeded = working.map(|bytes| bytes as u64 > bound);
    if shape == "shifted" && w == 100_000_000 {
        ensure!(
            exceeded == Some(false),
            "shifted working peak {working:?} missing or exceeds {bound} bytes"
        );
    }
    Ok(
        json!({"shape":shape,"base_bytes":len,"draft_bytes":draft.len(),"D_max":d,"W_max":w,
        "rounds_bytes":4*w.min(rounds),"trace":evidence(&trace),"trace_source":"separate diff_v1",
        "working_peak_bytes":working,"working_bound_bytes":working.map(|_|bound),
        "working_bound_exceeded":exceeded,
        "command":report.value(),"op_count":r.op_count}),
    )
}

fn traces(case: Case) -> Result<Value> {
    let mut dir = std::path::PathBuf::from("traces");
    if !dir.try_exists()? {
        dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    }
    let mut files = Vec::new();
    if dir.try_exists()? {
        for item in std::fs::read_dir(dir)? {
            let path = item?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut inputs = json!({});
    let grid = pairs(case.grid, case.smoke);
    let mut stats: Vec<_> = grid
        .iter()
        .map(|_| (0usize, Vec::new(), super::run::Report::default()))
        .collect();
    let mut samples = 0usize;

    for path in &files {
        let bytes = std::fs::read(path)?;
        inputs[path.file_name().unwrap().to_str().context("trace name")?] =
            json!(crate::b3::sha256::hex(&bytes));
        let mut trace = TraceFile::parse(std::str::from_utf8(&bytes)?)?;
        if case.smoke {
            trace.txns.truncate(3);
        }
        let events = convert(&trace)?.events;
        let mut replica = EgWalkerText::new();
        let mut prev = String::new();
        let mut iter = events.iter().peekable();

        while let Some(event) = iter.next() {
            replica.apply(event)?;
            if iter.peek().is_some_and(|e| e.intent == event.intent) {
                continue;
            }
            let mut next = String::new();
            for (id, offset, len) in replica.visible_runs() {
                next.extend(replica.text_of(id, offset, len).context("trace run")?.1);
            }
            if prev != next {
                for (&(d, w), (fallback, distances, timing)) in grid.iter().zip(&mut stats) {
                    let (answer, report) =
                        measure(|| diff_v1(prev.as_str(), &next, DiffLimits::for_tests(d, w)));
                    timing.merge(&report);
                    let trace = answer?.trace;
                    match trace.reason {
                        StopReason::WMax | StopReason::DMax | StopReason::Precheck => {
                            *fallback += 1
                        }
                        _ => distances.push(u64::from(trace.d.unwrap_or_else(|| {
                            prev.chars().count().abs_diff(next.chars().count()) as u32
                        }))),
                    }
                }
                samples += 1;
            }
            prev = next;
        }
        if !case.smoke {
            ensure!(prev == trace.end_content, "trace replay mismatch: {path:?}");
        }
    }
    let rows: Vec<_> = grid
        .iter()
        .zip(stats)
        .map(|(&(d, w), (fails, ds, timing))| {
            let share = (samples > 0).then(|| fails as f64 / samples as f64);
            json!({"D_max":d,"W_max":w,"edits":samples,"timing":timing.value(),
            "fallbacks":fails,"fallback_share":share,"D":distribution(&ds)})
        })
        .collect();
    Ok(
        json!({"inputs_sha256":inputs,"status":if files.is_empty(){"no traces"}else{"replayed"},
        "pairs":rows}),
    )
}
fn search_stats(case: &Value) -> Result<Value> {
    let search = &case["command"]["phases"]["DiffSearch"];
    let ns = search["exclusive_ns"]
        .as_u64()
        .context("missing search time")?;
    let w = case["trace"]["W"].as_u64().context("missing search work")?;
    ensure!(
        w > 0 && search["calls"] == 1 && case["working_peak_bytes"].is_u64(),
        "expected one measured search for {}",
        case["case"]
    );
    Ok(json!({
        "case":case["case"], "W_reached":w, "stop_reason":case["trace"]["reason"],
        "worst_search_ns":ns, "ns_per_W":ns as f64/w as f64,
        "search_allocator_peak_bytes":search["peak_bytes"],
        "command_allocator_peak_bytes":case["command"]["whole"]["peak_bytes"],
        "working_peak_bytes":case["working_peak_bytes"], "working_bound_bytes":case["working_bound_bytes"],
        "working_bound_exceeded":case["working_bound_exceeded"]
    }))
}

pub(super) fn summary(results: &[Value], grid: bool) -> Result<Value> {
    let traces = results.last().unwrap();
    let mut rows = Vec::new();
    for pair in traces["pairs"].as_array().unwrap() {
        let cases: Vec<_> = results
            .iter()
            .filter(|r| r["D_max"] == pair["D_max"] && r["W_max"] == pair["W_max"])
            .collect();
        let joint = cases
            .iter()
            .filter(|r| matches!(r["shape"].as_str(), Some("joint" | "largest")));
        let peak = if cfg!(target_os = "linux") {
            "VmHWM"
        } else {
            "ru_maxrss"
        };
        let at_limit =
            |c: &Value| c["trace"]["W"] == pair["W_max"] && c["trace"]["reason"] == "WMax";
        ensure!(
            !grid || cases.iter().any(|c| c["shape"] == "shifted" && at_limit(c)),
            "missing WMax search for D={} W={}",
            pair["D_max"],
            pair["W_max"]
        );
        let timed = cases
            .iter()
            .copied()
            .filter(|c| c["command"]["phases"]["DiffSearch"].is_object());
        let time = |c: &&Value| c["command"]["phases"]["DiffSearch"]["exclusive_ns"].as_u64();
        let observed = timed.clone().max_by_key(time).context("no search")?;
        let worst = timed
            .filter(|c| !grid || at_limit(c))
            .max_by_key(time)
            .context("no timed search at W_max")?;
        let mut row = search_stats(worst)?;
        for (key, value) in pair.as_object().unwrap() {
            if key != "timing" {
                row[key] = value.clone();
            }
        }
        row["rounds_bytes"] = worst["rounds_bytes"].clone();
        // A slower D-limited run is still relevant when choosing both limits.
        if observed["case"] != worst["case"] {
            row["slowest_observed"] = search_stats(observed)?;
        }
        row["joint_process_peak"] =
            json!({(peak):joint.clone().filter_map(|r|r[peak].as_u64()).max()});
        row["joint_writer_hold_ns"] = json!(
            joint
                .filter_map(|r| r["command"]["writer_hold_ns"]["max"].as_u64())
                .max()
        );
        rows.push(row);
    }
    Ok(json!(rows))
}
