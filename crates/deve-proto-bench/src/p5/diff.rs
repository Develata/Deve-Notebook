use super::{
    fixture::*,
    run::{Case, measure},
};
use crate::{
    args::Args, b3::sha256, convert::convert, p2d::distribution, spike2::harness::TRACE_PINS,
    trace::TraceFile,
};
use anyhow::{Context, Result, ensure};
use deve_core::{
    At,
    diff::{DiffLimits, StopReason, Trace, diff_v1},
};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_ledger::store::ReceiptState;
use deve_model::request::EditInput;
use serde_json::{Value, json};
use std::path::Path;

const SHAPES: [&str; 10] = [
    "precheck", "sparse", "blocks", "snake", "one", "forced_d", "forced_w", "joint", "largest",
    "control",
];
const EXHAUST: [&str; 2] = ["shifted", "probes"];
const GRID: ([u32; 3], [u64; 3]) = ([1000, 3000, 10000], [1_000_000, 10_000_000, 100_000_000]);

/// One pair, or the grid.
fn pairs(limits: Option<(u32, u64)>, smoke: bool) -> Vec<(u32, u64)> {
    if let Some(pair) = limits {
        return vec![pair];
    }
    let (ds, ws) = if smoke {
        ([16, 48, 160], [100, 1_000, 10_000])
    } else {
        GRID
    };
    ds.into_iter().flat_map(|d| ws.map(|w| (d, w))).collect()
}

/// The shapes' checks are derived for the grid's pairs (README), and the owner
/// signs one of them. Another pair needs its own derivation first.
pub(super) fn check_pair((d, w): (u32, u64)) -> Result<()> {
    ensure!(
        GRID.0.contains(&d) && GRID.1.contains(&w),
        "({d}, {w}) is not a pair of the grid"
    );
    Ok(())
}

pub(super) fn cases(limits: Option<(u32, u64)>, smoke: bool) -> Vec<String> {
    let grid = limits.is_none();
    let pairs = pairs(limits, smoke);
    let first = pairs[0];
    let mut names = Vec::new();
    for (d, w) in pairs {
        if grid {
            names.extend(EXHAUST.map(|shape| format!("{shape}-{d}-{w}")));
        }
        for shape in SHAPES {
            // The plain smoke invocation covers the fixed shapes.
            if smoke && grid && shape != "joint" {
                continue;
            }
            // These set their own limit, so once is enough.
            if shape.starts_with("forced") && (d, w) != first {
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

fn rounds(d: u64) -> u64 {
    (d + 1) * (d + 2) / 2
}

// Matches in the first t snakes of lengths n, n-1, ...
fn matches_before(t: u64, n: u64) -> u64 {
    t * (2 * n + 1 - t) / 2
}

// b^k a^n c^(D-k) -> a^n. At d=k+t, diagonal k-t reaches (k,t)
// from the right move. Down is absent or already exhausted the draft.
// This is probe rounds(d)-t, followed by n-t matches. Size n to
// refuse a snake unit on the last of r such diagonals (see README).
fn probe_plan(d: u64, w: u64) -> Result<(usize, usize)> {
    let r = if w <= rounds(d) {
        1
    } else {
        w.div_ceil(16_000_000).max(2)
    };
    let k = (1..d)
        .rev()
        .find(|&k| k + r - 1 <= d && rounds(k) < w)
        .context("no probe prefix")?;
    let t = r - 1;
    let probes = rounds(k + t) - t;
    let n = (w + 1 - probes + r * t / 2).div_ceil(r).max(d + 1);
    let before = probes + matches_before(t, n);
    ensure!(before <= w && w < before + n - t && n <= 16_777_216 - 187);
    ensure!(10 * probes >= 9 * w.min(rounds(d)));
    Ok((k as usize, n as usize))
}

fn probe_strings(d: usize, k: usize, n: usize) -> (String, String) {
    let draft = "a".repeat(n);
    (
        format!("{}{draft}{}", "b".repeat(k), "c".repeat(d - k)),
        draft,
    )
}

// Trace::w combines probes and matches. At a stop *inside* a snake
// the current probe has been paid. Check that premise against the
// preceding snakes, since a refused probe has the same stop coordinates.
fn probe_units(shape: &str, trace: &Trace, base: &str, b: usize) -> Result<u64> {
    let a = base.len();
    match (shape, trace.reason) {
        ("shifted" | "probes", StopReason::WMax) => {
            let (k, n) = if shape == "shifted" {
                ((b - a) / 2, a)
            } else {
                (base.find('a').context("missing run")?, b)
            };
            let d = u64::from(trace.d_stop.context("missing stop round")?);
            let t = d
                .checked_sub(k as u64)
                .context("stopped before first snake")?;
            let diag = k as i64 - t as i64;
            ensure!(trace.k_stop == Some(if shape == "shifted" { -diag } else { diag }));
            let probes = if shape == "shifted" {
                rounds(d) - d + t
            } else {
                rounds(d) - t
            };
            let before = probes + matches_before(t, n as u64);
            ensure!(
                before <= trace.w && trace.w < before + n as u64 - t,
                "{shape}: expected stop inside snake {t}"
            );
            Ok(probes)
        }
        ("sparse" | "snake", StopReason::WMax) => {
            // Both grid caps below the middle length stop in the first snake.
            ensure!(trace.d_stop == Some(2) && trace.k_stop == Some(0) && trace.w < a as u64);
            Ok(5)
        }
        ("sparse" | "snake" | "blocks", StopReason::Myers) => {
            // These completed searches have equal, unclipped middles.
            let d = u64::from(trace.d.context("missing distance")?);
            ensure!(a == b && d <= a as u64);
            Ok(rounds(d) - d / 2)
        }
        // No matches before the limits in the other synthetic searches.
        _ => Ok(trace.w),
    }
}

// The stopping round's values are allocated, but it is never pushed.
// Vec<Round> starts at four slots and doubles on the pinned 64-bit build.
fn round_metadata(trace: &Trace) -> u64 {
    let pushed = trace.d_stop.or(trace.d).unwrap_or(0);
    if pushed == 0 {
        0
    } else {
        24 * u64::from(pushed.max(4).next_power_of_two())
    }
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
        "probes" => {
            let (k, n) = probe_plan(d.into(), w)?;
            probe_strings(d as usize, k, n)
        }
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
        "shifted" | "probes" => ensure!(
            trace.w == w && trace.reason == StopReason::WMax,
            "D_max={d} W_max={w}: {shape} reached W={} ({:?})",
            trace.w,
            trace.reason
        ),
        "forced_d" => ensure!(trace.reason == StopReason::DMax),
        "forced_w" => ensure!(trace.reason == StopReason::WMax),
        "precheck" => ensure!(trace.reason == StopReason::Precheck),
        _ => {}
    }
    let slots = w.min(rounds(d.into()));
    let probes = probe_units(shape, &trace, &base, draft.len())?;
    ensure!(
        probes <= trace.w && (shape != "probes" || 10 * probes >= 9 * slots),
        "{shape}: {probes} probes, W={}, limit={slots}",
        trace.w
    );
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
    ensure!(report.counts().diff_since == 1, "older version not listed");
    // All synthetic cases are ASCII. Both ends differ whenever the
    // middles are materialized, so each byte becomes one four-byte scalar.
    let mut working = report.diff_working_peak().map(|bytes| bytes as u64);
    ensure!(
        working.is_some() == (trace.reason != StopReason::Precheck),
        "diff phase coverage disagrees with trace for {shape}"
    );
    let spec = 4 * slots;
    let middles = 4 * (len + draft.len()) as u64;
    let metadata = round_metadata(&trace);
    let bound = spec + middles + metadata;
    if case.mutant == Some("inflate-peak") && shape == "joint" {
        working = working.map(|bytes| bytes + bound + 1);
    }
    let exceeded = working.map(|bytes| bytes > bound);
    if case.limits.is_none() && trace.reason != StopReason::Precheck {
        ensure!(
            exceeded == Some(false),
            "{shape} working peak {working:?} missing or exceeds {bound} bytes"
        );
    }
    Ok(
        json!({"shape":shape,"base_bytes":len,"draft_bytes":draft.len(),"D_max":d,"W_max":w,
        "rounds_bytes":spec,"trace":evidence(&trace),"trace_source":"separate diff_v1",
        "probe_units":probes,"snake_units":trace.w-probes,
        "spec_rounds_bound_bytes":spec,"middle_bytes":working.map(|_|middles),
        "round_metadata_bytes":metadata,
        "excess_over_spec_bytes":working.map(|peak|peak.saturating_sub(spec+middles)),
        "working_peak_bytes":working,"working_bound_bytes":working.map(|_|bound),
        "working_bound_exceeded":exceeded,
        "command":report.value(),"op_count":r.op_count}),
    )
}

pub(super) fn trace_dir(args: &Args) -> &Path {
    let ours = concat!(env!("CARGO_MANIFEST_DIR"), "/traces");
    Path::new(args.get("traces").unwrap_or(ours))
}

/// The pinned files and their digests, by name. Git ignores the files, so a
/// fresh worktree has none.
fn pinned() -> Vec<(&'static str, &'static str)> {
    let mut pins: Vec<_> = TRACE_PINS
        .lines()
        .filter_map(|line| line.split_once("  traces/"))
        .map(|(hash, name)| (name, hash))
        .collect();
    pins.sort_unstable();
    pins
}

fn read_trace(dir: &Path, name: &str, hash: &str) -> Result<Vec<u8>> {
    let path = dir.join(name);
    let bytes = std::fs::read(&path)
        .with_context(|| format!("no trace {}: see --traces in the README", path.display()))?;
    ensure!(
        sha256::hex(&bytes) == hash,
        "{} is not the pinned trace",
        path.display()
    );
    Ok(bytes)
}

/// Fails unless every pinned trace is there. The fallback share the owner reads
/// is over all of them, so a full run never replays fewer.
pub(super) fn check_traces(dir: &Path) -> Result<()> {
    let pins = pinned();
    ensure!(pins.len() == 8, "{} trace pins", pins.len());
    for (name, hash) in pins {
        read_trace(dir, name, hash)?;
    }
    Ok(())
}

fn traces(case: Case) -> Result<Value> {
    const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/sequential.json");
    let files = if case.smoke {
        vec![("sequential.json", "")]
    } else {
        pinned()
    };
    let mut inputs = json!({});
    let grid = pairs(case.limits, case.smoke);
    let mut stats: Vec<_> = grid
        .iter()
        .map(|_| (0usize, Vec::new(), super::run::Report::default()))
        .collect();
    let mut samples = 0usize;

    for (name, hash) in files {
        let bytes = if case.smoke {
            FIXTURE.to_vec()
        } else {
            read_trace(case.traces, name, hash)?
        };
        inputs[name] = json!(sha256::hex(&bytes));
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
            ensure!(prev == trace.end_content, "trace replay mismatch: {name}");
        }
    }
    ensure!(samples > 0, "no trace edit was replayed");
    let rows: Vec<_> = grid
        .iter()
        .zip(stats)
        .map(|(&(d, w), (fails, ds, timing))| {
            let share = fails as f64 / samples as f64;
            json!({"D_max":d,"W_max":w,"edits":samples,"timing":timing.value(),
            "fallbacks":fails,"fallback_share":share,"D":distribution(&ds)})
        })
        .collect();
    Ok(json!({"inputs_sha256":inputs,"pairs":rows}))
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
        "probe_units":case["probe_units"], "snake_units":case["snake_units"],
        "worst_search_ns":ns, "ns_per_W":ns as f64/w as f64,
        "spec_rounds_bound_bytes":case["spec_rounds_bound_bytes"], "middle_bytes":case["middle_bytes"],
        "round_metadata_bytes":case["round_metadata_bytes"], "excess_over_spec_bytes":case["excess_over_spec_bytes"],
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
        if grid {
            for shape in EXHAUST {
                ensure!(
                    cases.iter().any(|c| c["shape"] == shape && at_limit(c)),
                    "missing {shape} WMax search for D={} W={}",
                    pair["D_max"],
                    pair["W_max"]
                );
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_parameters_fit_both_grids_without_building_inputs() {
        for smoke in [true, false] {
            for (d, w) in pairs(None, smoke) {
                let (k, n) = probe_plan(d.into(), w).unwrap();
                assert!(0 < k && k < d as usize && d < n as u32);
                assert!(n + 187 <= 1 << 24);
            }
        }
    }

    #[test]
    fn a_missing_or_changed_trace_is_refused() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("p5-traces-{}", std::process::id()));
        let _remove = Directory(dir.clone());
        std::fs::create_dir(&dir)?;
        let error = check_traces(&dir).unwrap_err().to_string();
        assert!(
            error.contains("no trace") && error.contains("A1.json"),
            "{error}"
        );
        std::fs::write(dir.join("A1.json"), "{}")?;
        let error = check_traces(&dir).unwrap_err().to_string();
        assert!(error.contains("not the pinned trace"), "{error}");
        Ok(())
    }

    #[test]
    fn only_grid_pairs() {
        assert!(check_pair((10_000, 10_000_000)).is_ok());
        assert!(check_pair((10_000, 20_000_000)).is_err());
        assert!(check_pair((4096, 10_000_000)).is_err());
    }

    #[test]
    fn seventh_snake_precedes_success() {
        let (base, draft) = probe_strings(26, 20, 64);
        // Final probe at (d,k) = (26,14), after six complete snakes.
        let probes = 378 - 6;
        let w = probes + (64 + 63 + 62 + 61 + 60 + 59) + 57;
        let trace = diff_v1(base.as_str(), &draft, DiffLimits::for_tests(26, w))
            .unwrap()
            .trace;
        assert_eq!((trace.reason, trace.w), (StopReason::WMax, w));
        assert_eq!((trace.d_stop, trace.k_stop), (Some(26), Some(14)));
        assert_eq!(
            probe_units("probes", &trace, &base, draft.len()).unwrap(),
            probes
        );
    }
}
