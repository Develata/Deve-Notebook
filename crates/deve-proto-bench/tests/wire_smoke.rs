//! The driver's runs on a small corpus, through the product `deve`, with at most
//! four clients, so they fit the shipped limits. Counts only; no time or size
//! is judged.
#![cfg(feature = "wire")]

use deve_proto_bench::{spike2::corpus::sha256_file, wire::scripted_refusals};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// A hang guard for one command.
const DEADLINE: Duration = Duration::from_secs(600);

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
    let mut child = command.spawn().unwrap();
    let end = Instant::now() + DEADLINE;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{what}: {status}");
            return;
        }
        if Instant::now() > end {
            let _ = child.kill();
            panic!("{what} did not end");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The fields the acceptance row of run A's latency wants. The lock has no
/// TOML reader, so Python's standard library reads the matrix.
fn row_fields() -> Vec<String> {
    let matrix = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/acceptance/flows.toml");
    let read = Command::new("python3")
        .arg("-c")
        .arg(
            r#"
import json, sys, tomllib
with open(sys.argv[1], "rb") as matrix:
    rows = tomllib.load(matrix)["flows"]
print(json.dumps(next(r for r in rows if r["id"] == "ipc_host_tail_latency")["external"]["fields"]))
"#,
        )
        .arg(matrix)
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
    let mut load = Command::new(env!("CARGO_BIN_EXE_wire"));
    load.args(["load", "--smoke", "--people", "2", "--agents", "2"])
        // A line no host can meet: the run still ends well, and says so.
        .args(["--memory-limit", "768000000", "--peak-line", "1"])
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
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["peak_line_verdict"], "missed");
    assert_eq!(v["scale"], "smoke");
    for empty in ["findings", "incomplete"] {
        assert_eq!(v[empty], serde_json::json!([]), "{empty}");
    }
    assert_eq!(v["failure"], Value::Null);
    assert_eq!(v["unpublished"], 0);
    // Both hot documents, as the host has them after the last commit.
    assert_eq!(v["watched"], 2);
    assert_eq!(v["watched_differing"], serde_json::json!([]));

    // The import came whole, over several entries, and reads as its trace.
    assert_eq!(v["imports_differing"], serde_json::json!([]));
    assert_eq!(v["imports"].as_array().unwrap().len(), 1);
    let import = &v["imports"][0];
    assert_eq!(import["frames"], PEER_FRAMES);
    assert_eq!(import["admitted"], PEER_FRAMES);
    assert!(import["entries"].as_u64().unwrap() >= PEER_FRAMES.div_ceil(64));
    assert!(import["completed_ns"].as_u64().is_some());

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
    for field in row_fields() {
        assert!(!v[&field].is_null(), "the row's field {field}");
    }
    assert!(v["memory"]["readings"].as_u64().unwrap() > 0);
    assert!(v["memory"]["host_resident_peak"].as_u64().unwrap() > 0);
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
    // The command that named the refused one, and the redo of the empty undo.
    assert_eq!(seen.rebased, 2);
    assert_eq!(seen.corrected, 1);
    assert_eq!(seen.empty_undo, 1);
    assert_eq!(seen.redo_without_target, 1);
    assert_eq!(seen.text, seen.expected);
}
