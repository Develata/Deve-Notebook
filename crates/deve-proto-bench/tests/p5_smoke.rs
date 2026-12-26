//! Only the small scale. Every success passes through the actual launcher.
#![cfg(feature = "engine")]
use deve_proto_bench::{
    p5::{artifact_path, journal_path, parse_maxrss},
    spike2::sample::parse_proc_memory,
};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, process::Command, sync::OnceLock};

fn binary() -> Command {
    static READY: OnceLock<()> = OnceLock::new();
    let exe = env!("CARGO_BIN_EXE_p5");
    READY.get_or_init(|| {
        // cargo test without DEVE_BUILD_COMMIT builds a deliberately unusable
        // launcher. Check that refusal and build just the binary with its SHA.
        if option_env!("DEVE_BUILD_COMMIT").is_none_or(str::is_empty) {
            let denied = Command::new(exe)
                .args(["tables", "--seed", "182", "--smoke", "--out", "unused"])
                .output()
                .unwrap();
            assert!(!denied.status.success());
            assert!(String::from_utf8_lossy(&denied.stderr).contains("DEVE_BUILD_COMMIT"));
            let git = Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            assert!(git.status.success());
            let sha = String::from_utf8(git.stdout).unwrap();
            let mut build = Command::new(env!("CARGO"));
            build.args([
                "build",
                "--locked",
                "--bin",
                "p5",
                "--features",
                "engine",
                "--profile",
                if cfg!(debug_assertions) {
                    "test"
                } else {
                    "release"
                },
            ]);
            assert!(
                build
                    .env("DEVE_BUILD_COMMIT", sha.trim())
                    .status()
                    .unwrap()
                    .success()
            );
        }
    });
    Command::new(exe)
}

fn expectations(root: &Path) -> &'static Value {
    // No direct TOML dependency in the locked bench package. Use the Python
    // standard library for TOML and an independent digest of the rebuilt p5.
    static EXPECTED: OnceLock<Value> = OnceLock::new();
    EXPECTED.get_or_init(|| {
        let result = Command::new("python3")
            .arg("-c")
            .arg(
                r#"
import hashlib, json, sys, tomllib
with open(sys.argv[1], "rb") as matrix:
    rows = tomllib.load(matrix)["flows"]
with open(sys.argv[2], "rb") as binary:
    digest = hashlib.file_digest(binary, "sha256").hexdigest()
print(json.dumps({"sha256": digest, "contracts": {
    row["id"]: row["external"] for row in rows if row.get("due") == "P5-7" and "external" in row
}, "diff_tests": sorted({f"{t['binary']} {t['test']}" for row in rows
    if row["id"].startswith("engine_diff_") or row["id"] == "diff_v1_tests"
    for t in row.get("tests", [])})}))
"#,
            )
            .arg(root.join("docs/acceptance/flows.toml"))
            .arg(env!("CARGO_BIN_EXE_p5"))
            .output()
            .expect("p5 contract tests need Python 3.11+");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    })
}

fn check_fields<'a>(fields: &'a [Value], v: &Value) -> Result<(), &'a str> {
    for field in fields {
        let field = field.as_str().unwrap();
        if v.get(field).is_none_or(Value::is_null) {
            return Err(field);
        }
    }
    Ok(())
}

/// `stem` names the evidence file and its row: the scenario, or `diff-grid`
/// for `diff --grid`, whose per-pair results have their own row.
fn check_contract(scenario: &str, stem: &str, v: &mut Value) {
    let id = match stem {
        "a3" => "engine_a3_at_scale",
        "charge" => "engine_cache_charge_measurement",
        "peaks" => "engine_command_peak_measurement",
        "diff" => "engine_diff_measurement",
        "diff-grid" => "engine_diff_limit_grid",
        "hidden_order" => "engine_hidden_order_measurement",
        "tables" => "engine_derived_tables_measurement",
        "keystroke" => "engine_keystroke_observation",
        "nv1" => "engine_stale_command_latency",
        _ => panic!("no acceptance row for {scenario}"),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let expected = expectations(root);
    let contract = &expected["contracts"][id];
    let fields = contract["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("missing {id} contract"));
    assert!(!fields.is_empty());
    check_fields(fields, v).unwrap_or_else(|field| panic!("{id}: absent or null {field}"));
    if matches!(stem, "diff" | "diff-grid") {
        for field in ["diff_trace", "phase_timings", "trace_replays"] {
            let saved = v.as_object_mut().unwrap().remove(field).unwrap();
            assert_eq!(
                check_fields(fields, v),
                Err(field),
                "{id} must require {field}"
            );
            v[field] = saved;
            let saved = v[field].take();
            assert_eq!(check_fields(fields, v), Err(field));
            v[field] = saved;
        }
    }
    let sha = v["source_sha"].as_str().unwrap();
    assert_eq!(v["source_sha"], v["source"]["commit"]);
    assert_eq!(v["binary_identity"], expected["sha256"]);
    // Exercise the launcher's path builder without overwriting acceptance
    // evidence with a test run. The smoke invocation below uses --out.
    let pattern = contract["artifact"].as_str().unwrap();
    assert_eq!(pattern, format!("evidence/{{source_sha}}/p5/{stem}.json"));
    let common = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .unwrap();
    assert!(common.status.success());
    let common = String::from_utf8(common.stdout).unwrap();
    assert_eq!(
        artifact_path(sha, stem).unwrap(),
        Path::new(common.trim())
            .join("deve")
            .join(pattern.replace("{source_sha}", sha))
    );
    assert_eq!(v["os"], v["machine"]["os"]);
    assert_eq!(v["hardware"], v["machine"]["hardware"]);
    assert_eq!(v["profile"], v["build"]["profile"]);
    assert_eq!(v["toolchain"], v["build"]["rustc"]);
    assert_eq!(v["workload"]["scale"], "smoke");
    assert!(v["samples"].as_u64().unwrap() > 0);
    let cases = v["cases"].as_array().unwrap();
    if matches!(scenario, "a3" | "peaks" | "diff") {
        assert_eq!(v["correctness"]["checks_passed"], true);
        assert_eq!(v["correctness"]["cases_checked"], cases.len());
    }
    for c in cases {
        let name = c["case"].as_str().unwrap();
        assert_eq!(v["child_exit_codes"][name], 0);
        for key in ["replica_budget", "view_budget", "main_tree_exempt"] {
            assert_eq!(v["budget_config"][name][key], c["cache"][key]);
        }
        for key in [
            "redb_bytes",
            "os_page_cache",
            "shadow_oracle",
            "a3_counting",
        ] {
            assert_eq!(v["cache_config"][key], c["cache"][key]);
        }
    }
    let max = |key: &str| {
        cases
            .iter()
            .map(|c| c[key].as_u64().unwrap())
            .max()
            .unwrap()
    };
    assert_eq!(
        v["allocator_run_peak_including_setup"],
        max("allocator_run_peak_bytes")
    );
    if matches!(scenario, "diff" | "peaks" | "hidden_order" | "charge") {
        let mut maximum = 0;
        for c in cases.iter().filter(|c| c["case"] != "traces") {
            let mut windows = Vec::new();
            match scenario {
                "diff" => windows.push(&c["command"]),
                "hidden_order" => windows.extend([&c["refusal"], &c["merge"]]),
                "charge" if c.get("nodes").is_some() => windows.extend([
                    &c["move"],
                    &c["undo"],
                    &c["invisible_move"],
                    &c["rollback"]["trial"],
                ]),
                "charge" => windows.push(&c["commit"]),
                "peaks" if c["case"] == "tree_restore" => windows.push(&c["trial"]),
                "peaks" if c["case"] == "delete" => {
                    for step in ["delete", "undo", "redo"] {
                        windows.extend([&c[step]["command"], &c[step]["receipt"]["reads"]]);
                    }
                    windows.push(&c["cold"]["load"]);
                }
                "peaks" => windows.extend([&c["command"], &c["receipt"]["reads"]]),
                _ => unreachable!(),
            }
            let peak = windows
                .iter()
                .map(|r| r["whole"]["peak_bytes"].as_u64().unwrap())
                .max()
                .unwrap();
            assert!(peak > 0 && peak <= c["allocator_run_peak_bytes"].as_u64().unwrap());
            maximum = maximum.max(peak);
            if scenario == "charge" {
                assert_eq!(v["allocation_peaks"][c["case"].as_str().unwrap()], peak);
            }
        }
        if scenario != "charge" {
            assert_eq!(v["allocator_peak"], maximum);
        }
    }
    if matches!(scenario, "diff" | "peaks" | "keystroke" | "nv1") {
        let source = if cfg!(target_os = "macos") {
            "ru_maxrss"
        } else {
            "VmHWM"
        };
        assert_eq!(
            v["vmhwm"],
            serde_json::json!({"source":source, "bytes":max(source)})
        );
    }
}

fn smoke(scenario: &str, extra: &[&str]) -> Value {
    let mut cmd = binary();
    let path = std::env::temp_dir().join(format!(
        "p5-smoke-{}-{scenario}-{}.json",
        std::process::id(),
        extra.len()
    ));
    let output = cmd
        .args([scenario, "--smoke", "--seed", "182", "--out"])
        .arg(&path)
        .args(extra)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(!journal_path(&path).exists(), "the output holds every case");
    std::fs::remove_file(path).unwrap();
    let stem = if extra.contains(&"--grid") {
        "diff-grid"
    } else {
        scenario
    };
    // D114 is a study before a decision, with no due row of its own (D86).
    if scenario != "covers" {
        check_contract(scenario, stem, &mut v);
    }
    let argv: Vec<_> = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|s| s.to_str().unwrap())
        .collect();
    assert_eq!(v["command"], serde_json::json!(argv));
    assert_eq!(v["exit_code"], output.status.code().unwrap());
    assert_eq!(v["scale"], "smoke");
    assert_eq!(v["seed"], 182);
    assert_eq!(v["scenario"], scenario);
    assert_eq!(v["source"]["commit"].as_str().unwrap().len(), 40);
    assert_eq!(v["machine"]["source"], v["source"]);
    assert!(v["machine"]["os"].is_string());
    assert!(v["build"]["rustc"].is_string());
    assert!(v["build"]["profile"].is_string());
    assert_eq!(v["build"]["features"][0], "engine");
    assert!(
        v["build"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "deve-crdt/testkit")
    );
    assert!(v["inputs_sha256"].is_object());
    let mut pids = BTreeSet::new();
    for c in v["cases"].as_array().unwrap() {
        assert!(pids.insert(c["pid"].as_u64().unwrap()));
        assert!(c["allocator_run_peak_bytes"].as_u64().unwrap() > 0);
        let (peak, other) = if cfg!(target_os = "macos") {
            ("ru_maxrss", "VmHWM")
        } else {
            ("VmHWM", "ru_maxrss")
        };
        assert!(c[peak].as_u64().unwrap() > 0 && c.get(other).is_none());
        assert!(c["cache"]["replica_budget"].is_u64() && c["cache"]["view_budget"].is_u64());
    }
    v
}
fn case<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["case"] == name)
        .unwrap()
}

#[test]
fn p5_long_cover_loads() {
    let v = smoke("covers", &[]);
    assert_eq!(v["cases"].as_array().unwrap().len(), 4);
    for target in ["tree", "text"] {
        for shape in ["line", "fork"] {
            let c = case(&v, &format!("{target}-{shape}"));
            assert_eq!(c["ops"], 80);
            assert_eq!(c["undos"], 80);
            assert_eq!(c["cache"]["a3_counting"], false);
            assert_eq!(c["cache"]["view_budget"], 0);
            assert!(c["load"]["whole"]["ns"].is_u64());
            assert_eq!(c["frames"], 160 + u64::from(target == "tree"));
            assert_eq!(c["heads"], if shape == "line" { 1 } else { 80 });
            assert_eq!(
                c["questions"],
                c["load"]["whole"]["hooks"]["replay_past_read"]
            );
        }
    }
    let line = case(&v, "tree-line");
    let fork = case(&v, "tree-fork");
    assert!(line["questions"].as_u64().unwrap() <= 80);
    assert!(fork["questions"].as_u64().unwrap() >= 79 * 80);
}

#[test]
fn p5_a3_smoke_and_pins() {
    let v = smoke("a3", &[]);
    assert_eq!(v["verdict"], "PASS");
    assert_eq!(v["history_sizes"], serde_json::json!([3, 5, 8]));
    assert_eq!(v["samples"], 27);
    assert_eq!(v["cases"].as_array().unwrap().len(), 9);
    for c in v["cases"].as_array().unwrap() {
        let n = c["appends"].as_u64().unwrap();
        let name = c["case"].as_str().unwrap();
        assert_eq!(v["append_times"][name]["count"], n);
        assert_eq!(v["counters"][name]["violations"], c["violations"]);
        let views = &c["view_replay"];
        assert_eq!(v["counters"][name]["view_replay"], *views);
        let warm = c["mode"] == "warm";
        let loads = if warm { 0 } else { n };
        let commands = if c["mode"] == "stale" { n * 2 } else { loads };
        let updates = if warm { n } else { 0 };
        for (kind, completed, fed) in [
            ("command_load", commands, c["command_fed"].as_u64().unwrap()),
            ("read_load", loads, c["view_fed"].as_u64().unwrap()),
            ("view_update", updates, updates),
        ] {
            assert_eq!(
                views[kind],
                serde_json::json!({
                    "completed":completed, "fed":fed, "predicates":0,
                    "judgments":0, "past_walk_steps":0, "stored_cover_steps":0,
                }),
                "{name} {kind}"
            );
        }
        let violations = c["violations"].as_object().unwrap();
        assert_eq!(violations.len(), 8);
        assert!(violations.values().all(|v| v == 0));
        assert_eq!(c["commands"]["writer_hold_ns"]["count"], n);
        match c["mode"].as_str().unwrap() {
            "warm" => {
                assert_eq!(c["hot_hits"], n);
                assert_eq!(c["view_hits"], n);
                assert_eq!(c["trusted_replay"], 0);
                assert_eq!(c["pin"], serde_json::json!([0u8; 6].to_vec()));
            }
            "cold" => {
                assert_eq!(c["judge_rows"], c["trusted_replay"]);
                assert!(c["pin"][0].as_u64().unwrap() > 0);
            }
            "stale" => {
                assert_eq!(c["stale_loads"], n);
                assert_eq!(c["reads"]["elapsed_ns"]["count"], n);
                assert_eq!(c["view_hits"], n);
                assert_eq!(c["pin"][5], c["view_fed"]);
            }
            _ => panic!(),
        }
    }
}
#[test]
fn p5_a3_forced_cold_fails() {
    let out = binary()
        .args([
            "a3",
            "--case",
            "warm-3",
            "--child",
            "--seed",
            "182",
            "--smoke",
            "--mutant",
            "forced-cold",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("warm replay/log read"));
}

fn reject_mutant(scenario: &str, mutant: &str, message: &str) -> String {
    let path = std::env::temp_dir().join(format!("p5-{}-{mutant}.json", std::process::id()));
    assert!(!path.exists());
    let mut cmd = binary();
    cmd.args([scenario, "--smoke", "--seed", "182", "--mutant", mutant]);
    if scenario == "diff" {
        cmd.arg("--grid");
    }
    let out = cmd.arg("--out").arg(&path).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains(message), "{err}");
    assert!(!path.exists());
    // The failure and every case that finished are kept beside it.
    let kept = std::fs::read_to_string(journal_path(&path)).unwrap();
    std::fs::remove_file(journal_path(&path)).unwrap();
    let kept: Vec<Value> = kept
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(kept[0]["scenario"], scenario);
    assert_eq!(kept[0]["source_sha"].as_str().unwrap().len(), 40);
    let failed = |c: &&Value| c["failure"].is_string();
    let (bad, good): (Vec<_>, Vec<_>) = kept[1..].iter().partition(failed);
    assert!(!bad.is_empty() && good.iter().all(|c| c["result"]["case"] == c["case"]));
    if mutant == "unknown-base" {
        // Measured and kept, and a failure all the same.
        assert_eq!(bad[0]["result"]["findings"][0]["code"], "UnknownBase");
        assert_eq!(bad[0]["result"]["requests"], 205);
    }
    if !matches!(scenario, "nv1" | "keystroke") {
        assert!(!good.is_empty(), "no case ran after the failure");
    }
    err.into_owned()
}

#[test]
fn p5_a3_warmup_read_fails() {
    reject_mutant(
        "a3",
        "warmup-read",
        "warm replay/log read at append 0 (warmup=1)",
    );
}

#[test]
fn p5_a3_one_cold_load_fails_stale_count() {
    reject_mutant("a3", "drop-stale", "stale loads 2 != measured appends 3");
}

#[test]
fn p5_a3_wrong_pin_fails() {
    reject_mutant("a3", "wrong-pin", "pinned [");
}

#[test]
fn p5_diff_grid_rejects_short_search() {
    reject_mutant(
        "diff",
        "cap-w",
        "D_max=16 W_max=100: shifted reached W=99 (WMax)",
    );
}

#[test]
fn p5_diff_grid_rejects_inflated_peak() {
    reject_mutant("diff", "inflate-peak", "joint working peak");
}

#[test]
fn p5_charge_smoke() {
    let v = smoke("charge", &[]);
    assert_eq!(
        v["cache_charges"]["branches-3"]["views"],
        case(&v, "branches-3")["views"]
    );
    assert_eq!(
        v["update_timings"]["branches-3"]["commit"],
        case(&v, "branches-3")["commit"]["whole"]["ns"]
    );
    for n in [1, 3, 10] {
        let c = case(&v, &format!("branches-{n}"));
        assert_eq!(c["updated"], n);
        assert_eq!(c["views"].as_array().unwrap().len(), n);
    }
    for kind in ["controls", "hot"] {
        assert!(
            case(&v, &format!("{kind}-16"))["judging"]["freed_bytes"]
                .as_u64()
                .unwrap()
                > 0
        );
    }
    let tree = case(&v, "tree-15");
    for name in ["tree-6", "tree-15"] {
        for copy in ["judging", "main"] {
            let size = &v["tree_sizes"][name][copy];
            assert!(
                size["freed_bytes"].as_u64().is_some_and(|n| n > 0),
                "{name}: no {copy} tree size"
            );
            assert_eq!(*size, case(&v, name)[copy]);
            // Only the MAIN view has a charge, so one copy cannot stand for both.
            assert_eq!(size["charge_bytes"].is_u64(), copy == "main");
        }
    }
    assert_eq!(
        v["joint_peak"]["tree-15"],
        tree["rollback"]["trial"]["whole"]["peak_bytes"]
    );
    assert_eq!(tree["exported"], 15);
    assert_eq!(tree["tree_list"]["elapsed_ns"]["count"], 4);
    assert_eq!(tree["rollback"]["trial"]["tree_restores"], 1);
    assert!(tree["two_map_bytes"].as_u64().unwrap() > 0);
}
#[test]
fn p5_peaks_smoke() {
    let v = smoke("peaks", &[]);
    let repeated = case(&v, "repeated_missing");
    assert_eq!(repeated["missing_source"], "paged");
    assert!(repeated["receipt"]["pages"].as_u64().unwrap() > 1);
    assert_eq!(repeated["missing_repetitions"], repeated["splices"]);
    assert_eq!(
        v["tree_rebuild_time"],
        case(&v, "tree_restore")["trial"]["phases"]["TreeRebuild"]["ns"]
    );
    assert_eq!(v["cases"].as_array().unwrap().len(), 8);
    let c = case(&v, "committed_inserts");
    assert_eq!(c["event_admissions"], c["splices"]);
    // One insert past what a `doc.edit` plans (D137), refused with no op.
    assert_eq!(c["over_limit"]["splices"], 10_001);
    assert_eq!(c["over_limit"]["receipt"]["pages"], 0);
    assert!(c["receipt"]["pages"].as_u64().unwrap() > 1);
    assert!(
        case(&v, "refused_splices")["receipt"]["pages"]
            .as_u64()
            .unwrap()
            > 1
    );
    let phases = &c["command"]["phases"];
    for name in [
        "BuildAndLookup",
        "CommandPreflight",
        "Sign",
        "Trial",
        "Judgment",
        "IndexAdmission",
        "CommitInfo",
        "Commit",
        "Events",
        "Receipt",
    ] {
        assert!(phases[name]["peak_bytes"].as_u64().unwrap() > 0 && phases[name]["ns"].is_u64());
        assert!(phases[name]["hooks"]["op_id_hashes"].is_u64());
    }
    assert_eq!(phases["Sign"]["hooks"]["signatures"], c["splices"]);
    assert_eq!(phases["Trial"]["hooks"]["signatures"], c["splices"]);
    assert_eq!(
        case(&v, "tree_restore")["trial"]["phases"]["TreeRebuild"]["calls"],
        1
    );
    assert_eq!(case(&v, "delete")["undo"]["visible_changed"], true);
}

fn check_diff_evidence(v: &Value) {
    for c in v["cases"].as_array().unwrap() {
        let name = c["case"].as_str().unwrap();
        let phases = v
            .pointer(v["phase_timings"][name].as_str().unwrap())
            .unwrap();
        if name == "traces" {
            assert_eq!(phases, &c["pairs"]);
            assert_eq!(
                v.pointer(v["diff_trace"][name].as_str().unwrap()),
                Some(phases)
            );
        } else {
            assert_eq!(phases, &c["command"]["phases"]);
            assert_eq!(v["diff_trace"][name], c["trace"]);
        }
    }
}

#[test]
fn p5_diff_smoke() {
    let v = smoke("diff", &["--d-max", "3000", "--w-max", "10000000"]);
    assert_eq!(v["candidates"].as_array().unwrap().len(), 1);
    check_diff_evidence(&v);
    let c = case(&v, "sparse-3000-10000000");
    for name in [
        "DiffTrim",
        "DiffMiddles",
        "DiffSearch",
        "DiffBacktrack",
        "DiffSlide",
        "DiffReplay",
    ] {
        assert_eq!(c["command"]["phases"][name]["calls"], 1);
    }
    assert_eq!(c["trace"]["d"], 4);
    assert_eq!(
        case(&v, "forced_d-3000-10000000")["trace"]["reason"],
        "DMax"
    );
    assert_eq!(
        case(&v, "forced_w-3000-10000000")["trace"]["reason"],
        "WMax"
    );
}

/// The rerun's file has its row's fields, and its list of tests is the matrix's.
#[test]
fn p5_v1_rerun_smoke() {
    let out = std::env::temp_dir().join(format!("p5-v1-{}.json", std::process::id()));
    let run = |args: &[&str]| {
        let mut cmd = binary();
        cmd.args(["v1-rerun", "--seed", "182", "--out"]).arg(&out);
        cmd.args(args).output().unwrap()
    };
    // A full run rejects even a matching pair supplied by a caller. An
    // equal-valued smoke must still identify itself as unsigned.
    let pair = ["--d-max", "10000", "--w-max", "10000000"];
    for (args, message) in [
        (&pair[..], "a rerun takes the signed pair"),
        (&pair[..2], "a rerun takes the signed pair"),
        (&pair[2..], "a rerun takes the signed pair"),
        (&["--smoke"], "needs --d-max and --w-max"),
    ] {
        let run = run(args);
        let err = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success() && err.contains(message), "{err}");
        assert!(!out.exists() && !journal_path(&out).exists());
    }
    let done = run(&[&["--smoke"], &pair[..]].concat());
    let err = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{err}");
    let v: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert!(!journal_path(&out).exists());

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let expected = expectations(root);
    let contract = &expected["contracts"]["engine_diff_v1_rerun"];
    check_fields(contract["fields"].as_array().unwrap(), &v).unwrap();
    assert_eq!(
        contract["artifact"],
        "evidence/{source_sha}/p5/v1-rerun.json"
    );
    assert_eq!(
        (&v["verdict"], &v["scale"]),
        (&"PASS".into(), &"smoke".into())
    );
    assert_eq!(
        v["limits"],
        serde_json::json!({"D_max":10_000, "W_max":10_000_000, "signed":false})
    );
    assert_eq!(v["scenario_evidence"]["candidates"][0]["D_max"], 10_000);
    assert_eq!(v["commands"].as_array().unwrap().len(), 5);
    let mut ran: BTreeSet<String> = BTreeSet::new();
    let suites = v["test_results"]["suites"].as_object().unwrap();
    let oracle = "oracle_commands".to_owned();
    for (binary, suite) in suites.iter().chain([(&oracle, &v["oracle_results"])]) {
        for (name, outcome) in suite["tests"].as_object().unwrap() {
            assert_eq!(outcome, "ok");
            ran.insert(format!("deve-core::{binary} {name}"));
        }
    }
    let left_out = v["test_results"]["left_out"].as_array().unwrap();
    for name in left_out
        .iter()
        .filter(|n| n.as_str().unwrap().contains("::"))
    {
        ran.insert(format!(
            "deve-core::oracle_commands {}",
            name.as_str().unwrap()
        ));
    }
    let rows: BTreeSet<String> = expected["diff_tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ran, rows);
}

/// A full run never writes over a measurement, nor starts beside one.
#[test]
fn p5_full_run_keeps_an_existing_output() {
    let out = std::env::temp_dir().join(format!("p5-kept-{}.json", std::process::id()));
    std::fs::write(&out, "measured").unwrap();
    let run = binary()
        .args(["tables", "--seed", "182", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("exists: move it away"), "{err}");
    assert_eq!(std::fs::read(&out).unwrap(), b"measured");
    assert!(!journal_path(&out).exists());
    std::fs::remove_file(&out).unwrap();
}

/// No pair is assumed, and a full run without the traces stops before its first
/// case.
#[test]
fn p5_diff_needs_its_pair_and_traces() {
    let dir = std::env::temp_dir().join(format!("p5-no-traces-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let out = dir.join("out.json");
    let empty = dir.to_str().unwrap();
    let pair = ["--d-max", "10000", "--w-max", "10000000"];
    let traces = [&pair[..], &["--traces", empty]].concat();
    for (args, message) in [
        (&[][..], "diff needs --d-max and --w-max, or --grid"),
        (&["--d-max", "10000"], "diff needs --d-max and --w-max"),
        (
            &["--d-max", "10000", "--w-max", "7"],
            "not a pair of the grid",
        ),
        (&[&["--grid"], &pair[..]].concat(), "are for diff"),
        (&traces, "no trace "),
        (&["--grid", "--traces", empty], "no trace "),
    ] {
        let run = binary()
            .args(["diff", "--seed", "182", "--out"])
            .arg(&out)
            .args(args)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success() && err.contains(message), "{err}");
        assert!(!out.exists() && !journal_path(&out).exists());
    }
    std::fs::remove_dir(dir).unwrap();
}
#[test]
fn p5_diff_grid_and_trace_hash() {
    let v = smoke("diff", &["--grid"]);
    let replay = &v["trace_replays"]["sequential.json"];
    assert_eq!(replay["basis"], "fixture-prefix");
    assert_eq!(replay["id_scheme"], "trace");
    assert_eq!(replay["snapshots"], 3);
    assert_eq!(replay["edits"], 3);
    assert_eq!(replay.get("end_content_match"), Some(&Value::Null));
    assert_eq!(v["correctness"]["exact_replays"], 0);
    assert_eq!(v["correctness"]["timing_only"], 0);
    assert_eq!(
        v["inputs_sha256"]["sequential.json"],
        deve_proto_bench::b3::sha256::hex(include_bytes!("fixtures/sequential.json"))
    );
    check_diff_evidence(&v);
    assert_eq!(v["candidates"].as_array().unwrap().len(), 9);
    assert_eq!(v["samples"], 27 + 9 * 3);
    let mut pairs = BTreeSet::new();
    for row in v["candidates"].as_array().unwrap() {
        assert_eq!(row["edits"], 3);
        assert_eq!(row["matched"]["edits"], 0);
        assert_eq!(row["matched"].get("fallback_share"), Some(&Value::Null));
        assert_eq!(row["fallback_share"], 0.0);
        assert!(row["joint_writer_hold_ns"].is_u64());
        let d = row["D_max"].as_u64().unwrap();
        let w = row["W_max"].as_u64().unwrap();
        assert!(pairs.insert((d, w)));
        assert!([16, 48, 160].contains(&d) && [100, 1000, 10000].contains(&w));
        assert_eq!(row["rounds_bytes"], 4 * w.min((d + 1) * (d + 2) / 2));
        let shifted = case(&v, &format!("shifted-{d}-{w}"));
        let probes = case(&v, &format!("probes-{d}-{w}"));
        assert_eq!(probes["trace"]["W"], w);
        assert_eq!(probes["trace"]["reason"], "WMax");
        let charged = probes["probe_units"].as_u64().unwrap();
        assert!(10 * charged >= 9 * w.min((d + 1) * (d + 2) / 2));
        assert!(charged < w);
        assert_eq!(
            charged,
            match (d, w) {
                (_, 100) => 91,
                (16, _) => 152,
                (_, 1000) => 990,
                (48, 10000) => 1224,
                (160, 10000) => 9870,
                _ => unreachable!(),
            }
        );
        assert_eq!(shifted["trace"]["W"], w);
        assert_eq!(shifted["trace"]["reason"], "WMax");
        assert!(shifted["trace"]["d_stop"].as_u64().unwrap() < 8);
        assert_eq!(shifted["working_bound_exceeded"], false);
        assert_eq!(row["W_reached"], w);
        assert_eq!(row["stop_reason"], "WMax");
        let joint = case(&v, &format!("joint-{d}-{w}"));
        assert_eq!(joint["snake_units"], 0);
        assert_eq!(joint["probe_units"], joint["trace"]["W"]);
        for c in [shifted, probes, joint] {
            let units = c["probe_units"].as_u64().unwrap() + c["snake_units"].as_u64().unwrap();
            assert_eq!(units, c["trace"]["W"]);
            let pushed = c["trace"]["d_stop"].as_u64().unwrap();
            let metadata = 24 * pushed.max(4).next_power_of_two();
            let spec = 4 * w.min((d + 1) * (d + 2) / 2);
            let middles =
                4 * (c["base_bytes"].as_u64().unwrap() + c["draft_bytes"].as_u64().unwrap());
            assert_eq!(c["spec_rounds_bound_bytes"], spec);
            assert_eq!(c["middle_bytes"], middles);
            assert_eq!(c["round_metadata_bytes"], metadata);
            assert_eq!(c["working_bound_bytes"], spec + middles + metadata);
            assert_eq!(c["working_bound_exceeded"], false);
            let excess = c["working_peak_bytes"]
                .as_u64()
                .unwrap()
                .saturating_sub(spec + middles);
            assert_eq!(c["excess_over_spec_bytes"], excess);
            if c["shape"] == "joint" {
                assert_eq!(excess, metadata);
            }
            let phases = &c["command"]["phases"];
            let middles = &phases["DiffMiddles"];
            let peak = middles["peak_bytes"].as_u64().unwrap();
            let entry = peak - middles["peak_growth_bytes"].as_u64().unwrap();
            assert_eq!(
                c["working_peak_bytes"],
                peak.max(phases["DiffSearch"]["peak_bytes"].as_u64().unwrap()) - entry
            );
        }
        let slowest = [shifted, probes, joint]
            .into_iter()
            .filter(|c| c["trace"]["reason"] == "WMax" && c["trace"]["W"] == w)
            .map(|c| {
                c["command"]["phases"]["DiffSearch"]["exclusive_ns"]
                    .as_u64()
                    .unwrap()
            })
            .max()
            .unwrap();
        assert_eq!(row["worst_search_ns"], slowest);
        for stat in std::iter::once(row).chain(row.get("slowest_observed")) {
            let c = case(&v, stat["case"].as_str().unwrap());
            let search = &c["command"]["phases"]["DiffSearch"];
            assert_eq!(stat["worst_search_ns"], search["exclusive_ns"]);
            assert_eq!(stat["search_allocator_peak_bytes"], search["peak_bytes"]);
            assert_eq!(
                stat["command_allocator_peak_bytes"],
                c["command"]["whole"]["peak_bytes"]
            );
            assert_eq!(stat["W_reached"], c["trace"]["W"]);
            assert_eq!(stat["stop_reason"], c["trace"]["reason"]);
            let unit = search["exclusive_ns"].as_f64().unwrap() / c["trace"]["W"].as_f64().unwrap();
            assert!((stat["ns_per_W"].as_f64().unwrap() - unit).abs() < 1e-8);
            for field in [
                "probe_units",
                "snake_units",
                "spec_rounds_bound_bytes",
                "middle_bytes",
                "round_metadata_bytes",
                "excess_over_spec_bytes",
                "working_bound_bytes",
                "working_peak_bytes",
                "working_bound_exceeded",
            ] {
                assert_eq!(stat[field], c[field], "{field}");
            }
        }
    }
}
#[test]
fn p5_hidden_order_smoke() {
    let v = smoke("hidden_order", &[]);
    assert_eq!(v["samples"], 16);
    assert_eq!(v["cases"].as_array().unwrap().len(), 8);
    assert_eq!(case(&v, "whole-8-1")["list"], "whole");
    assert_eq!(case(&v, "tail-8-1")["list"], "tail");
    for c in v["cases"].as_array().unwrap() {
        let timings = &v["timings"][c["case"].as_str().unwrap()];
        for mode in ["merge", "refusal"] {
            let since = &c[mode]["phases"]["Since"];
            assert_eq!(timings[mode]["since_ns"], since["ns"]);
            assert_eq!(since["calls"], 1);
            assert_eq!(since["hooks"]["diff_since"], 1);
            assert!(c[mode]["phases"].get("OrderInSlot").is_none());
        }
        assert!(c["merge"]["phases"].get("SinceNamed").is_none());
        assert!(timings["merge"]["named_ns"].is_null());
        assert_eq!(c["merge"]["whole"]["hooks"]["diff_since_named"], 0);
        // The named form's time stands on its own in a refusal that needs
        // names. In `whole` `diff_since` already rebuilds from the empty
        // prefix and names every run; a `--merge` commit has none (D93).
        let named = &c["refusal"]["phases"]["SinceNamed"];
        if c["list"] == "whole" {
            assert!(named.is_null());
            assert_eq!(c["refusal"]["whole"]["hooks"]["diff_since_named"], 0);
            continue;
        }
        assert_eq!(named["calls"], 1);
        assert_eq!(named["hooks"]["diff_since_named"], 1);
        assert_eq!(named["hooks"]["diff_since"], 0);
        assert!(named["ns"].as_u64().unwrap() > 0);
        assert_eq!(timings["refusal"]["named_ns"], named["ns"]);
    }
}
#[test]
fn p5_tables_smoke() {
    let v = smoke("tables", &[]);
    let c = case(&v, "rebuild");
    assert_eq!(v["table_bytes"], c["derived_bytes"]);
    assert_eq!(
        v["pages_written"]["append"],
        c["append_writes"]["pages_written"]
    );
    assert_eq!(v["pages_written"]["rebuild"], c["writes"]["pages_written"]);
    assert_eq!(v["rebuild_time"], c["rebuild"]["whole"]["ns"]);
    assert_eq!(v["samples"], 1);
    assert_eq!(c["answers_equal"], true);
    assert!(c["append_writes"]["pages_written"].as_u64().unwrap() > 0);
    assert!(c["tables"].get("ops").is_none());
    assert!(
        c["derived_bytes"].as_u64().unwrap() > 0
            && c["writes"]["pages_written"].as_u64().unwrap() > 0
    );
    assert!(c["tables"]["history_order"]["rows"].as_u64().unwrap() > 0);
}
#[test]
fn p5_linux_peak_parser() {
    assert_eq!(
        parse_proc_memory("VmRSS: 10 kB\nVmHWM:\t128 kB\n"),
        (Some(131072), Some(10240))
    );
    assert_eq!(parse_proc_memory("VmHWM: 20 MB").0, None);
}
#[test]
fn p5_darwin_peak_parser() {
    assert_eq!(
        parse_maxrss(
            "  0.01 real\n    8257536  maximum resident set size\n  345 peak memory footprint"
        ),
        Some(8257536)
    );
    assert_eq!(parse_maxrss("10 peak memory footprint"), None);
}
fn check_load(v: &Value) {
    let c = case(v, "spike2");
    assert_eq!(c["merge"], false);
    assert_eq!(c["requests"], 205);
    for client in c["clients"].as_object().unwrap().values() {
        assert_eq!(
            client["offered"],
            client["committed"].as_u64().unwrap() + client["refused"].as_u64().unwrap()
        );
    }
    let all = &v["counts"]["whole_run"];
    assert_eq!(all["agent_block_whole"]["offered"], 7);
    assert_eq!(all["agent_block_splices"]["offered"], 8);
    assert_eq!(all["agent_long_branch_whole"]["offered"], 1);
    assert_eq!(all["agent_long_branch_splices"]["offered"], 1);
    assert_eq!(
        v["diff"]["stop_reasons"],
        serde_json::json!({"one-sided":8})
    );
    assert_eq!(v["diff"]["client_draft"]["count"], 8);
    assert_eq!(
        v["baseline"]["source_sha"],
        "2822122bcdd68ffb0443d64be25c1741dbafa265"
    );
    assert_eq!(v["baseline"]["groups"]["agent_block"]["count"], 963);
    for name in ["agent_block", "agent_edit", "agent_long_branch"] {
        assert_eq!(v["baseline"]["engine_viewer"][name], v["latency"][name]);
    }
}

#[test]
fn p5_nv1_smoke() {
    let v = smoke("nv1", &[]);
    check_load(&v);
    let mut n = 0;
    for name in [
        "agent_block_whole",
        "agent_block_splices",
        "agent_long_branch_whole",
        "agent_long_branch_splices",
        "agent_edit",
        "keystroke",
        "undo",
        "redo",
    ] {
        let group = &v["latency"]["stale"][name]["committed"];
        let count = group["count"].as_u64().unwrap();
        n += count;
        if count == 0 {
            continue;
        }
        for field in ["command", "scheduled_to_return"] {
            assert_eq!(group[field]["count"], count);
            if count < 100 {
                assert!(
                    group[field]["maximum_at_percentiles"]
                        .as_array()
                        .unwrap()
                        .contains(&Value::from(99))
                );
            }
        }
        let phases = v
            .pointer(v["phase_timings"][name]["committed"].as_str().unwrap())
            .unwrap();
        assert_eq!(phases, &group["phases"]);
        let sum: u64 = phases
            .as_object()
            .unwrap()
            .values()
            .map(|p| p["sum_ns"].as_u64().unwrap())
            .sum();
        assert_eq!(group["command"]["sum_ns"], sum);
        assert_eq!(phases.get("Diff").is_some(), name.ends_with("_whole"));
        if !matches!(name, "undo" | "redo") {
            assert_eq!(phases["OlderVersion"]["count"], count);
        }
    }
    assert_eq!(v["samples"], n);
    for name in [
        "agent_block_whole",
        "agent_block_splices",
        "agent_long_branch",
    ] {
        assert!(v["counts"]["window"][name]["stale"].as_u64().unwrap() > 0);
    }
}

#[test]
fn p5_nv1_replacement_fails() {
    reject_mutant("nv1", "replace-block", "diff stop is not one-sided");
}
#[test]
fn p5_nv1_extra_answer_fails() {
    reject_mutant("nv1", "extra-answer", "offered != committed + refused");
}

#[test]
fn p5_keystroke_smoke() {
    let v = smoke("keystroke", &[]);
    check_load(&v);
    let c = case(&v, "spike2");
    assert_eq!(v["latency"], c["latency"]);
    assert_eq!(v["phase_timings"], c["phase_timings"]);
    let n = v["samples"].as_u64().unwrap();
    for group in [
        "keystroke",
        "keystroke_writer_queue",
        "keystroke_command",
        "keystroke_return",
        "keystroke_after_return",
    ] {
        let g = &v["latency"][group];
        assert_eq!(g["count"], n);
        let times = ["p50_ns", "p95_ns", "p99_ns", "max_ns"].map(|k| g[k].as_u64().unwrap());
        assert!(times.is_sorted());
    }
    for group in [
        "keystroke_long_history",
        "keystroke_short_history",
        "keystroke_warmup",
        "undo",
        "redo",
        "agent_block",
        "agent_edit",
        "agent_long_branch",
        "cold_load",
        "import_op_whole_run",
    ] {
        assert!(
            v["latency"][group]["count"].as_u64().unwrap() > 0,
            "{group}"
        );
    }
    assert!(v["latency"].get("keystroke_during_import").is_some());
    assert_eq!(c["requests"], 205);
    assert_eq!(c["corpus"]["request_plan"]["requests"], c["requests"]);
    assert_eq!(n, v["counts"]["window"]["keystroke"]["committed"]);
    assert_eq!(v["counts"]["window"]["keystroke"]["offered"], 118);
    for g in c["generators"].as_object().unwrap().values() {
        let bases = &g["bases"];
        let count: u64 = [
            "person_snapshot",
            "agent_stale_draw",
            "agent_warm_end",
            "agent_snapshot",
            "own_ready",
            "own_pending",
            "rebased",
        ]
        .iter()
        .map(|&k| bases[k].as_u64().unwrap())
        .sum();
        assert_eq!(g["sent"], count);
    }
    for name in ["Authorization", "Trial", "Sign", "Commit", "Events"] {
        assert_eq!(v["phase_timings"][name]["count"], n);
        assert!(v["phase_timings"][name]["max_ns"].as_u64().unwrap() > 0);
    }
    assert_eq!(c["imports"].as_array().unwrap().len(), 1);
    assert_eq!(c["viewers_checked"], 8);
    assert_eq!(c["generators"].as_object().unwrap().len(), 12);
    for key in ["judging_budget", "view_budget"] {
        assert_eq!(v["cache_config"][key], 96 << 20);
    }
    for key in [
        "ledger.redb",
        "ledger-setup.frames",
        "ledger-setup.json",
        "imports.frames",
    ] {
        assert_eq!(v["inputs_sha256"][key].as_str().unwrap().len(), 64);
    }
    assert_eq!(
        v["references"],
        serde_json::json!({"p95_ns":16_000_000,"memory_bytes":600_000_000,"binding":false})
    );
}

#[test]
fn p5_keystroke_missing_viewer_fails() {
    reject_mutant("keystroke", "drop-viewer", "missing viewer completion");
}

/// A refusal that is no conflict fails the run (D90) at its end, with its times.
#[test]
fn p5_nv1_finding_fails() {
    reject_mutant("nv1", "unknown-base", "spike2: 1 findings");
}

#[test]
fn p5_nv1_shadow_oracle_fails() {
    reject_mutant(
        "nv1",
        "shadow-oracle",
        "the shadow oracle ran inside the command",
    );
}

/// The run stops when the first agent finds no snapshot, long before its
/// schedule of 26 s ends, and says how far behind the writer was. The time
/// is the run's own, from its error: setup runs in another process first.
#[test]
fn p5_nv1_lost_history_stops_at_once() {
    let err = reject_mutant(
        "nv1",
        "lose-history",
        "agent 3: no published version at its staleness",
    );
    let at = err
        .split(" into the run")
        .next()
        .and_then(|s| s.rsplit(' ').next())
        .unwrap_or_default();
    // `Duration`'s debug form: whole seconds read "s" with no smaller unit.
    let secs = at
        .strip_suffix('s')
        .filter(|n| !n.ends_with(['m', 'µ', 'n']));
    let secs = secs.map_or(Ok(0.0), str::parse::<f64>);
    assert!(at.ends_with('s') && secs.is_ok_and(|s| s < 20.0), "{err}");
    assert!(err.contains("oldest waiting command: "), "{err}");
}

/// A thread that panics stops the run with its reason and the writer's
/// lag, not with the panic's own exit code.
#[test]
fn p5_nv1_panicked_generator_fails() {
    let err = reject_mutant("nv1", "panic-generator", "generator: panicked");
    assert!(err.contains("oldest waiting command: "), "{err}");
}

#[test]
fn load_flags() {
    for scenario in ["keystroke", "nv1"] {
        let out = binary().args([scenario, "--seed", "182"]).output().unwrap();
        assert!(String::from_utf8_lossy(&out.stderr).contains("missing --corpus"));
        for (flag, msg) in [
            ("--merge-policy", "unknown flag"),
            ("--judging-budget", "smoke budgets are fixed"),
            ("--view-budget", "smoke budgets are fixed"),
            ("--d-max", "are for diff"),
        ] {
            let out = binary()
                .args([scenario, "--smoke", "--seed", "182", flag, "0"])
                .output()
                .unwrap();
            assert!(String::from_utf8_lossy(&out.stderr).contains(msg));
        }
    }
}
