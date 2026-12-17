//! Validate acceptance bindings and check execution evidence.
mod check;
mod command;
mod environment;
mod inputs;
mod ledger;
mod matrix;
mod nextest;
mod scan;
mod source;

use matrix::{Finding, Report};
use serde::Serialize;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn output(command: &mut Command) -> Result<String> {
    let result = command.output().map_err(|e| format!("{command:?}: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "{command:?}: {}\n{}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(result.stdout)?)
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    output(Command::new("git").current_dir(root).args(args))
}

#[derive(Serialize)]
struct Response {
    well_formed: bool,
    execution_checked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    notice: Option<&'static str>,
    counts: Option<matrix::Counts>,
    findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rows: Option<Vec<check::Outcome>>,
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let check = match args.next().as_deref() {
        Some("check") => true,
        Some("lint") => false,
        _ => return usage(),
    };
    let mut options = check::Options::default();
    let mut matrix = None;
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" if !json => json = true,
            "--matrix" if matrix.is_none() => {
                let Some(path) = args.next() else {
                    return usage();
                };
                matrix = Some(PathBuf::from(path));
            }
            "--skip-heavy" if check && !options.skip_heavy => options.skip_heavy = true,
            "--no-reuse" if check && !options.no_reuse => options.no_reuse = true,
            "--row" | "--lane" if check && options.row.is_none() && options.lane.is_none() => {
                let Some(value) = args.next() else {
                    return usage();
                };
                if arg == "--row" {
                    options.row = Some(value);
                } else if matrix::LANES.contains(&value.as_str()) {
                    options.lane = Some(value);
                } else {
                    return usage();
                }
            }
            _ => return usage(),
        }
    }
    let root = git(Path::new("."), &["rev-parse", "--show-toplevel"])
        .map(|p| PathBuf::from(p.trim_end()))
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let path = matrix.unwrap_or_else(|| root.join("docs/acceptance/flows.toml"));
    let mut results = Vec::new();
    let report = match fs::read_to_string(&path) {
        Ok(input) => {
            let mut report = matrix::lint(&input, &root, &path);
            if !report.findings.iter().any(|f| f.code == "toml_parse")
                && let Err(error) = check::inspect(
                    &root,
                    &path,
                    &input,
                    check.then_some(options),
                    &mut results,
                    &mut report,
                )
            {
                report.add("environment", "matrix", error.to_string());
            }
            report
        }
        Err(error) => Report::from_finding(Finding {
            code: "matrix_read",
            location: path.display().to_string(),
            message: error.to_string(),
        }),
    };
    let notice = (check && environment::proptest_set())
        .then_some("Cleared PROPTEST_* from child environment.");
    let ok = report.findings.is_empty();
    if json {
        let well_formed = report.findings.iter().all(|f| {
            matches!(
                f.code,
                "environment" | "discovery" | "execution" | "selection" | "invalid_record"
            )
        });
        println!(
            "{}",
            serde_json::to_string(&Response {
                well_formed,
                notice,
                execution_checked: check::execution_checked(&results),
                counts: well_formed.then_some(report.counts),
                findings: report.findings,
                warnings: report.warnings,
                rows: check.then_some(results),
            })
            .unwrap()
        );
    } else {
        if let Some(message) = notice {
            println!("{message}");
        }
        if !check && ok {
            let counts = report.counts;
            println!(
                "Acceptance matrix is well-formed: {} planned, {} required, {} conditional. Execution not checked.",
                counts.planned, counts.required, counts.conditional
            );
        }
        for row in results {
            println!(
                "{}{} {} {}{}",
                row.id,
                if row.kind == check::Kind::Observation {
                    " (observation)"
                } else {
                    ""
                },
                row.status,
                if row.invalid { "INVALID record, " } else { "" },
                row.reason
            );
        }
        for warning in report.warnings {
            eprintln!("warning: {warning}");
        }
        for f in report.findings {
            eprintln!("{} [{}]: {}", f.location, f.code, f.message);
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "Usage: deve-acceptance lint|check [--json] [--matrix PATH]\n       check options: [--row ID | --lane LANE] [--no-reuse] [--skip-heavy]"
    );
    ExitCode::from(2)
}
