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
fn pairs(grid: bool) -> Vec<(u32, u64)> {
    if !grid {
        return vec![(3000, 10_000_000)];
    }
    [1000, 3000, 10000]
        .into_iter()
        .flat_map(|d| [1_000_000, 10_000_000, 100_000_000].map(|w| (d, w)))
        .collect()
}
pub(super) fn cases(grid: bool, smoke: bool) -> Vec<String> {
    let mut names = Vec::new();
    for (d, w) in pairs(grid) {
        for shape in SHAPES {
            // The separate smoke invocation without --grid covers all shapes.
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
    let limits = DiffLimits::for_tests(d, w);
    let legal = case.size(16_777_216 - 187, 128);
    let large = case.size(16_000_000, 96);
    let replace = |n| ("a".repeat(n), "b".repeat(n));
    let (base, draft) = match shape {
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
    Ok(
        json!({"shape":shape,"base_bytes":len,"draft_bytes":draft.len(),"D_max":d,"W_max":w,
        "rounds_bytes":4*w.min(rounds),"trace":evidence(&trace),"trace_source":"separate diff_v1",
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
    let grid = pairs(case.grid);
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
pub(super) fn summary(results: &[Value]) -> Value {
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
        let mut row = pair.clone();
        row.as_object_mut().unwrap().remove("timing");
        row["rounds_bytes"] = cases[0]["rounds_bytes"].clone();
        row["worst_search_ns"] = json!(
            cases
                .iter()
                .filter_map(|r| r["command"]["phases"]["DiffSearch"]["exclusive_ns"].as_u64())
                .max()
        );
        row["joint_process_peak"] =
            json!({(peak):joint.clone().filter_map(|r|r[peak].as_u64()).max()});
        row["joint_writer_hold_ns"] = json!(
            joint
                .filter_map(|r| r["command"]["writer_hold_ns"]["max"].as_u64())
                .max()
        );
        rows.push(row);
    }
    json!(rows)
}
