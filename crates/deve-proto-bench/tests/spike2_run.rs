//! B6.3 test (`docs/work/1b-b6.md`, B6.3): a tiny run, seconds long on a
//! tiny corpus with synthetic traces, through the real binary's launcher
//! and worker, checks the artifact's shape and its correctness results. It
//! needs no fetched traces.

use deve_proto_bench::spike2::corpus::{self, SetupParams, sha256_file};
use deve_proto_bench::spike2::harness::{CERTIFIES, SCHEMA, default_import_at};
use serde_json::Value;
use std::process::Command;

#[test]
fn a_tiny_run_writes_a_complete_artifact() {
    let dir = std::env::temp_dir().join(format!("deve-b6-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tdir = dir.join("traces");
    std::fs::create_dir_all(&tdir).unwrap();
    let mut sha = String::new();
    for (name, fixture) in [
        ("syn-seq", include_str!("fixtures/sequential.json")),
        ("syn-conc", include_str!("fixtures/concurrent.json")),
    ] {
        let p = tdir.join(format!("{name}.json"));
        std::fs::write(&p, fixture).unwrap();
        sha.push_str(&format!(
            "{}  traces/{name}.json\n",
            sha256_file(&p).unwrap()
        ));
    }
    std::fs::write(dir.join("traces.sha256"), sha).unwrap();
    let params = SetupParams {
        seed: 3,
        cold_docs: 8,
        cold_min_bytes: 200,
        cold_max_bytes: 2_000,
        max_blocks: 2,
        max_person_edits: 3,
        hot_traces: vec!["syn-conc".into()],
        hot_short: 2,
        hot_min_bytes: 2_000,
        hot_max_bytes: 4_000,
        imports: vec!["syn-seq".into(), "syn-conc".into()],
        people: 3,
        agents: 3,
    };
    let db_path = dir.join("db.redb");
    let frames = dir.join("imports.frames");
    let (_meta, _) = corpus::setup(
        &params,
        &db_path,
        &frames,
        &tdir,
        &dir.join("traces.sha256"),
    )
    .unwrap();
    // Short bursts, every one undone and every undo redone, so the control
    // path runs (the plan's 2 % would not, here).
    let minutes = 0.1;
    let at: Vec<String> = default_import_at(minutes * 60.0, 2)
        .iter()
        .map(f64::to_string)
        .collect();
    let out = dir.join("run.json");
    let flags: Vec<String> = [
        "--db",
        db_path.to_str().unwrap(),
        "--frames",
        frames.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--warmup-secs",
        "1",
        "--minutes",
        &minutes.to_string(),
        "--cold-open-ms",
        "300",
        "--lru",
        "2",
        "--chunk-frames",
        "2",
        "--import-at",
        &at.join(","),
        "--undo-p",
        "1",
        "--redo-p",
        "1",
        "--burst-min",
        "3",
        "--burst-max",
        "8",
        "--long-branch-every-s",
        "2",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let exe = env!("CARGO_BIN_EXE_deve-proto-bench");
    let status = Command::new(exe)
        .arg("spike2-run")
        .args(&flags)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "the launcher exits 0 for a complete, correct run"
    );
    let j: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    // An existing artifact is never overwritten (B6 delta review 6), and a
    // second run on the same database is refused (B6 review 13).
    let again = Command::new(exe)
        .arg("spike2-run")
        .args(&flags)
        .output()
        .unwrap();
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("exists"));
    let out2 = dir.join("run2.json");
    let flags2: Vec<String> = flags
        .iter()
        .map(|f| {
            if *f == out.to_str().unwrap() {
                out2.to_str().unwrap().to_string()
            } else {
                f.clone()
            }
        })
        .collect();
    let again = Command::new(exe)
        .arg("spike2-run")
        .args(&flags2)
        .output()
        .unwrap();
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already used by a run"));
    assert!(!out2.exists());
    // The run's identity: its raw file carries its run ID.
    let run_id = j["worker"]["run_id"].as_str().unwrap().to_string();
    assert!(dir.join(format!("run.json.{run_id}.raw.jsonl")).exists());
    assert!(
        j["worker"]["identity_failures"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(j["worker"]["raw_errors"].as_array().unwrap().is_empty());
    let phases: Vec<&str> = j["memory"]["worker_phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["phase"].as_str().unwrap())
        .collect();
    assert_eq!(
        phases,
        [
            "before_db_open",
            "after_recovery",
            "after_hot_load",
            "after_drain",
            "after_raw_written"
        ]
    );

    assert_eq!(j["schema"], SCHEMA);
    assert_eq!(j["certifies"], CERTIFIES);
    assert_eq!(j["complete"], true, "failure: {}", j["failure"]);
    for key in [
        "host",
        "build",
        "params",
        "setup",
        "gates",
        "groups",
        "breakdowns",
        "fsync_share",
        "keystroke_counts",
        "memory",
        "cold_loads",
        "hot_growth",
        "imports",
        "correctness",
        "generators",
    ] {
        assert!(!j[key].is_null(), "missing `{key}`");
    }
    // The worker sealed its memory after its work; on Linux with a VmHWM.
    assert_eq!(j["worker"]["exit"]["code"], 0);
    assert!(!j["worker"]["seal"].is_null(), "the worker wrote its seal");
    if cfg!(target_os = "linux") {
        assert!(j["worker"]["seal"]["vm_hwm_bytes"].as_u64().unwrap() > 0);
    }
    assert_eq!(j["eligibility"]["eligible"], false);
    assert!(!j["eligibility"]["reasons"].as_array().unwrap().is_empty());
    for i in j["imports"].as_array().unwrap() {
        assert_eq!(i["admitted_matches_frames"], true, "{i}");
        assert!(i["scheduled_s"].as_f64().is_some() && i["first_enqueued_s"].as_f64().is_some());
        assert_eq!(i["blocked"], false, "{i}");
    }
    for gate in ["keystroke_materialization_p95", "whole_process_peak"] {
        let g = &j["gates"][gate];
        assert!(g["definition"].as_str().is_some_and(|d| !d.is_empty()));
        // A tiny run is never the plan's load: it must not pass or fail.
        assert_eq!(g["verdict"], "not_evaluated", "{gate}: {g}");
        assert!(!g["reasons"].as_array().unwrap().is_empty());
    }
    for group in [
        "keystroke",
        "keystroke_warmup",
        "keystroke_during_import",
        "control",
        "agent_block",
        "agent_long_branch",
        "agent_edit",
        "import_op_whole_run",
        "cold_load",
        "cold_open_lru_hit",
    ] {
        assert!(j["groups"].get(group).is_some(), "missing group `{group}`");
    }
    assert!(j["groups"]["keystroke"]["count"].as_u64().unwrap() > 0);
    for g in [
        "keystroke_long_history",
        "keystroke_short_history",
        "keystroke_doc:trace:syn-conc",
    ] {
        assert!(j["groups"].get(g).is_some(), "missing group `{g}`");
    }
    let m = &j["host_internals"]["materializations"];
    assert_eq!(
        m["import_final_whole_run"], 2,
        "an import is materialized once: {m}"
    );
    assert!(m["hot_short_whole_run"].as_u64().unwrap() > 0);
    assert!(
        j["host_internals"]["queues_high_water"]["interactive_queue"]
            .as_u64()
            .is_some()
    );
    assert!(
        j["memory"]["allocator_whole_run_peak_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(j["hot_growth"][0]["chars_at_end"].as_u64().is_some());
    assert!(
        j["groups"]["import_op_whole_run"]["count"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        j["groups"]["control"]["count"].as_u64().unwrap_or(0) > 0,
        "no undo or redo ran: {}",
        j["generators"]
    );
    assert!(!j["cold_loads"].as_array().unwrap().is_empty());
    // Keystrokes by identity, and the path witnesses of review 19: a redo
    // and a long-branch block were admitted.
    let kc = &j["keystroke_counts"];
    for k in [
        "not_completed_in_window",
        "extra",
        "doubled",
        "misattributed",
        "admitted_unmaterialized",
    ] {
        assert_eq!(kc[k], 0, "{k}: {kc}");
    }
    assert_eq!(kc["scheduled_in_window"], kc["completed_in_window"]);
    // The launcher's independent plan (B6 delta review 7) agrees.
    assert_eq!(kc["planned_in_window"], kc["completed_in_window"]);
    assert!(kc["load_incomplete"].as_array().unwrap().is_empty(), "{kc}");
    let by = &kc["ops_by_class"];
    for k in ["undo", "redo", "agent_long_branch"] {
        assert!(by[k]["whole_run"].as_u64().unwrap() > 0, "no {k}: {by}");
    }
    assert!(j["host"].get("low_power_mode").is_some());
    // Host and binary identity (B6 delta review 4), and the frame file the
    // launcher hashed is the one setup wrote and the worker read (5).
    assert_eq!(j["host"]["binary_sha256"].as_str().map(str::len), Some(64));
    for k in [
        "machine_id",
        "in_container",
        "cpuset_cpus_effective",
        "cpus_online",
    ] {
        assert!(j["host"].get(k).is_some(), "host.{k}");
    }
    let reasons: Vec<&str> = j["eligibility"]["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect();
    assert!(
        !reasons.iter().any(|r| r.contains("frame file")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("people")),
        "the plan's 4 people: {reasons:?}"
    );
    let c = &j["correctness"];
    assert_eq!(c["passed"], true, "{c}");
    assert_eq!(c["past_walks"], 0);
    assert_eq!(j["hot_growth"].as_array().unwrap().len(), 3);
    let imports = j["imports"].as_array().unwrap();
    assert_eq!(imports.len(), 2);
    for i in imports {
        assert_eq!(i["writer"]["text_matches_oracle"], true, "{i}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
