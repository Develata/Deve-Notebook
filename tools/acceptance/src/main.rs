//! Lint the Deve-Notebook acceptance matrix.

mod matrix;
mod source;

use std::{
    env,
    ffi::OsStr,
    fmt::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use matrix::{Finding, Report};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut matrix = None;
    let mut json = false;
    if args.next().as_deref() != Some(OsStr::new("lint")) {
        return usage();
    }
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--json") if !json => json = true,
            Some("--matrix") if matrix.is_none() => {
                let Some(path) = args.next() else {
                    return usage();
                };
                matrix = Some(PathBuf::from(path));
            }
            _ => return usage(),
        }
    }
    let matrix = matrix.unwrap_or_else(|| repo.join("docs/acceptance/flows.toml"));
    let report = match std::fs::read_to_string(&matrix) {
        Ok(input) => matrix::lint(&input, &repo),
        Err(error) => Report::from_finding(Finding {
            code: "matrix_read",
            location: matrix.display().to_string(),
            message: error.to_string(),
        }),
    };
    if json {
        println!("{}", report_json(&report));
    } else if report.findings.is_empty() {
        let counts = report.counts;
        println!(
            "Acceptance matrix is well-formed: {} planned, {} required, {} conditional. Execution is not checked until batch 2.",
            counts.planned, counts.required, counts.conditional
        );
    } else {
        for finding in &report.findings {
            eprintln!(
                "{} [{}]: {}",
                finding.location, finding.code, finding.message
            );
        }
    }
    if report.findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn usage() -> ExitCode {
    eprintln!("Usage: deve-acceptance lint [--json] [--matrix PATH]");
    ExitCode::from(2)
}

fn report_json(report: &Report) -> String {
    let well_formed = report.findings.is_empty();
    let mut output =
        format!("{{\"well_formed\":{well_formed},\"execution_checked\":false,\"counts\":");
    if well_formed {
        let counts = &report.counts;
        write!(
            output,
            "{{\"planned\":{},\"required\":{},\"conditional\":{}}}",
            counts.planned, counts.required, counts.conditional
        )
        .unwrap();
    } else {
        output.push_str("null");
    }
    output.push_str(",\"findings\":[");
    for (i, finding) in report.findings.iter().enumerate() {
        if i > 0 {
            output.push(',');
        }
        output.push_str("{\"code\":");
        json_string(&mut output, finding.code);
        output.push_str(",\"location\":");
        json_string(&mut output, &finding.location);
        output.push_str(",\"message\":");
        json_string(&mut output, &finding.message);
        output.push('}');
    }
    output.push_str("]}");
    output
}

fn json_string(output: &mut String, value: &str) {
    output.push('"');
    for c in value.chars() {
        match c {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0}'..='\u{1f}' => write!(output, "\\u{:04x}", u32::from(c)).unwrap(),
            _ => output.push(c),
        }
    }
    output.push('"');
}
