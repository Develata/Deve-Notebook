#[path = "check/clauses.rs"]
mod clauses;
#[path = "check/commands.rs"]
mod commands;
#[path = "check/lint.rs"]
mod lint;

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
        Self::populate(tool, root)
    }

    #[cfg(unix)]
    fn linked(&self) -> Self {
        let root = self.0.with_extension("linked");
        assert!(
            Command::new("git")
                .current_dir(&self.0)
                .args(["worktree", "add", "--quiet", "--detach", "--no-checkout"])
                .arg(&root)
                .arg("HEAD")
                .status()
                .unwrap()
                .success()
        );
        Self::populate(Path::new(env!("CARGO_MANIFEST_DIR")), root)
    }

    fn populate(tool: &Path, root: PathBuf) -> Self {
        copy(&tool.join("tests/fixtures/workspace"), &root);
        fs::create_dir_all(root.join("docs/work")).unwrap();
        fs::write(root.join("docs/work/2.md"), "## X fixture\n").unwrap();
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
                    "docs/work/2.md",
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

fn unit_fixture(name: &str) -> Fixture {
    let f = Fixture::new(name);
    fs::create_dir(f.0.join("sample/src")).unwrap();
    f.write(
        "sample/Cargo.toml",
        &format!(
            "{}\n[lib]\nname = 'sample_app'\n",
            include_str!("fixtures/workspace/sample/Cargo.toml")
        ),
    );
    f.write("sample/src/lib.rs", GATE);
    f.write("sample/src/main.rs", &format!("fn main() {{}}\n{GATE}"));
    f
}

#[test]
fn unit_keys_select_exact_tests_and_hash_the_package_closure() {
    let f = unit_fixture("units");
    f.write(
        "flows.toml",
        &MATRIX
            .replacen("sample::gate", "sample", 1)
            .replace("sample::gate", "sample::bin/sample")
            .replace("\"second\" }", "\"bound\" }"),
    );
    let run = || f.run(&["check"], true, false);
    let before = run();
    let hit = run();
    f.write("helper/new-input", "changed");
    let after = run();
    for i in 0..2 {
        assert_eq!(before["rows"][i]["status"], "RAN PASS");
        assert_eq!(hit["rows"][i]["status"], "REUSED PASS");
        assert_eq!(after["rows"][i]["status"], "RAN PASS");
        assert_ne!(
            before["rows"][i]["fingerprint"],
            after["rows"][i]["fingerprint"]
        );
    }
}

#[test]
fn unit_keys_require_unambiguous_discovery() {
    let f = unit_fixture("unit-discovery");
    let check = |binary: &str, name: &str, issue: &str| {
        f.write(
            "flows.toml",
            &MATRIX
                .replacen("sample::gate", binary, 1)
                .replace("\"bound\"", &format!("\"{name}\"")),
        );
        let result = f.run(&["check", "--row", "first"], false, false);
        assert_eq!(result["rows"][0]["status"], "BLOCKED", "{result}");
        assert_eq!(result["findings"][0]["code"], "discovery", "{result}");
        assert!(
            result["rows"][0]["reason"]
                .as_str()
                .unwrap()
                .contains(issue),
            "{result}"
        );
    };
    for id in ["sample_app", "sample::bin/missing"] {
        check(id, "bound", "missing binary");
    }
    for id in ["sample", "sample::bin/sample"] {
        check(id, "ignored", "ignored test");
        check(id, "gated", "test not listed");
        check(id, "orphan", "test not listed");
    }
    fs::create_dir(f.0.join("other/tests")).unwrap();
    for (id, short, source) in [
        ("sample", "sample_app", "lib"),
        ("sample::bin/sample", "sample", "main"),
    ] {
        let path = format!("sample/src/{source}.rs");
        let old = fs::read_to_string(f.0.join(&path)).unwrap();
        f.write(&path, &old.replace("fn bound()", "fn renamed()"));
        check(id, "bound", "test not listed");
        f.write(&path, &old);
        f.write(
            &format!("other/tests/{short}.rs"),
            "#[test] fn duplicate() {}",
        );
        check(id, "bound", "ambiguous binary");
    }
}

#[test]
fn unit_seeds_are_never_exempt() {
    let f = unit_fixture("unit-seeds");
    fs::create_dir_all(f.0.join("sample/proptest-regressions/module")).unwrap();
    for (id, source) in [("sample::bin/sample", "main"), ("sample", "lib")] {
        f.write("flows.toml", &MATRIX.replacen("sample::gate", id, 1));
        for seed in ["other.txt", "module/other.txt"] {
            let path = format!("proptest-regressions/{seed}");
            f.write(&format!("sample/{path}"), "old");
            // A runtime path, invisible to the lexical scanner.
            f.write(
                &format!("sample/src/{source}.rs"),
                &format!(
                    r#"
                fn main() {{}}
                #[test] fn bound() {{ std::fs::write("{path}", "new").unwrap(); }}
            "#
                ),
            );
            let result = f.run(&["check", "--row", "first"], false, false);
            assert_eq!(result["rows"][0]["status"], "BLOCKED", "{result}");
            assert_eq!(
                result["rows"][0]["reason"],
                format!("input changed during check: file sample/{path}")
            );
        }
    }
    // A seed of another package in the closure belongs to its own tests.
    fs::create_dir(f.0.join("helper/proptest-regressions")).unwrap();
    f.write("helper/proptest-regressions/peer.txt", "old");
    f.write(
        "sample/src/lib.rs",
        r#"#[test] fn bound() {
            std::fs::write("../helper/proptest-regressions/peer.txt", "new").unwrap();
        }"#,
    );
    let result = f.run(&["check", "--row", "first"], true, false);
    assert_eq!(result["rows"][0]["status"], "RAN PASS", "{result}");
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
            "tests =",
            "features = [\"sample/enabled\"]\ntests =",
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
            .replace("\"required\"", "\"planned\"\nmode = \"automated\""),
    );
    assert_eq!(
        f.run(&["lint"], false, false)["findings"][0]["code"],
        "overdue"
    );
}

#[test]
fn scanned_regression_changes_block_only_readers() {
    let f = Fixture::new("scanned-regression");
    let file = "helper/proptest-regressions/peer.txt";
    fs::create_dir(f.0.join("helper/proptest-regressions")).unwrap();
    f.write(file, "old");
    // Both rows fingerprint helper, but only the first scans sample.
    fs::create_dir(f.0.join("helper/tests")).unwrap();
    f.write("helper/tests/unique.rs", "#[test] fn second() {}");
    f.write(
        "flows.toml",
        &MATRIX.replace(
            r#"binary = "sample::gate", test = "second""#,
            r#"binary = "helper::unique", test = "second""#,
        ),
    );
    f.write(
        "sample/tests/gate.rs",
        r#"#[test]
        fn bound() {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../helper/proptest-regressions/peer.txt");
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            std::fs::write(path, "new").unwrap();
        }"#,
    );
    let result = f.run(&["check"], false, false);
    assert_eq!(fs::read(f.0.join(file)).unwrap(), b"new");
    assert_eq!(result["rows"][0]["status"], "BLOCKED", "{result}");
    assert_eq!(
        result["rows"][0]["reason"],
        format!("input changed during check: file {file}")
    );
    assert_eq!(result["rows"][1]["status"], "RAN PASS", "{result}");
    assert!(!f.0.join(".git/deve/acceptance-ledger/first").exists());
}

#[test]
fn local_regression_reads_block_changes_and_reuse_after_restore() {
    let f = Fixture::new("local-seeds");
    let bump = r#"
        pub fn bump() {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("proptest-regressions/other.txt");
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            std::fs::write(path, "new").unwrap();
        }"#;
    for (package, caller) in [("sample", "bump"), ("helper", "helper::bump")] {
        let seed = format!("{package}/proptest-regressions/other.txt");
        fs::create_dir(f.0.join(package).join("proptest-regressions")).unwrap();
        let gate = format!("#[test] fn bound() {{ {caller}(); }}");
        if package == "sample" {
            f.write("sample/tests/gate.rs", &format!("{bump}\n{gate}"));
        } else {
            f.write("helper/src/lib.rs", bump);
            f.write("sample/tests/gate.rs", &gate);
        }
        // Restoring the original input must not find a published pass.
        for _ in 0..2 {
            f.write(&seed, "old");
            let result = f.run(&["check", "--row", "first"], false, false);
            assert_eq!(fs::read(f.0.join(&seed)).unwrap(), b"new");
            assert_eq!(result["rows"][0]["status"], "BLOCKED", "{result}");
            assert_eq!(
                result["rows"][0]["reason"],
                format!("input changed during check: file {seed}")
            );
        }
    }
}

#[test]
fn local_regression_reads_are_tracked_in_every_recognized_form() {
    let f = Fixture::new("seed-forms");
    let seed = "sample/proptest-regressions/other.txt";
    fs::create_dir(f.0.join("sample/proptest-regressions")).unwrap();
    for read in [
        r#"include!("../proptest-regressions/other.txt")"#,
        r#"include!(concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/", "other.txt"))"#,
        r#"include!(concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/", stringify!(other), ".txt"))"#,
        r#"{
            let name = ["other", "txt"].join(".");
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("proptest-regressions");
            std::fs::read_to_string(dir.join(name)).unwrap().parse::<i32>().unwrap()
        }"#,
    ] {
        // The write is a runtime path, invisible to the scanner.
        f.write(
            "sample/tests/gate.rs",
            &format!(
                r#"#[test] fn bound() {{
                    assert_eq!({read}, 1);
                    std::fs::write("proptest-regressions/other.txt", "2").unwrap();
                }}"#
            ),
        );
        // Restoring the original input must not find a published pass.
        for _ in 0..2 {
            f.write(seed, "1");
            let result = f.run(&["check", "--row", "first"], false, false);
            assert_eq!(fs::read(f.0.join(seed)).unwrap(), b"2", "{read}: {result}");
            assert_eq!(
                result["rows"][0]["reason"],
                format!("input changed during check: file {seed}"),
                "{read}"
            );
        }
    }
}

#[test]
fn removing_a_scanned_seed_cannot_hide_its_reference() {
    let f = Fixture::new("remove-seed");
    let seed = "sample/proptest-regressions/other.txt";
    fs::create_dir(f.0.join("sample/proptest-regressions")).unwrap();
    f.write(seed, "old");
    f.write("sample/tests/gate.rs", r#"#[test]
        fn bound() {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("proptest-regressions/other.txt");
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            std::fs::remove_file(path).unwrap();
        }"#);
    let result = f.run(&["check", "--row", "first"], false, false);
    assert!(!f.0.join(seed).exists());
    assert_eq!(result["rows"][0]["status"], "BLOCKED");
    assert_eq!(
        result["rows"][0]["reason"],
        format!("input changed during check: file {seed}")
    );
}

#[test]
fn test_bindings_hash_ignored_local_reads() {
    let f = Fixture::new("ignored-read");
    f.write(".gitignore", "/target/\n/sample/data.txt\n");
    f.write(
        "sample/tests/gate.rs",
        r#"#[test]
        fn bound() { assert_eq!(include_str!("../data.txt"), "one"); }"#,
    );
    f.write("sample/data.txt", "one");
    let args = ["check", "--row", "first"];
    let before = f.run(&args, true, false);
    assert_eq!(before["rows"][0]["status"], "RAN PASS");
    f.write("sample/data.txt", "two");
    let after = f.run(&args, false, false);
    assert_eq!(after["rows"][0]["status"], "NOT TESTED");
    assert_eq!(after["findings"][0]["code"], "execution");
    assert_ne!(
        before["rows"][0]["fingerprint"],
        after["rows"][0]["fingerprint"]
    );
}

#[cfg(unix)]
#[test]
fn code_links_cannot_redirect_nested_reads() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new("code-link");
    fs::create_dir(f.0.join("shared")).unwrap();
    f.write("shared/d.txt", "one");
    f.write(
        "helper/src/m.rs",
        r#"pub const D: &str = include_str!("d.txt");"#,
    );
    symlink("../helper/src/m.rs", f.0.join("shared/m.rs")).unwrap();
    symlink("helper", f.0.join("alias")).unwrap();
    for form in [
        r#"#[path = "../../shared/m.rs"] mod m;"#,
        r#"mod m { include!("../../shared/m.rs"); }"#,
    ] {
        for path in ["shared/m.rs", "alias/../shared/m.rs"] {
            f.write("sample/tests/gate.rs", &form.replace("shared/m.rs", path));
            invalid_scanned_path(&f, path);
            let blocked = f.run(&["check", "--row", "first"], false, false);
            assert_eq!(blocked["rows"][0]["status"], "BLOCKED");
        }
    }
}

#[cfg(unix)]
#[test]
fn linked_package_or_parent_is_a_finding_even_when_ignored() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new("package-link");
    fs::create_dir(f.0.join("real")).unwrap();
    fs::rename(f.0.join("sample"), f.0.join("real/sample")).unwrap();
    f.write("real/sample/tests/gate.rs", "#[test] fn bound() {}");
    assert!(
        Command::new("git")
            .current_dir(&f.0)
            .args(["add", "sample", "real"])
            .status()
            .unwrap()
            .success()
    );
    symlink("real/sample", f.0.join("sample")).unwrap();
    f.write(".gitignore", "/target/\n/sample\n");
    for member in ["sample", "crates/sample"] {
        if member == "crates/sample" {
            symlink("real", f.0.join("crates")).unwrap();
            f.write(
                "Cargo.toml",
                &include_str!("fixtures/workspace/Cargo.toml")
                    .replace("\"sample\"", "\"crates/sample\""),
            );
            f.write(
                "real/sample/Cargo.toml",
                &include_str!("fixtures/workspace/sample/Cargo.toml")
                    .replace("../helper", "../../helper"),
            );
        }
        let lint = f.run(&["lint"], false, false);
        let finding = &lint["findings"][0];
        assert_eq!(finding["code"], "invalid_input", "{lint}");
        let message = finding["message"].as_str().unwrap();
        assert!(
            message.contains("symlink")
                && message.contains(member)
                && !message.contains(&*f.0.to_string_lossy()),
            "{lint}"
        );
    }
}

/// Cargo compiles each of these sources and Git lists none of them in the
/// package, so an edit could not change the fingerprint.
#[test]
fn every_cargo_target_source_must_be_listed_in_its_package() {
    let f = Fixture::new("target-source");
    let manifest = include_str!("fixtures/workspace/sample/Cargo.toml");
    fs::create_dir(f.0.join("shared")).unwrap();
    f.write("shared/gate.rs", "#[test] fn bound() {}");
    let check = |source: &str| {
        let lint = f.run(&["lint"], false, false);
        let finding = &lint["findings"][0];
        assert_eq!(finding["code"], "invalid_input", "{lint}");
        let message = finding["message"].as_str().unwrap();
        assert!(
            message.contains(source)
                && message.contains("listed by Git")
                && !message.contains(&*f.0.to_string_lossy()),
            "{lint}"
        );
        let blocked = f.run(&["check", "--row", "first"], false, false);
        assert_eq!(blocked["rows"][0]["status"], "BLOCKED", "{blocked}");
    };
    // Cargo keeps `..`; only an absolute path names the outside file as Git does.
    let absolute = format!("[lib]\npath = '{}/shared/gate.rs'\n", f.0.display());
    for target in [
        "[[test]]\nname = 'gate'\npath = '../shared/gate.rs'\n",
        "[lib]\npath = '../shared/gate.rs'\n",
        &absolute,
    ] {
        f.write("sample/Cargo.toml", &format!("{manifest}\n{target}"));
        check("shared/gate.rs");
    }
    f.write("sample/Cargo.toml", manifest);
    f.run(&["lint"], true, false);

    let git = |args: &[&str]| {
        let status = Command::new("git").current_dir(&f.0).args(args).status();
        assert!(status.unwrap().success());
    };
    git(&["rm", "-r", "--quiet", "--cached", "sample"]);
    f.run(&["lint"], true, false);
    for ignored in ["/sample/", "/sample/tests/gate.rs"] {
        f.write(".gitignore", &format!("/target/\n{ignored}\n"));
        check("sample/tests/gate.rs");
    }
    f.write(".gitignore", "/target/\n");
    f.run(&["lint"], true, false);
    git(&["init", "--quiet", "sample"]);
    check("sample/tests/gate.rs");
}

#[test]
fn escaped_references_are_not_optional_missing_files() {
    let f = Fixture::new("escaped");
    for source in [
        r#"include_str!("\x2e\x2e/\x2e\x2e/input.txt")"#,
        r#"include!("\x6d.rs")"#,
        r#"#[path = "\x6d.rs"] mod m;"#,
        r#"concat!(env!("CARGO_MANIFEST_DIR"), "/\x61")"#,
        r#"let path = "\x61"; let dir = env!("CARGO_MANIFEST_DIR"); dir.join(path);"#,
    ] {
        f.write("sample/tests/gate.rs", source);
        invalid_scanned_path(&f, r"\x");
    }
}

fn invalid_scanned_path(f: &Fixture, path: &str) {
    let lint = f.run(&["lint"], false, false);
    let finding = &lint["findings"][0];
    assert_eq!(finding["code"], "invalid_input", "{lint}");
    let message = finding["message"].as_str().unwrap();
    assert!(
        message.contains(path)
            && message.contains("sample/tests/gate.rs")
            && !message.contains(&*f.0.to_string_lossy()),
        "{lint}"
    );
}

#[cfg(unix)]
#[test]
fn scanned_data_rejects_symlink_components_before_reuse() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new("scanned-link");
    f.write("helper/a.txt", "A");
    f.write("helper/b.txt", "B");
    fs::create_dir(f.0.join("shared")).unwrap();
    let path = "shared/selected.txt";
    let gate = r#"#[test]
        fn bound() {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../shared/selected.txt");
            assert_eq!(std::fs::read(path).unwrap(), b"A");
        }"#;
    f.write("sample/tests/gate.rs", gate);
    f.write(path, "A");
    let pass = f.run(&["check", "--row", "first"], true, false);
    assert_eq!(pass["rows"][0]["status"], "RAN PASS");
    // Both targets already belong to the package closure.
    for target in ["../helper/a.txt", "../helper/b.txt"] {
        fs::remove_file(f.0.join(path)).unwrap();
        symlink(target, f.0.join(path)).unwrap();
        invalid_scanned_path(&f, path);
    }
    symlink("helper", f.0.join("alias")).unwrap();
    for reference in ["alias/a.txt", "alias/../helper/a.txt"] {
        f.write("sample/tests/gate.rs", &gate.replace(path, reference));
        invalid_scanned_path(&f, reference);
    }
    f.write("sample/tests/gate.rs", &gate.replace(path, "shared"));
    invalid_scanned_path(&f, "invalid repository input: shared");
    // The source itself, which Git lists as a link.
    f.write("shared/gate.rs", "#[test] fn bound() {}");
    fs::remove_file(f.0.join("sample/tests/gate.rs")).unwrap();
    symlink("../../shared/gate.rs", f.0.join("sample/tests/gate.rs")).unwrap();
    invalid_scanned_path(&f, "symlink");
}

#[test]
fn scanned_data_obeys_repository_path_rules() {
    let f = Fixture::new("scanned-path");
    for path in [
        "vendor/x/.git/HEAD",
        "vendor/y/.GIT/HEAD",
        #[cfg(unix)]
        "vendor/x/a:b",
        #[cfg(unix)]
        r"vendor/x/a\b",
    ] {
        fs::create_dir_all(f.0.join(path).parent().unwrap()).unwrap();
        f.write(path, "data");
        f.write(
            "sample/tests/gate.rs",
            &format!(r#"const DATA: &[u8] = include_bytes!(r"../../{path}");"#),
        );
        invalid_scanned_path(&f, path);
    }
}

/// Reads the scanner finds need no `inputs` entry: each form still puts the
/// file in the fingerprint, so editing it forces a new run.
#[test]
fn lexical_data_reads_need_no_declaration() {
    let f = Fixture::new("data");
    f.write(
        "shared.rs",
        r#"pub const DATA: &str = include_str!("input.txt");"#,
    );
    f.write(".gitignore", "/target/\n/input.txt\n");
    let original = fs::read_to_string(f.0.join("input.txt")).unwrap();
    for (source, read) in [
        ("", r#"include_str!("../../input.txt")"#),
        (r#"#[path = "../../shared.rs"] mod shared;"#, "shared::DATA"),
        (
            r#"mod shared { include!("../../shared.rs"); }"#,
            "shared::DATA",
        ),
        (
            "",
            r#"std::str::from_utf8(include_bytes!(r"../../input.txt")).unwrap()"#,
        ),
        (
            "",
            r#"std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../input.txt")).unwrap()"#,
        ),
        (
            "",
            r#"{
            let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(base.join("..").join("input.txt")).unwrap()
        }"#,
        ),
        (
            "",
            r#"include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../input.txt"))"#,
        ),
        (
            "",
            r#"include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "", "/..", "/input.txt"))"#,
        ),
        (
            "",
            r#"{
            let root = env!("CARGO_MANIFEST_DIR");
            std::fs::read_to_string(std::path::Path::new(root).join("../input.txt",)).unwrap()
        }"#,
        ),
        (
            "",
            r#"{
            let mut base: std::path::PathBuf = env!("CARGO_MANIFEST_DIR").into();
            base = base.join("../input.txt");
            std::fs::read_to_string(base).unwrap()
        }"#,
        ),
        (
            r#"const ROOT: &str = env!("CARGO_MANIFEST_DIR");"#,
            r#"std::fs::read_to_string(std::path::Path::new(ROOT).join("../input.txt")).unwrap()"#,
        ),
        // Neither a raw byte string nor a nested comment may hide the read.
        (
            r#"const _: &[u8] = br"\";"#,
            r#"include_str!("../../input.txt")"#,
        ),
        (
            r#"/* /* nested */ " */"#,
            r#"include_str!("../../input.txt")"#,
        ),
    ] {
        let gate = format!(
            "{source}\n#[test] fn bound() {{ assert_eq!(({read}).trim(), helper::EXPECTED); }}"
        );
        f.write("sample/tests/gate.rs", &gate);
        let lint = f.run(&["lint"], true, false);
        assert_eq!(lint["findings"], serde_json::json!([]), "{gate}: {lint}");
        let run = || f.run(&["check", "--row", "first"], true, false);
        let before = run();
        assert_eq!(before["rows"][0]["status"], "RAN PASS", "{gate}");
        assert_eq!(run()["rows"][0]["status"], "REUSED PASS", "{gate}");
        f.write("input.txt", &format!("{original}\n"));
        let after = run();
        assert_eq!(after["rows"][0]["status"], "RAN PASS", "{gate}");
        assert_ne!(
            before["rows"][0]["fingerprint"], after["rows"][0]["fingerprint"],
            "{gate}: input.txt is not in the fingerprint"
        );
        f.write("input.txt", &original);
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
fn shared_junit_is_verified_against_each_record_before_reuse() {
    let f = Fixture::new("shared-junit");
    f.run(&["check"], true, false);
    let first: Value = serde_json::from_slice(&fs::read(&f.records()[0]).unwrap()).unwrap();
    let report = Path::new(first["report"].as_str().unwrap());
    let saved = fs::read(report).unwrap();
    for bytes in [&[][..], &[saved.as_slice(), b"\n"].concat()] {
        fs::write(report, bytes).unwrap();
        let rerun = f.run(&["check"], false, false);
        assert_eq!(rerun["findings"].as_array().unwrap().len(), 2);
        for row in rerun["rows"].as_array().unwrap() {
            assert_eq!(row["status"], "RAN PASS");
            assert_eq!(row["invalid_record"], true);
        }
    }
    f.run(&["check", "--no-reuse"], true, false);
    let hit = f.run(&["check"], true, false);
    for row in hit["rows"].as_array().unwrap() {
        assert_eq!(row["status"], "REUSED PASS");
    }
}

// Preserve the exact field order of a valid ledger record, including its checksum.
fn resign(record: &str) -> String {
    use sha2::{Digest, Sha256};
    let (body, _) = record.rsplit_once(r#""checksum":""#).unwrap();
    let empty = format!(r#"{body}"checksum":""}}"#);
    format!(r#"{body}"checksum":"{:x}"}}"#, Sha256::digest(empty))
}

#[test]
fn mismatched_evidence_cannot_borrow_a_shared_digest() {
    let f = Fixture::new("wrong-evidence");
    f.run(&["check"], true, false);
    let path = f.records().pop().unwrap();
    let original = fs::read_to_string(&path).unwrap();
    let record = serde_json::from_str::<Value>(&original).unwrap();
    assert_eq!(resign(&original), original);
    for changed in [
        original.replace("junit_sha256", "command_sha256"),
        original.replace(record["junit_sha256"].as_str().unwrap(), &"a".repeat(64)),
    ] {
        fs::write(&path, resign(&changed)).unwrap();
        let rerun = f.run(&["check"], false, false);
        assert_eq!(rerun["rows"][0]["invalid_record"], true);
        assert_eq!(rerun["rows"][0]["status"], "RAN PASS");
        assert_eq!(rerun["rows"][1]["status"], "REUSED PASS");
    }
}

#[cfg(unix)]
#[test]
fn shared_evidence_never_follows_old_records_or_redirected_directories() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new("old-record");
    let check = ["check", "--row", "first"];
    f.run(&check, true, false);
    let path = f.records().pop().unwrap();
    let original = fs::read_to_string(&path).unwrap();
    let record = serde_json::from_str::<Value>(&original).unwrap();
    let report = record["report"].as_str().unwrap();
    let old = f.0.join("target/nextest/acceptance-legacy");
    fs::create_dir_all(&old).unwrap();
    // A valid digest and a re-signed record still cannot authorize an old path.
    let saved = old.join("report.xml");
    let bytes = fs::read(report).unwrap();
    fs::write(&saved, &bytes).unwrap();
    let evidence = f.0.join(".git/deve/evidence");
    let nextest = evidence.join("nextest");
    let elsewhere = evidence.join("report.xml");
    fs::write(&elsewhere, &bytes).unwrap();
    symlink(&old, nextest.join("link")).unwrap();
    for other in [
        saved.clone(),
        elsewhere,
        nextest.join("../report.xml"),
        nextest.join("link/report.xml"),
    ] {
        fs::write(
            &path,
            resign(&original.replace(report, other.to_str().unwrap())),
        )
        .unwrap();
        let rerun = f.run(&check, false, false);
        assert_eq!(rerun["rows"][0]["invalid_record"], true);
        assert_eq!(rerun["rows"][0]["status"], "RAN PASS");
    }
    fs::rename(&nextest, evidence.join("saved")).unwrap();
    symlink(old.parent().unwrap(), &nextest).unwrap();
    fs::write(
        old.join("nextest.toml"),
        "report-name = \"acceptance-legacy\"\n",
    )
    .unwrap();
    let entries = || {
        fs::read_dir(old.parent().unwrap())
            .unwrap()
            .map(|item| item.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = entries();
    let blocked = f.run(&check, false, false);
    assert_ne!(blocked["rows"][0]["status"], "RAN PASS");
    // A command-only run still prunes after publication.
    f.write(
        "flows.toml",
        include_str!("fixtures/workspace/commands.toml"),
    );
    let blocked = f.run(&check, false, false);
    assert_eq!(blocked["rows"][0]["status"], "BLOCKED");
    assert_eq!(entries(), before);
    assert_eq!(fs::read(saved).unwrap(), bytes);
    fs::rename(&evidence, f.0.join(".git/deve/safe")).unwrap();
    symlink(f.0.join("target"), &evidence).unwrap();
    f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(entries(), before);
    assert!(!f.0.join("target/second.json").exists());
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
    let reports = f.0.join(".git/deve/evidence/nextest");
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
        &MATRIX.replacen("tests =", "kind = \"observation\"\ntests =", 1),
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
            ("RUST_RECURSION_COUNT", "2"),
            ("RUSTUP_ACCEPTANCE_FIXTURE", "ignored"),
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
        &MATRIX.replacen("tests =", "features = [\"sample/enabeld\"]\ntests =", 1),
    );
    let result = f.run(&["check"], false, false);
    assert_eq!(result["findings"][0]["code"], "discovery");
    assert_eq!(result["rows"][1]["status"], "RAN PASS");
    for bad in [
        MATRIX.replacen("#Sample", "#Missing", 1),
        MATRIX.replacen("tests =", "mode = 42\ntests =", 1),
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
fn release_discovery_and_execution_do_not_build_an_unbound_integration() {
    let f = Fixture::new("narrow");
    f.write(
        "flows.toml",
        &MATRIX.replace("tests =", "heavy = true\ntests ="),
    );
    f.write(
        "sample/tests/unbound.rs",
        "compile_error!(\"unbound release target\");",
    );
    let run = f.run(&["check"], true, false);
    for result in run["rows"].as_array().unwrap() {
        assert_eq!(result["status"], "RAN PASS");
    }
    // Test names remain exact even when discovery builds just one binary.
    f.write(
        "flows.toml",
        &MATRIX
            .replace("tests =", "heavy = true\ntests =")
            .replace("\"second\" }", "\"bound_suffix\" }"),
    );
    let mixed = f.run(&["check"], false, false);
    assert_eq!(mixed["rows"][0]["status"], "REUSED PASS");
    assert_eq!(mixed["rows"][1]["status"], "NOT TESTED");
}

#[test]
fn heavy_ignored_test_requires_release_and_can_be_skipped() {
    let f = Fixture::new("heavy");
    f.write(
        "flows.toml",
        &MATRIX
            .replace("\"bound\"", "\"ignored\"")
            .replacen("tests =", "heavy = true\ntests =", 1),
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
    let release = f.0.join("target/release");
    fs::rename(&release, f.0.join("target/saved-release")).unwrap();
    let hit = f.run(&["check", "--row", "first"], true, false);
    assert_eq!(hit["rows"][0]["status"], "REUSED PASS");
    assert!(!release.exists(), "heavy cache hit rebuilt release");
    f.write(
        "flows.toml",
        &MATRIX
            .replace("tests =", "heavy = true\ntests =")
            .replace("\"bound\"", "\"ignored\""),
    );
    let mixed = f.run(&["check"], true, false);
    assert_eq!(mixed["rows"][0]["status"], "REUSED PASS");
    assert_eq!(mixed["rows"][1]["status"], "RAN PASS");
    assert!(release.exists());
}

#[test]
fn missing_evidence_is_no_record_and_only_abandoned_reports_are_pruned() {
    let f = Fixture::new("reports");
    let one = ["check", "--row", "first"];
    f.run(&one, true, false);
    let record: Value = serde_json::from_slice(&fs::read(&f.records()[0]).unwrap()).unwrap();
    let xml = Path::new(record["report"].as_str().unwrap());
    let dir = xml.parent().unwrap();
    fs::rename(dir.join(".completed"), f.0.join("saved-marker")).unwrap();
    let active = dir.with_file_name("acceptance-1-1");
    fs::create_dir(&active).unwrap();
    let owner = fs::File::create_new(active.join(".running")).unwrap();
    owner.lock().unwrap();
    fs::write(
        active.join("nextest.toml"),
        "[profile.default.junit]\nreport-name = \"acceptance-1-1\"\n",
    )
    .unwrap();
    let hit = f.run(&one, true, false);
    assert_eq!(hit["rows"][0]["status"], "REUSED PASS");
    assert!(xml.is_file() && active.is_dir());
    drop(owner);
    // The record of a lost report counts for nothing: the row runs again (D95).
    fs::rename(xml, f.0.join("saved-report")).unwrap();
    let lost = f.run(&one, true, false);
    assert_eq!(lost["rows"][0]["invalid_record"], false);
    assert_eq!(lost["rows"][0]["status"], "RAN PASS");
    assert!(!active.exists());
    f.run(&["check", "--row", "first", "--no-reuse"], true, false);
    assert!(!dir.exists());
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
fn changed_inputs_revoke_the_starting_pass_even_outside_the_selected_row() {
    let f = Fixture::new("in-run-change");
    // The last row stays byte-identical. The new target belongs to a package
    // outside its dependency closure and needs no manifest edit.
    fs::create_dir_all(f.0.join("extra/tests")).unwrap();
    fs::create_dir_all(f.0.join("extra/src")).unwrap();
    f.write("extra/src/lib.rs", "");
    f.write(
        "extra/Cargo.toml",
        &include_str!("fixtures/workspace/other/Cargo.toml").replace("other", "extra"),
    );
    f.write(
        "Cargo.toml",
        &include_str!("fixtures/workspace/Cargo.toml").replace("\"other\"", "\"other\", \"extra\""),
    );
    f.write(
        "Cargo.lock",
        &format!(
            "{}\n[[package]]\nname=\"extra\"\nversion=\"0.0.0\"\n",
            include_str!("fixtures/workspace/Cargo.lock")
        ),
    );
    f.write(
        "sample/tests/gate.rs",
        r#"#[test] #[ignore] fn second() {
        if let Ok(path) = std::fs::read_to_string("../armed") {
            std::fs::rename("../incoming", format!("../{path}")).unwrap();
            std::fs::rename("../armed","../fired").unwrap();
        }
    }"#,
    );
    let clause = "obligations = [{ spec = \"docs/spec.md#Sample\", kind = \"headings\", prefix = \"Method\" }]\n";
    f.write("docs/spec.md", "# Sample\n## Method `X`\n");
    let rows = MATRIX.replace("tests =", "heavy = true\ntests =");
    let matrix = format!("{clause}{rows}");
    let (header, flows) = matrix.split_once("[[flows]]").unwrap();
    let (_, last) = flows.split_once("[[flows]]").unwrap();
    let selected = ["check", "--row", "second"];
    let check = || f.run(&selected, true, false)["rows"][0].clone();
    f.write("flows.toml", &matrix);
    let seed = check();
    let record =
        f.0.join(".git/deve/acceptance-ledger/second")
            .join(format!("{}.json", seed["fingerprint"].as_str().unwrap()));
    let collision = "extra/tests/gate.rs";
    let new_target = "#[test] fn different() {}";
    for (destination, incoming, input) in [
        (
            "flows.toml",
            &format!("{header}[[flows]]{last}")[..],
            "matrix",
        ),
        ("flows.toml", &rows, "matrix"),
        (collision, new_target, "test targets named gate"),
    ] {
        assert!(record.is_file());
        f.write("armed", destination);
        f.write("incoming", incoming);
        let result = f.run(&["check", "--row", "second", "--no-reuse"], false, false);
        assert_eq!(fs::read_to_string(f.0.join(destination)).unwrap(), incoming);
        assert_eq!(result["rows"][0]["status"], "BLOCKED");
        assert_eq!(
            result["rows"][0]["reason"],
            format!("input changed during check: {input}")
        );
        assert_eq!(result["execution_checked"], false);
        assert!(!record.exists());
        fs::remove_file(f.0.join("fired")).unwrap();
        fs::remove_file(f.0.join(destination)).unwrap();
        f.write("flows.toml", &matrix);
        assert_eq!(check()["status"], "RAN PASS");
        assert_eq!(check()["status"], "REUSED PASS");
    }
    // Changes between checks must also invalidate a discovery-free heavy hit.
    f.write(collision, new_target);
    let result = f.run(&selected, false, false);
    assert_eq!(result["rows"][0]["status"], "BLOCKED");
    assert_eq!(result["findings"][0]["code"], "discovery");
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
                "mode = \"automated\"",
            ),
    );
    let result = f.run(&["check"], false, false);
    assert_eq!(result["findings"][0]["code"], "overdue");
    assert_eq!(result["rows"][0]["status"], "BLOCKED");
    assert_eq!(result["rows"][1]["status"], "RAN PASS");
}

#[test]
fn constenv_and_indirect_literal_changes_force_execution() {
    let f = Fixture::new("constenv");
    for binding in [
        r#"const V: &str = "FIXTURE_FAIL";"#,
        r#"static V: &str = "FIXTURE_FAIL";"#,
        r#"let V: &str = "FIXTURE_FAIL";"#,
        r#"let names = [r"FIXTURE_FAIL"]; let V = names[0];"#,
    ] {
        f.write(
            "sample/tests/gate.rs",
            &GATE.replace(
                r#"assert!(std::env::var_os("FIXTURE_FAIL").is_none());"#,
                &format!("{binding} assert!(std::env::var_os(V).is_none());"),
            ),
        );
        let args = ["check", "--row", "first"];
        let pass = f.run(&args, true, false);
        let fail = f.run(&args, false, true);
        assert_eq!(fail["rows"][0]["status"], "NOT TESTED");
        assert_ne!(
            pass["rows"][0]["fingerprint"],
            fail["rows"][0]["fingerprint"]
        );
    }
    // Included source is code whatever its extension.
    f.write(
        "sample/read.inc",
        r#"assert!(std::env::var_os("FIXTURE_FAIL").is_none())"#,
    );
    f.write(
        "sample/tests/gate.rs",
        r#"#[test] fn bound() { include!("../read.inc"); }"#,
    );
    let args = ["check", "--row", "first"];
    f.run(&args, true, false);
    let fail = f.run(&args, false, true);
    assert_eq!(fail["rows"][0]["status"], "NOT TESTED", "{fail}");
}

#[test]
fn pathattr_and_include_follow_code_outside_the_package_closure() {
    let f = Fixture::new("pathattr");
    fs::create_dir_all(f.0.join("solo/src")).unwrap();
    f.write("solo/src/lib.rs", "");
    f.write(
        "solo/Cargo.toml",
        &include_str!("fixtures/workspace/other/Cargo.toml").replace("other", "solo"),
    );
    f.write(
        "Cargo.toml",
        &include_str!("fixtures/workspace/Cargo.toml").replace("\"other\"", "\"other\",\"solo\""),
    );
    f.write(
        "Cargo.lock",
        &format!(
            "{}\n[[package]]\nname=\"solo\"\nversion=\"0.0.0\"\n",
            include_str!("fixtures/workspace/Cargo.lock")
        ),
    );
    for code in [
        r#"#[path = "../../solo/src/shared.rs"] mod shared;"#,
        r#"mod shared { include!("../../solo/src/shared.rs"); }"#,
    ] {
        let gate = format!(
            "{code}\n{}",
            GATE.replace(
                "fn bound() {",
                r#"fn bound() { assert_eq!(shared::V,"one");"#
            )
        );
        f.write("sample/tests/gate.rs", &gate);
        let args = ["check", "--row", "first"];
        // A module of the outside source, then a module of that module.
        f.write("solo/src/shared.rs", "pub mod nested; pub use nested::V;");
        assert!(
            f.run(&["lint"], false, false)
                .to_string()
                .contains("solo/src/shared.rs: no source found for mod nested;")
        );
        fs::create_dir_all(f.0.join("solo/src/nested")).unwrap();
        f.write("solo/src/nested.rs", "mod leaf; pub use leaf::V;");
        for leaf in ["solo/src/nested/leaf.rs", "solo/src/nested.rs"] {
            f.write(leaf, r#"pub const V:&str="one";"#);
            let pass = f.run(&args, true, false);
            assert_eq!(pass["rows"][0]["status"], "RAN PASS", "{leaf}: {pass}");
            f.write(leaf, r#"pub const V:&str="two";"#);
            let fail = f.run(&args, false, false);
            assert_eq!(fail["findings"][0]["code"], "execution", "{leaf}: {fail}");
        }
        fs::remove_dir_all(f.0.join("solo/src/nested")).unwrap();
        fs::remove_file(f.0.join("solo/src/nested.rs")).unwrap();
        f.write("solo/src/shared.rs", r#"pub const V:&str="one";"#);
        let pass = f.run(&args, true, false);
        f.write("solo/src/shared.rs", r#"pub const V:&str="two";"#);
        let fail = f.run(&args, false, false);
        assert_eq!(fail["findings"][0]["code"], "execution");
        assert_ne!(
            pass["rows"][0]["fingerprint"],
            fail["rows"][0]["fingerprint"]
        );
        f.write(
            "sample/tests/gate.rs",
            &gate.replace("../../solo/src/shared.rs", "../../../../Cargo.toml"),
        );
        assert!(
            f.run(&["lint"], false, false)
                .to_string()
                .contains("leaves repository")
        );
    }
}

#[test]
fn ontimeout_and_success_overrides_cannot_publish() {
    let f = Fixture::new("ontimeout");
    fs::create_dir(f.0.join(".config")).unwrap();
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace(
            "fn bound() {",
            r#"fn bound() {
                std::thread::sleep(std::time::Duration::from_secs(5));
                panic!("never reached");"#,
        ),
    );
    let timeout = r#"slow-timeout = { period = "1s", terminate-after = 1, on-timeout = "pass" }"#;
    for setting in [
        format!("[profile.default]\n{timeout}"),
        format!("[[profile.custom.overrides]]\nfilter = 'all()'\n{timeout}"),
        "[profile.custom.slow-timeout]\non-timeout = 'fail'".into(),
        "[profile.default]\nleak-timeout = { period = '1s', result = 'pass' }".into(),
        "[profile.default]\nflaky-result = 'pass'".into(),
        "[profile.default]\nrun-extra-args = ['--list']".into(),
        "[[profile.default.overrides]]\nfilter='all()'\nrun-extra-args=['--skip=bound']".into(),
        "[[profile.default.overrides]]\nfilter = 'all()'\njunit.flaky-fail-status = 'success'"
            .into(),
    ] {
        f.write(".config/nextest.toml", &setting);
        let blocked = f.run(&["check", "--row", "first"], false, false);
        assert_eq!(blocked["rows"][0]["status"], "BLOCKED");
        assert!(
            blocked["rows"][0]["reason"]
                .as_str()
                .unwrap()
                .contains(".config/nextest.toml"),
            "{blocked}"
        );
        assert!(!f.0.join(".git/deve/acceptance-ledger/first").exists());
    }
}

#[test]
fn unchanged_failure_revokes_forced_and_shared_successes() {
    for shared in [false, true] {
        let f = Fixture::new("revocation");
        f.write(
            "sample/tests/gate.rs",
            &GATE.replace(
                r#"std::env::var_os("FIXTURE_FAIL").is_none()"#,
                r#"!std::path::Path::new("../fail-now").exists()"#,
            ),
        );
        if shared {
            f.write(
                "flows.toml",
                &MATRIX.replace("test = \"second\"", "test = \"bound\""),
            );
        }
        let one = ["check", "--row", "first"];
        let selection: &[&str] = if shared { &one } else { &["check"] };
        let pass = f.run(selection, true, false);
        f.write("fail-now", "yes");
        let failure = if shared {
            f.run(&["check"], false, false)
        } else {
            f.run(&["check", "--no-reuse"], false, false)
        };
        assert_eq!(
            failure["rows"][0]["fingerprint"],
            pass["rows"][0]["fingerprint"]
        );
        assert_eq!(failure["rows"][0]["status"], "NOT TESTED");
        assert!(f.records().is_empty());
        let retry = f.run(selection, false, false);
        assert_eq!(retry["rows"][0]["status"], "NOT TESTED");
        if !shared {
            assert_eq!(retry["rows"][1]["status"], "REUSED PASS");
        }
    }
}

#[test]
fn persist_only_affects_rows_bound_to_the_regression_binary() {
    let f = Fixture::new("persist");
    fs::create_dir(f.0.join("sample/proptest-regressions")).unwrap();
    f.write("sample/proptest-regressions/gate.txt", "old");
    f.write("sample/tests/peer.rs", "#[test] fn second() {}");
    f.write(
        "flows.toml",
        &MATRIX.replace(
            "sample::gate\", test = \"second",
            "sample::peer\", test = \"second",
        ),
    );
    f.write(
        "sample/tests/gate.rs",
        &GATE.replace(
            "fn bound() {",
            r#"fn bound() { std::fs::write("proptest-regressions/gate.txt","new").unwrap();"#,
        ),
    );
    let check = || f.run(&["check", "--no-reuse"], false, true);
    let result = check();
    let reason = result["rows"][0]["reason"].as_str().unwrap();
    assert!(
        reason.contains("bound failed") && reason.contains("sample/proptest-regressions/gate.txt"),
        "{result}"
    );
    assert_eq!(result["rows"][1]["status"], "RAN PASS", "{result}");
    f.write("flows.toml", MATRIX);
    f.write("sample/proptest-regressions/gate.txt", "old");
    assert_eq!(check()["rows"][1]["status"], "BLOCKED");
    // Only a file at the top level names its target.
    let nested = "proptest-regressions/module/other.txt";
    fs::create_dir(f.0.join("sample/proptest-regressions/module")).unwrap();
    f.write(&format!("sample/{nested}"), "old");
    f.write(
        "sample/tests/gate.rs",
        &format!(r#"#[test] fn bound() {{ std::fs::write("{nested}", "new").unwrap(); }}"#),
    );
    let result = f.run(&["check", "--row", "first"], false, false);
    assert_eq!(
        result["rows"][0]["reason"],
        format!("input changed during check: file sample/{nested}")
    );
}
