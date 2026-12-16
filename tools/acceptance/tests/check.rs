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
        Self::create(tool, root)
    }

    fn create(tool: &Path, root: PathBuf) -> Self {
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
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::copy(root.join("spec.md"), root.join("docs/spec.md")).unwrap();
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
                    "docs/spec.md",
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
        self.with_env(args, ok, if fail { &[("FIXTURE_FAIL", "1")] } else { &[] })
    }
    fn with_env(&self, args: &[&str], ok: bool, vars: &[(&str, &str)]) -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_deve-acceptance"));
        command
            .current_dir(&self.0)
            .args(args)
            .args(["--json", "--matrix", "flows.toml"])
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("FIXTURE_FAIL");
        command.envs(vars.iter().copied());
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
    for (i, (name, issue)) in [
        ("ignored", "ignored test"),
        ("gated", "test not listed"),
        ("orphan", "test not listed"),
    ]
    .into_iter()
    .enumerate()
    {
        f.write(
            "flows.toml",
            &MATRIX.replace("\"bound\"", &format!("\"{name}\"")),
        );
        let json = f.run(&["check"], false, false);
        assert_eq!(
            json["rows"][1]["status"],
            if i == 0 { "RAN PASS" } else { "REUSED PASS" },
            "{json}"
        );
        assert_eq!(json["rows"][0]["status"], "BLOCKED");
        assert_eq!(json["findings"].as_array().unwrap().len(), 1);
        let finding = &json["findings"][0];
        assert_eq!(finding["code"], "discovery");
        assert_eq!(finding["location"], "first");
        let message = finding["message"].as_str().unwrap();
        assert!(
            message.contains(issue) && message.contains(&format!("sample::gate::{name}")),
            "{json}"
        );
        assert_eq!(json["well_formed"], true);
        assert_eq!(json["execution_checked"], false);
        assert!(f.0.join(".git/deve/acceptance-ledger/second").exists());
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
    let renamed = f.run(&["check"], false, false);
    assert_eq!(renamed["findings"][0]["code"], "discovery");
    assert_eq!(renamed["rows"][1]["status"], "RAN PASS");
    assert!(
        renamed["rows"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("test not listed")
    );
    f.write("sample/tests/gate.rs", GATE);
    fs::create_dir(f.0.join("other/tests")).unwrap();
    f.write("other/tests/gate.rs", "#[test] fn duplicate(){}");
    let ambiguous = f.run(&["check"], false, false);
    assert_eq!(ambiguous["findings"].as_array().unwrap().len(), 2);
    for row in ambiguous["rows"].as_array().unwrap() {
        assert_eq!(row["status"], "BLOCKED");
        assert!(row["reason"].as_str().unwrap().contains("ambiguous binary"));
    }
    // Both rows above used the ambiguous target. Move just the second
    // binding to a unique binary, then remove the first target altogether.
    f.write("other/tests/unique.rs", "#[test] fn second(){}");
    let separate = MATRIX.replace(
        r#"binary = "sample::gate", test = "second""#,
        r#"binary = "other::unique", test = "second""#,
    );
    f.write("flows.toml", &separate);
    let json = f.run(&["check"], false, false);
    assert_eq!(json["rows"][0]["status"], "BLOCKED");
    assert_eq!(json["rows"][1]["status"], "RAN PASS");
    fs::rename(
        f.0.join("sample/tests/gate.rs"),
        f.0.join("sample/tests/moved.rs"),
    )
    .unwrap();
    let missing = f.run(&["check"], false, false);
    assert_eq!(missing["findings"][0]["code"], "discovery");
    assert_eq!(
        missing["rows"][0]["reason"],
        "missing binary for sample::gate::bound"
    );
    assert_eq!(missing["rows"][1]["status"], "REUSED PASS");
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
    assert_eq!(json["execution_checked"], true);
    f.write("flows.toml", &MATRIX.replace("\"bound\"", "\"ignored\""));
    let mixed = f.run(&["check"], false, false);
    assert_eq!(mixed["rows"][0]["status"], "BLOCKED");
    assert_eq!(mixed["rows"][1]["status"], "REUSED PASS");
    assert_eq!(mixed["execution_checked"], false);
    f.write("flows.toml", MATRIX);
    let path = f.records().pop().unwrap();
    let old = fs::read(&path).unwrap();
    let json = f.run(&["check", "--no-reuse"], false, true);
    assert_eq!(json["rows"][0]["status"], "NOT TESTED", "{json}");
    assert_eq!(json["execution_checked"], true);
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
    let json = f.run(&["check"], true, false);
    assert_eq!(json["rows"][0]["status"], "REUSED PASS");
    assert_eq!(json["execution_checked"], true);
}

#[test]
fn input_changes_force_execution_and_keep_eight() {
    let f = Fixture::new("inputs");
    let check = || f.run(&["check", "--row", "first"], true, false)["rows"][0]["status"].clone();
    assert_eq!(check(), "RAN PASS");
    f.write(".gitignore", "/target/\nignored-untracked.txt\n");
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
    let reports = f.0.join("target/nextest");
    let dirs = fs::read_dir(&reports)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with("acceptance-"))
        .collect::<Vec<_>>();
    assert_eq!(dirs.len(), 8, "{dirs:?}");
    for record in f.records() {
        let record: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
        let xml = Path::new(record["report"].as_str().unwrap());
        assert!(xml.starts_with(&reports) && xml.is_file());
        use sha2::{Digest, Sha256};
        assert_eq!(
            record["junit_sha256"],
            format!("{:x}", Sha256::digest(fs::read(xml).unwrap()))
        );
    }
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
    assert_eq!(json["execution_checked"], false);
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

#[test]
fn observation_cannot_bind_tests() {
    let f = Fixture::new("observe");
    f.write(
        "flows.toml",
        &MATRIX.replacen("mode =", "kind = \"observation\"\nmode =", 1),
    );
    let json = f.run(&["check"], false, true);
    assert_eq!(json["rows"][0]["kind"], "observation");
    assert_eq!(json["rows"][0]["status"], "BLOCKED");
    assert_eq!(json["rows"][1]["kind"], "gate");
    assert_eq!(json["rows"][1]["status"], "RAN PASS");
    assert_eq!(json["execution_checked"], false);
}

#[test]
fn untracked_spec_and_missing_matrix_fail_lint() {
    let f = Fixture::new("paths");
    f.write("docs/copy.md", "# Sample\n");
    f.write(
        "flows.toml",
        &MATRIX.replace("docs/spec.md", "docs/copy.md"),
    );
    assert_eq!(
        f.run(&["lint"], false, false)["findings"][0]["code"],
        "spec_path"
    );
    #[cfg(unix)]
    {
        fs::rename(f.0.join("docs/spec.md"), f.0.join("saved.md")).unwrap();
        std::os::unix::fs::symlink(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workspace/spec.md"),
            f.0.join("docs/spec.md"),
        )
        .unwrap();
        f.write("flows.toml", MATRIX);
        assert_eq!(
            f.run(&["lint"], false, false)["findings"][0]["code"],
            "spec_path"
        );
    }
    fs::rename(f.0.join("flows.toml"), f.0.join("saved.toml")).unwrap();
    assert_eq!(
        f.run(&["lint"], false, false)["findings"][0]["code"],
        "matrix_read"
    );
}

#[test]
fn untracked_module_and_unrelated_member_feature_force_failures() {
    let f = Fixture::new("untracked");
    let check = |ok| f.run(&["check", "--row", "first"], ok, false);
    f.write("helper/src/lib.rs", "mod util; pub use util::EXPECTED;");
    f.write("helper/src/util.rs", r#"pub const EXPECTED:&str="one";"#);
    assert_eq!(check(true)["rows"][0]["status"], "RAN PASS");
    assert_eq!(check(true)["rows"][0]["origin_dirty"], true);
    f.write("helper/src/util.rs", r#"pub const EXPECTED:&str="two";"#);
    assert_eq!(check(false)["findings"][0]["code"], "execution");

    fs::create_dir_all(f.0.join("extra/src")).unwrap();
    f.write("extra/src/lib.rs", "");
    f.write(
        "Cargo.toml",
        &include_str!("fixtures/workspace/Cargo.toml").replace("\"other\"", "\"other\",\"extra\""),
    );
    f.write(
        "helper/Cargo.toml",
        &format!(
            "{}\n[features]\nx=[]\n",
            include_str!("fixtures/workspace/helper/Cargo.toml")
        ),
    );
    f.write(
        "helper/src/lib.rs",
        r#"pub const EXPECTED:&str=if cfg!(feature="x") {"two"} else {"one"};"#,
    );
    let extra = r#"[package]
name="extra"
version.workspace=true
edition="2024"
[dependencies]
helper={path="../helper"}
"#;
    f.write("extra/Cargo.toml", extra);
    f.write(
        "Cargo.lock",
        &format!(
            "{}\n[[package]]\nname=\"extra\"\nversion=\"0.0.0\"\ndependencies=[\"helper\"]\n",
            include_str!("fixtures/workspace/Cargo.lock")
        ),
    );
    let pass = check(true);
    f.write(
        "extra/Cargo.toml",
        &extra.replace("}", ",features=[\"x\"]}"),
    );
    let fail = check(false);
    assert_eq!(fail["findings"][0]["code"], "execution", "{fail}");
    assert_ne!(
        fail["rows"][0]["fingerprint"],
        pass["rows"][0]["fingerprint"]
    );
}

#[test]
fn environment_and_ignored_config_control_reuse() {
    let f = Fixture::new("env");
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace(
            "fn bound() {",
            r#"fn bound() {
        assert!(std::env::var_os("PROPTEST_CASES").is_none());
        for prefix in ["RUST","CARGO","NEXTEST"] {
            assert!(std::env::var_os(format!("{prefix}_FIXTURE")).is_none());
        }"#,
        ),
    );
    let check = |ok, vars: &[(&str, &str)]| f.with_env(&["check", "--row", "first"], ok, vars);
    let pass = check(true, &[]);
    let cleared = check(
        true,
        &[
            ("PROPTEST_CASES", "1"),
            ("CARGO_PKG_VERSION", "bogus"),
            ("CARGO_TERM_COLOR", "never"),
        ],
    );
    assert_eq!(cleared["rows"][0]["status"], "REUSED PASS", "{cleared}");
    assert!(cleared["notice"].as_str().unwrap().contains("PROPTEST_"));
    f.with_env(&["check", "--no-reuse"], true, &[("PROPTEST_CASES", "1")]);
    for name in [
        "FIXTURE_FAIL",
        "RUST_FIXTURE",
        "CARGO_FIXTURE",
        "NEXTEST_FIXTURE",
    ] {
        let fail = check(false, &[(name, "1")]);
        assert_eq!(fail["findings"][0]["code"], "execution", "{fail}");
        assert_ne!(
            fail["rows"][0]["fingerprint"],
            pass["rows"][0]["fingerprint"]
        );
    }
    fs::create_dir(f.0.join(".config")).unwrap();
    f.write(
        ".config/nextest.toml",
        "[profile.default]\nfail-fast = false\n",
    );
    assert_eq!(check(true, &[])["rows"][0]["status"], "RAN PASS");
    fs::create_dir(f.0.join(".cargo")).unwrap();
    f.write(".gitignore", "/target/\nconfig.toml\n");
    f.write(".cargo/config.toml", "[env]\nFIXTURE_FAIL=\"1\"");
    assert_eq!(check(false, &[])["findings"][0]["code"], "execution");
    f.write(".cargo/config.toml", "[env]\nPROPTEST_CASES=\"1\"");
    assert!(check(false, &[]).to_string().contains("inject PROPTEST_"));
}

#[test]
fn workspace_timeout_terminates_a_slow_case_without_losing_its_peer() {
    let f = Fixture::new("timeout");
    fs::create_dir(f.0.join(".config")).unwrap();
    f.write(
        ".config/nextest.toml",
        r#"[profile.default]
slow-timeout = { period = "1s", terminate-after = 1, grace-period = "1s" }
"#,
    );
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace(
            "fn bound() {",
            "fn bound() { std::thread::sleep(std::time::Duration::from_secs(5));",
        ),
    );
    let result = f.run(&["check"], false, false);
    assert_eq!(result["findings"][0]["code"], "execution", "{result}");
    assert_eq!(result["rows"][0]["status"], "NOT TESTED");
    assert_eq!(result["rows"][1]["status"], "RAN PASS");
    let peer = f.run(&["check", "--row", "second"], true, false);
    assert_eq!(peer["rows"][0]["status"], "REUSED PASS");
}

#[test]
fn ancestor_and_cargo_home_config_are_inputs() {
    let outer = Fixture::new("ancestor");
    let f = Fixture::create(Path::new(env!("CARGO_MANIFEST_DIR")), outer.0.join("inner"));
    let home = outer.0.join("home");
    fs::create_dir(&home).unwrap();
    let check = |ok| {
        f.with_env(
            &["check", "--row", "first"],
            ok,
            &[("CARGO_HOME", home.to_str().unwrap())],
        )
    };
    assert_eq!(check(true)["rows"][0]["status"], "RAN PASS");
    outer.write("home/config.toml", "[env]\nFIXTURE_FAIL=\"1\"");
    assert_eq!(check(false)["findings"][0]["code"], "execution");
    outer.write("home/config.toml", "# no env");
    assert_eq!(check(true)["rows"][0]["status"], "RAN PASS");
    fs::create_dir(outer.0.join(".cargo")).unwrap();
    outer.write(".cargo/config", "[env]\nFIXTURE_FAIL=\"1\"");
    assert_eq!(check(false)["findings"][0]["code"], "execution");
}

#[test]
fn features_are_local_and_single_selection_has_same_identity() {
    let f = Fixture::new("features");
    let matrix = MATRIX.replace("\"bound\"", "\"gated\"").replace(
        "test = \"second\" }]",
        "test = \"gated\" }]\nfeatures = [\"sample/enabled\"]",
    );
    f.write("flows.toml", &matrix);
    let full = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(full["rows"][0]["status"], "BLOCKED");
    assert_eq!(full["rows"][1]["status"], "RAN PASS");
    for (i, id) in ["first", "second"].iter().enumerate() {
        let one = f.run(&["check", "--no-reuse", "--row", id], i == 1, false);
        assert_eq!(one["rows"][0], full["rows"][i]);
    }
    f.write(
        "flows.toml",
        &MATRIX.replacen("inputs =", "features = [\"sample/enabeld\"]\ninputs =", 1),
    );
    let result = f.run(&["check"], false, false);
    assert_eq!(result["findings"][0]["code"], "discovery");
    assert_eq!(result["rows"][1]["status"], "RAN PASS");
    for bad in [
        MATRIX.replacen("#Sample", "#Missing", 1),
        MATRIX.replacen("mode = \"automated\"", "mode = 42", 1),
    ] {
        f.write("flows.toml", &bad);
        let result = f.run(&["check"], false, false);
        assert_eq!(result["rows"][0]["status"], "BLOCKED");
        assert_eq!(result["rows"][1]["status"], "REUSED PASS");
    }
}

#[test]
fn regression_file_keeps_failure_and_independent_success() {
    let f = Fixture::new("persist");
    fs::create_dir(f.0.join("other/tests")).unwrap();
    f.write("other/tests/unique.rs", "#[test] fn second(){}");
    f.write(
        "flows.toml",
        &MATRIX.replace(
            "sample::gate\", test = \"second",
            "other::unique\", test = \"second",
        ),
    );
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace(
            "fn bound() {",
            r#"fn bound() {
        std::fs::write("regressions.txt","seed").unwrap();"#,
        ),
    );
    let first = f.run(&["check", "--no-reuse"], false, true);
    let reason = first["rows"][0]["reason"].as_str().unwrap();
    assert!(
        reason.contains("bound failed") && reason.contains("sample/regressions.txt"),
        "{first}"
    );
    assert_eq!(first["rows"][1]["status"], "RAN PASS");
    assert_eq!(
        f.run(&["check"], true, false)["rows"][1]["status"],
        "REUSED PASS"
    );
}

#[test]
fn heavy_ignored_test_requires_release_and_can_be_skipped() {
    let f = Fixture::new("heavy");
    f.write(
        "flows.toml",
        &MATRIX.replace("\"bound\"", "\"ignored\"").replacen(
            "inputs =",
            "heavy = true\ninputs =",
            1,
        ),
    );
    f.write("sample/tests/gate.rs",&GATE.replace("fn ignored() {}", "fn ignored() { assert!(!cfg!(debug_assertions)); std::fs::write(\"../ran\",\"yes\").unwrap(); }"));
    let skip = f.run(&["check", "--skip-heavy"], true, false);
    assert_eq!(skip["rows"][0]["status"], "SKIPPED");
    assert!(!f.0.join("ran").exists());
    assert_eq!(
        f.run(&["check"], true, false)["rows"][0]["status"],
        "RAN PASS"
    );
    assert!(f.0.join("ran").exists());
}

#[cfg(unix)]
#[test]
fn compiler_identity_is_a_miss_and_old_record_is_preserved() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("toolchain");
    let shim = f.0.join("rustc-shim");
    let check = || {
        f.with_env(
            &["check", "--row", "first"],
            true,
            &[("RUSTC", shim.to_str().unwrap())],
        )
    };
    for (id, expected) in [("a", "RAN PASS"), ("b", "RAN PASS"), ("a", "REUSED PASS")] {
        f.write("rustc-shim",&format!("#!/bin/sh\nif [ \"$1\" = -Vv ]; then rustc -Vv; echo fixture-{id}; else exec rustc \"$@\"; fi\n"));
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
        let json = check();
        assert_eq!(json["rows"][0]["invalid_record"], false);
        assert_eq!(json["rows"][0]["status"], expected);
    }
    assert_eq!(f.records().len(), 2);
}

#[test]
fn publish_error_blocks_and_drops_prepared_files() {
    let f = Fixture::new("publish");
    let dir = f.0.join(".git/deve/acceptance-ledger");
    fs::create_dir_all(&dir).unwrap();
    f.write(".git/deve/acceptance-ledger/second", "not a directory");
    let json = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(json["findings"][0]["code"], "environment");
    assert!(
        json["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "BLOCKED")
    );
    assert!(f.records().is_empty());
}

#[test]
fn lint_rejects_patch_and_nonmember_paths() {
    let f = Fixture::new("paths");
    let manifest = include_str!("fixtures/workspace/Cargo.toml");
    f.write(
        "Cargo.toml",
        &format!("{manifest}\n[patch.crates-io]\nhelper={{path=\"helper\"}}"),
    );
    assert!(
        f.run(&["lint"], false, false)
            .to_string()
            .contains("[patch]")
    );
    f.write(
        "Cargo.toml",
        &manifest.replace("members =", "exclude = [\"extra\"]\nmembers ="),
    );
    fs::create_dir_all(f.0.join("extra/src")).unwrap();
    f.write(
        "extra/Cargo.toml",
        "[package]\nname=\"extra\"\nversion=\"0.0.0\"\nedition=\"2024\"\n",
    );
    f.write("extra/src/lib.rs", "");
    f.write(
        "sample/Cargo.toml",
        &format!(
            "{}\nextra={{path=\"../extra\"}}",
            include_str!("fixtures/workspace/sample/Cargo.toml")
        ),
    );
    let json = f.run(&["check"], false, false);
    assert!(
        json.to_string().contains("not a workspace member"),
        "{json}"
    );
}

#[test]
fn writing_a_new_input_blocks_only_dependent_passes() {
    let f = Fixture::new("changed");
    fs::create_dir(f.0.join("other/tests")).unwrap();
    f.write("other/tests/unique.rs", "#[test] fn second(){}");
    f.write(
        "flows.toml",
        &MATRIX.replace(
            "sample::gate\", test = \"second",
            "other::unique\", test = \"second",
        ),
    );
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace(
            "fn bound() {",
            r#"fn bound() {
        std::fs::write("regressions.txt","seed").unwrap();"#,
        ),
    );
    let json = f.run(&["check"], false, false);
    assert_eq!(json["rows"][0]["status"], "BLOCKED");
    assert!(
        json["rows"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("sample/regressions.txt")
    );
    assert_eq!(json["rows"][1]["status"], "RAN PASS");
    assert_eq!(
        f.run(&["check"], true, false)["rows"][1]["status"],
        "REUSED PASS"
    );
}

#[test]
fn observation_is_overdue_after_closure() {
    let f = Fixture::new("overdue");
    f.write(
        "flows.toml",
        &MATRIX
            .replacen(
                "state = \"required\"",
                "state = \"planned\"\nkind = \"observation\"",
                1,
            )
            .replace(
                "tests = [{ binary = \"sample::gate\", test = \"bound\" }]",
                "",
            ),
    );
    let result = f.run(&["check"], false, false);
    assert_eq!(result["findings"][0]["code"], "overdue");
    assert_eq!(result["rows"][0]["status"], "BLOCKED");
    assert_eq!(result["rows"][1]["status"], "RAN PASS");
}
