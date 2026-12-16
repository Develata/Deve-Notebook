use super::*;

const VALID: &str = include_str!("../tests/fixtures/valid.toml");
const TEST: &str = r#"{ binary = "deve-ledger::command", test = "transaction::example" }"#;

fn check(input: &str) -> Report {
    lint(
        input,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
    )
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
        &changed(r#"phase = "2""#, "phase = 2"),
        "invalid_type",
        "phase must be",
    );
    for (key, old, bad) in [
        ("surface", "library", "socket"),
        ("audience", "agent", "robot"),
        ("phase", "2", "0"),
        ("state", "required", "passed"),
        ("mode", "automated", "automatic"),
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
    for mode in ["automated", "agent"] {
        let line = format!(r#"mode = "{mode}""#);
        rejects(
            &changed(&line, &format!("{line}\nmode_reason = \"Unused.\"")),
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
        &changed(&format!("tests = [{TEST}]"), ""),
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
        &changed("fields = [\"source_sha\"]", "fields = []"),
        "invalid_type",
        "fields must be a non-empty array",
    );
    rejects(
        &changed(
            &format!("tests = [{TEST}]"),
            &format!(
                "tests = [{TEST}]\nexternal = {{ artifact = \"receipt.json\", fields = [\"source_sha\"] }}"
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
        &changed("spec.md#Gate map", "absent.md#Gate map"),
        "spec_path",
        "cannot read spec path",
    );
    rejects(
        &changed("spec.md#Gate map", "../spec.md#Gate map"),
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
                r#"spec = "spec.md""#,
                &format!(r#"spec = "spec.md{anchor}""#),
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
            "outside the section spec.md#Gate map",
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
