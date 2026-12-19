//! Exercise the real command contracts against disposable workspaces.
use super::Fixture;
use serde_json::Value;
use std::{fs, process::Command};

fn bind(f: &Fixture, id: &str, inputs: &str) {
    let matrix: toml::Table = include_str!("../../../../docs/acceptance/flows.toml")
        .parse()
        .unwrap();
    let row = matrix["flows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_str() == Some(id))
        .unwrap();
    let mut contract = toml::toml! {
        fields = ["source_sha", "toolchain", "os", "command", "exit_code", "verdict"]
    };
    contract.insert("command".into(), row["external"]["command"].clone());
    if id.starts_with("apps_") {
        contract.insert("reuse".into(), false.into());
    } else {
        let field = if id.starts_with("core_") {
            "dependency_tree"
        } else {
            "script_exit_code"
        };
        contract["fields"]
            .as_array_mut()
            .unwrap()
            .push(field.into());
    }
    bind_command(f, id, inputs, "pr", &contract);
}

fn bind_command(f: &Fixture, id: &str, inputs: &str, lane: &str, external: &toml::Table) {
    let script = serde_json::to_string(external["command"].as_str().unwrap()).unwrap();
    let fields = external["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>();
    let policy = if external.get("reuse").and_then(toml::Value::as_bool) == Some(false) {
        "reuse = false, "
    } else {
        ""
    };
    f.write(
        "flows.toml",
        &format!(
            r#"due = ["X"]
closed = []
[[flows]]
id = "{id}"
outcome = "Fixture"
surface = "external"
audience = "both"
phase = "2"
due = "X"
spec = "docs/spec.md#Sample"
covers = ["X"]
state = "planned"
mode = "automated"
lane = "{lane}"
{inputs}
external = {{ {policy}artifact = "target/acceptance/{id}.json", command = {script}, fields = {fields:?} }}
"#
        ),
    );
}

fn run(f: &Fixture, id: &str, inputs: &str, ok: bool) -> Value {
    bind(f, id, inputs);
    f.run(&["check", "--row", id], ok, false)["rows"][0]["status"].clone()
}

fn artifact(f: &Fixture, id: &str) -> Value {
    serde_json::from_slice(&fs::read(f.0.join(format!("target/acceptance/{id}.json"))).unwrap())
        .unwrap()
}

fn invoke(f: &Fixture, args: &[&str]) -> String {
    let output = Command::new(args[0])
        .args(&args[1..])
        .current_dir(&f.0)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const BASE: &str = "\
[package]
name='deve-core'
version='0.1.0'
edition='2024'
[dependencies]
deve-ledger={path='../helper',features=['store']}
deve-model={path='../other'}
";

fn core_fixture(name: &str) -> Fixture {
    let f = Fixture::new(name);
    f.write(
        "Cargo.toml",
        "[workspace]\nresolver='3'\nmembers=['sample','helper','other','extra']\n",
    );
    fs::create_dir_all(f.0.join("extra/src")).unwrap();
    f.write("extra/src/lib.rs", "");
    for (dir, package) in [
        ("helper", "deve-ledger"),
        ("other", "deve-model"),
        ("extra", "deve-crdt"),
    ] {
        f.write(&format!("{dir}/Cargo.toml"), &format!("[package]\nname='{package}'\nversion='0.1.0'\nedition='2024'\n[features]\nstore=[]\n"));
    }
    f.write("sample/Cargo.toml", BASE);
    f
}

#[test]
fn strict_edges_reject_optional_target_missing_and_unexpected_members() {
    let f = core_fixture("core-edges");
    let id = "core_workspace_dependencies";
    let check = |manifest: &str, ok| {
        f.write("sample/Cargo.toml", manifest);
        invoke(&f, &["cargo", "generate-lockfile", "--offline"]);
        assert_eq!(
            run(&f, id, "inputs = [\"Cargo.lock\"]", ok),
            if ok { "RAN PASS" } else { "NOT TESTED" }
        );
    };
    check(
        &format!("{BASE}[dev-dependencies]\ndeve-crdt={{path='../extra'}}\n"),
        true,
    );
    let tree = artifact(&f, id);
    assert!(
        tree["dependency_tree"]
            .as_str()
            .unwrap()
            .contains("deve-ledger")
    );
    for extra in [
        "deve-crdt={path='../extra',optional=true}\n[features]\nopt=['dep:deve-crdt']",
        "[target.'cfg(windows)'.dependencies]\ndeve-crdt={path='../extra'}",
    ] {
        check(&format!("{BASE}{extra}"), false);
        assert!(
            artifact(&f, id)["dependency_tree"]
                .as_str()
                .unwrap()
                .contains("deve-crdt")
        );
        assert_eq!(
            run(
                &f,
                "core_dependency_boundary",
                "inputs = [\"Cargo.lock\"]",
                true
            ),
            "RAN PASS"
        );
    }
    check(&BASE.replace(",features=['store']", ""), false);
    check(BASE.split_once("deve-model=").unwrap().0, false);
    f.write(
        "extra/Cargo.toml",
        "[package]\nname='unexpected'\nversion='0.1.0'\nedition='2024'\n",
    );
    check(&format!("{BASE}unexpected={{path='../extra'}}"), false);
}

#[test]
fn store_cannot_depend_on_a_core_feature() {
    let f = core_fixture("core-store");
    let manifest = BASE.replace(",features=['store']", "");
    f.write(
        "sample/Cargo.toml",
        &format!("{manifest}[features]\ntestkit=['deve-ledger/store']\n"),
    );
    invoke(&f, &["cargo", "generate-lockfile", "--offline"]);
    let id = "core_workspace_dependencies";
    assert_eq!(
        run(&f, id, "inputs = [\"Cargo.lock\"]", false),
        "NOT TESTED"
    );
    let evidence = artifact(&f, id);
    let ledgers = evidence["dependency_tree"]
        .as_str()
        .unwrap()
        .lines()
        .filter(|line| line.starts_with("deve-ledger "))
        .collect::<Vec<_>>();
    assert!(ledgers.iter().any(|line| line.ends_with("|store")));
    assert!(ledgers.iter().any(|line| line.ends_with('|')));
}

#[test]
fn strict_edges_include_build_dependencies() {
    let f = core_fixture("core-build");
    f.write(
        "sample/Cargo.toml",
        &format!("{BASE}[build-dependencies]\ndeve-crdt={{path='../extra'}}\n"),
    );
    invoke(&f, &["cargo", "generate-lockfile", "--offline"]);
    let id = "core_workspace_dependencies";
    assert_eq!(
        run(&f, id, "inputs = [\"Cargo.lock\"]", false),
        "NOT TESTED"
    );
    assert!(
        artifact(&f, id)["dependency_tree"]
            .as_str()
            .unwrap()
            .contains("deve-crdt")
    );
}

#[test]
fn strict_edges_check_the_package_name_of_renamed_git_dependencies() {
    let f = core_fixture("core-git");
    // Cargo's directory source replacement keeps the locked Git identity offline.
    fs::create_dir_all(f.0.join("vendor/lib/src")).unwrap();
    fs::create_dir_all(f.0.join(".cargo")).unwrap();
    f.write("vendor/lib/src/lib.rs", "");
    f.write(
        "vendor/lib/.cargo-checksum.json",
        r#"{"files":{},"package":null}"#,
    );
    let url = "https://example.invalid/fixture";
    f.write(
        ".cargo/config.toml",
        &format!(
            "[source.remote]\ngit='{url}'\nreplace-with='local'\n\
         [source.local]\ndirectory='vendor'\n[net]\noffline=true\n"
        ),
    );
    invoke(&f, &["cargo", "generate-lockfile", "--offline"]);
    let lock = fs::read_to_string(f.0.join("Cargo.lock")).unwrap();
    let id = "core_workspace_dependencies";
    for (name, allowed) in [
        ("ordinary", true),
        ("deve-crdt", false),
        ("deve-new", false),
        ("peer", false),
    ] {
        if name == "peer" {
            f.write(
                "extra/Cargo.toml",
                "[package]\nname='peer'\nversion='0.1.0'\nedition='2024'\n",
            );
        }
        f.write(
            "vendor/lib/Cargo.toml",
            &format!("[package]\nname='{name}'\nversion='0.2.0'\nedition='2024'\n"),
        );
        f.write(
            "sample/Cargo.toml",
            &format!("{BASE}alias={{package='{name}',git='{url}'}}\n"),
        );
        let mut updated = lock.replace(
            "dependencies = [",
            &format!("dependencies = [\n \"{name} 0.2.0\","),
        );
        if name == "peer" {
            updated = updated.replace("deve-crdt", "peer");
        }
        f.write("Cargo.lock", &format!(
            "{updated}\n[[package]]\nname='{name}'\nversion='0.2.0'\nsource='git+{url}#{:040}'\n", 1
        ));
        assert_eq!(
            run(&f, id, "inputs = [\"Cargo.lock\"]", allowed),
            if allowed { "RAN PASS" } else { "NOT TESTED" }
        );
        let tree = artifact(&f, id);
        assert!(
            tree["dependency_tree"]
                .as_str()
                .unwrap()
                .contains(&format!("{name} v0.2.0 ({url}#")),
            "{tree}"
        );
    }
}

#[test]
fn signed_boundary_records_the_single_tree_it_checked() {
    let f = core_fixture("core-single-tree");
    invoke(&f, &["cargo", "generate-lockfile", "--offline"]);
    let id = "core_dependency_boundary";
    bind(&f, id, "inputs = [\"Cargo.lock\"]");
    let matrix = fs::read_to_string(f.0.join("flows.toml")).unwrap();
    let fake = "cargo() { echo call >> calls; echo 'deve-core v1'; }";
    f.write(
        "flows.toml",
        &matrix.replace("command = \"", &format!("command = \"{fake}\\n")),
    );
    assert_eq!(
        f.run(&["check", "--row", id], true, false)["rows"][0]["status"],
        "RAN PASS"
    );
    assert_eq!(fs::read_to_string(f.0.join("calls")).unwrap(), "call\n");
    assert_eq!(artifact(&f, id)["dependency_tree"], "deve-core v1");
}

#[test]
fn strict_app_scan_reads_ignored_tracked_and_hidden_untracked_callers() {
    let f = Fixture::new("apps");
    fs::create_dir(f.0.join("apps")).unwrap();
    f.write("apps/main.rs", "fn main() {}");
    f.write("apps/caller.rs", "DiffLimits::for_tests()");
    invoke(&f, &["git", "add", "apps"]);
    f.write(".rgignore", "apps/caller.rs\n");
    let inputs = "inputs = [\"apps\"]";
    let id = "apps_no_test_limit_callers";
    assert_eq!(
        run(&f, "apps_without_test_limits", inputs, true),
        "RAN PASS"
    );
    f.write(".rgignore", "");
    assert_eq!(
        run(&f, "apps_without_test_limits", inputs, false),
        "NOT TESTED"
    );
    f.write(".gitignore", "/target/\napps/caller.rs\napps/ignored.rs\n");
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
    f.write("apps/caller.rs", "fn normal() {}");
    assert_eq!(run(&f, id, inputs, true), "RAN PASS");
    f.write("apps/ignored.rs", "for_tests()");
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
    // A BOM must not make the scanner transcode away matching bytes.
    fs::write(f.0.join("apps/ignored.rs"), b"\xff\xfe\0for_tests()").unwrap();
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
    f.write("apps/ignored.rs", "");
    assert_eq!(run(&f, id, inputs, true), "RAN PASS");
    assert_eq!(run(&f, id, inputs, true), "RAN PASS");
    f.write("apps/.hidden.rs", "x::for_tests()");
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
    f.write("apps/.hidden.rs", "with_diff_limits()");
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
}

#[test]
fn strict_scan_reads_disk_even_when_git_trusts_the_index() {
    let f = Fixture::new("apps-index");
    fs::create_dir(f.0.join("apps")).unwrap();
    f.write("apps/main.rs", "");
    invoke(&f, &["git", "add", "apps"]);
    invoke(
        &f,
        &["git", "update-index", "--assume-unchanged", "apps/main.rs"],
    );
    f.write(".git/info/exclude", "apps/main.rs\n");
    f.write("apps/main.rs", "DiffLimits::for_tests()");
    assert_eq!(
        run(
            &f,
            "apps_no_test_limit_callers",
            "inputs = [\"apps\"]",
            false
        ),
        "NOT TESTED"
    );
}

#[cfg(unix)]
#[test]
fn strict_scan_follows_a_tracked_link_outside_apps() {
    let f = Fixture::new("apps-link");
    fs::create_dir(f.0.join("apps")).unwrap();
    f.write("shared.rs", "with_diff_limits()");
    std::os::unix::fs::symlink("../shared.rs", f.0.join("apps/link.rs")).unwrap();
    invoke(&f, &["git", "add", "apps", "shared.rs"]);
    assert_eq!(
        run(
            &f,
            "apps_no_test_limit_callers",
            "inputs = [\"apps\"]",
            false
        ),
        "NOT TESTED"
    );
}

#[test]
fn external_commands_cannot_pass_on_exit_status_alone() {
    let f = Fixture::new("external");
    assert!(
        invoke(
            &f,
            &[
                "cargo",
                "test",
                "--locked",
                "-p",
                "sample",
                "no_such_case_anywhere"
            ]
        )
        .contains("running 0 tests")
    );
    let id = "paired";
    let contract = toml::toml! {
        command = "cat response.json"
        fields = ["source_sha", "toolchain", "os", "command", "exit_code", "verdict", "selections", "dependency_trees"]
    };
    bind_command(&f, id, "", "external", &contract);
    let external = f.run(&["check", "--row", id], true, false);
    assert_eq!(external["rows"][0]["status"], "NOT TESTED");
    assert!(!f.0.join("target/acceptance/paired.json").exists());

    // Simulate promotion with the same fields. Only stdout changes between
    // attempts, so the blocked attempt must revoke the seeded fingerprint.
    let inputs = r#"inputs = ["Cargo.lock"]"#;
    bind_command(&f, id, inputs, "pr", &contract);
    f.write(
        "response.json",
        r#"{"selections":[["-p","sample"]],"dependency_trees":["sample"]}"#,
    );
    let pass = f.run(&["check", "--row", id], true, false);
    assert_eq!(pass["rows"][0]["status"], "RAN PASS");
    let fp = pass["rows"][0]["fingerprint"].as_str().unwrap();
    let ledger = f.0.join(".git/deve/acceptance-ledger").join(id);
    assert!(ledger.join(format!("{fp}.json")).is_file());

    f.write("response.json", "ok");
    let rejected = f.run(&["check", "--row", id, "--no-reuse"], false, false);
    assert_eq!(rejected["well_formed"], true);
    assert_eq!(rejected["rows"][0]["status"], "BLOCKED");
    assert_eq!(rejected["rows"][0]["fingerprint"], fp);
    assert_eq!(fs::read_dir(ledger).unwrap().count(), 0);
    let data = artifact(&f, id);
    assert_eq!(data["exit_code"], 0);
    assert_eq!(data["stdout_excerpt"], "ok");
    assert_eq!(data["verdict"], "BLOCKED");
    for field in ["selections", "dependency_trees"] {
        assert_eq!(data.get(field), Some(&Value::Null));
    }

    let unrecordable = toml::toml! {
        command = "echo ok"
        fields = ["source_sha", "toolchain", "os", "command", "verdict", "listed_tests", "executed_tests"]
    };
    bind_command(&f, "unrecordable", inputs, "pr", &unrecordable);
    let blocked = f.run(&["check", "--row", "unrecordable"], false, false);
    assert_eq!(blocked["well_formed"], false);
    assert_eq!(blocked["rows"][0]["status"], "BLOCKED");
    let findings = blocked["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    for field in ["listed_tests", "executed_tests"] {
        assert!(
            findings
                .iter()
                .any(|finding| finding["code"] == "evidence_field"
                    && finding["message"] == format!("command does not record {field}"))
        );
    }
    assert!(!f.0.join("target/acceptance/unrecordable.json").exists());
}

#[cfg(unix)]
#[test]
fn script_controls_record_the_inner_exit_code_and_reject_the_wrong_one() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("script-control");
    fs::create_dir(f.0.join("scripts")).unwrap();
    let script = "scripts/check-product-features.sh";
    let inputs = "inputs = [\"scripts\"]";
    for (suffix, expected) in [
        ("unknown_package", 2),
        ("forced_testkit", 4),
        ("cargo_failure", 2),
        ("silent_cargo", 6),
        ("empty_inverted", 6),
        ("joint", 4),
    ] {
        let id = format!("product_features_{suffix}");
        f.write(
            script,
            &format!("#!/bin/sh\necho diagnostics\nexit {expected}\n"),
        );
        fs::set_permissions(f.0.join(script), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(run(&f, &id, inputs, true), "RAN PASS");
        let data = artifact(&f, &id);
        assert_eq!(data["script_exit_code"], expected);
        assert_eq!(data["exit_code"], 0);
        assert_eq!(data["stderr_excerpt"], "diagnostics\n");
        f.write(script, "#!/bin/sh\nexit 0\n");
        assert_eq!(run(&f, &id, inputs, false), "NOT TESTED");
        assert_eq!(artifact(&f, &id)["script_exit_code"], 0);
    }
}
