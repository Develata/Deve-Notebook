use std::path::Path;
use std::process::{Command, Output};

fn lint(fixture: &str, json: bool) -> Output {
    let tool = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_deve-acceptance"));
    command
        .current_dir(tool)
        .arg("lint")
        .arg("--matrix")
        .arg(Path::new("tests/fixtures").join(fixture));
    if json {
        command.arg("--json");
    }
    command.output().unwrap()
}

#[test]
fn text_and_json_success_only_report_structure() {
    let text = lint("cli-valid.toml", false);
    assert_eq!(text.status.code(), Some(0));
    assert!(text.stderr.is_empty());
    assert_eq!(
        String::from_utf8(text.stdout).unwrap(),
        "Acceptance matrix is well-formed: 1 planned, 0 required, 0 conditional. Execution is not checked until batch 2.\n"
    );
    let json = lint("cli-valid.toml", true);
    assert_eq!(json.status.code(), Some(0));
    assert!(json.stderr.is_empty());
    assert_eq!(
        String::from_utf8(json.stdout).unwrap().trim_end(),
        r#"{"well_formed":true,"execution_checked":false,"counts":{"planned":1,"required":0,"conditional":0},"findings":[]}"#
    );
}

#[test]
fn failed_lint_reports_finding_in_the_selected_format() {
    let text = lint("invalid.toml", false);
    assert_eq!(text.status.code(), Some(1));
    assert!(text.stdout.is_empty());
    assert!(
        String::from_utf8(text.stderr)
            .unwrap()
            .contains("[toml_parse]")
    );
    let json = lint("invalid.toml", true);
    assert_eq!(json.status.code(), Some(1));
    assert!(json.stderr.is_empty());
    let json = String::from_utf8(json.stdout).unwrap();
    assert!(json.starts_with(
        r#"{"well_formed":false,"execution_checked":false,"counts":null,"findings":[{"code":"toml_parse","location":"matrix","message":"#
    ));
    assert!(json.contains(r"\u000a"));
}
