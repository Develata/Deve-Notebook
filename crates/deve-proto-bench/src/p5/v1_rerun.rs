//! After the owner signs the diff's limits: the diff's tests, the differential
//! against the oracle and the `diff` scenario, once more, on the commit that sets
//! `DiffLimits::V1` (docs/work/2-p5.md, P5-7).
use super::{
    journal::Journal,
    run::{check_checkout, workspace},
};
use crate::b3::sha256;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

/// A full rerun takes its thresholds from the same type as the product.
pub(super) const SIGNED: (u32, u64) = deve_core::diff::DiffLimits::V1.thresholds();

/// `deve-core`'s test binaries and the tests that must pass in each: those of
/// the matrix's P5-6 rows on the diff. `p5_v1_rerun_smoke` compares the two.
const TESTS: [(&str, &[&str]); 3] = [
    (
        "diff",
        &[
            "diff_v1::counterexample_ab_ba",
            "diff_v1::defect_on_inconsistent_base",
            "diff_v1::distance_cutoff_azb",
            "diff_v1::fallback_slide_range",
            "diff_v1::one_sided_long",
            "diff_v1::precheck_xaaaaay_xby",
            "diff_v1::properties_replay_and_distance",
            "diff_v1::quadratic_work_a_bm",
            "diff_v1::revisited_diagonal_abbaab_bba",
            "diff_v1::signed_search_boundaries",
            "diff_v1::slide_aab_aaab",
            "diff_v1::slide_lf_splices",
            "diff_v1::snake_cap_w5",
            "diff_v1::tie_aa_bab",
            "diff_v1::trace_matches_reference_digests",
            "diff_v1::work_cutoff_azb",
            "diff_v1_oracle::exhaustive_unlimited",
            "diff_v1_oracle::limits_sweep",
            "diff_v1_oracle::random_thresholds",
            "diff_v1_oracle::reference_random_inputs",
        ],
    ),
    (
        "commands",
        &[
            "edit::text::diff_counterexample",
            "edit::text::diff_fallback_run_broken",
            "edit::text::diff_slide_lf",
            "edit::text::signed_whole_keeps_the_middle_and_replays_the_receipt",
        ],
    ),
    (
        "oracle_commands",
        &[
            "edit::edit_against_oracle",
            "models::slide_model",
            "models::whole_vectors",
        ],
    ),
];
/// The Python reference's own assertions, and the digests the tests compare with.
const REFERENCE: [&[&str]; 2] = [
    &["-I", "docs/research/2026-12-15-p5-diff/diff_v1.py"],
    &[
        "-I",
        "-B",
        "docs/research/2026-12-15-p5-diff/trace_digests.py",
        "--check",
    ],
];
/// About a minute each, so a smoke leaves them out and says so.
const LONG: [&str; 2] = [
    "edit::edit_against_oracle",
    "docs/research/2026-12-15-p5-diff/diff_v1.py",
];

/// Each test of the output with its outcome, if the wanted ones all passed. Cargo
/// exits 0 when a filter matches nothing, so the names count, not the status.
fn passed(stdout: &str, wanted: &[&str]) -> Result<Value> {
    let mut tests = BTreeMap::new();
    for (name, outcome) in stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.split_once(" ... "))
    {
        ensure!(
            tests.insert(name, outcome).is_none(),
            "duplicate test: {name}"
        );
    }
    for name in wanted {
        let outcome = tests.get(name).copied().unwrap_or("not run");
        ensure!(outcome == "ok", "{name}: {outcome}");
    }
    ensure!(
        tests.values().all(|&outcome| outcome == "ok"),
        "not every test passed: {tests:?}"
    );
    ensure!(
        tests.len() == wanted.len(),
        "unexpected test set: {tests:?}"
    );
    Ok(json!(tests))
}

/// Runs a command from the workspace and keeps what it was and how it ended.
fn step(mut command: Command, wanted: Option<&[&str]>) -> Result<(Value, i32)> {
    let argv: Vec<_> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let out = command.current_dir(workspace()).output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    ensure!(
        out.status.success(),
        "{argv:?} {}:\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let code = out.status.code().context("no exit code")?;
    let mut result = json!({"command":argv, "exit_code":code});
    if let Some(wanted) = wanted {
        result["tests"] = passed(&stdout, wanted).with_context(|| format!("{argv:?}"))?;
    }
    Ok((result, code))
}

fn cargo_test(binary: &str, wanted: &[&str]) -> Command {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()));
    command.args(["test", "--locked", "-p", "deve-core"]);
    command.args(["--features", "testkit", "--test", binary]);
    if !cfg!(debug_assertions) {
        command.arg("--release");
    }
    command.args(["--", "--include-ignored", "--exact"]);
    command.args(wanted);
    command
}

/// The same two pressure cases as in the grid (D104 and D136). A
/// missing reading cannot disappear behind the other case's maximum.
/// These are calibration checks on finished commands, never deadlines.
fn check_pressure(diff: &Value) -> Result<()> {
    let source = if cfg!(target_os = "linux") {
        "VmHWM"
    } else {
        "ru_maxrss"
    };
    let cases = diff["cases"].as_array().context("no diff cases")?;
    let (mut peak, mut hold) = (0, 0);
    for shape in ["joint", "largest"] {
        let mut selected = cases.iter().filter(|c| c["shape"] == shape);
        let case = selected
            .next()
            .with_context(|| format!("missing {shape}"))?;
        ensure!(selected.next().is_none(), "duplicate {shape}");
        ensure!(
            case["D_max"] == SIGNED.0 && case["W_max"] == SIGNED.1,
            "wrong thresholds on {shape}"
        );
        let bytes = case[source].as_u64().unwrap_or(0);
        let ns = case["command"]["writer_hold_ns"]["max"]
            .as_u64()
            .unwrap_or(0);
        // Both disjoint middles use the full signed work budget in one
        // command. Its search phase lies inside the writer interval.
        let search = &case["command"]["phases"]["DiffSearch"];
        let working = case["working_peak_bytes"].as_u64().unwrap_or(0);
        let bound = case["working_bound_bytes"].as_u64().unwrap_or(0);
        ensure!(
            case["trace"]["reason"] == "WMax"
                && case["trace"]["W"] == SIGNED.1
                && search["calls"] == 1
                && case["command"]["writer_hold_ns"]["count"] == 1
                && (1..=ns).contains(&search["exclusive_ns"].as_u64().unwrap_or(0)),
            "{shape}: inconsistent search or hold"
        );
        ensure!(
            (1..=bound).contains(&working) && case["working_bound_exceeded"] == false,
            "{shape}: inconsistent working memory"
        );
        ensure!(
            (1..=512_000_000).contains(&bytes),
            "{shape}: {source} {bytes} bytes"
        );
        ensure!(
            (1..=1_000_000_000).contains(&ns),
            "{shape}: writer hold {ns} ns"
        );
        peak = peak.max(bytes);
        hold = hold.max(ns);
    }
    let summary = &diff["candidates"][0];
    ensure!(
        summary["joint_process_peak"][source] == peak && summary["joint_writer_hold_ns"] == hold,
        "wrong pressure maxima"
    );
    Ok(())
}

// A sibling called <summary>.diff can arrive while the tests run. The
// smoke child may replace regular trial files, so give it a fresh directory.
fn smoke_diff(path: &Path) -> Result<PathBuf> {
    let dir = path.parent().context("no directory")?.join(format!(
        ".p5-v1-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir(&dir)?;
    Ok(dir.join("diff.json"))
}

fn read_diff(evidence: &Path, smoke: bool) -> Result<(Vec<u8>, Value)> {
    let bytes = std::fs::read(evidence)?;
    let v: Value = serde_json::from_slice(&bytes)?;
    if smoke {
        std::fs::remove_file(evidence)?;
        std::fs::remove_dir(evidence.parent().context("no directory")?)?;
    }
    Ok((bytes, v))
}

/// `(d, w)` is [`SIGNED`], or a smoke's own pair.
pub(super) fn run(
    mut out: Value,
    path: &Path,
    exe: &Path,
    (d, w): (u32, u64),
    traces: &Path,
    smoke: bool,
    previous: Option<std::fs::Metadata>,
) -> Result<()> {
    ensure!(smoke || (d, w) == SIGNED, "a rerun takes the signed pair");
    let sha = out["source_sha"]
        .as_str()
        .context("missing source")?
        .to_owned();
    // A full run leaves its own evidence, a smoke only this summary of it.
    let full = (!smoke)
        .then(|| super::artifact_path(&sha, "diff"))
        .transpose()?;
    if let Some(evidence) = &full {
        ensure!(!evidence.exists(), "{} exists", evidence.display());
    }
    let mut journal = Journal::create(path, &out, previous)?;
    let mut done = BTreeMap::new();
    for (binary, names) in TESTS {
        let mut names = names.to_vec();
        if smoke {
            names.retain(|n| !LONG.contains(n));
        }
        let answer = step(cargo_test(binary, &names), Some(&names));
        if let Some((result, _)) = journal.record(binary, answer)? {
            done.insert(binary, result);
        }
    }
    let mut reference = Vec::new();
    for args in REFERENCE {
        if smoke && args.iter().any(|a| LONG.contains(a)) {
            continue;
        }
        let mut python = Command::new("python3");
        python.args(args);
        if let Some((result, _)) = journal.record("reference", step(python, None))? {
            reference.push(result);
        }
    }

    if !smoke {
        // The tests compiled the checkout, the scenario is this binary. The
        // launcher saw the checkout before them, this is after.
        check_checkout(&sha)?;
    }
    let evidence = match full {
        Some(evidence) => evidence,
        None => smoke_diff(path)?,
    };
    let mut diff = Command::new(exe);
    diff.args(["diff", "--seed", "182"]);
    diff.args(["--d-max", &d.to_string(), "--w-max", &w.to_string()]);
    if smoke {
        diff.arg("--smoke");
    } else {
        std::fs::create_dir_all(evidence.parent().context("no directory")?)?;
        diff.arg("--traces").arg(traces);
    }
    diff.arg("--out").arg(&evidence);
    let answer = step(diff, None).and_then(|(mut result, code)| {
        let (bytes, v) = read_diff(&evidence, smoke)?;
        ensure!(
            v["source_sha"] == out["source_sha"] && v["binary_identity"] == out["binary_identity"],
            "the diff ran on another build"
        );
        ensure!(
            v["scenario"] == "diff" && v["scale"] == out["scale"] && v["exit_code"] == 0,
            "the diff scenario did not finish at the required scale"
        );
        ensure!(
            v["candidates"].as_array().is_some_and(|xs| xs.len() == 1)
                && v["candidates"][0]["D_max"] == d
                && v["candidates"][0]["W_max"] == w,
            "the diff ran at another pair"
        );
        if !smoke {
            check_pressure(&v)?;
        }
        result["file"] = if smoke {
            json!(evidence.strip_prefix(workspace()).unwrap_or(&evidence))
        } else {
            json!(format!("evidence/{sha}/p5/diff.json"))
        };
        result["sha256"] = json!(sha256::hex(&bytes));
        for field in ["scale", "correctness", "candidates", "vmhwm"] {
            result[field] = v[field].clone();
        }
        Ok((result, code))
    });
    let scenario = journal.record("diff scenario", answer)?;
    journal.check()?;
    let (scenario, _) = scenario.context("the scenario passed")?;

    let commands: Vec<_> = done
        .values()
        .chain(&reference)
        .chain([&scenario])
        .map(|r| json!({"command":r["command"], "exit_code":r["exit_code"]}))
        .collect();
    out["commands"] = json!(commands);
    out["limits"] = json!({"D_max":d, "W_max":w, "signed":!smoke});
    out["oracle_results"] = json!(done.remove("oracle_commands"));
    out["test_results"] = json!({"suites":done, "reference":reference, "left_out":if smoke { &LONG[..] } else { &[] }});
    out["scenario_evidence"] = scenario;
    out["exit_code"] = json!(0);
    // Every step above passed, or there is no file.
    out["verdict"] = json!("PASS");
    journal.publish(&out)
}

#[test]
fn pressure_requires_both_readings_and_their_maxima() {
    let source = if cfg!(target_os = "linux") {
        "VmHWM"
    } else {
        "ru_maxrss"
    };
    let case = |name, bytes, ns| {
        json!({
            "shape":name, "D_max":SIGNED.0, "W_max":SIGNED.1,
            (source):bytes,
            "trace":{"reason":"WMax","W":SIGNED.1},
            "working_peak_bytes":165_000_000, "working_bound_bytes":168_000_000,
            "working_bound_exceeded":false,
            "command":{
                "writer_hold_ns":{"max":ns,"count":1},
                "phases":{"DiffSearch":{"exclusive_ns":40_000_000,"calls":1}}
            }
        })
    };
    let good = json!({
        "cases":[case("joint", 512_000_000, 200_000_000), case("largest", 300_000_000, 1_000_000_000)],
        "candidates":[{"joint_process_peak":{(source):512_000_000}, "joint_writer_hold_ns":1_000_000_000}]
    });
    check_pressure(&good).unwrap();
    // Keep the maxima faithful when testing the cut itself.
    for (path, summary, value) in [
        (
            format!("/cases/0/{source}"),
            format!("/candidates/0/joint_process_peak/{source}"),
            512_000_001,
        ),
        (
            "/cases/1/command/writer_hold_ns/max".into(),
            "/candidates/0/joint_writer_hold_ns".into(),
            1_000_000_001,
        ),
    ] {
        let mut over = good.clone();
        *over.pointer_mut(&path).unwrap() = json!(value);
        *over.pointer_mut(&summary).unwrap() = json!(value);
        assert!(check_pressure(&over).is_err(), "{path}");
    }
    for (path, wrong) in [
        (format!("/cases/1/{source}"), Value::Null),
        ("/cases/0/command/writer_hold_ns/max".into(), json!(0)),
        (
            "/cases/0/command/writer_hold_ns/max".into(),
            json!(39_999_999),
        ),
        ("/cases/0/command/writer_hold_ns/count".into(), json!(0)),
        (
            "/cases/1/command/phases/DiffSearch/exclusive_ns".into(),
            json!(0),
        ),
        ("/cases/0/command/phases/DiffSearch/calls".into(), json!(2)),
        ("/cases/1/trace/reason".into(), json!("DMax")),
        ("/cases/0/trace/W".into(), json!(9_999_999)),
        ("/cases/1/working_bound_exceeded".into(), json!(true)),
        ("/cases/0/working_peak_bytes".into(), json!(168_000_001)),
        ("/cases/0/working_bound_bytes".into(), Value::Null),
        ("/cases/0/shape".into(), json!("control")),
        ("/cases/1/shape".into(), json!("joint")),
        ("/cases/0/D_max".into(), json!(3000)),
        ("/cases/1/W_max".into(), json!(1_000_000)),
        ("/candidates/0/joint_writer_hold_ns".into(), json!(9)),
        (
            format!("/candidates/0/joint_process_peak/{source}"),
            json!(7),
        ),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(&path).unwrap() = wrong;
        assert!(check_pressure(&bad).is_err(), "{path}");
    }
}

#[test]
fn a_test_that_did_not_run_is_no_pass() {
    let ok = "running 2 tests\ntest a::b ... ok\ntest a::c ... ok\n\ntest result: ok. 2 passed";
    assert_eq!(
        passed(ok, &["a::b", "a::c"]).unwrap(),
        json!({"a::b":"ok", "a::c":"ok"})
    );
    for (stdout, message) in [
        (
            "running 0 tests\n\ntest result: ok. 0 passed",
            "a::b: not run",
        ),
        ("test a::b ... ignored\n", "a::b: ignored"),
        ("test a::b ... FAILED\n", "a::b: FAILED"),
        ("test a::b ... ok\ntest a::c ... FAILED\n", "not every test"),
        ("test a::b ... FAILED\ntest a::b ... ok\n", "duplicate test"),
        ("test a::b ... ok\ntest a::b ... ok\n", "duplicate test"),
        ("test a::b ... ok\ntest a::c ... ok\n", "unexpected test"),
    ] {
        let error = passed(stdout, &["a::b"]).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn a_smoke_leaves_a_late_sibling_diff_alone() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("v1-diff")?;
    let summary = dir.path().join("v1.json");
    let evidence = smoke_diff(&summary)?;
    let sibling = dir.path().join("v1.json.diff");
    std::fs::write(&sibling, b"arrived during the rerun")?;
    let private = evidence.parent().unwrap();
    assert_ne!(private, dir.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(private.metadata()?.permissions().mode() & 0o077, 0);
    }
    super::run::publish_smoke(&evidence)?;
    let (_, result) = read_diff(&evidence, true)?;
    assert_eq!(result, json!({"result":"B"}));
    assert_eq!(std::fs::read(sibling)?, b"arrived during the rerun");
    assert!(!private.exists());
    Ok(())
}

#[test]
fn reading_the_diff_keeps_full_evidence_and_unrelated_files() -> Result<()> {
    use std::fs;
    let dir = crate::test_dir::TestDir::create("v1-keep")?;
    let full = dir.path().join("diff.json");
    fs::write(&full, b"{}")?;
    read_diff(&full, false)?;
    assert_eq!(fs::read(&full)?, b"{}");

    let evidence = smoke_diff(&dir.path().join("v1.json"))?;
    let other = evidence.with_extension("other");
    fs::write(&other, b"keep")?;
    super::run::publish_smoke(&evidence)?;
    assert!(read_diff(&evidence, true).is_err());
    assert_eq!(fs::read(other)?, b"keep");
    Ok(())
}
