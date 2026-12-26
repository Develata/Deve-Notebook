use super::*;

const VALID: &str = include_str!("../tests/fixtures/valid.toml");
const TEST: &str = r#"{ binary = "deve-ledger::command", test = "transaction::example" }"#;
const REAL_MATRIX: &str = include_str!("../../../docs/acceptance/flows.toml");

fn production(input: &str) -> Report {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let alias = root.join("docs/acceptance/../acceptance/flows.toml");
    lint(input, &root, &alias)
}

#[test]
fn production_id_inventory_is_tracked_sorted_and_exact_in_both_directions() {
    use std::fs;
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/ids-{ns}"));
    fs::create_dir_all(root.join("docs/acceptance")).unwrap();
    crate::git(&root, &["init", "-q"]).unwrap();
    let matrix = root.join(PRODUCTION);
    fs::write(&matrix, VALID).unwrap();
    let file = "docs/acceptance/row-ids.txt";
    let inventory = "conditional_shell conditional\nfuture_script planned\nrequired_script required\nverified_shape required\n";
    let errors = |input: &str| {
        lint(input, &root, &matrix)
            .findings
            .into_iter()
            .filter(|f| {
                matches!(
                    f.code,
                    "row_inventory" | "missing_row" | "unlisted_row" | "row_state"
                )
            })
            .map(|f| (f.code, f.message))
            .collect::<Vec<_>>()
    };
    let write = |text: &str| fs::write(root.join(file), text).unwrap();
    write(inventory);
    assert_eq!(errors(VALID)[0].0, "row_inventory"); // untracked
    crate::git(&root, &["add", "--", file]).unwrap();
    assert!(errors(VALID).is_empty());
    for (id, old, new) in [
        ("required_script", "required", "planned"),
        ("future_script", "planned", "required"),
        ("conditional_shell", "conditional", "planned"),
    ] {
        let (head, tail) = VALID.split_once(id).unwrap();
        let edit = tail.replacen(
            &format!("state = \"{old}\""),
            &format!("state = \"{new}\""),
            1,
        );
        let differences = errors(&format!("{head}{id}{edit}"));
        assert_eq!(differences.len(), 1, "{differences:?}");
        let (code, message) = &differences[0];
        assert_eq!(*code, "row_state");
        assert!(
            message.contains(id)
                && message.contains(&format!("matrix {new}"))
                && message.contains(&format!("row-ids.txt {old}")),
            "{message}"
        );
    }
    let changed = errors(&changed("verified_shape", "another_shape"));
    assert_eq!(changed.len(), 2);
    for (code, name) in [
        ("missing_row", "verified_shape"),
        ("unlisted_row", "another_shape"),
    ] {
        assert!(
            changed
                .iter()
                .any(|(k, msg)| *k == code && msg.contains(name))
        );
    }
    let removed = VALID
        .split_once("[[flows]]")
        .unwrap()
        .1
        .split_once("[[flows]]")
        .unwrap()
        .0;
    let lost = errors(&VALID.replace(&format!("[[flows]]{removed}"), ""));
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].0, "missing_row");
    assert!(lost[0].1.contains("verified_shape"));
    for bad in [
        "verified_shape planned",
        "z wrong",
        "z required extra",
        "z  planned",
        "z",
        "",
    ] {
        write(&format!("{inventory}{bad}\n"));
        assert!(
            errors(VALID)
                .iter()
                .any(|(code, _)| *code == "row_inventory")
        );
    }
    write(&inventory.replace(
        "conditional_shell conditional\nfuture_script planned",
        "future_script planned\nconditional_shell conditional",
    ));
    assert_eq!(errors(VALID)[0].0, "row_inventory");
    fs::remove_file(root.join(file)).unwrap();
    assert_eq!(errors(VALID)[0].0, "row_inventory");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn production_requires_each_obligation_source_even_with_a_path_alias() {
    let missing = |input: &str| {
        production(input)
            .findings
            .into_iter()
            .filter(|f| f.code == "missing_obligation_source")
            .map(|f| f.message)
            .collect::<Vec<_>>()
    };
    let header = REAL_MATRIX.split_once("[[flows]]").unwrap().0;
    let declarations = header
        .split_once("obligations = [\n")
        .unwrap()
        .1
        .split_once("\n]")
        .unwrap()
        .0;
    let sources: Vec<_> = declarations.lines().collect();
    assert_eq!(sources.len(), 7);
    let all = format!("obligations = [\n{declarations}\n]");
    for replacement in ["", "obligations = []", "obligations = 0"] {
        assert_eq!(missing(&header.replace(&all, replacement)).len(), 7);
    }
    for line in &sources {
        let found = missing(&header.replace(line, ""));
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        let source = line.split('"').nth(1).unwrap();
        assert!(found[0].contains(source), "{found:?}");
    }
    let duplicate = missing(&header.replace(sources[0], sources[1]));
    assert_eq!(duplicate.len(), 1);
    assert!(duplicate[0].contains("Method"));
    for (before, after) in [
        (r#"surface = "ipc""#, r#"surface = ["ipc", "library"]"#),
        (r#", surface = ["ipc", "cli"]"#, ""),
        (r#"column = "Code""#, r#"column = "Other""#),
    ] {
        assert_eq!(missing(&header.replacen(before, after, 1)).len(), 1);
    }
    let reversed = sources.into_iter().rev().collect::<Vec<_>>().join("\n");
    let permuted = header
        .replace(declarations, &reversed)
        .replace(r#"["ipc", "cli"]"#, r#"["cli", "ipc"]"#);
    assert!(missing(&permuted).is_empty());
}

fn check(input: &str) -> Report {
    use std::{fs, sync::OnceLock};
    static ROOT: OnceLock<std::path::PathBuf> = OnceLock::new();
    let root = ROOT.get_or_init(|| {
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = tool.join(format!("target/schema-{}", std::process::id()));
        fs::create_dir_all(root.join("docs/registry")).unwrap();
        fs::copy(
            tool.join("tests/fixtures/spec.md"),
            root.join("docs/spec.md"),
        )
        .unwrap();
        let legacy = "docs/registry/acceptance-matrix.tsv";
        fs::copy(tool.join("tests/fixtures").join(legacy), root.join(legacy)).unwrap();
        crate::git(&root, &["init", "-q"]).unwrap();
        fs::create_dir_all(root.join("docs/work")).unwrap();
        fs::write(root.join("docs/work/2.md"), "## P6 fixture\n## P7\n").unwrap();
        fs::write(
            root.join("docs/work/5.md"),
            "| Item | Status |\n|---|---|\n| P7 shared | planned |\n",
        )
        .unwrap();
        crate::git(&root, &["add", "docs/spec.md", "docs/work"]).unwrap();
        root
    });
    lint(input, root, &root.join("flows.toml"))
}

fn changed(before: &str, after: &str) -> String {
    assert!(VALID.contains(before), "fixture lacks {before:?}");
    VALID.replacen(before, after, 1)
}

fn rejects(input: &str, code: &str, message: &str) {
    let report = check(input);
    assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
    let finding = &report.findings[0];
    assert_eq!(finding.code, code, "{finding:?}");
    assert!(finding.message.contains(message), "{finding:?}");
}

#[test]
fn fixture_satisfies_the_schema() {
    let report = check(VALID);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    assert_eq!(report.counts.planned, 1);
    assert_eq!(report.counts.required, 2);
    assert_eq!(report.counts.conditional, 1);
}

#[test]
fn malformed_toml_and_unknown_fields() {
    rejects("due = [", "toml_parse", "TOML parse error");
    rejects(
        &changed(
            r#"surface = "library""#,
            "surfaec = true\nsurface = \"library\"",
        ),
        "unknown_field",
        "unknown field \"surfaec\"",
    );
    rejects(
        &changed(
            TEST,
            r#"{ binary = "deve-ledger::command", test = "transaction::example", ignore = true }"#,
        ),
        "unknown_field",
        "unknown field \"ignore\"",
    );
}

#[test]
fn invalid_and_duplicate_ids() {
    rejects(
        &changed("verified_shape", "Bad-id"),
        "invalid_id",
        "must match [a-z0-9_]+",
    );
    rejects(
        &changed("future_script", "verified_shape"),
        "duplicate_id",
        "duplicate id \"verified_shape\"",
    );
}

#[test]
fn missing_wrong_type_and_undeclared_values() {
    for line in VALID.lines().skip(4).take_while(|line| !line.is_empty()) {
        let (key, _) = line.split_once(" = ").unwrap();
        if ["features", "tests", "control", "legacy"].contains(&key) {
            continue;
        }
        rejects(
            &changed(line, ""),
            "missing_field",
            &format!("missing field {key:?}"),
        );
    }
    rejects(
        &changed("state = \"required\"", "state = 2"),
        "invalid_type",
        "state must be",
    );
    for (key, old, bad) in [
        ("surface", "library", "socket"),
        ("state", "required", "passed"),
        ("mode", "agent", "automatic"),
        ("lane", "pr", "all"),
        ("due", "P6", "P8"),
    ] {
        rejects(
            &changed(
                &format!(r#"{key} = "{old}""#),
                &format!(r#"{key} = "{bad}""#),
            ),
            "invalid_choice",
            &format!("{key} value {bad:?}"),
        );
    }
}

#[test]
fn only_a_test_binding_can_infer_automated_mode() {
    let with_mode = |value: &str| changed("tests =", &format!("mode = {value}\ntests ="));
    assert!(check(&with_mode("\"automated\"")).findings.is_empty());
    rejects(&with_mode("false"), "invalid_type", "mode must be");
    rejects(&with_mode("\"automatic\""), "invalid_choice", "mode value");
    rejects(&changed("mode = \"agent\"", ""), "missing_field", "mode");
    for key in ["phase", "audience"] {
        rejects(&format!("{VALID}\n{key} = \"old\""), "unknown_field", key);
    }
}

#[test]
fn mode_reason_only_for_owner_judgment() {
    for reason in VALID.lines().filter(|line| line.starts_with("mode_reason")) {
        rejects(
            &changed(reason, ""),
            "missing_field",
            "missing field \"mode_reason\"",
        );
        rejects(
            &changed(reason, r#"mode_reason = " ""#),
            "invalid_type",
            "mode_reason must be a non-blank string",
        );
    }
    for (mode, line) in [
        ("automated", "lane = \"pr\""),
        ("agent", "mode = \"agent\""),
    ] {
        rejects(
            &changed(line, &format!("{line}\nmode_reason = \"Unused.\"")),
            "unexpected_mode_reason",
            &format!("{mode} rows must omit mode_reason"),
        );
    }
}

#[test]
fn results_cannot_be_stored_in_the_matrix() {
    for field in [r#"status = "RAN PASS""#, "passed = true"] {
        let key = field.split_whitespace().next().unwrap();
        rejects(
            &format!("{VALID}\n{field}"),
            "unknown_field",
            &format!("unknown field {key:?}"),
        );
    }
}

#[test]
fn required_evidence_and_test_keys() {
    rejects(
        &changed(&format!("tests = [{TEST}]"), "mode = \"automated\"").replace(
            "features = [\"deve-ledger/store\", \"deve-ledger/testkit\"]",
            "",
        ),
        "missing_evidence",
        "required rows need tests or external evidence",
    );
    rejects(
        &changed(TEST, r#"{ test = "transaction::example" }"#),
        "missing_field",
        "missing field \"binary\"",
    );
    rejects(
        &changed(TEST, r#"{ binary = "deve-ledger::command" }"#),
        "missing_field",
        "missing field \"test\"",
    );
    rejects(
        &changed(TEST, &format!("{TEST}, {TEST}")),
        "duplicate_test",
        "duplicate test key",
    );
    rejects(
        &changed(TEST, ""),
        "invalid_type",
        "tests must be a non-empty array",
    );
    rejects(
        &changed(TEST, r#"{ binary = "deve-ledger::command", test = " " }"#),
        "invalid_type",
        "test must be a non-blank string",
    );
    rejects(
        &changed(
            "fields = [\"source_sha\", \"toolchain\", \"os\", \"verdict\", \"owner_receipt\"]",
            "fields = []",
        ),
        "invalid_type",
        "fields must be a non-empty array",
    );
    rejects(
        &changed(
            &format!("tests = [{TEST}]"),
            &format!(
                "tests = [{TEST}]\nexternal = {{ artifact = \"evidence/receipt.json\", fields = [\"source_sha\", \"toolchain\", \"os\", \"verdict\"] }}"
            ),
        ),
        "conflicting_evidence",
        "choose tests or external evidence",
    );
}

#[test]
fn closed_must_be_an_explicit_subset_of_due() {
    rejects(&changed("closed = []", ""), "missing_field", "closed");
    rejects(
        &changed("closed = []", r#"closed = ["P8"]"#),
        "unknown_closed",
        "P8",
    );
    rejects(
        &changed("closed = []", r#"closed = ["P7"]"#),
        "overdue",
        "P7",
    );
}

#[test]
fn planned_rows_and_conditional_triggers() {
    rejects(
        &changed(r#"state = "required""#, r#"state = "planned""#),
        "planned_tests",
        "planned rows must omit tests",
    );
    rejects(
        &changed("condition = \"The owner accepts the optional shell.\"", ""),
        "missing_field",
        "missing field \"condition\"",
    );
}

#[test]
fn features_are_package_qualified() {
    rejects(
        &changed("deve-ledger/testkit", "testkit"),
        "invalid_feature",
        "must use package/feature form",
    );
}

#[test]
fn spec_path_and_anchor_must_resolve() {
    rejects(
        &changed("docs/spec.md#Gate map", "absent.md#Gate map"),
        "spec_path",
        "cannot read spec path",
    );
    rejects(
        &changed("docs/spec.md#Gate map", "../docs/spec.md#Gate map"),
        "spec_path",
        "must be repository-relative",
    );
    rejects(
        &changed("#Gate map", ""),
        "spec_anchor",
        "needs a #Heading or a quote",
    );
    for anchor in ["#Nonexistent heading", "#Example only", "#"] {
        rejects(
            &changed("#Gate map", anchor),
            "spec_anchor",
            "does not exist",
        );
    }
}

#[test]
fn line_anchors_are_rejected_even_with_a_matching_quote() {
    for anchor in ["#L1", "#L0", "#L999999"] {
        rejects(
            &changed(
                r#"spec = "docs/spec.md""#,
                &format!(r#"spec = "docs/spec.md{anchor}""#),
            ),
            "spec_line_anchor",
            &format!("line anchor {anchor} is not allowed"),
        );
    }
}

#[test]
fn quotes_are_literal_and_unique_across_the_file() {
    let original = "A fixture promise has an observable result.";
    rejects(
        &changed(original, " "),
        "invalid_type",
        "quote must be a non-blank string",
    );
    rejects(
        &changed(original, "A fixture promise has an observable result!"),
        "quote_missing",
        "quote not found",
    );
    // One match inside the named section and another outside still fails.
    rejects(
        &changed(original, "Repeated text."),
        "quote_ambiguous",
        "more than once",
    );
    rejects(
        &changed("The captured evidence shows the result.", "界界"),
        "quote_ambiguous",
        "more than once",
    );
}

#[test]
fn quotes_cannot_cross_section_boundaries() {
    for outside in [
        "The captured evidence shows the result.",
        "An optional shell can reconnect.",
    ] {
        rejects(
            &changed("A fixture promise has an observable result.", outside),
            "quote_outside_section",
            "outside the section docs/spec.md#Gate map",
        );
    }
}

#[test]
fn legacy_checks_only_the_id_columns() {
    rejects(
        &changed("case.store-005", "nonexistent-case"),
        "legacy_id",
        "unknown legacy requirement_id or case_id",
    );
    rejects(
        &changed("case.store-005", "flow.ai.chat"),
        "legacy_id",
        "unknown legacy requirement_id or case_id",
    );
}

#[test]
fn independent_findings_are_accumulated() {
    let input = VALID
        .replace("verified_shape", "Invalid-ID")
        .replace("future_script", "Invalid-ID")
        .replace("case.store-005", "nonexistent-case")
        .replacen("#Gate map", "#Wrong", 1);
    let report = check(&input);
    let codes: Vec<_> = report.findings.iter().map(|finding| finding.code).collect();
    assert_eq!(
        codes,
        ["invalid_id", "spec_anchor", "legacy_id", "invalid_id"]
    );
}

#[test]
fn anchors_and_controls_reject_drift() {
    rejects(
        &changed("#Gate map", "#Duplicate"),
        "spec_ambiguous",
        "more than once",
    );
    rejects(
        &changed("#Gate map", "#Hidden"),
        "spec_anchor",
        "does not exist",
    );
    assert!(check(&changed("#Gate map", "#Real")).findings.is_empty());
    rejects(
        &changed("docs/spec.md#Gate map", "docs/spec.md#Real").replacen(
            "legacy =",
            "quote = \"Outside the section.\"\nlegacy =",
            1,
        ),
        "quote_outside_section",
        "outside",
    );
    for bad in [".git/HEAD", "SPEC.md"] {
        rejects(&changed("docs/spec.md#Gate map", bad), "spec_path", "path");
    }
    let line = VALID.lines().find(|l| l.starts_with("control")).unwrap();
    rejects(
        &changed(line, "control = \"free text\""),
        "invalid_type",
        "reference",
    );
    for (before, after, code) in [
        ("#Gate map", "#Duplicate", "spec_ambiguous"),
        ("#Gate map", "#L42", "spec_line_anchor"),
        ("spec.md", "SPEC.md", "spec_path"),
        ("Gate map", "Appendix", "quote_outside_section"),
        (
            "A failing sample must be rejected.",
            "Repeated text.",
            "quote_ambiguous",
        ),
        (
            "A failing sample must be rejected.",
            "Mutant.",
            "quote_missing",
        ),
    ] {
        let report = check(&changed(line, &line.replace(before, after)));
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].code, code);
        assert!(report.findings[0].location.ends_with(".control"));
    }
}

#[test]
fn bindings_require_consistent_state_mode_lane_and_features() {
    for state in ["planned", "required"] {
        let line = format!("state = \"{state}\"");
        rejects(
            &changed(&line, &format!("{line}\ncondition = \"unused\"")),
            "unexpected_condition",
            "conditional",
        );
    }
    for mode in ["agent", "review", "manual"] {
        let extra = if mode == "agent" {
            ""
        } else {
            "\nmode_reason = \"Owner needed.\""
        };
        rejects(
            &changed("tests =", &format!("mode = \"{mode}\"{extra}\ntests =")),
            "tests_mode",
            "automated",
        );
    }
    rejects(
        &changed("lane = \"pr\"", "lane = \"external\""),
        "tests_lane",
        "external",
    );
    rejects(
        &format!("{VALID}\nfeatures = [\"sample/feature\"]"),
        "features_without_tests",
        "features require tests",
    );
}

#[test]
fn artifact_paths_binding_and_gate_verdict() {
    for path in [
        "Cargo.toml",
        "/tmp/a",
        "x/../a",
        "C:/a",
        "target/acceptance/old.json",
        "evidence/nextest/acceptance-x/report.xml",
        "evidence/NexTest",
        "evidence/concurrent/a",
        "evidence/../a",
        "evidence/{nope}",
        "evidence/{os",
        "evidence/x}",
        "evidence/{{os}}",
    ] {
        rejects(
            &changed("evidence/{source_sha}/script.json", path),
            "artifact_path",
            "relative",
        );
    }
    rejects(
        &format!("{VALID}\nkind = \"record\""),
        "invalid_choice",
        "kind",
    );
    for field in ["toolchain", "os", "verdict", "reviewer_2", "verdict_1"] {
        rejects(
            &changed(&format!(", \"{field}\""), ""),
            "evidence_field",
            field,
        );
    }
    let obs = changed(", \"verdict\"", "")
        .replace("script.json", "{os}/script.json")
        .replacen("external =", "kind = \"observation\"\nexternal =", 1);
    assert!(check(&obs).findings.is_empty());
    rejects(
        &obs.replace("closed = []", "closed = [\"P7\"]"),
        "overdue",
        "P7",
    );
    rejects(
        &changed("artifact =", "command = \"run\", artifact ="),
        "evidence_field",
        "command",
    );
}

#[test]
fn evidence_contracts_and_governing_paths() {
    for path in [
        "src/lib.rs",
        "docs/acceptance/README.md",
        "docs/acceptance/flows.toml",
        "docs/registry/a",
        "docs/plan/a",
        "docs/features/a",
        "docs/acceptance-cases/a",
    ] {
        rejects(&changed("docs/spec.md", path), "spec_path", "path");
    }
    rejects(
        &changed(", quote = \"A failing sample must be rejected.\"", ""),
        "missing_field",
        "quote",
    );
    rejects(
        &changed(", \"owner_receipt\"", ""),
        "evidence_field",
        "owner_receipt",
    );
    rejects(
        &changed("script.json", "required.json"),
        "duplicate_artifact",
        "artifact",
    );
    rejects(
        &format!("{VALID}\ninputs = [\".git/HEAD\"]"),
        "invalid_input",
        "file",
    );
    rejects(
        &format!("{VALID}\nheavy = false"),
        "heavy_without_tests",
        "tests",
    );
    rejects(
        &changed("features =", "heavy = 1\nfeatures ="),
        "invalid_type",
        "boolean",
    );
    rejects(
        &changed("features =", "kind = \"observation\"\nfeatures ="),
        "observation_tests",
        "tests",
    );
    let p6 = changed("due = \"P7\"", "due = \"P6\"\nkind = \"observation\"");
    assert_eq!(check(&p6).findings.len(), 3);
    let required = VALID.replace("lane = \"external\"", "lane = \"pr\"");
    rejects(&required, "external_lane", "required pr");
}

#[test]
fn nextest_binary_ids_reject_malformed_parts() {
    for id in [
        "::gate",
        " ::gate",
        "pkg::",
        "pkg:: ",
        "pkg::bin/",
        "pkg::bin/ ",
        "pkg::/gate",
        "pkg::bin/a/b",
        "pkg::example/name",
        "pkg::a::b",
        "pkg:gate",
        "pkg/bin",
        r"pkg::bin/a\\b",
        "pkg name",
        "pkg::bin/ name",
    ] {
        rejects(
            &changed("deve-ledger::command", id),
            "invalid_binary",
            "package",
        );
    }
    for id in ["", " "] {
        rejects(
            &changed("deve-ledger::command", id),
            "invalid_type",
            "binary",
        );
    }
}
