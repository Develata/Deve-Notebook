//! After the owner signs the diff's limits: the diff's tests, the differential
//! against the oracle and the `diff` scenario, once more, on the commit that sets
//! `DiffLimits::V1` (docs/work/2-p5.md, P5-7).
use super::{journal::Journal, run::workspace};
use crate::b3::sha256;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

/// The pair of `DiffLimits::V1`. The constants commit reads it from the type
/// here, which needs an accessor there. Until then no rerun is evidence, and no
/// argument can stand in for it.
pub(super) const SIGNED: Option<(u32, u64)> = None;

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

fn text(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(workspace())
        .output()?;
    ensure!(out.status.success(), "{program} {args:?}: {}", out.status);
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// Each test of the output with its outcome, if the wanted ones all passed. Cargo
/// exits 0 when a filter matches nothing, so the names count, not the status.
fn passed(stdout: &str, wanted: &[&str]) -> Result<Value> {
    let tests: BTreeMap<_, _> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.split_once(" ... "))
        .collect();
    for name in wanted {
        let outcome = tests.get(name).copied().unwrap_or("not run");
        ensure!(outcome == "ok", "{name}: {outcome}");
    }
    ensure!(
        tests.values().all(|&outcome| outcome == "ok"),
        "not every test passed: {tests:?}"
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

/// `(d, w)` is [`SIGNED`], or a smoke's own pair.
pub(super) fn run(
    mut out: Value,
    path: &Path,
    exe: &Path,
    (d, w): (u32, u64),
    traces: &Path,
    smoke: bool,
) -> Result<()> {
    if !smoke {
        // The tests compile the checkout, the scenario is this binary.
        let head = text("git", &["rev-parse", "HEAD"])?;
        ensure!(
            out["source_sha"] == head,
            "the checkout is at {head}, this binary is not"
        );
        let dirty = text("git", &["status", "--porcelain"])?;
        ensure!(dirty.is_empty(), "the checkout has changes:\n{dirty}");
    }
    let mut journal = Journal::create(path, &out)?;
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

    // A full run leaves its own evidence, a smoke only this summary of it.
    let evidence = if smoke {
        PathBuf::from(format!("{}.diff", path.display()))
    } else {
        let sha = out["source_sha"].as_str().context("missing source")?;
        super::artifact_path(sha, "diff")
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
        let bytes = std::fs::read(&evidence)?;
        let v: Value = serde_json::from_slice(&bytes)?;
        if smoke {
            std::fs::remove_file(&evidence)?;
        }
        ensure!(
            v["source_sha"] == out["source_sha"] && v["binary_identity"] == out["binary_identity"],
            "the diff ran on another build"
        );
        ensure!(
            v["candidates"][0]["D_max"] == d && v["candidates"][0]["W_max"] == w,
            "the diff ran at another pair"
        );
        result["file"] = json!(evidence.strip_prefix(workspace()).unwrap_or(&evidence));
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
    out["limits"] = json!({"D_max":d, "W_max":w, "signed":SIGNED == Some((d, w))});
    out["oracle_results"] = json!(done.remove("oracle_commands"));
    out["test_results"] = json!({"suites":done, "reference":reference, "left_out":if smoke { &LONG[..] } else { &[] }});
    out["scenario_evidence"] = scenario;
    out["exit_code"] = json!(0);
    // Every step above passed, or there is no file.
    out["verdict"] = json!("PASS");
    journal.publish(&out)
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
    ] {
        let error = passed(stdout, &["a::b"]).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
}
