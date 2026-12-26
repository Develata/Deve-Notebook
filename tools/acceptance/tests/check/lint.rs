use super::{Fixture, MATRIX};
use std::{fs, process::Command};

const HEADINGS: &str = r#"{ spec = "docs/spec.md#Sample", kind = "headings", prefix = "Method" }"#;
const TABLE: &str = r#"{ spec = "docs/spec.md#Sample", kind = "table", column = "Code" }"#;
const LITERALS: &str = r#"{ spec = "codes.rs#codes!", kind = "literals" }"#;

fn track(f: &Fixture, path: &str) {
    assert!(
        Command::new("git")
            .current_dir(&f.0)
            .args(["add", path])
            .status()
            .unwrap()
            .success()
    );
}

fn matrix(entries: &str) -> String {
    format!("obligations = [{entries}]\n{MATRIX}")
}

#[test]
fn deleting_the_only_cover_leaves_the_clause_uncovered() {
    let f = Fixture::new("reverse");
    f.write(
        "docs/spec.md",
        "# Sample\n## Method `read:one`\n## Method `read:two`\n",
    );
    let covered = matrix(HEADINGS).replacen("covers = [\"X\"]", "covers = [\"read{arg}\"]", 1);
    let (top, flows) = covered.split_once("[[flows]]").unwrap();
    let (_, second) = flows.split_once("[[flows]]").unwrap();
    f.write("flows.toml", &format!("{top}[[flows]]{second}"));
    let json = f.run(&["check", "--row", "second"], false, false);
    let findings = json["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["code"], "uncovered_obligation");
    assert_eq!(findings[0]["location"], "obligations[1]");
    assert_eq!(json["rows"][0]["status"], "RAN PASS");
    // A planned row satisfies coverage without making an execution claim.
    let covered = covered
        .replace("closed = [\"X\"]", "closed = []")
        .replacen("required", "planned", 1)
        .replace(
            "tests = [{ binary = \"sample::gate\", test = \"bound\" }]",
            "mode = \"automated\"",
        );
    f.write("flows.toml", &covered);
    f.run(&["lint"], true, false);
}

#[test]
fn coverage_requires_the_declared_surface() {
    let f = Fixture::new("surface");
    f.write("docs/spec.md", "# Sample\n## Method `X`\n");
    let entry = HEADINGS.replace(" }", ", surface = \"ipc\" }");
    let singleton = entry.replace("\"ipc\"", "[\"ipc\"]");
    let text = matrix(&format!("{entry}, {singleton}"));
    f.write("flows.toml", &text);
    let json = f.run(&["lint"], false, false);
    let findings = json["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["code"], "uncovered_obligation");
    for part in ["X", "docs/spec.md#Sample", "ipc"] {
        assert!(findings[0]["message"].as_str().unwrap().contains(part));
    }
    f.write("flows.toml", &text.replace("library", "ipc"));
    f.run(&["lint"], true, false);
}

#[test]
fn either_surface_must_cover_the_family_on_the_same_row() {
    let f = Fixture::new("either-surface");
    f.write(
        "docs/spec.md",
        "# Sample\n## Method `X{one}`\n## Method `X:two`\n",
    );
    let entry = HEADINGS.replace(" }", r#", surface = ["ipc", "cli"] }"#);
    let reversed = HEADINGS.replace(" }", r#", surface = ["cli", "ipc"] }"#);
    let text = matrix(&format!("{entry}, {reversed}")).replacen(
        r#"covers = ["X"]"#,
        r#"covers = ["X{three}"]"#,
        1,
    );
    for surface in ["ipc", "cli"] {
        f.write("flows.toml", &text.replacen("library", surface, 1));
        f.run(&["lint"], true, false);
    }

    // Only the library row covers X. The CLI row covers another family.
    let wrong = text.replacen("library", "cli", 1).replace("X{three}", "Y");
    f.write("flows.toml", &wrong);
    let json = f.run(&["lint"], false, false);
    let findings = json["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{json}");
    assert_eq!(findings[0]["code"], "uncovered_obligation");
    for part in ["X", "docs/spec.md#Sample", "ipc", "cli"] {
        assert!(findings[0]["message"].as_str().unwrap().contains(part));
    }
}

#[test]
fn invalid_surface_lists_are_findings_without_partial_coverage_checks() {
    let f = Fixture::new("bad-surfaces");
    f.write("docs/spec.md", "# Sample\n## Method `X`\n");
    for (value, code) in [
        ("[]", "invalid_type"),
        (r#"["ipc", "ipc"]"#, "duplicate_value"),
        (r#"["ipc", "ui"]"#, "invalid_choice"),
        (r#"["ipc", " "]"#, "invalid_type"),
        (r#"["ipc", 1]"#, "invalid_type"),
        ("true", "invalid_type"),
    ] {
        let entry = HEADINGS.replace(" }", &format!(", surface = {value} }}"));
        f.write("flows.toml", &matrix(&entry));
        let json = f.run(&["lint"], false, false);
        let findings = json["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{value}: {json}");
        assert_eq!(findings[0]["location"], "obligations[1]");
        assert_eq!(findings[0]["code"], code, "{value}");
    }
}

#[test]
fn extraction_obeys_sections_tables_and_rust_comments() {
    let f = Fixture::new("extract");
    f.write(
        "docs/spec.md",
        r#"# Sample
~~~md
## Method `fenced`
~~~
<!--
## Method `comment`
-->
<details open>
## Method `details`
</details>
<pre>
## Method `pre`
</pre>
## Method `X` ###
### Subsection
| Other |
|---|
| ignored |

| Left | Code |
|---|:---:|
| left \| right | `A:one`, `B` |
| 2 | C |

| Code |
|---|
| ignored |
# End
## Method `outside`
"#,
    );
    f.write(
        "codes.rs",
        r##"/*
codes! {
    "ignored"
}
*/
codes! {
    // "ignored"
    /* "ignored"
}
    */
    "D", r#"E"#,
}
const OTHER: &str = "ignored";"##,
    );
    track(&f, "codes.rs");
    let text = matrix(&format!("{HEADINGS}, {TABLE}, {LITERALS}"));
    f.write("flows.toml", &text);
    let json = f.run(&["lint"], false, false);
    let findings = json["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 5, "{json}");
    assert!(findings.iter().all(|v| v["code"] == "uncovered_obligation"));
    f.write(
        "flows.toml",
        &text.replace(
            "[\"X\"]\nstate",
            "[\"X\",\"A{suffix}\",\"B\",\"C\",\"D\",\"E\"]\nstate",
        ),
    );
    f.run(&["lint"], true, false);
}

#[test]
fn obligation_sources_fail_locally() {
    let f = Fixture::new("sources");
    let reject = |entry: &str| {
        f.write("flows.toml", &matrix(entry));
        let json = f.run(&["lint"], false, false);
        assert_eq!(json["findings"].as_array().unwrap().len(), 1, "{json}");
        let finding = &json["findings"][0];
        assert_eq!(finding["location"], "obligations[1]", "{json}");
        assert_eq!(finding["code"], "obligation_source", "{json}");
    };
    reject(HEADINGS); // no keys
    reject(&HEADINGS.replace("#Sample", "#Missing"));
    reject(&HEADINGS.replace("spec.md", "missing.md"));
    reject(&TABLE.replace("#Sample", ""));
    reject(TABLE); // no column
    f.write("docs/spec.md", "# Sample\n| Code |\n|---|\n");
    reject(TABLE); // no body
    f.write("codes.rs", "codes! {\n\"X\"\n}\n");
    reject(LITERALS); // untracked
    track(&f, "codes.rs");
    reject(&LITERALS.replace("#codes!", ""));
    for path in ["codes.txt", "docs/codes.rs"] {
        f.write(path, "codes! {\n\"X\"\n}\n");
        track(&f, path);
        reject(&LITERALS.replace("codes.rs", path));
    }
    reject(&LITERALS.replace("codes.rs", "Codes.rs"));
    reject(&LITERALS.replace("codes!", "missing!"));
    f.write("codes.rs", "codes! {\n\"X\"\n }\n");
    reject(LITERALS); // unterminated
    f.write("codes.rs", "codes! {\n// \"X\"\n}\n");
    reject(LITERALS);
    fs::write(f.0.join("codes.rs"), [0xff]).unwrap();
    reject(LITERALS);
    fs::rename(f.0.join("codes.rs"), f.0.join("saved.rs")).unwrap();
    reject(LITERALS);
    #[cfg(unix)]
    {
        f.write("saved.rs", "codes! {\n\"X\"\n}\n");
        std::os::unix::fs::symlink("saved.rs", f.0.join("codes.rs")).unwrap();
        reject(LITERALS);
    }
}

#[test]
fn obligation_schema_checks_each_kind() {
    let f = Fixture::new("schema");
    for (entry, code) in [
        ("42".to_owned(), "invalid_type"),
        (HEADINGS.replace("prefix", "typo"), "unknown_field"),
        (HEADINGS.replace("headings", "heading"), "invalid_choice"),
        (
            HEADINGS.replace(", prefix = \"Method\"", ""),
            "missing_field",
        ),
        (TABLE.replace(", column = \"Code\"", ""), "missing_field"),
        (
            LITERALS.replace(" }", ", prefix = \"X\" }"),
            "unknown_field",
        ),
        (
            HEADINGS.replace(" }", ", surface = \"ui\" }"),
            "invalid_choice",
        ),
    ] {
        f.write("flows.toml", &matrix(&entry));
        let json = f.run(&["lint"], false, false);
        assert!(
            json["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["location"] == "obligations[1]" && v["code"] == code),
            "{json}"
        );
    }
}

#[test]
fn unknown_work_item_includes_unused_due_entries() {
    let f = Fixture::new("unknown");
    f.write(
        "docs/work/2.md",
        "## X\n## P50\n~~~\n## P5\n~~~\n| Item | Other |\n|---|---|\n| Z | P5 |\n",
    );
    f.write("docs/work/3.md", "## P5\n"); // untracked
    f.write(
        "flows.toml",
        &MATRIX.replace("due = [\"X\"]", "due = [\"X\", \"P5-6\"]"),
    );
    let json = f.run(&["lint"], false, false);
    assert_eq!(json["findings"][0]["code"], "unknown_work_item");
    assert_eq!(json["findings"][0]["location"], "due");
}

#[test]
fn work_item_uses_the_base_and_all_defining_plans() {
    let f = Fixture::new("phase");
    f.write(
        "docs/work/2.md",
        "| Item | Status |\n|---|---|\n| X | open |\n",
    );
    let text = MATRIX.replace("\"X\"", "\"X-1\"");
    f.write("flows.toml", &text);
    f.run(&["lint"], true, false);
    f.write("docs/work/2.md", "## Y\n");
    let json = f.run(&["lint"], false, false);
    assert_eq!(json["findings"][0]["code"], "unknown_work_item");
    assert_eq!(json["findings"][0]["location"], "due");
    f.write("docs/work/3.md", "## X shared\n");
    track(&f, "docs/work/3.md");
    f.run(&["lint"], true, false);
}

#[test]
fn redundant_input_only_for_scanned_files() {
    let f = Fixture::new("redundant");
    let reject = |matrix: &str, id: &str| {
        f.write("flows.toml", matrix);
        let json = f.run(&["lint"], false, false);
        let findings = json["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{json}");
        assert_eq!(findings[0]["code"], "redundant_input");
        assert_eq!(findings[0]["location"], id);
        assert!(
            findings[0]["message"]
                .as_str()
                .unwrap()
                .contains("input.txt")
        );
    };
    reject(
        &MATRIX.replacen("tests =", "inputs = [\"input.txt\"]\ntests =", 1),
        "first",
    );
    let commands = include_str!("../fixtures/workspace/commands.toml")
        .replace("[\"input.txt\", \"docs\"]", "[\"Cargo.lock\"]");
    reject(&format!("{commands}\ninputs = [\"input.txt\"]"), "second");
    f.write("flows.toml", &commands);
    f.run(&["lint"], true, false);
}
