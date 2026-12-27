//! The driver's runs on a small corpus, through the product `deve`, with at most
//! four clients, so they fit the shipped limits. Counts only; no time or size
//! is judged.
#![cfg(feature = "wire")]

use deve_proto_bench::{spike2::corpus::sha256_file, wire::scripted_refusals};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// A hang guard for one command. Well below the 600 s that the acceptance
/// runner gives the whole suite, so that a command that hangs is named.
const DEADLINE: Duration = Duration::from_secs(300);

/// A private directory under `/tmp`: a socket's path must be short.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(format!("/tmp/dw-{}-{name}", std::process::id()));
        // Left by a dead process that had this PID.
        let _ = fs::remove_dir_all(&path);
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A failed run keeps its log and artifact.
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// The product `deve`, built apart from the test's features under the lock the
/// app's tests take, and copied to `to`.
fn product(to: &Path) -> PathBuf {
    let target = Path::new(env!("CARGO_BIN_EXE_wire"))
        .ancestors()
        .nth(2)
        .unwrap();
    let product = target.join("product");
    fs::create_dir_all(&product).unwrap();
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(product.join("build.lock"))
        .unwrap();
    lock.lock().unwrap();
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .args(["build", "--locked", "-p", "deve"])
        .arg("--message-format=json-render-diagnostics")
        .env("CARGO_TARGET_DIR", &product)
        .stdout(Stdio::piped());
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    let mut build = cargo.spawn().unwrap();
    let mut paths = Vec::new();
    for line in io::BufReader::new(build.stdout.take().unwrap()).lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == "deve"
            && let Some(path) = message["executable"].as_str()
        {
            paths.push(PathBuf::from(path));
        }
    }
    assert!(build.wait().unwrap().success());
    assert_eq!(paths.len(), 1, "one deve executable: {paths:?}");
    let binary = to.join("deve");
    fs::copy(&paths[0], &binary).unwrap();
    binary
}

/// The frames of the synthetic import: its creating move and its events.
const PEER_FRAMES: u64 = 321;

/// Writes P5's small `peer` trace and its pin into `dir`, so that the small
/// corpus needs no download.
fn traces(dir: &Path) -> (PathBuf, PathBuf) {
    let traces = dir.join("traces");
    fs::create_dir(&traces).unwrap();
    let text = "abcdefgh";
    let txns: Vec<Value> = (0..PEER_FRAMES - 1)
        .map(|i| serde_json::json!({"patches": [[i * 8, 0, text]]}))
        .collect();
    let end = text.repeat(txns.len());
    let data = serde_json::to_vec(&serde_json::json!({"endContent": end, "txns": txns})).unwrap();
    let trace = traces.join("peer.json");
    fs::write(&trace, data).unwrap();
    let pins = dir.join("traces.sha256");
    let digest = sha256_file(&trace).unwrap();
    fs::write(&pins, format!("{digest}  traces/peer.json\n")).unwrap();
    (traces, pins)
}

fn corpus(to: &Path, dir: &Path) {
    let (trace_dir, pins) = traces(dir);
    let mut setup = Command::new(env!("CARGO_BIN_EXE_deve-proto-bench"));
    setup
        .args(["spike2-setup", "--backend", "ledger", "--seed", "182"])
        .args(["--cold-docs", "24", "--cold-min-bytes", "512"])
        .args(["--cold-max-bytes", "2048", "--max-person-edits", "4"])
        .args(["--max-blocks", "2", "--people", "2", "--agents", "2"])
        .args(["--hot-traces", "", "--imports", "peer", "--hot-short", "2"])
        .args(["--hot-min-bytes", "2048", "--hot-max-bytes", "4096"])
        .arg("--trace-dir")
        .arg(trace_dir)
        .arg("--sha-file")
        .arg(pins)
        .arg("--out-dir")
        .arg(to)
        .stdout(Stdio::null());
    finish(setup, "spike2-setup");
}

/// Runs `command` to its end, within [`DEADLINE`].
fn finish(mut command: Command, what: &str) {
    let mut child = command.process_group(0).spawn().unwrap();
    let status = ended(&mut child, DEADLINE, what);
    assert!(status.success(), "{what}: {status}");
}

/// The exit of `child`, which leads a process group: within `bound`, or the
/// group is killed, with whatever host it started.
fn ended(child: &mut Child, bound: Duration, what: &str) -> ExitStatus {
    let end = Instant::now() + bound;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > end {
            signal("KILL", &format!("-{}", child.id()));
            let _ = child.wait();
            panic!("{what} did not end");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn signal(name: &str, to: &str) -> bool {
    let kill = Command::new("kill")
        .args([format!("-{name}").as_str(), to])
        .stderr(Stdio::null())
        .status()
        .unwrap();
    kill.success()
}

/// The fields an acceptance row wants of its artifact. The lock has no
/// TOML reader, so Python's standard library reads the matrix.
fn row_fields(row: &str) -> Vec<String> {
    let matrix = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/acceptance/flows.toml");
    let read = Command::new("python3")
        .arg("-c")
        .arg(
            r#"
import json, sys, tomllib
with open(sys.argv[1], "rb") as matrix:
    rows = tomllib.load(matrix)["flows"]
row = sys.argv[2]
contract = next(r for r in rows if r["id"] == row)["external"]
platform = "" if row == "ipc_host_tail_latency" else "{os}/"
assert contract["artifact"] == "evidence/{source_sha}/p6/" + platform + row + ".json"
print(json.dumps(contract["fields"]))
"#,
        )
        .arg(matrix)
        .arg(row)
        .output()
        .expect("the row check needs Python 3.11+");
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );
    serde_json::from_slice(&read.stdout).unwrap()
}

#[test]
fn load_runs_the_workload_through_the_host() {
    let scratch = Scratch::new("load");
    let dir = &scratch.0;
    let deve = product(dir);
    let data = dir.join("corpus");
    corpus(&data, dir);
    let out = dir.join("load.json");
    // Exercise the second process and real RSS readers without opening a
    // user's unlock.lock in the automated suite. Only a smoke uses this stub.
    use std::os::unix::fs::PermissionsExt;
    let helper = dir.join("helper");
    fs::write(
        &helper,
        r#"#!/bin/sh
set -eu
case "$1" in
    seal17) echo fixture > "$2" ;;
    open17) test "$(cat "$2")" = fixture && exec sleep 1 ;;
    *) exit 7 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let joint = dir.join("joint.json");
    let mut load = Command::new(env!("CARGO_BIN_EXE_wire"));
    load.args(["load", "--smoke", "--people", "2", "--agents", "2"])
        // A line no host can meet: the run still ends well, and says so.
        .args(["--memory-limit", "768000000", "--peak-line", "1"])
        .arg("--key-evidence")
        .arg(&helper)
        .arg("--joint-out")
        .arg(&joint)
        .arg("--corpus")
        .arg(&data)
        .arg("--work")
        .arg(dir.join("work"))
        .arg("--host")
        .arg(&deve)
        .arg("--out")
        .arg(&out);
    finish(load, "wire load");

    let v: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    let j = artifact(&joint, "ipc_joint_unlock_measurement");
    assert_eq!(j["workload"]["log_n"], 17);
    assert_eq!(j["connections_before_unlock"], 4);
    assert_eq!(j["connections_after_unlock"], 4);
    assert_eq!(
        j["workload"]["unlock"],
        "before releasing the workload connections"
    );
    assert_eq!(
        j["inputs_sha256"]["owner_binary"],
        sha256_file(&helper).unwrap()
    );
    assert_eq!(j["inputs_sha256"]["load"], sha256_file(&out).unwrap());
    assert_eq!(j["binary_identity"], v["binary_identity"]);
    assert_ne!(j["host_pid"], j["unlock_pid"]);
    let samples = j["samples"].as_array().unwrap();
    assert!(samples.len() >= 2);
    assert!(
        v["memory"]["host_resident_peak"].as_u64().unwrap() >= j["host_peak"].as_u64().unwrap()
    );
    assert_eq!(v["memory"]["of_which_during_unlock"], samples.len());
    for sample in samples {
        for high in ["host_hwm", "unlock_hwm"] {
            if cfg!(target_os = "linux") {
                assert!(sample[high].as_u64().unwrap() > 0);
            } else {
                assert_eq!(sample.get(high), Some(&Value::Null));
            }
        }
    }
    let rss = |row: &Value, name: &str| row[name].as_u64().filter(|&x| x > 0).unwrap();
    assert_eq!(
        j["host_peak"],
        samples.iter().map(|s| rss(s, "host_rss")).max().unwrap()
    );
    assert_eq!(
        j["unlock_peak"],
        samples.iter().map(|s| rss(s, "unlock_rss")).max().unwrap()
    );
    assert_eq!(
        j["joint_peak"],
        samples
            .iter()
            .map(|s| rss(s, "host_rss") + rss(s, "unlock_rss"))
            .max()
            .unwrap()
    );
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["peak_line_verdict"], "missed");
    assert!(rss(&v["memory"], "host_resident_peak") >= rss(&v["stress"], "host_resident_before"));
    assert!(v["memory"]["readings"].as_u64().unwrap() > samples.len() as u64);
    if cfg!(target_os = "linux") {
        assert!(
            rss(&v["memory"], "host_high_water") >= rss(&v["stress"], "host_high_water_before")
        );
    }
    assert_eq!(v["scale"], "smoke");
    for empty in ["findings", "incomplete"] {
        assert_eq!(v[empty], serde_json::json!([]), "{empty}");
    }
    assert_eq!(v["failure"], Value::Null);
    assert_eq!(v["unpublished"], 0);
    // Both hot documents, as the host has them after the last commit.
    assert_eq!(v["watched"], 2);
    assert_eq!(v["watched_differing"], serde_json::json!([]));
    // Both people's connections reached the streams' tip after `done`.
    let caught = v["catch_up"].as_array().unwrap();
    assert_eq!(caught.len(), 2, "{caught:?}");
    for c in caught {
        assert_eq!(c["watched"], 1, "{c}");
        assert!(c["behind_at_done"].as_u64().is_some(), "{c}");
        assert!(c["ns"].as_u64().is_some(), "{c}");
    }
    assert_eq!(v["latency_judged"]["latency"], "answer");
    for of in ["p99_ns", "viewer_beside_it_p99_ns"] {
        assert!(v["latency_judged"][of]["keystroke"].is_u64(), "{of}");
    }

    // The import came whole, over several entries, and reads as its trace.
    assert_eq!(v["imports_differing"], serde_json::json!([]));
    assert_eq!(v["imports"].as_array().unwrap().len(), 1);
    let import = &v["imports"][0];
    assert_eq!(import["frames"], PEER_FRAMES);
    assert_eq!(import["admitted"], PEER_FRAMES);
    assert!(import["entries"].as_u64().unwrap() >= PEER_FRAMES.div_ceil(64));
    assert!(import["completed_ns"].as_u64().is_some());

    let split = &v["keystrokes_by_import"];
    assert!(split.is_object());
    for name in ["answer", "answer_from_send", "viewer"] {
        let mut count = 0;
        let mut sum = 0;
        for window in ["during", "outside"] {
            let group = &split[window][name];
            let ns = &group["ns"];
            let slow = group["over_16ms"].as_u64().unwrap();
            if ns.is_null() {
                assert_eq!(slow, 0);
            } else {
                let n = ns["count"].as_u64().unwrap();
                assert!(slow <= n);
                assert_eq!(ns["p95_ns"].as_u64().unwrap() > 16_000_000, slow > n / 20);
                count += n;
                sum += ns["sum_ns"].as_u64().unwrap();
            }
        }
        assert_eq!(v["latency"][name]["keystroke"]["count"], count);
        assert_eq!(v["latency"][name]["keystroke"]["sum_ns"], sum);
    }
    assert_eq!(
        split["during"]["viewer"]["ns"],
        v["latency"]["viewer_during_import"]["keystroke"]
    );

    // Every connection's edit of the limit committed, as a chain, and was
    // read back.
    let stress = &v["stress"];
    assert_eq!(stress["connections"], 4);
    assert_eq!(stress["refused"], serde_json::json!([]));
    assert_eq!(stress["read"], 4);
    assert!(stress["ops_each"].as_u64().unwrap() >= 2);
    assert!(stress["text_bytes"].as_u64().unwrap() > 2_000_000);
    assert!(stress["readings"].as_u64().unwrap() >= 1);
    assert_eq!(v["stress_error"], Value::Null);
    assert_eq!(v["stop_error"], Value::Null);
    assert_eq!(v["check_error"], Value::Null);
    assert_eq!(v["void_because"], serde_json::json!([]));

    let count = |key: &str| v["counts"][key].as_u64().unwrap();
    for key in [
        "keystrokes",
        "undos",
        "redos",
        "agent_blocks",
        "agent_edits",
        "long_branches",
        "committed",
        // Some command names a version that is not the newest.
        "stale",
        "cold_opens",
    ] {
        assert!(count(key) > 0, "no {key}");
    }
    let conflicts: u64 = v["counts"]["conflicts"]
        .as_object()
        .unwrap()
        .values()
        .map(|n| n.as_u64().unwrap())
        .sum();
    // Every scheduled command was answered, or its redo had no target.
    assert_eq!(
        count("sent"),
        count("committed") + conflicts + count("empty_undo") + count("redo_without_target")
    );
    // Only a committed op that a viewer published gives a viewer sample: an
    // undo or a redo that did nothing would give none.
    for (latency, class) in [
        ("answer", "keystroke"),
        ("viewer", "keystroke"),
        ("viewer", "undo"),
        ("viewer", "redo"),
        ("cold_open", "cold_open"),
    ] {
        assert!(
            v["latency"][latency][class]["count"]
                .as_u64()
                .is_some_and(|n| n > 0),
            "no {latency} latency of {class}"
        );
    }
    for field in row_fields("ipc_host_tail_latency") {
        assert!(!v[&field].is_null(), "the row's field {field}");
    }
    assert!(v["memory"]["readings"].as_u64().unwrap() > 0);
    assert!(v["memory"]["host_resident_peak"].as_u64().unwrap() > 0);
}

#[test]
fn joint_arguments_are_paired_and_outputs_are_distinct() {
    for (extra, why) in [
        (vec!["--key-evidence", "file"], "--joint-out"),
        (vec!["--joint-out", "joint.json"], "--key-evidence"),
        (
            vec!["--key-evidence", "file", "--joint-out", "load.json"],
            "distinct",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_wire"))
            .args([
                "load",
                "--corpus",
                "none",
                "--work",
                "unused",
                "--out",
                "load.json",
            ])
            .args(extra)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(why), "{error}");
    }
}

/// What the load reaches only by chance, sent through the driver's own client.
#[test]
fn a_refused_command_rebases_the_one_that_names_it() {
    let scratch = Scratch::new("script");
    let dir = &scratch.0;
    let deve = product(dir);
    let data = dir.join("corpus");
    corpus(&data, dir);
    let seen = scripted_refusals(&data, &dir.join("work"), &deve).unwrap();

    assert_eq!(seen.findings, Vec::<String>::new());
    assert_eq!(
        seen.conflicts.into_iter().collect::<Vec<_>>(),
        [("RunBroken".to_string(), 1)]
    );
    // The splitting insert, the rebased one and the one that names it.
    assert_eq!(seen.committed, 3);
    // A refused command and an empty undo are answers too, and apart.
    assert_eq!(seen.answered, (3, 2));
    // The command that named the refused one, and the redo of the empty undo.
    assert_eq!(seen.rebased, 2);
    assert_eq!(seen.corrected, 1);
    assert_eq!(seen.empty_undo, 1);
    assert_eq!(seen.redo_without_target, 1);
    assert_eq!(seen.text, seen.expected);
}

/// A corpus, the product host and a directory for one run.
fn stand(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let scratch = Scratch::new(name);
    let deve = product(&scratch.0);
    let data = scratch.0.join("corpus");
    corpus(&data, &scratch.0);
    (scratch, deve, data)
}

/// `wire <run>` on `data`, to its end.
fn wire(run: &str, data: &Path, work: &Path, deve: &Path, out: &Path, more: &[&str]) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wire"));
    command
        .args([run, "--smoke"])
        .args(more)
        .arg("--corpus")
        .arg(data)
        .arg("--work")
        .arg(work)
        .arg("--host")
        .arg(deve)
        .arg("--out")
        .arg(out);
    finish(command, run);
}

/// The artifact at `path`, which has every field `row` wants and ended well.
fn artifact(path: &Path, row: &str) -> Value {
    let v: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    for field in row_fields(row) {
        assert!(!v[&field].is_null(), "{row}: no {field}");
    }
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["scale"], "smoke");
    v
}

#[test]
fn load_ends_when_its_host_stops_answering() {
    let (scratch, deve, data) = stand("stopped");
    let dir = &scratch.0;
    let out = dir.join("load.json");
    let mut load = Command::new(env!("CARGO_BIN_EXE_wire"));
    load.args(["load", "--smoke", "--people", "2", "--agents", "2"])
        .args(["--minutes", "0.1", "--settle-secs", "5"])
        .arg("--corpus")
        .arg(&data)
        .arg("--work")
        .arg(dir.join("work"))
        .arg("--host")
        .arg(&deve)
        .arg("--out")
        .arg(&out)
        .stderr(Stdio::piped());
    let mut load = load.process_group(0).spawn().unwrap();
    let (line, lines) = std::sync::mpsc::channel();
    let stderr = load.stderr.take().unwrap();
    std::thread::spawn(move || {
        for read in io::BufReader::new(stderr).lines().map_while(Result::ok) {
            eprintln!("{read}");
            let _ = line.send(read);
        }
    });
    let started = lines.recv_timeout(Duration::from_secs(120));
    if started.as_deref() != Ok("load: generators started") {
        signal("KILL", &format!("-{}", load.id()));
        panic!("the load did not start: {started:?}");
    }
    std::thread::sleep(Duration::from_secs(2));
    let found = Command::new("pgrep")
        .args(["-P", &load.id().to_string()])
        .output()
        .unwrap();
    let host = String::from_utf8(found.stdout).unwrap().trim().to_string();
    assert!(host.parse::<u32>().is_ok(), "one host: {host:?}");
    assert!(signal("STOP", &host));
    // The window, the settle deadline, and a minute in which a stopped host
    // does not end.
    let status = ended(
        &mut load,
        Duration::from_secs(150),
        "a load on a stopped host",
    );
    assert!(!status.success());

    let v: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(v["exit_code"], 1);
    let why = v["failure"].as_str().unwrap();
    assert!(why.contains("within 5 s of the window"), "{why}");
    assert!(v["stop_error"].as_str().is_some(), "{}", v["stop_error"]);
    let void = v["void_because"].to_string();
    assert!(void.contains("within 5 s of the window"), "{void}");
    assert!(void.contains("the host did not stop"), "{void}");
    // What was answered before the host stopped is in the artifact.
    assert!(v["counts"]["committed"].as_u64().unwrap() > 0);
    assert!(!signal("0", &host), "the host is still there");
}

#[test]
fn writer_commits_a_request_in_parts_with_commands_beside_it() {
    let (scratch, deve, data) = stand("writer");
    let dir = &scratch.0;
    let out = dir.join("writer.json");
    // Run B's shape. Slower commands than run B's: on a slow machine one takes
    // longer than 50 ms, and the backlog would make up most of the run.
    let more = ["--runs", "2", "--cadence-ms", "500"];
    wire("writer", &data, &dir.join("work"), &deve, &out, &more);

    let v = artifact(&out, "ipc_writer_latency");
    let requests = v["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request["refused"], Value::Null);
        assert_eq!(request["gave_up"], serde_json::json!([]));
        assert_eq!(request["ops"], 10_000);
        assert_eq!(request["bytes"], 16 << 20);
        assert_eq!(request["parts"], 64);
        let n = |key| request[key].as_u64().unwrap();
        let fixed = 155 + 32 * n("heads") + 12 * 10_000;
        assert_eq!(n("bytes"), fixed + n("text_bytes"));
    }
    let control = &v["limit_control"];
    assert_eq!(control["ops"], 10_001);
    assert_eq!(control["code"], "TooManyChanges");
    assert_eq!(control["op_count"], 0);
    assert_eq!(control["heads_unchanged"], true);
    for beside in ["before", "settling", "after"] {
        let seen = &v["latency"][beside];
        assert!(seen["sent"].as_u64().unwrap() > 0, "{beside}");
        assert_eq!(seen["refused"], serde_json::json!({}), "{beside}");
    }
    // A connection closed while the engine settles keeps its slot until the
    // engine has seen it close, so a later one may be refused: a result, and
    // the only refusal there may be.
    let new = &v["latency"]["new_connection"];
    assert!(new["sent"].as_u64().unwrap() > 0);
    let refused = new["refused"].as_object().unwrap();
    assert!(
        refused.keys().all(|why| why.contains("connection limit")),
        "{refused:?}"
    );
    assert_eq!(v["failed"], Value::Null);
}

#[test]
fn ready_times_a_start_after_each_kind_of_cut_commit() {
    let (scratch, deve, data) = stand("ready");
    let dir = &scratch.0;
    // A store an earlier run would have left.
    let mut prepare = Command::new(env!("CARGO_BIN_EXE_wire"));
    prepare
        .args(["prepare", "--corpus"])
        .arg(&data)
        .arg("--work")
        .arg(dir.join("earlier"))
        .stdout(Stdio::null());
    finish(prepare, "wire prepare");
    let out = dir.join("ready.json");
    let earlier = dir.join("earlier");
    let more = ["--samples", "1", "--from", earlier.to_str().unwrap()];
    wire("ready", &data, &dir.join("work"), &deve, &out, &more);

    let v = artifact(&out, "ipc_host_ready_measurement");
    assert_eq!(v["repair_modes"], serde_json::json!(["full", "quick"]));
    let starts = v["samples"].as_array().unwrap();
    assert_eq!(starts.len(), 2);
    for (start, quick) in starts.iter().zip([false, true]) {
        assert_eq!(start["recovery_required"], true);
        assert_eq!(start["two_phase_commit"], quick);
        // Both cuts need D119's full check, including the one with
        // allocator state recorded. The header still distinguishes them.
        assert_eq!(start["mode"], if quick { "quick" } else { "full" });
        let steps = start["full_repair_callbacks"].as_u64().unwrap();
        assert!(steps > 0);
        assert!(start["ready_ns"].as_u64().unwrap() > 0);
    }
    let copied = sha256_file(&earlier.join("store/ledger.redb")).unwrap();
    assert_eq!(v["inputs_sha256"]["store_db"], copied);
}

#[test]
fn ready_keeps_its_artifact_when_a_start_fails() {
    let scratch = Scratch::new("unready");
    let dir = &scratch.0;
    let data = dir.join("corpus");
    corpus(&data, dir);
    let out = dir.join("ready.json");
    let mut ready = Command::new(env!("CARGO_BIN_EXE_wire"));
    ready
        .args(["ready", "--smoke", "--samples", "1", "--corpus"])
        .arg(&data)
        .arg("--work")
        .arg(dir.join("work"))
        // A host that ends at once.
        .args(["--host", "/usr/bin/false", "--out"])
        .arg(&out);
    let mut ready = ready.process_group(0).spawn().unwrap();
    assert!(!ended(&mut ready, DEADLINE, "wire ready").success());

    let v: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(v["exit_code"], 1);
    let why = v["failed"].as_str().unwrap();
    assert!(why.starts_with("full start 0"), "{why}");
    assert_eq!(v["samples"], serde_json::json!([]));
}

#[test]
fn idle_reads_memory_by_connection_and_times_commands_beside_transfers() {
    let (scratch, deve, data) = stand("idle");
    let dir = &scratch.0;
    let out = dir.join("idle.json");
    let latency = dir.join("transfer.json");
    let more = [
        "--settle-ms",
        "100",
        "--transfer-secs",
        "1",
        "--latency-out",
        latency.to_str().unwrap(),
    ];
    wire("idle", &data, &dir.join("work"), &deve, &out, &more);

    let v = artifact(&out, "ipc_buffer_idle_measurement");
    let readings = v["idle_memory"]["resident_bytes_by_connections"]
        .as_array()
        .unwrap();
    let connections = deve_protocol::limits::HostLimits::default().connections;
    assert_eq!(v["connections"], connections);
    assert_eq!(readings.len(), connections as usize + 1);
    assert_eq!(v["samples"], readings.len());
    assert!(readings.iter().all(|r| r.as_u64().unwrap() > 0));
    // Even after measuring every slot, an extra connection must see the limit.
    let one_more = v["idle_memory"]["one_more"].as_str().unwrap();
    assert!(one_more.starts_with("refused"), "{one_more}");
    assert!(one_more.contains("connection limit"), "{one_more}");

    let v = artifact(&latency, "ipc_buffer_latency_measurement");
    assert_eq!(v["transfer_size"], 16 << 20);
    assert_eq!(v["failed"], Value::Null);
    assert_eq!(v["gave_up"], Value::Null);
    assert!(v["transfers"].as_u64().unwrap() >= 1);
    for window in ["small_command_p99", "outside_transfers"] {
        assert!(v[window]["sent"].as_u64().unwrap() > 0, "{window}");
        assert_eq!(v[window]["refused"], serde_json::json!({}), "{window}");
    }
}
