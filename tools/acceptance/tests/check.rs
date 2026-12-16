use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

const MATRIX: &str = include_str!("fixtures/workspace/flows.toml");
const GATE: &str = include_str!("fixtures/workspace/sample/tests/gate.rs");

fn copy(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for item in fs::read_dir(src).unwrap() {
        let item = item.unwrap();
        if item.file_name() == "target" {
            continue;
        }
        let dest = dst.join(item.file_name());
        if item.path().is_dir() {
            copy(&item.path(), &dest)
        } else {
            fs::copy(item.path(), dest).unwrap();
        }
    }
}

struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str) -> Self {
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ns = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = tool.join(format!("target/{name}-{ns}"));
        // Borrow an existing HEAD without committing or changing the caller's index.
        assert!(
            Command::new("git")
                .args([
                    "clone",
                    "--quiet",
                    "--shared",
                    "--no-checkout",
                    "--single-branch"
                ])
                .arg(tool.join("../.."))
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        copy(&tool.join("tests/fixtures/workspace"), &root);
        let dest = root.join("tools/acceptance");
        copy(&tool.join("src"), &dest.join("src"));
        for name in ["Cargo.toml", "Cargo.lock"] {
            fs::copy(tool.join(name), dest.join(name)).unwrap();
        }
        fs::copy(
            tool.join("../../rust-toolchain.toml"),
            root.join("rust-toolchain.toml"),
        )
        .unwrap();
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args([
                    "add",
                    "sample",
                    "helper",
                    "other",
                    "tools/acceptance",
                    "Cargo.toml",
                    "Cargo.lock",
                    "rust-toolchain.toml"
                ])
                .status()
                .unwrap()
                .success()
        );
        Self(root)
    }

    fn run(&self, args: &[&str], ok: bool, fail: bool) -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_deve-acceptance"));
        command
            .current_dir(&self.0)
            .args(args)
            .args(["--json", "--matrix", "flows.toml"])
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("FIXTURE_FAIL");
        if fail {
            command.env("FIXTURE_FAIL", "1");
        }
        let out = command.output().unwrap();
        let json: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"));
        assert_eq!(out.status.code(), Some(if ok { 0 } else { 1 }), "{json}");
        json
    }
    fn write(&self, path: &str, contents: &str) {
        fs::write(self.0.join(path), contents).unwrap()
    }
    fn records(&self) -> Vec<PathBuf> {
        fs::read_dir(self.0.join(".git/deve/acceptance-ledger/first"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn discovery_rejects_renamed_ignored_compiled_out_orphan_and_ambiguous() {
    let f = Fixture::new("discovery");
    for (name, issue) in [
        ("ignored", "ignored test"),
        ("gated", "test not listed"),
        ("orphan", "test not listed"),
    ] {
        f.write(
            "flows.toml",
            &MATRIX.replace("\"bound\"", &format!("\"{name}\"")),
        );
        let json = f.run(&["check"], false, false);
        assert!(
            json["findings"][0]["message"]
                .as_str()
                .unwrap()
                .contains(issue),
            "{json}"
        );
        assert!(
            json["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "BLOCKED")
        );
    }
    f.write(
        "flows.toml",
        &MATRIX.replace("\"bound\"", "\"gated\"").replacen(
            "inputs =",
            "features = [\"sample/enabled\"]\ninputs =",
            1,
        ),
    );
    f.run(&["check"], true, false);
    f.write("flows.toml", MATRIX);
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace("fn bound()", "fn renamed()"),
    );
    assert!(
        f.run(&["check"], false, false)
            .to_string()
            .contains("test not listed")
    );
    f.write("sample/tests/gate.rs", GATE);
    fs::create_dir(f.0.join("other/tests")).unwrap();
    f.write("other/tests/gate.rs", "#[test] fn duplicate(){}");
    assert!(
        f.run(&["check"], false, false)
            .to_string()
            .contains("ambiguous binary")
    );
}

#[test]
fn lint_closed_and_external_inputs() {
    let f = Fixture::new("lint");
    f.write(
        "flows.toml",
        &MATRIX
            .lines()
            .filter(|s| !s.starts_with("tests ="))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("\"required\"", "\"planned\""),
    );
    assert_eq!(
        f.run(&["lint"], false, false)["findings"][0]["code"],
        "overdue"
    );
    f.write(
        "flows.toml",
        &MATRIX.replace("inputs = [\"input.txt\"]", ""),
    );
    for code in [
        GATE,
        r#"include_bytes!(r"../../input.txt")"#,
        r#"Path::new(env!("CARGO_MANIFEST_DIR")).join("../input.txt")"#,
        r#"let base = Path::new(env!("CARGO_MANIFEST_DIR")); base.join("..").join("input.txt")"#,
        r#"include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../input.txt"))"#,
    ] {
        f.write("sample/tests/gate.rs", code);
        assert_eq!(
            f.run(&["lint"], false, false)["findings"][0]["code"],
            "undeclared_input"
        );
    }
}

#[test]
fn failure_is_local_and_does_not_publish_corruption_reruns() {
    let f = Fixture::new("records");
    let json = f.run(&["check", "--lane", "pr"], true, false);
    assert_eq!(json["rows"][0]["status"], "RAN PASS");
    let path = f.records().pop().unwrap();
    let old = fs::read(&path).unwrap();
    let json = f.run(&["check", "--no-reuse"], false, true);
    assert_eq!(json["rows"][0]["status"], "NOT TESTED", "{json}");
    assert_eq!(json["rows"][1]["status"], "RAN PASS");
    assert_eq!(fs::read(&path).unwrap(), old);
    for data in [
        b"broken".to_vec(),
        String::from_utf8(old)
            .unwrap()
            .replace("\"first\"", "\"wrong\"")
            .into_bytes(),
    ] {
        fs::write(&path, data).unwrap();
        let json = f.run(&["check"], false, false);
        assert_eq!(json["findings"][0]["code"], "invalid_record");
        assert_eq!(json["rows"][0]["invalid_record"], true);
        assert_eq!(json["rows"][0]["status"], "RAN PASS");
        assert_eq!(json["rows"][1]["status"], "REUSED PASS");
    }
    f.run(&["check", "--no-reuse"], true, false);
    assert_eq!(
        f.run(&["check"], true, false)["rows"][0]["status"],
        "REUSED PASS"
    );
}

#[test]
fn input_changes_force_execution_and_keep_eight() {
    let f = Fixture::new("inputs");
    let check = || f.run(&["check", "--row", "first"], true, false)["rows"][0]["status"].clone();
    assert_eq!(check(), "RAN PASS");
    f.write("sample/ignored-untracked.txt", "ignored");
    f.write("flows.toml", &MATRIX.replace("second test", "other test"));
    assert_eq!(check(), "REUSED PASS");
    for path in [
        "sample/tests/gate.rs",
        "helper/src/lib.rs",
        "other/src/lib.rs",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "tools/acceptance/src/main.rs",
        "input.txt",
        "flows.toml",
    ] {
        let mut contents = fs::read_to_string(f.0.join(path)).unwrap();
        if path == "flows.toml" {
            contents = contents.replacen("outcome =", "outcome  =", 1);
        } else {
            contents.push('\n');
        }
        f.write(path, &contents);
        assert_eq!(check(), "RAN PASS", "unchanged fingerprint for {path}");
    }
    assert_eq!(f.records().len(), 8);
    f.write("input.txt", "changed");
    assert_eq!(
        f.run(&["check", "--row", "first"], false, false)["findings"][0]["code"],
        "execution"
    );
    assert_eq!(f.records().len(), 8);
}

#[test]
fn build_and_ledger_errors_block_all_selected_rows() {
    let f = Fixture::new("blocked");
    f.write(
        "sample/tests/gate.rs",
        "compile_error!(\"fixture build failed\");",
    );
    let json = f.run(&["check"], false, false);
    assert!(json.to_string().contains("fixture build failed"), "{json}");
    assert!(
        json["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "BLOCKED")
    );
    assert!(!f.0.join(".git/deve/acceptance-ledger/first").exists());
    f.write("sample/tests/gate.rs", GATE);
    f.write(".git/deve/acceptance-ledger/first", "not a directory");
    let json = f.run(&["check"], false, false);
    assert_eq!(json["findings"][0]["code"], "environment");
    assert!(
        json["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "BLOCKED")
    );
    assert!(!f.0.join(".git/deve/acceptance-ledger/second").exists());
}
