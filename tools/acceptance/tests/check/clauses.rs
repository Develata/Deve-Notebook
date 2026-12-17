//! Exercise the real command contracts against disposable workspaces.
use super::Fixture;
use serde_json::Value;
use std::{fs, process::Command};

fn row(id: &str) -> toml::Value {
    let matrix: toml::Table = include_str!("../../../../docs/acceptance/flows.toml")
        .parse()
        .unwrap();
    matrix["flows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_str() == Some(id))
        .unwrap()
        .clone()
}

fn bind(f: &Fixture, id: &str, inputs: &str) {
    let r = row(id);
    let external = &r["external"];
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
    let lane = r["lane"].as_str().unwrap();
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

#[test]
fn strict_edges_reject_optional_target_missing_and_unexpected_members() {
    let f = Fixture::new("core-edges");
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
    let base = "[package]\nname='deve-core'\nversion='0.1.0'\nedition='2024'\n[dependencies]\ndeve-ledger={path='../helper',features=['store']}\ndeve-model={path='../other'}\n";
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
        &format!("{base}[dev-dependencies]\ndeve-crdt={{path='../extra'}}\n"),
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
        check(&format!("{base}{extra}"), false);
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
    check(&base.replace(",features=['store']", ""), false);
    check(base.split_once("deve-model=").unwrap().0, false);
    f.write(
        "extra/Cargo.toml",
        "[package]\nname='unexpected'\nversion='0.1.0'\nedition='2024'\n",
    );
    check(&format!("{base}unexpected={{path='../extra'}}"), false);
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
    f.write("apps/ignored.rs", "for_tests()");
    assert_eq!(run(&f, id, inputs, true), "RAN PASS");
    f.write("apps/.hidden.rs", "x::for_tests()");
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
    f.write("apps/.hidden.rs", "with_diff_limits()");
    assert_eq!(run(&f, id, inputs, false), "NOT TESTED");
}

#[test]
fn commands_with_unrecordable_fields_remain_external_even_when_selected() {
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
    for (id, fields) in [
        ("diff_v1_tests", ["listed_tests", "executed_tests"]),
        ("product_features", ["selections", "dependency_trees"]),
    ] {
        assert_eq!(run(&f, id, "", true), "NOT TESTED");
        assert_eq!(row(id)["lane"].as_str(), Some("external"));
        let path = f.0.join("flows.toml");
        f.write(
            "flows.toml",
            &fs::read_to_string(path).unwrap().replace(
                "lane = \"external\"",
                "lane = \"pr\"\ninputs = [\"Cargo.lock\"]",
            ),
        );
        let rejected = f.run(&["check", "--row", id], false, false);
        assert_eq!(rejected["rows"][0]["status"], "BLOCKED");
        for field in fields {
            assert!(rejected["findings"].to_string().contains(field));
        }
    }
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
