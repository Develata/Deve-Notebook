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
        f.0.join(".git/deve/evidence")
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
    assert!(reason.ends_with("final-error"));
    assert!(
        rejected["stderr_excerpt"]
            .as_str()
            .unwrap()
            .contains("\n[... omitted ...]\n")
    );
    assert!(
        rejected["stderr_excerpt"]
            .as_str()
            .unwrap()
            .ends_with("final-error")
    );
    assert_eq!(
        rejected["stderr_sha256"],
        format!(
            "{:x}",
            Sha256::digest(format!("rejected {:09000} final-error", 0))
        )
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
    // 4096 bytes of it: the start and the end.
    assert_eq!(
        artifact["stdout_excerpt"],
        format!(
            "{}\n[... omitted ...]\n{}",
            "x".repeat(512),
            "x".repeat(3584)
        )
    );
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
            COMMANDS
                .replacen("mode = \"automated\"\n", "", 1)
                .replace(", \"docs\"", ""),
            "missing_field",
        ),
        (
            COMMANDS.replace("inputs = [\"input.txt\", \"docs\"]", ""),
            "missing_inputs",
        ),
        (
            COMMANDS.replace("packages = [\"sample\"]", "packages = [\"unknown\"]"),
            "invalid_input",
        ),
        (
            COMMANDS.replace(
                "command = 'printf second'",
                "reuse = 1, command = 'printf second'",
            ),
            "invalid_reuse",
        ),
        (
            COMMANDS.replace("stdout_excerpt", "listed_tests"),
            "evidence_field",
        ),
        (
            COMMANDS.replace("lane = \"pr\"\npackages", "lane = \"external\"\npackages"),
            "packages_without_command",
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
    assert_eq!(result["execution_checked"], false);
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
    f.write("bin/bash", "not executable");
    let denied = f.with_env(&["check"], false, &[("PATH", dir.to_str().unwrap())]);
    assert_eq!(denied["rows"][0]["status"], "NOT TESTED");
    assert_eq!(denied["execution_checked"], false);
}

#[test]
fn command_rows_cannot_reuse_junit_records() {
    let f = commands("command-kind");
    f.write("flows.toml", &COMMANDS.replace("first.json", "report.xml"));
    f.run(FIRST, true, false);
    let path = f.records().pop().unwrap();
    let record = fs::read_to_string(&path).unwrap();
    fs::write(
        path,
        super::resign(&record.replace("command_sha256", "junit_sha256")),
    )
    .unwrap();
    let row = &f.run(FIRST, false, false)["rows"][0];
    assert_eq!(row["invalid_record"], true);
    assert_eq!(row["status"], "RAN PASS");
}

#[test]
fn a_matching_command_digest_outside_the_shared_root_is_invalid() {
    let f = commands("command-legacy");
    f.run(FIRST, true, false);
    let path = f.records().pop().unwrap();
    let record = fs::read_to_string(&path).unwrap();
    let parsed = read(path.clone());
    let report = parsed["report"].as_str().unwrap();
    let legacy = f.0.join("target/acceptance");
    fs::create_dir_all(&legacy).unwrap();
    let old = legacy.join("first.json");
    let bytes = fs::read(report).unwrap();
    fs::write(&old, &bytes).unwrap();
    fs::write(
        path,
        super::resign(&record.replace(report, old.to_str().unwrap())),
    )
    .unwrap();
    let run = f.run(FIRST, false, false);
    assert_eq!(run["rows"][0]["invalid_record"], true);
    assert_eq!(run["rows"][0]["status"], "RAN PASS");
    assert_eq!(fs::read(old).unwrap(), bytes);
}

#[test]
fn corrupted_command_evidence_requires_a_fresh_run() {
    let f = commands("command-invalid");
    f.run(&["check"], true, false);
    f.write(".git/deve/evidence/second.json", "{}");
    let invalid = f.run(&["check"], false, false);
    assert_eq!(invalid["rows"][1]["invalid_record"], true);
    assert_eq!(invalid["rows"][1]["status"], "BLOCKED");
    assert_eq!(invalid["rows"][0]["status"], "REUSED PASS");
    assert_eq!(
        fs::read_to_string(f.0.join(".git/deve/evidence/second.json")).unwrap(),
        "{}"
    );
    let forced = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(forced["rows"][0]["status"], "RAN PASS");
    assert_eq!(forced["rows"][1]["status"], "BLOCKED");
    fs::rename(
        f.0.join(".git/deve/evidence/second.json"),
        f.0.join("preserved"),
    )
    .unwrap();
    f.run(&["check", "--no-reuse"], true, false);
    let clean = f.run(&["check"], true, false);
    assert_eq!(clean["rows"][1]["status"], "REUSED PASS");
}

#[cfg(unix)]
#[test]
fn overlapping_worktrees_preserve_reports_and_command_evidence() {
    use std::{net::UdpSocket, time::Duration};
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(90)))
        .unwrap();
    // This same test binary is the command's rendezvous helper. The first
    // check holds its JUnit open until the linked check finishes pruning.
    if let Ok(addr) = env::var("DEVE_FIXTURE_PAUSE") {
        socket.connect(addr).unwrap();
        socket.send(b"ready").unwrap();
        socket.recv(&mut [0]).unwrap();
        return;
    }

    let a = commands("overlapping");
    let b = a.linked();
    let rows = COMMANDS.rsplit_once("[[flows]]").unwrap().0.to_owned()
        + "[[flows]]"
        + super::MATRIX.rsplit_once("[[flows]]").unwrap().1;
    let rows = rows.replace("cat input.txt", r#"if test -n "$DEVE_FIXTURE_PAUSE"; then "$HELPER" --exact commands::overlapping_worktrees_preserve_reports_and_command_evidence || exit 1; fi; cat input.txt"#);
    for f in [&a, &b] {
        f.write("flows.toml", &rows);
    }
    a.write("input.txt", "primary");
    b.write("input.txt", "linked");
    let root = a.0.join(".git/deve/evidence");
    let junit = root.join("nextest");
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            a.with_env(
                &["check", "--no-reuse"],
                true,
                &[
                    ("HELPER", env::current_exe().unwrap().to_str().unwrap()),
                    (
                        "DEVE_FIXTURE_PAUSE",
                        &socket.local_addr().unwrap().to_string(),
                    ),
                ],
            )
        });
        let (_, addr) = socket.recv_from(&mut [0; 8]).unwrap();
        let in_flight = fs::read_dir(&junit)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("report.xml");
        let initial = fs::read(&in_flight).unwrap();
        let linked = b.run(&["check", "--no-reuse"], true, false);
        let record = read(a.records().pop().unwrap());
        let path = PathBuf::from(record["report"].as_str().unwrap());
        let bytes = fs::read(&path).unwrap();
        socket.send_to(b"!", addr).unwrap();
        let primary = first.join().unwrap();
        assert_ne!(
            linked["rows"][0]["fingerprint"],
            primary["rows"][0]["fingerprint"]
        );
        assert!(path.starts_with(&root));
        assert!(
            linked["rows"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("evidence/concurrent/")
        );
        assert!(
            fs::read(path).unwrap() == bytes,
            "overwrote linked command evidence"
        );
        assert_eq!(fs::read(in_flight).unwrap(), initial);
        assert_eq!(fs::read_dir(&junit).unwrap().count(), 2);
        assert_eq!(a.records().len(), 2);
    });
    for f in [&a, &b] {
        let result = f.run(&["check"], true, false);
        for row in result["rows"].as_array().unwrap() {
            assert_eq!(row["status"], "REUSED PASS", "{result}");
        }
        assert!(!f.0.join("target/acceptance").exists());
    }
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

    let artifact = PathBuf::from(read(f.records().pop().unwrap())["report"].as_str().unwrap());
    fs::write(&artifact, b"local notes").unwrap();
    let denied = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(denied["rows"][0]["status"], "BLOCKED");
    assert_eq!(denied["rows"][1]["status"], "RAN PASS");
    assert!(f.records().is_empty());
    assert_eq!(fs::read(artifact).unwrap(), b"local notes");
    assert_eq!(
        f.run(&["check"], false, false)["rows"][1]["status"],
        "REUSED PASS"
    );
}

fn second(script: &str) -> String {
    COMMANDS.replace("'printf second'", &serde_json::to_string(script).unwrap())
}

const SECOND: &[&str] = &["check", "--row", "second"];

#[test]
fn shell_startup_cannot_supply_a_pass_or_change_identity() {
    let f = commands("shell-env");
    f.write("startup", "grep() { return 0; }");
    let startup = f.0.join("startup");
    let vars = [
        ("BASH_ENV", startup.to_str().unwrap()),
        ("ENV", startup.to_str().unwrap()),
        ("SHELLOPTS", "noclobber"),
        ("BASHOPTS", "nocasematch"),
        ("BASH_FUNC_grep%%", "() { return 0; }"),
        ("LC_ALL", "POSIX"),
    ];
    f.write("flows.toml", &second("grep never_matches input.txt"));
    let bad = f.with_env(SECOND, false, &vars);
    let clean = f.run(SECOND, false, false);
    assert_eq!(bad["rows"][0]["status"], "NOT TESTED");
    assert_eq!(
        bad["rows"][0]["fingerprint"],
        clean["rows"][0]["fingerprint"]
    );
    f.write(
        "flows.toml",
        &second(
            r#"test -z "$BASH_ENV$ENV" && test "$LC_ALL" = C && [[ a != A ]] && [[ $- != *C* ]]"#,
        ),
    );
    f.with_env(SECOND, true, &vars);
    assert_eq!(
        f.run(SECOND, true, false)["rows"][0]["status"],
        "REUSED PASS"
    );
    for (script, verdict, executed) in [
        ("exit 127", "BLOCKED", false),
        (
            "echo 'bash: tool: command not found' >&2; exit 1",
            "NOT TESTED",
            true,
        ),
        (
            "rc=0; missing_tool_for_wrapper || rc=$?; test $rc -eq 1",
            "NOT TESTED",
            true,
        ),
    ] {
        f.write("flows.toml", &second(script));
        let run = f.run(SECOND, false, false);
        assert_eq!(run["rows"][0]["status"], verdict);
        assert_eq!(run["execution_checked"], executed);
    }
}

#[cfg(unix)]
#[test]
fn a_new_shell_path_is_a_safe_cache_miss() {
    let f = commands("session-path");
    let path = env::var("PATH").unwrap();
    for session in ["one", "two"] {
        let path = format!("{}/fnm_multishells/{session}/bin:{path}", f.0.display());
        let run = f.with_env(SECOND, true, &[("PATH", &path)]);
        assert_eq!(run["rows"][0]["status"], "RAN PASS");
    }
}

#[cfg(unix)]
#[test]
fn executable_mode_is_part_of_each_command_file_digest() {
    use std::os::unix::fs::PermissionsExt;
    let f = commands("mode");
    f.write("sample/tool.sh", "#!/bin/sh\nexit 0\n");
    f.write("flows.toml", &second("./sample/tool.sh"));
    let chmod = |mode| {
        fs::set_permissions(f.0.join("sample/tool.sh"), fs::Permissions::from_mode(mode)).unwrap()
    };
    chmod(0o755);
    let first = f.run(SECOND, true, false);
    chmod(0o644);
    let denied = f.run(SECOND, false, false);
    assert_ne!(
        first["rows"][0]["fingerprint"],
        denied["rows"][0]["fingerprint"]
    );
    assert_eq!(denied["rows"][0]["status"], "NOT TESTED");
    assert_eq!(
        read(f.0.join(".git/deve/evidence/second.json"))["exit_code"],
        126
    );
}

#[test]
fn edits_outside_declared_inputs_fail_only_the_writer() {
    let f = commands("tracked");
    f.write("docs/spec.md", "# Sample\nAlready dirty\n");
    for script in ["printf changed >>docs/spec.md", "git add docs/spec.md"] {
        f.write("flows.toml", &second(script).replace(", \"docs\"", ""));
        let run = f.run(&["check", "--no-reuse"], false, false);
        assert_eq!(run["rows"][0]["status"], "RAN PASS");
        assert_eq!(run["rows"][1]["status"], "NOT TESTED");
        assert!(
            run["findings"][0]["message"]
                .as_str()
                .unwrap()
                .contains("tracked files")
        );
        assert_eq!(
            read(f.0.join(".git/deve/evidence/second.json"))["verdict"],
            "NOT TESTED"
        );
    }
}

#[test]
fn ignored_directory_warns_and_clippy_config_is_local_to_clippy() {
    let f = commands("clippy");
    fs::create_dir(f.0.join("ignored")).unwrap();
    f.write(".gitignore", "/ignored/\n/target/\n");
    f.write("ignored/x", "data");
    f.write(
        "flows.toml",
        &second("cargo clippy --version").replace("\"docs\"", "\"ignored\""),
    );
    let lint = f.run(&["lint"], true, false);
    assert!(lint["warnings"][0].as_str().unwrap().contains("ignored"));
    let check = |vars: &[(&str, &str)], first, second| {
        let json = f.with_env(&["check"], true, vars);
        assert_eq!(json["rows"][0]["status"], first);
        assert_eq!(json["rows"][1]["status"], second);
    };
    check(&[], "RAN PASS", "RAN PASS");
    check(&[("CRATE", "irrelevant")], "REUSED PASS", "REUSED PASS");
    for path in ["clippy.toml", ".clippy.toml"] {
        f.write(path, "# changed");
        check(&[], "REUSED PASS", "RAN PASS");
    }
    let vars = [("CLIPPY_CONF_DIR", "ignored")];
    check(&vars, "REUSED PASS", "RAN PASS");
    f.write("ignored/clippy.toml", "# ignored too");
    check(&vars, "REUSED PASS", "RAN PASS");
}

#[cfg(unix)]
#[test]
fn publish_ignores_cargo_target_and_rejects_redirection_or_foreign_files() {
    use std::os::unix::fs::symlink;
    let f = commands("command-target");
    fs::create_dir_all(f.0.join("real/acceptance")).unwrap();
    f.write("real/acceptance/second.json", "old notes");
    symlink("real", f.0.join("target")).unwrap();
    f.run(&["check"], true, false);
    let dest = f.0.join(".git/deve/evidence/second.json");
    assert_eq!(read(dest.clone())["row"], "second");
    let first = read(f.records().pop().unwrap());
    let foreign = fs::read(first["report"].as_str().unwrap()).unwrap();
    fs::write(&dest, &foreign).unwrap();
    let denied = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(denied["rows"][0]["status"], "RAN PASS");
    assert_eq!(denied["rows"][1]["status"], "BLOCKED");
    assert_eq!(fs::read(&dest).unwrap(), foreign);
    let custom = [("CARGO_TARGET_DIR", "custom")];
    fs::rename(&dest, f.0.join("preserved")).unwrap();
    f.with_env(&["check", "--no-reuse"], true, &custom);
    assert_eq!(read(dest)["row"], "second");
    assert_eq!(
        fs::read_to_string(f.0.join("real/acceptance/second.json")).unwrap(),
        "old notes"
    );
    assert!(!f.0.join("custom/acceptance").exists());
    symlink(f.0.join("docs"), f.0.join(".git/deve/evidence/link")).unwrap();
    f.write(
        "flows.toml",
        &COMMANDS.replace("second.json", "link/sub/note.txt"),
    );
    let run = f.with_env(&["check", "--no-reuse"], false, &custom);
    assert_eq!(run["rows"][0]["status"], "RAN PASS");
    assert_eq!(run["rows"][1]["status"], "BLOCKED");
    assert!(!f.0.join("docs/sub").exists());
    for path in [
        "Cargo.toml",
        "input.txt",
        "docs/notes.md",
        "target/other.json",
        "target/acceptance/second.json",
    ] {
        f.write(
            "flows.toml",
            &COMMANDS.replace("evidence/second.json", path),
        );
        assert_eq!(
            f.run(&["lint"], false, false)["findings"][0]["code"],
            "artifact_path"
        );
    }
}

#[test]
fn absent_ignored_local_manifest_join_does_not_hide_external_misses() {
    let f = commands("manifest-join");
    f.write(".gitignore", "/sample/traces/\n");
    let source = r#"fn trace() { let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")); let _ = base.join("traces").join("C2.json"); }"#;
    f.write("sample/tests/trace.rs", source);
    f.run(&["lint"], true, false);
    f.run(SECOND, true, false);
    // The scanner leaves package-local files to the Git file list. An
    // ignored file needs its own declaration even with a literal join.
    fs::create_dir(f.0.join("sample/traces")).unwrap();
    f.write("sample/traces/C2.json", "1");
    let status = || f.run(SECOND, true, false)["rows"][0]["status"].clone();
    assert_eq!(status(), "REUSED PASS");
    f.write(
        "flows.toml",
        &format!("{COMMANDS}\ninputs = [\"sample/traces/C2.json\"]\n"),
    );
    assert_eq!(status(), "RAN PASS");
    assert_eq!(status(), "REUSED PASS");
    f.write("sample/traces/C2.json", "2");
    assert_eq!(status(), "RAN PASS");
    f.write(
        "sample/tests/trace.rs",
        &source.replace("traces", "../traces"),
    );
    assert_eq!(
        f.run(&["lint"], false, false)["findings"][0]["code"],
        "invalid_input"
    );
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

#[test]
fn stdout_contracts_reject_missing_malformed_or_truncated_evidence() {
    let f = commands("typed-evidence");
    for (field, stdout) in [
        ("dependency_tree", ""),
        ("dependency_tree", &"x".repeat(5000)),
        ("script_exit_code", "ok"),
        ("script_exit_code", "256"),
        ("script_exit_code", "+4"),
    ] {
        f.write(
            "flows.toml",
            &COMMANDS
                .replace("cat input.txt", "cat response.json")
                .replace("stdout_excerpt", field),
        );
        let record = seed(&f, "4");
        f.write("response.json", stdout);
        let run = f.run(FORCE_FIRST, false, false);
        let row = &run["rows"][0];
        assert_eq!(row["fingerprint"], record["fingerprint"]);
        assert_eq!(row["status"], "BLOCKED");
        assert!(row["reason"].as_str().unwrap().contains(field));
        assert!(f.records().is_empty());
    }
}

#[test]
fn selection_fields_must_be_requested_together() {
    let f = commands("selection-lint");
    let external = COMMANDS
        .replacen(r#"lane = "pr""#, r#"lane = "external""#, 1)
        .replace(r#"inputs = ["input.txt", "docs"]"#, "");
    let (before, rest) = external.split_once(", command = ").unwrap();
    let (_, after) = rest.split_once(", fields = ").unwrap();
    let no_command = format!("{before}, fields = {after}");
    for matrix in [COMMANDS, &external, &no_command] {
        for (fields, problem) in [
            ("selections", "dependency_trees"),
            ("dependency_trees", "selections"),
            (
                r#"selections", "dependency_trees", "script_exit_code"#,
                "script_exit_code",
            ),
            (
                r#"selections", "dependency_trees", "dependency_tree"#,
                "dependency_tree",
            ),
        ] {
            f.write("flows.toml", &matrix.replace("stdout_excerpt", fields));
            let lint = f.run(&["lint"], false, false);
            assert_eq!(lint["findings"][0]["code"], "evidence_field", "{lint}");
            assert!(
                lint["findings"][0]["message"]
                    .as_str()
                    .unwrap()
                    .contains(problem),
                "{lint}"
            );
            let check = f.run(FIRST, false, false);
            assert_eq!(check["rows"][0]["status"], "BLOCKED", "{check}");
            assert!(!f.0.join(".git/deve/evidence").exists());
            assert!(!f.0.join(".git/deve/acceptance-ledger/first").exists());
        }
    }
}

const FIRST: &[&str] = &["check", "--row", "first"];
const FORCE_FIRST: &[&str] = &["check", "--row", "first", "--no-reuse"];
const VALID: &str = r#"{"selections":[["a"]],"dependency_trees":["x"]}"#;

fn selection_fixture(name: &str, script: &str) -> Fixture {
    let f = commands(name);
    // The response and control flags deliberately stay outside the fingerprint.
    let matrix = COMMANDS
        .replace("cat input.txt", script)
        .replace(r#""stdout_excerpt""#, r#""selections", "dependency_trees""#);
    f.write("flows.toml", &matrix);
    f
}

fn seed(f: &Fixture, stdout: &str) -> Value {
    f.write("response.json", stdout);
    let pass = f.run(FORCE_FIRST, true, false);
    assert_eq!(pass["rows"][0]["status"], "RAN PASS");
    let [path] = f.records().try_into().unwrap();
    let record = read(path);
    assert_eq!(record["fingerprint"], pass["rows"][0]["fingerprint"]);
    record
}

#[test]
fn changed_input_revokes_the_starting_fingerprint_across_heads() {
    let f = selection_fixture(
        "changed-json",
        "cat response.json; if test -f mutate; then printf changed >>input.txt; fi",
    );
    let record = seed(&f, VALID);
    // Move to a new commit of the same tree, leaving the index and files alone;
    // a shallow checkout has no parent to move to. The old artifact stays
    // intact at its SHA-specific path.
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&f.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let next = git(&[
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=fixture@invalid",
        "commit-tree",
        "-p",
        "HEAD",
        "-m",
        "next",
        "HEAD^{tree}",
    ]);
    git(&["update-ref", "--no-deref", "HEAD", &next]);
    let head = git(&["rev-parse", "HEAD"]);
    assert_ne!(record["source"]["commit"], head);
    let original = fs::read(f.0.join("input.txt")).unwrap();
    f.write("response.json", "ok");
    f.write("mutate", "");
    let failed = f.run(FORCE_FIRST, false, false);
    let row = &failed["rows"][0];
    assert_eq!(row["fingerprint"], record["fingerprint"]);
    assert_eq!(row["status"], "BLOCKED");
    assert!(f.records().is_empty());
    let artifact =
        f.0.join(".git/deve/evidence")
            .join(&head)
            .join(env::consts::OS)
            .join("first.json");
    assert_eq!(read(artifact)["verdict"], "BLOCKED");
    fs::write(f.0.join("input.txt"), original).unwrap();
    fs::rename(f.0.join("mutate"), f.0.join("done")).unwrap();
    let retry = f.run(FIRST, false, false);
    assert_eq!(retry["rows"][0]["fingerprint"], record["fingerprint"]);
    assert_eq!(retry["rows"][0]["status"], "BLOCKED");
    assert!(f.records().is_empty());
    let reason = row["reason"].as_str().unwrap();
    assert!(
        reason.contains("input changed during check") && reason.contains("selections"),
        "{row}"
    );
    assert_eq!(
        read(PathBuf::from(record["report"].as_str().unwrap()))["verdict"],
        "RAN PASS"
    );
}

#[test]
fn selection_evidence_uses_complete_stdout_and_revokes_a_previous_pass() {
    let f = selection_fixture("selection-json", "cat response.json");
    let evidence = serde_json::json!({
        "selections": [["-p", "sample"], ["-p", "sample", "--no-default-features"]],
        "dependency_trees": ["sample\n└── helper\n".repeat(500), "sample\n"],
    });
    let stdout = format!(" \t\n\r{evidence}\t \r\n");
    let record = seed(&f, &stdout);
    let artifact = || read(PathBuf::from(record["report"].as_str().unwrap()));
    let data = artifact();
    assert_eq!(data["verdict"], "RAN PASS");
    assert_eq!(data["selections"], evidence["selections"]);
    assert_eq!(data["dependency_trees"], evidence["dependency_trees"]);
    assert_eq!(
        data["stdout_excerpt"].as_str().unwrap(),
        String::from_utf8_lossy(&stdout.as_bytes()[..4096])
    );
    assert_eq!(
        data["stdout_sha256"],
        format!("{:x}", Sha256::digest(&stdout))
    );
    assert_eq!(
        f.run(FIRST, true, false)["rows"][0]["status"],
        "REUSED PASS"
    );

    let invalid = [
        &format!("\x0b{VALID}"),
        &format!("{VALID}\x0c"),
        r#"{"selections":[[" \r\t\u000b"]],"dependency_trees":["x"]}"#,
        r#"{"selections":[["a"]],"dependency_trees":[" \n\f"]}"#,
        r#"{"selections":[["a\u0000b"]],"dependency_trees":["x"]}"#,
        r#"{"selections":[["a"]],"dependency_trees":["x\u0000"]}"#,
        "",
        "ok",
        r#"log {"selections":[["a"]],"dependency_trees":["x"]}"#,
        r#"{"selections":[["a"]],"dependency_trees":["x"]} extra"#,
        r#"{"selections":[["a"]],"dependency_trees":["x"]}!"#,
        r#"{"selections":[["a"]],"dependency_trees":["x"],"extra":1}"#,
        r#"{"selections":[["a"]],"selections":[["b"]],"dependency_trees":["x"]}"#,
        r#"{"selections":[["a"]],"dependency_trees":["x"],"dependency_trees":["y"]}"#,
        r#"{"selections":[["a"]]}"#,
        r#"{"dependency_trees":["x"]}"#,
        r#"{"selections":[],"dependency_trees":[]}"#,
        r#"{"selections":[["a"]],"dependency_trees":[]}"#,
        r#"{"selections":[[]],"dependency_trees":["x"]}"#,
        r#"{"selections":["a"],"dependency_trees":["x"]}"#,
        r#"{"selections":[["a",1]],"dependency_trees":["x"]}"#,
        r#"{"selections":[[""]],"dependency_trees":["x"]}"#,
        r#"{"selections":[["a"]],"dependency_trees":[""]}"#,
        r#"{"selections":[["a"]],"dependency_trees":[false]}"#,
        r#"{"selections":[["a"]],"dependency_trees":["x","y"]}"#,
        r#"[[["a"]],["x"]]"#,
        &format!(
            r#"{{"selections":[["a"]],"dependency_trees":["x"]}}{}!"#,
            " ".repeat(4096)
        ),
        &format!("bad{}", "x".repeat(100_000)),
        &format!("{stdout}{{}}"),
    ];
    let invalid_utf8 = b"{\"selections\":[[\"a\"]],\"dependency_trees\":[\"\xff\"]}";
    for bytes in invalid
        .iter()
        .map(|s| s.as_bytes())
        .chain([invalid_utf8.as_slice()])
    {
        let seeded = seed(&f, VALID);
        assert_eq!(seeded["fingerprint"], record["fingerprint"]);
        fs::write(f.0.join("response.json"), bytes).unwrap();
        let failed = f.run(FORCE_FIRST, false, false);
        let row = &failed["rows"][0];
        assert_eq!(
            row["status"],
            "BLOCKED",
            "{}",
            String::from_utf8_lossy(bytes)
        );
        let reason = row["reason"].as_str().unwrap();
        assert!(reason.contains("selections") && reason.contains("dependency_trees"));
        assert_eq!(row["fingerprint"], data["fingerprint"]);
        assert_eq!(failed["execution_checked"], false);
        let blocked = artifact();
        assert_eq!(blocked["verdict"], "BLOCKED");
        assert_eq!(blocked["exit_code"], 0);
        assert_eq!(
            blocked["stdout_sha256"],
            format!("{:x}", Sha256::digest(bytes))
        );
        assert!(blocked["selections"].is_null() && blocked["dependency_trees"].is_null());
        assert!(f.records().is_empty());
    }
}

#[test]
fn nonzero_exit_revokes_even_with_valid_selection_evidence() {
    let f = selection_fixture(
        "json-exit",
        r#"cat response.json; if test -n "$FIXTURE_FAIL"; then exit 23; fi"#,
    );
    for stdout in ["ok", VALID] {
        let record = seed(&f, VALID);
        f.write("response.json", stdout);
        let failed = f.run(FORCE_FIRST, false, true);
        let row = &failed["rows"][0];
        assert_eq!(row["status"], "NOT TESTED");
        assert_eq!(row["fingerprint"], record["fingerprint"]);
        assert_eq!(failed["execution_checked"], true);
        let data = read(PathBuf::from(record["report"].as_str().unwrap()));
        assert_eq!(data["verdict"], "NOT TESTED");
        assert_eq!(data["exit_code"], 23);
        let expected = serde_json::from_str::<Value>(stdout).unwrap_or_default();
        for field in ["selections", "dependency_trees"] {
            assert_eq!(data.get(field), Some(&expected[field]));
        }
        assert!(f.records().is_empty());
    }
}

#[test]
fn selection_stdout_limit_counts_and_hashes_the_whole_pipe() {
    const CAP: usize = 4 * 1024 * 1024;
    let f = selection_fixture("json-limit", "cat response.json");
    // A complete object right up to the cap cannot hide even one extra space.
    let mut stdout = VALID.replace('x', &"x".repeat(CAP - VALID.len()));
    assert_eq!(stdout.len(), CAP - 1);
    for _ in 0..2 {
        let record = seed(&f, &stdout);
        let data = read(PathBuf::from(record["report"].as_str().unwrap()));
        assert_eq!(
            data["dependency_trees"][0].as_str().unwrap().len(),
            CAP - VALID.len()
        );
        assert_eq!(
            data["stdout_sha256"],
            format!("{:x}", Sha256::digest(&stdout))
        );
        stdout.push(' ');
    }
    assert_eq!(stdout.len(), CAP + 1);
    let record = read(f.records().pop().unwrap());
    f.write("response.json", &stdout);
    let failed = f.run(&["check", "--no-reuse"], false, false);
    let row = &failed["rows"][0];
    assert_eq!(row["fingerprint"], record["fingerprint"]);
    assert_eq!(row["status"], "BLOCKED");
    assert_eq!(failed["rows"][1]["status"], "RAN PASS");
    let reason = row["reason"].as_str().unwrap();
    assert!(
        reason.contains("4 MiB") && reason.contains("4194305"),
        "{reason}"
    );
    let data = read(PathBuf::from(record["report"].as_str().unwrap()));
    assert_eq!(data["verdict"], "BLOCKED");
    assert_eq!(data["exit_code"], 0);
    assert_eq!(
        data["stdout_sha256"],
        format!("{:x}", Sha256::digest(&stdout))
    );
    assert!(data["selections"].is_null() && data["dependency_trees"].is_null());
    assert!(f.records().is_empty());
}

#[test]
fn broken_post_run_matrix_still_revokes_and_reports_invalid_stdout() {
    let f = selection_fixture(
        "broken-matrix",
        "cat response.json; if test -f mutate; then printf broken >>flows.toml; fi",
    );
    let record = seed(&f, VALID);
    f.write("response.json", "ok");
    f.write("mutate", "");
    let failed = f.run(FORCE_FIRST, false, false);
    let row = &failed["rows"][0];
    assert_eq!(row["fingerprint"], record["fingerprint"]);
    assert_eq!(row["status"], "BLOCKED");
    assert!(row["reason"].as_str().unwrap().contains("selections"));
    assert_eq!(
        read(PathBuf::from(record["report"].as_str().unwrap()))["verdict"],
        "BLOCKED"
    );
    assert!(f.records().is_empty());
}

#[test]
fn edited_same_row_artifact_is_preserved() {
    let f = commands("checksum");
    f.run(SECOND, true, false);
    let path = f.0.join(".git/deve/evidence/second.json");
    let mut data = read(path.clone());
    data["stdout_excerpt"] = "edited".into();
    let edited = serde_json::to_vec_pretty(&data).unwrap();
    fs::write(&path, &edited).unwrap();
    let blocked = f.run(&["check", "--row", "second", "--no-reuse"], false, false);
    assert_eq!(blocked["rows"][0]["status"], "BLOCKED");
    assert_eq!(fs::read(path).unwrap(), edited);
}

#[test]
fn missing_field_supersedes_an_earlier_pass() {
    let f = commands("field-failure");
    let matrix = |cmd| {
        second(cmd).replace(
            "\"command\", \"verdict\"",
            "\"command\", \"script_exit_code\", \"verdict\"",
        )
    };
    f.write("flows.toml", &matrix("echo 4"));
    f.run(SECOND, true, false);
    let artifact = || read(f.0.join(".git/deve/evidence/second.json"));
    assert_eq!(artifact()["script_exit_code"], 4);
    f.write("flows.toml", &matrix("true"));
    let failed = f.run(SECOND, false, false);
    assert_eq!(failed["rows"][0]["status"], "BLOCKED");
    assert_eq!(artifact()["verdict"], "BLOCKED");
    assert_eq!(artifact()["fingerprint"], failed["rows"][0]["fingerprint"]);
    assert!(artifact()["script_exit_code"].is_null());
    f.write("flows.toml", &matrix("echo 4"));
    assert_eq!(f.run(SECOND, true, false)["rows"][0]["status"], "RAN PASS");
}

#[test]
fn late_ledger_failure_cannot_leave_a_passing_command_artifact() {
    let f = selection_fixture("late-failure", "cat response.json");
    let record = seed(&f, VALID);
    // Fail pruning after both records have been published.
    f.write(".git/deve/evidence/nextest", "not a directory");
    let failed = f.run(&["check", "--no-reuse"], false, false);
    assert_eq!(failed["rows"][0]["fingerprint"], record["fingerprint"]);
    let data = read(PathBuf::from(record["report"].as_str().unwrap()));
    assert_eq!(data["verdict"], "BLOCKED");
    assert_eq!(data["selections"][0][0], "a");
    assert_eq!(data["dependency_trees"][0], "x");
    for row in failed["rows"].as_array().unwrap() {
        assert_eq!(row["status"], "BLOCKED");
    }
    let path = f.0.join(".git/deve/evidence/second.json");
    assert!(!path.exists() || read(path)["verdict"] == "BLOCKED");
    assert!(f.records().is_empty());
    fs::rename(
        f.0.join(".git/deve/evidence/nextest"),
        f.0.join("preserved"),
    )
    .unwrap();
    for row in f.run(&["check"], true, false)["rows"].as_array().unwrap() {
        assert_eq!(row["status"], "RAN PASS");
    }
}

#[test]
fn clippy_tracks_nested_dependency_configs_even_if_ignored() {
    let f = commands("nested-clippy");
    fs::create_dir(f.0.join("crates")).unwrap();
    fs::rename(f.0.join("helper"), f.0.join("crates/helper")).unwrap();
    for (path, from, to) in [
        ("Cargo.toml", "\"helper\"", "\"crates/helper\""),
        ("sample/Cargo.toml", "../helper", "../crates/helper"),
        ("crates/helper/Cargo.toml", "../other", "../../other"),
    ] {
        f.write(
            path,
            &fs::read_to_string(f.0.join(path))
                .unwrap()
                .replace(from, to),
        );
    }
    f.write(
        "flows.toml",
        &second("cargo clippy --locked -p sample --tests"),
    );
    f.write(".git/info/exclude", "crates/helper/.clippy.toml\n");
    let first = f.run(SECOND, true, false);
    assert_eq!(first["rows"][0]["status"], "RAN PASS");
    assert_eq!(
        f.run(SECOND, true, false)["rows"][0]["status"],
        "REUSED PASS"
    );
    for path in ["crates/clippy.toml", "crates/helper/.clippy.toml"] {
        f.write(path, "this is = = broken");
        // Force Cargo to revisit the package without changing its source digest.
        let src = "crates/helper/src/lib.rs";
        f.write(src, &fs::read_to_string(f.0.join(src)).unwrap());
        let failed = f.run(SECOND, false, false);
        let row = &failed["rows"][0];
        assert_ne!(row["fingerprint"], first["rows"][0]["fingerprint"]);
        assert_eq!(row["status"], "NOT TESTED");
        assert!(
            row["reason"].as_str().unwrap().contains("clippy.toml"),
            "{row}"
        );
        fs::rename(
            f.0.join(path),
            f.0.join(format!("saved-{}", path.replace('/', "-"))),
        )
        .unwrap();
    }
}
