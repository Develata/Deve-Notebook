//! B6.3 test (`docs/work/1b-b6.md`, B6.3): a tiny run, seconds long on a
//! tiny corpus with synthetic traces, through the real binary's launcher,
//! worker and report, checks the artifact's shape and its correctness
//! results. It needs no fetched traces.

use deve_proto_bench::spike2::corpus::{self, SetupParams, sha256_file};
use deve_proto_bench::spike2::harness::{CERTIFIES, RunParams, SCHEMA, default_import_at};
use deve_proto_bench::spike2::receipt::INFRA_SCHEMA;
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
    let with_out = |flags: &[String], o: &std::path::Path| -> Vec<String> {
        flags
            .iter()
            .map(|f| {
                if *f == out.to_str().unwrap() {
                    o.to_str().unwrap().to_string()
                } else {
                    f.clone()
                }
            })
            .collect()
    };
    // Refusals that must leave the database unused (B6 second delta review
    // 1, 4): an output directory that does not exist, and an official run
    // whose preflight fails (on any test host: no build receipt, and no
    // 768 MB cgroup with two CPUs).
    let missing = with_out(&flags, &dir.join("no-such-dir").join("run.json"));
    let refused = Command::new(exe)
        .arg("spike2-run")
        .args(&missing)
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("does not exist"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let refused = Command::new(exe)
        .arg("spike2-run")
        .args(&flags)
        .args(["--role", "official"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains("an official run cannot start"), "{err}");
    assert!(err.contains("no build receipt"), "{err}");
    assert!(!out.exists());
    // The run: the launcher writes the receipt and prints its path.
    let run = Command::new(exe)
        .arg("spike2-run")
        .args(&flags)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "the launcher exits 0 when the worker exited 0: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let receipt = std::path::PathBuf::from(String::from_utf8(run.stdout).unwrap().trim());
    assert!(receipt.exists(), "{}", receipt.display());
    assert!(!out.exists(), "the launcher parses nothing");
    // The report, in another process: the artifact.
    let report = Command::new(exe)
        .args(["spike2-run", "--mode", "report", "--receipt"])
        .arg(&receipt)
        .output()
        .unwrap();
    assert!(
        report.status.success(),
        "the report exits 0 for a complete, correct run: {}",
        String::from_utf8_lossy(&report.stderr)
    );
    let j: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(j["role"], "diagnostic");
    assert_eq!(j["worker"]["handshake"], "sealed");
    // A report never overwrites an artifact.
    let again = Command::new(exe)
        .args(["spike2-run", "--mode", "report", "--receipt"])
        .arg(&receipt)
        .output()
        .unwrap();
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("exists"));
    // Raw results missing (B6 second delta review 2): a failure artifact
    // from the receipt alone, and a non-zero exit.
    let noraw = dir.join("run-noraw.json");
    let failed = Command::new(exe)
        .args(["spike2-run", "--mode", "report", "--receipt"])
        .arg(&receipt)
        .arg("--raw")
        .arg(dir.join("gone.raw.jsonl"))
        .arg("--out")
        .arg(&noraw)
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let f: Value = serde_json::from_slice(&std::fs::read(&noraw).unwrap()).unwrap();
    assert_eq!(f["complete"], false);
    assert!(
        f["failure"].as_str().is_some_and(|s| !s.is_empty()),
        "{}",
        f["failure"]
    );
    assert!(!f["worker"]["raw_errors"].as_array().unwrap().is_empty());
    assert_eq!(
        f["worker"]["exit"]["code"], 0,
        "the exit comes from the receipt"
    );
    assert_eq!(f["run"]["run_id"], j["run"]["run_id"]);
    for gate in ["keystroke_materialization_p95", "whole_process_peak"] {
        assert_eq!(f["gates"][gate]["verdict"], "not_evaluated", "{gate}");
    }
    // The reviewer's counterexample (B6 third check 3): a receipt that is
    // otherwise official, with a launcher-read VmHWM over 600 MB, and the
    // raw results missing. The breach is kept, but never as an official
    // `fail`: whether an import was blocked is unknown.
    let mut rc: Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    let limited = serde_json::json!({
        "cgroup": "/sys/fs/cgroup", "memory_max": 768_000_000u64, "memory_swap_max": 0,
        "oom_kill": 0, "oom": 0,
    });
    for (f, v) in limited.as_object().unwrap() {
        rc["launch_cgroup"]["at_launch"][f] = v.clone();
        rc["cgroup_end"][f] = v.clone();
    }
    rc["role"] = "official".into();
    rc["official_preflight"] = serde_json::json!([]);
    rc["linux"] = true.into();
    rc["db_mount"] = serde_json::json!({
        "path": "/data/spike2.redb", "device": "254:1", "mount_point": "/data",
        "fstype": "ext4", "super_options": "rw",
    });
    rc["build_check"] = serde_json::json!({
        "path": "/build-receipt.json", "receipt": null, "running_binary_sha256": null,
        "compiled_commit": null, "running_profile": "release", "failures": [],
    });
    rc["build"]["profile"] = "release".into();
    rc["meta"]["params"] = serde_json::to_value(SetupParams::default()).unwrap();
    rc["params"] = serde_json::to_value(RunParams::plan(2)).unwrap();
    rc["input_failures"] = serde_json::json!([]);
    rc["exit_reading"]["vm_hwm_bytes"] = 700_000_000u64.into();
    let fake = dir.join("fake.receipt.json");
    std::fs::write(&fake, serde_json::to_vec(&rc).unwrap()).unwrap();
    let host = dir.join("host");
    std::fs::create_dir_all(&host).unwrap();
    let custom = |b: u8, a: u8| {
        format!("Battery Power:\n lowpowermode         {b}\nAC Power:\n lowpowermode         {a}\n")
    };
    for f in ["pmset-custom-before.txt", "pmset-custom-after.txt"] {
        std::fs::write(host.join(f), custom(0, 0)).unwrap();
    }
    // The window sampler's file, every 10 s from the host's run start to
    // its end, all off, with the host bounds and the operator's
    // confirmation. The bounds are the host's, not the receipt's.
    let (t0, t1) = (1_800_000_000u64, 1_800_000_100u64);
    let window: String = (0..=10).map(|i| format!("{} 0\n", t0 + 10 * i)).collect();
    std::fs::write(host.join("pmset-window.txt"), window).unwrap();
    std::fs::write(host.join("run-start.txt"), format!("{t0}\n")).unwrap();
    std::fs::write(host.join("run-end.txt"), format!("{t1}\n")).unwrap();
    std::fs::write(
        host.join("operator-confirmation.txt"),
        "on-ac-power-throughout: yes\nno-power-mode-automation: yes\n",
    )
    .unwrap();
    std::fs::write(
        host.join("docker-context.json"),
        r#"[{"Name":"desktop-linux","Endpoints":{"docker":{"Host":"unix:///x/docker.sock"}}}]"#,
    )
    .unwrap();
    std::fs::write(
        host.join("docker-version.txt"),
        "Client:\n Version: 29\n\nServer: Docker Desktop 4.50.0 (1)\n",
    )
    .unwrap();
    // The container's state, bound to the run by the launcher's hostname
    // and by the cidfile's full ID.
    let hostname = rc["host"]["hostname"].as_str().unwrap().to_string();
    let full_id = format!("{hostname}0123");
    let cidfile = dir.join("cid");
    std::fs::write(&cidfile, format!("{full_id}\n")).unwrap();
    let bound = dir.join("bound-state.json");
    std::fs::write(
        &bound,
        format!(
            r#"[{{"Id":"{full_id}","State":{{"Status":"exited","OOMKilled":false,"ExitCode":0}}}}]"#
        ),
    )
    .unwrap();
    let off = dir.join("run-official-noraw.json");
    let r = Command::new(exe)
        .args(["spike2-report", "--receipt"])
        .arg(&fake)
        .arg("--raw")
        .arg(dir.join("gone.raw.jsonl"))
        .arg("--host-evidence")
        .arg(&host)
        .arg("--container-state")
        .arg(&bound)
        .arg("--cid")
        .arg(&cidfile)
        .arg("--out")
        .arg(&off)
        .output()
        .unwrap();
    assert!(!r.status.success());
    let o: Value = serde_json::from_slice(&std::fs::read(&off).unwrap()).unwrap();
    let reasons = o["eligibility"]["reasons"].as_array().unwrap();
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0]
            .as_str()
            .unwrap()
            .contains("raw results are missing")
    );
    let m = &o["gates"]["whole_process_peak"];
    assert_eq!(m["verdict"], "not_evaluated", "{m}");
    assert!(
        m["diagnostic_breaches"].to_string().contains("700000000"),
        "the breach is kept: {m}"
    );
    assert_eq!(o["host_evidence"]["low_power_mode"], false);
    assert_eq!(o["timing"], "d41-viewer-rope");
    assert_eq!(o["evidence_errors"], serde_json::json!([]));
    assert_eq!(o["container_state"]["exit_code"], 0);
    // The same receipt with Low Power Mode on for battery after the run,
    // and no container state: each is a reason (fourth check 2, fifth
    // check 3).
    std::fs::write(host.join("pmset-custom-after.txt"), custom(1, 0)).unwrap();
    let off2 = dir.join("run-official-noraw-2.json");
    let r = Command::new(exe)
        .args(["spike2-report", "--receipt"])
        .arg(&fake)
        .arg("--raw")
        .arg(dir.join("gone.raw.jsonl"))
        .arg("--host-evidence")
        .arg(&host)
        .arg("--out")
        .arg(&off2)
        .output()
        .unwrap();
    assert!(!r.status.success());
    let o: Value = serde_json::from_slice(&std::fs::read(&off2).unwrap()).unwrap();
    let reasons = o["eligibility"]["reasons"].to_string();
    for want in [
        "Low Power Mode is on for Battery Power (pmset-custom-after.txt)",
        "changed around the run",
        "no valid container state",
        "no cidfile",
    ] {
        assert!(reasons.contains(want), "{want}: {reasons}");
    }
    // A receipt of another timing is refused, with no artifact (fourth
    // check 5).
    let mut old = rc.clone();
    old["timing"] = "d39-visible".into();
    let oldp = dir.join("old.receipt.json");
    std::fs::write(&oldp, serde_json::to_vec(&old).unwrap()).unwrap();
    let r = Command::new(exe)
        .args(["spike2-report", "--receipt"])
        .arg(&oldp)
        .arg("--out")
        .arg(dir.join("old.json"))
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("refusing"));
    assert!(!dir.join("old.json").exists());
    // A missing receipt (B6 third check 2): an infrastructure-failure
    // artifact from the container's state, with no verdict.
    let state = dir.join("container-state.json");
    std::fs::write(
        &state,
        r#"[{"Id":"c0","Name":"/spike2-x","State":{"Status":"exited","OOMKilled":true,"ExitCode":137,"StartedAt":"s","FinishedAt":"f"},"HostConfig":{"Memory":768000000,"MemorySwap":768000000,"CpusetCpus":"0,1"}}]"#,
    )
    .unwrap();
    let infra = dir.join("run-infra.json");
    let r = Command::new(exe)
        .args(["spike2-report", "--receipt"])
        .arg(dir.join("lost.receipt.json"))
        .arg("--container-state")
        .arg(&state)
        .arg("--out")
        .arg(&infra)
        .output()
        .unwrap();
    assert!(!r.status.success());
    let i: Value = serde_json::from_slice(&std::fs::read(&infra).unwrap()).unwrap();
    assert_eq!(i["schema"], INFRA_SCHEMA);
    assert_eq!(i["complete"], false);
    assert_eq!(i["container_state"]["oom_killed"], true);
    assert_eq!(i["container_state"]["exit_code"], 137);
    for gate in ["keystroke_materialization_p95", "whole_process_peak"] {
        assert_eq!(i["gates"][gate]["verdict"], "not_evaluated", "{gate}");
    }
    assert!(
        i["gates"]["whole_process_peak"]["diagnostic_breaches"]
            .to_string()
            .contains("OOM")
    );
    // Only a reserved receipt left (the launcher died during the run): an
    // infrastructure failure that carries it.
    let mut reserved = rc.clone();
    reserved["phase"] = "reserved".into();
    std::fs::write(
        dir.join("r9.receipt.tmp"),
        serde_json::to_vec(&reserved).unwrap(),
    )
    .unwrap();
    // An empty container state (a failed `docker inspect` redirected) is
    // an evidence error in the artifact, not a reason to stop before the
    // reserved receipt (fourth check 2).
    let empty = dir.join("empty-state.json");
    std::fs::write(&empty, "").unwrap();
    let infra2 = dir.join("run-infra2.json");
    let r = Command::new(exe)
        .args(["spike2-report", "--receipt"])
        .arg(dir.join("r9.receipt.json"))
        .arg("--container-state")
        .arg(&empty)
        .arg("--out")
        .arg(&infra2)
        .output()
        .unwrap();
    assert!(!r.status.success());
    let i: Value = serde_json::from_slice(&std::fs::read(&infra2).unwrap()).unwrap();
    assert_eq!(i["schema"], INFRA_SCHEMA);
    assert_eq!(i["reserved_receipt"]["phase"], "reserved");
    assert_eq!(i["evidence_errors"].as_array().unwrap().len(), 1, "{i}");
    assert_eq!(i["timing"], "d41-viewer-rope");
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
    let flags2 = with_out(&flags, &out2);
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
    // Names derived from the run ID alone (B6 third check 1), and the
    // reserved receipt renamed to its final name.
    assert!(dir.join(format!("{run_id}.raw.jsonl")).exists());
    assert_eq!(receipt, dir.join(format!("{run_id}.receipt.json")));
    assert!(!dir.join(format!("{run_id}.receipt.tmp")).exists());
    // Fifth check 1, through the report: the run's own raw results with
    // every import on time and one agent that stopped early. The known
    // incomplete load is among the eligibility reasons, and neither gate
    // gives a verdict (the memory breach case is in the verdict table).
    let raw_text = std::fs::read_to_string(dir.join(format!("{run_id}.raw.jsonl"))).unwrap();
    let mut lines = raw_text.lines();
    let mut raw: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let seal = lines.next().unwrap();
    let gens = raw["generators"].as_array_mut().unwrap();
    let last = gens.len() - 1;
    gens[last]["incomplete"] = "stopped early (injected)".into();
    let stopped = dir.join("agent-stopped.raw.jsonl");
    std::fs::write(&stopped, format!("{raw}\n{seal}\n")).unwrap();
    let st = dir.join("run-agent-stopped.json");
    let r = Command::new(exe)
        .args(["spike2-report", "--receipt"])
        .arg(&receipt)
        .arg("--raw")
        .arg(&stopped)
        .arg("--out")
        .arg(&st)
        .output()
        .unwrap();
    assert!(!r.status.success(), "an incomplete load fails correctness");
    let s: Value = serde_json::from_slice(&std::fs::read(&st).unwrap()).unwrap();
    let rs = s["eligibility"]["reasons"].to_string();
    assert!(
        rs.contains("the load is incomplete: stopped early (injected)"),
        "{rs}"
    );
    assert!(
        !rs.contains("was blocked") && !rs.contains("completion record"),
        "{rs}"
    );
    for i in s["imports"].as_array().unwrap() {
        assert_eq!(i["blocked"], false);
    }
    for gate in ["keystroke_materialization_p95", "whole_process_peak"] {
        assert_eq!(s["gates"][gate]["verdict"], "not_evaluated", "{gate}");
    }
    assert_eq!(j["worker"]["handshake"], "sealed");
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
    assert!(m["viewer_update_hot_short_whole_run"].as_u64().unwrap() > 0);
    assert!(
        m.get("hot_short_whole_run").is_none(),
        "no full visible() per batch: {m}"
    );
    assert!(
        j["breakdowns"]["viewer_update_hot_short"]["count"]
            .as_u64()
            .unwrap()
            > 0
    );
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
    // The import schedule is met and known (fourth check 1).
    assert!(
        !reasons.iter().any(|r| r.contains("was blocked")
            || r.contains("completion record")
            || r.contains("the plan's arrival")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("people")),
        "the plan's 4 people: {reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("diagnostic run")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("no build receipt")),
        "{reasons:?}"
    );
    let c = &j["correctness"];
    assert_eq!(c["passed"], true, "{c}");
    assert_eq!(c["past_walks"], 0);
    // The viewer texts (B6.7, D41): each hot document's rope equals its
    // visible() at load and after the window.
    for k in ["viewer_at_load", "viewer_at_end"] {
        let v = c[k].as_array().unwrap();
        assert_eq!(v.len(), 3, "{k}: {v:?}");
        assert!(v.iter().all(|r| r[1] == true), "{k}: {v:?}");
    }
    let ropes = &j["memory"]["viewer_ropes"];
    assert!(
        ropes["build_alloc_delta_bytes"].as_i64().unwrap() > 0,
        "{ropes}"
    );
    assert_eq!(ropes["chars_at_end"].as_array().unwrap().len(), 3);
    assert!(
        j["gates"]["keystroke_materialization_p95"]["definition"]
            .as_str()
            .unwrap()
            .contains("viewer text")
    );
    assert_eq!(j["hot_growth"].as_array().unwrap().len(), 3);
    let imports = j["imports"].as_array().unwrap();
    assert_eq!(imports.len(), 2);
    for i in imports {
        assert_eq!(i["writer"]["text_matches_oracle"], true, "{i}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
