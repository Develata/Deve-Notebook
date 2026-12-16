use crate::{
    Result,
    inputs::Workspace,
    ledger::{Ledger, Lookup, Source},
    matrix::Report,
    nextest,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Default)]
pub struct Options {
    pub row: Option<String>,
    pub lane: Option<String>,
    pub no_reuse: bool,
}

#[derive(Deserialize, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Key {
    pub binary: String,
    pub test: String,
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}::{}", self.binary, self.test)
    }
}

#[derive(Default, Deserialize, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Gate,
    Observation,
}

#[derive(Deserialize)]
pub struct Row {
    pub id: String,
    #[serde(default)]
    kind: Kind,
    state: String,
    mode: String,
    lane: String,
    #[serde(default)]
    pub tests: Vec<Key>,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(skip)]
    pub text: String,
}

#[derive(Serialize)]
pub struct Outcome {
    pub id: String,
    pub kind: Kind,
    pub status: &'static str,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(rename = "invalid_record")]
    pub invalid: bool,
    #[serde(skip)]
    selected: bool,
    #[serde(skip)]
    resolved: bool,
}

// An executed failure is conclusive evidence too. Inactive rows have no job.
pub fn execution_checked(results: &[Outcome]) -> bool {
    let mut jobs = results.iter().filter(|r| r.selected).peekable();
    jobs.peek().is_some() && jobs.all(|job| job.resolved)
}

impl Outcome {
    fn issue(&mut self, report: &mut Report, code: &'static str, reason: String) {
        self.reason = reason;
        if self.kind == Kind::Gate {
            report.add(code, &self.id, &self.reason);
        }
    }
}

fn local(lane: &str, os: &str) -> bool {
    matches!(
        (lane, os),
        ("pr", _) | ("linux+macos", "linux" | "macos") | ("macos", "macos")
    )
}

fn inactive(row: &Row) -> Option<String> {
    if !local(&row.lane, std::env::consts::OS) || row.tests.is_empty() && row.state == "required" {
        Some(format!("lane {} requires separate evidence", row.lane))
    } else if row.state != "required" {
        Some(format!("{} ({})", row.state, row.lane))
    } else if row.mode != "automated" {
        Some(format!("{} judgment required", row.mode))
    } else {
        None
    }
}

pub fn inspect(
    root: &Path,
    path: &Path,
    input: &str,
    options: Option<Options>,
    results: &mut Vec<Outcome>,
    report: &mut Report,
) -> Result<()> {
    #[derive(Deserialize)]
    struct Matrix {
        flows: Vec<toml::Spanned<Row>>,
    }
    let matrix: Matrix = toml::from_str(input)?;
    // For an array of tables toml spans only the header. Slice between
    // parsed header offsets, so multiline strings cannot invent a boundary.
    let mut entries = matrix.flows.into_iter().peekable();
    let mut rows = Vec::new();
    while let Some(entry) = entries.next() {
        let span = entry.span().start..entries.peek().map_or(input.len(), |e| e.span().start);
        let mut row = entry.into_inner();
        row.text = input[span].to_owned();
        rows.push(row);
    }
    let mut selected = Vec::new();
    if let Some(opts) = &options {
        for row in &rows {
            if opts.row.as_ref().is_some_and(|id| *id != row.id)
                || opts.lane.as_ref().is_some_and(|lane| *lane != row.lane)
            {
                continue;
            }
            let reason = inactive(row);
            if reason.is_none() {
                selected.push(row);
            }
            results.push(Outcome {
                id: row.id.clone(),
                selected: reason.is_none(),
                resolved: false,
                status: if reason.is_some() {
                    "NOT TESTED"
                } else {
                    "BLOCKED"
                },
                reason: reason.unwrap_or_else(|| "see findings".into()),
                origin: None,
                invalid: false,
                kind: row.kind,
            });
        }
        if results.is_empty() {
            report.add("selection", "matrix", "no matching row or lane");
            return Ok(());
        }
    }
    if rows.iter().all(|r| r.tests.is_empty()) {
        return Ok(());
    }
    let workspace = Workspace::load(root)?;
    workspace.lint(&rows, report)?;
    let Some(options) = options else {
        return Ok(());
    };
    if !report.findings.is_empty() || selected.is_empty() {
        return Ok(());
    }
    let jobs = selected
        .into_iter()
        .zip(results.iter_mut().filter(|r| r.selected))
        .collect::<Vec<_>>();
    execute(root, path, input, workspace, jobs, options.no_reuse, report)
}

fn execute(
    root: &Path,
    path: &Path,
    input: &str,
    workspace: Workspace<'_>,
    mut jobs: Vec<(&Row, &mut Outcome)>,
    no_reuse: bool,
    report: &mut Report,
) -> Result<()> {
    let selected: Vec<&Row> = jobs.iter().map(|(r, _)| *r).collect();
    let features = selected
        .iter()
        .flat_map(|r| r.features.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(",");
    let source = Source::read(root)?;
    let ledger = Ledger::open(root)?;
    let fingerprints = workspace.fingerprints(&selected, &features)?;
    let list = nextest::discover(root, &features)?;
    // Reject the entire binding before looking for a cached pass. Never
    // schedule a subset of a row, even when other rows share some keys.
    let mut complete = true;
    jobs.retain_mut(|(row, result)| {
        let issues = row
            .tests
            .iter()
            .filter_map(|k| list.issue(k))
            .collect::<Vec<_>>();
        if issues.is_empty() {
            return true;
        }
        result.issue(report, "discovery", issues.join(", "));
        complete = false;
        false
    });
    drop(list);
    let mut pending = BTreeSet::new();
    {
        let _lock = ledger.lock()?;
        for (row, result) in &mut jobs {
            if !no_reuse {
                match ledger.read(&row.id, &fingerprints[&row.id], &source)? {
                    Lookup::Hit(origin) => {
                        result.origin = Some(origin);
                        continue;
                    }
                    Lookup::Invalid => {
                        result.invalid = true;
                        report.add(
                            "invalid_record",
                            &row.id,
                            "INVALID last-success record. Run --no-reuse to replace it on success.",
                        );
                    }
                    Lookup::Missing => {}
                }
            }
            pending.extend(row.tests.iter().cloned());
        }
    }
    let run = if pending.is_empty() {
        None
    } else {
        Some(nextest::run(root, &workspace.target, &features, &pending)?)
    };
    if fs::read_to_string(path)? != input
        || Source::read(root)? != source
        || Workspace::load(root)?.fingerprints(&selected, &features)? != fingerprints
    {
        return Err("inputs changed during check".into());
    }
    let mut records = Vec::new();
    for (row, result) in jobs {
        if let Some(run) = &run
            && let Some((key, kind)) = row
                .tests
                .iter()
                .find_map(|k| run.failures.get(k).map(|v| (k, *v)))
        {
            result.resolved = kind != "skipped";
            result.status = if kind == "skipped" {
                "SKIPPED"
            } else {
                "NOT TESTED"
            };
            result.issue(report, "execution", format!("{key} {kind}"));
            complete = false;
        } else if let Some(origin) = &result.origin {
            result.resolved = true;
            result.status = "REUSED PASS";
            result.reason = format!("from {origin}");
        } else if let Some(run) = &run {
            result.resolved = true;
            result.status = "RAN PASS";
            result.reason = format!(
                "({} test{})",
                row.tests.len(),
                if row.tests.len() == 1 { "" } else { "s" }
            );
            records.push((&row.id, &fingerprints[&row.id], &run.sha));
        }
    }
    if complete && report.findings.is_empty() && !records.is_empty() {
        let _lock = ledger.lock()?;
        // Finish all fallible reads and temporary writes before publishing any row.
        let pending = records
            .into_iter()
            .map(|(id, fp, sha)| ledger.prepare(id, fp, &source, sha))
            .collect::<Result<Vec<_>>>()?;
        for record in pending {
            record.publish()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::local;

    #[test]
    fn lanes_follow_host_os() {
        for os in ["linux", "macos", "windows"] {
            assert!(local("pr", os));
            assert_eq!(local("linux+macos", os), os != "windows");
            assert_eq!(local("macos", os), os == "macos");
            assert!(!local("external", os));
        }
    }
}
