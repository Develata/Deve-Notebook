//! B6.3 test (`docs/work/1b-b6.md`, B6.3): a tiny run, seconds long on a
//! tiny corpus with synthetic traces, checks the artifact's shape and its
//! correctness results. It needs no fetched traces.

use deve_proto_bench::spike2::corpus::{self, SetupParams, sha256_file};
use deve_proto_bench::spike2::harness::{self, CERTIFIES, RunParams, SCHEMA, default_import_at};
use deve_proto_bench::spike2::store;
use serde_json::Value;
use std::sync::Arc;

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
    let (meta, _) = corpus::setup(
        &params,
        &db_path,
        &frames,
        &tdir,
        &dir.join("traces.sha256"),
    )
    .unwrap();
    let db = Arc::new(store::open(&db_path).unwrap());
    // Short bursts, every one undone and every undo redone, so the control
    // path runs (the plan's 2 % would not, here).
    let minutes = 0.1;
    let run = RunParams {
        warmup_secs: 1.0,
        minutes,
        cold_open_ms: 300,
        lru: 2,
        chunk_frames: 2,
        import_at_s: default_import_at(minutes * 60.0, 2),
        people: 3,
        agents: 3,
        undo_p: 1.0,
        redo_p: 1.0,
        burst_keys: (3, 8),
    };
    let art = harness::run(&run, db, &frames, &meta).unwrap();
    let j: Value = serde_json::to_value(&art).unwrap();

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
    assert_eq!(j["keystroke_counts"]["not_completed_in_window"], 0);
    let c = &j["correctness"];
    assert_eq!(c["passed"], true, "{c}");
    assert_eq!(c["past_walks"], 0);
    assert_eq!(j["hot_growth"].as_array().unwrap().len(), 3);
    let imports = j["imports"].as_array().unwrap();
    assert_eq!(imports.len(), 2);
    for i in imports {
        assert_eq!(i["writer"]["text_matches_oracle"], true, "{i}");
    }
    drop(art);
    std::fs::remove_dir_all(&dir).unwrap();
}
