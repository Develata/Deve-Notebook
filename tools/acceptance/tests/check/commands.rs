use super::Fixture;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

const COMMANDS: &str = include_str!("../fixtures/workspace/commands.toml");

fn commands(name: &str) -> Fixture {
    let f = Fixture::new(name);
    f.write("flows.toml", COMMANDS);
    f
}

fn read(path: PathBuf) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn command_artifact_reuse_and_local_revocation() {
    let f = commands("command-records");
    let run = f.with_env(
        &["check"],
        true,
        &[("PROPTEST_CASES", "1"), ("CARGO_PKG_NAME", "bad")],
    );
    let first = &run["rows"][0];
    assert_eq!(first["status"], "RAN PASS");
    let record = read(f.records().pop().unwrap());
    let sha = record["source"]["commit"].as_str().unwrap();
    let artifact =
        f.0.join("target/acceptance")
            .join(sha)
            .join(env::consts::OS)
            .join("first.json");
    let data = read(artifact.clone());
    let matrix: toml::Table = COMMANDS.parse().unwrap();
    let contract = &matrix["flows"][0]["external"];
    for field in contract["fields"].as_array().unwrap() {
        assert!(data.get(field.as_str().unwrap()).is_some(), "{data}");
    }
    assert_eq!(data["source_sha"], sha);
    assert_eq!(data["dirty"], true);
    assert_eq!(data["toolchain"], record["source"]["toolchain"]);
    assert_eq!(data["os"], env::consts::OS);
    assert_eq!(data["command"], contract["command"].as_str().unwrap());
    assert_eq!(data["fingerprint"], first["fingerprint"]);
    assert_eq!(data["verdict"], "RAN PASS");
    assert_eq!(data["exit_code"], 0);
    let bytes = fs::read(f.0.join("input.txt")).unwrap();
    assert_eq!(data["stdout_excerpt"], std::str::from_utf8(&bytes).unwrap());
    assert_eq!(
        data["stdout_sha256"],
        format!("{:x}", Sha256::digest(bytes))
    );
    assert_eq!(data["stderr_sha256"], format!("{:x}", Sha256::digest([])));
    let reused = f.run(&["check"], true, false);
    assert_eq!(reused["rows"][0]["status"], "REUSED PASS");
    assert_eq!(reused["rows"][0]["origin"], sha);

    f.write("fail-flag", "on");
    let failed = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(failed["execution_checked"], true);
    assert_eq!(failed["rows"][0]["fingerprint"], first["fingerprint"]);
    assert_eq!(failed["rows"][0]["status"], "NOT TESTED");
    let reason = failed["rows"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("23") && reason.contains("rejected") && reason.len() < 4200);
    assert_eq!(failed["rows"][1]["status"], "RAN PASS");
    assert!(f.records().is_empty());
    let rejected = read(artifact);
    assert_eq!(rejected["exit_code"], 23);
    assert_eq!(rejected["verdict"], "NOT TESTED");
    assert_eq!(
        rejected["stderr_sha256"],
        format!("{:x}", Sha256::digest(format!("rejected {:09000}", 0)))
    );
    let retry = f.run(&["check"], false, false);
    assert_eq!(retry["rows"][0]["status"], "NOT TESTED");
    assert_eq!(retry["rows"][1]["status"], "REUSED PASS");
}

#[test]
fn command_fingerprint_tracks_files_directories_text_and_closures() {
    let f = commands("command-inputs");
    let check = |a: &str, b: &str| {
        let json = f.run(&["check"], true, false);
        assert_eq!(json["rows"][0]["status"], a, "{json}");
        assert_eq!(json["rows"][1]["status"], b, "{json}");
    };
    let ran = "RAN PASS";
    let hit = "REUSED PASS";
    check(ran, ran);
    check(hit, hit);
    f.write("docs/new.txt", "untracked");
    check(ran, hit);
    f.write("docs/new.txt", "changed");
    check(ran, hit);
    f.write("helper/src/new.rs", "// dependency");
    check(hit, ran);
    f.write("input.txt", &"x".repeat(100_000));
    check(ran, ran); // sample also imports input.txt
    let record = f
        .records()
        .into_iter()
        .map(read)
        .max_by_key(|v| v["unix_ns"].as_u64())
        .unwrap();
    let artifact = read(PathBuf::from(record["report"].as_str().unwrap()));
    assert_eq!(artifact["stdout_excerpt"].as_str().unwrap().len(), 4096);
    assert_eq!(
        artifact["stdout_sha256"],
        format!("{:x}", Sha256::digest("x".repeat(100_000)))
    );
    f.write(
        "flows.toml",
        &COMMANDS.replace("cat input.txt", "cat ./input.txt"),
    );
    check(ran, hit);
    let manifest = fs::read_to_string(f.0.join("other/Cargo.toml")).unwrap();
    f.write(
        "other/Cargo.toml",
        &format!("{manifest}\n# unrelated member\n"),
    );
    check(ran, ran);
    let changed = f.with_env(&["check"], true, &[("RUST_COMMAND_FIXTURE", "new")]);
    for row in changed["rows"].as_array().unwrap() {
        assert_eq!(row["status"], ran);
    }
}

#[test]
fn command_contracts_and_planned_selection() {
    let f = commands("command-contracts");
    for (changed, code) in [
        (
            COMMANDS.replace("inputs = [\"input.txt\", \"docs\"]", ""),
            "missing_inputs",
        ),
        (
            COMMANDS.replace("packages = [\"sample\"]", "packages = [\"unknown\"]"),
            "invalid_input",
        ),
        (
            COMMANDS.replace("stdout_excerpt", "dependency_tree"),
            "evidence_field",
        ),
        (
            COMMANDS.replace("lane = \"pr\"", "lane = \"external\""),
            "command_lane",
        ),
    ] {
        f.write("flows.toml", &changed);
        let lint = f.run(&["lint"], false, false);
        assert_eq!(lint["findings"][0]["code"], code, "{lint}");
    }
    f.write("flows.toml", &COMMANDS.replacen("required", "planned", 1));
    let default = f.run(&["check"], true, false);
    assert_eq!(default["rows"][0]["status"], "NOT TESTED");
    assert_eq!(default["rows"][1]["status"], "RAN PASS");
    let explicit = f.run(&["check", "--row", "first"], true, false);
    assert_eq!(explicit["rows"][0]["status"], "RAN PASS");
}

#[test]
fn missing_tool_and_changed_inputs_cannot_publish_a_pass() {
    let f = commands("command-missing");
    for (replacement, reason) in [
        (
            "missing_acceptance_interpreter_3901 input.txt",
            "missing_acceptance_interpreter_3901",
        ),
        ("printf changed >>input.txt", "input changed"),
    ] {
        f.write(
            "flows.toml",
            &COMMANDS.replace("cat input.txt", replacement),
        );
        let json = f.run(&["check", "--row", "first"], false, false);
        assert_eq!(json["rows"][0]["status"], "BLOCKED");
        assert!(
            json["rows"][0]["reason"].as_str().unwrap().contains(reason),
            "{json}"
        );
        assert_eq!(json["execution_checked"], false);
        assert!(!f.0.join(".git/deve/acceptance-ledger/first").exists());
    }
}

#[cfg(unix)]
#[test]
fn missing_bash_blocks_execution() {
    let f = commands("command-bash");
    let dir = f.0.join("bin");
    fs::create_dir(&dir).unwrap();
    for name in ["git", "rustc", "cargo"] {
        let binary = env::split_paths(&env::var_os("PATH").unwrap())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
            .unwrap();
        std::os::unix::fs::symlink(binary, dir.join(name)).unwrap();
    }
    let result = f.with_env(&["check"], false, &[("PATH", dir.to_str().unwrap())]);
    for row in result["rows"].as_array().unwrap() {
        assert_eq!(row["status"], "BLOCKED");
        assert!(
            row["reason"]
                .as_str()
                .unwrap()
                .contains("cannot spawn bash"),
            "{result}"
        );
    }
}

#[test]
fn corrupted_command_evidence_requires_a_fresh_run() {
    let f = commands("command-invalid");
    f.run(&["check"], true, false);
    f.write("target/acceptance/second.json", "{}");
    let invalid = f.run(&["check"], false, false);
    assert_eq!(invalid["rows"][1]["invalid_record"], true);
    assert_eq!(invalid["rows"][1]["status"], "RAN PASS");
    f.run(&["check", "--no-reuse"], true, false);
    let clean = f.run(&["check"], true, false);
    assert_eq!(clean["rows"][1]["status"], "REUSED PASS");
}

#[test]
fn commands_follow_tests_and_publish_independent_evidence() {
    let f = commands("command-mixed");
    let test = super::MATRIX.split("[[flows]]").nth(2).unwrap();
    let command = COMMANDS
        .split("[[flows]]")
        .nth(1)
        .unwrap()
        .replace("cat input.txt", "test -f sample/ran && cat input.txt");
    f.write(
        "flows.toml",
        &format!("due = [\"X\"]\nclosed = []\n[[flows]]{command}[[flows]]{test}"),
    );
    f.write(".gitignore", "/sample/ran\n");
    f.write(
        "sample/tests/gate.rs",
        &super::GATE.replace(
            "fn second() {}",
            "fn second() { std::fs::write(\"ran\", b\"ok\").unwrap(); }",
        ),
    );
    let json = f.run(&["check"], true, false);
    assert_eq!(json["rows"][0]["status"], "RAN PASS");
    assert_eq!(json["rows"][1]["status"], "RAN PASS");
    let hit = f.run(&["check"], true, false);
    assert_eq!(hit["rows"][0]["status"], "REUSED PASS");
    assert_eq!(hit["rows"][1]["status"], "REUSED PASS");
}

#[test]
fn boundary_pipeline_distinguishes_dev_and_normal_edges_in_fixture() {
    let f = commands("command-tree");
    let matrix: toml::Table = include_str!("../../../../docs/acceptance/flows.toml")
        .parse()
        .unwrap();
    let boundary = matrix["flows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"].as_str() == Some("core_dependency_boundary"))
        .unwrap();
    let pipeline = boundary["external"]["command"].as_str().unwrap();
    f.write(
        "flows.toml",
        &COMMANDS
            .replace("packages = [\"sample\"]", "inputs = [\"Cargo.lock\"]")
            .replace("'printf second'", &serde_json::to_string(pipeline).unwrap()),
    );
    let check = |ok| f.run(&["check", "--row", "second"], ok, false)["rows"][0]["status"].clone();
    // The final awk succeeds on empty input. pipefail must preserve Cargo's error.
    assert_eq!(check(false), "NOT TESTED");
    for path in ["sample/Cargo.toml", "helper/Cargo.toml", "Cargo.lock"] {
        let text = fs::read_to_string(f.0.join(path))
            .unwrap()
            .replace("\"sample\"", "\"deve-core\"")
            .replace("\"helper\"", "\"deve-crdt\"")
            .replace("helper =", "deve-crdt =");
        f.write(path, &text);
    }
    assert_eq!(check(true), "RAN PASS");
    assert_eq!(check(true), "REUSED PASS");
    let manifest = fs::read_to_string(f.0.join("sample/Cargo.toml")).unwrap();
    f.write(
        "sample/Cargo.toml",
        &manifest.replace("[dev-dependencies]", "[dependencies]"),
    );
    assert_eq!(check(false), "NOT TESTED");
}
