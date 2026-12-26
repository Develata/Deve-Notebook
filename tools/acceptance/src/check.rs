use crate::{
    Result, command,
    inputs::{Fingerprint, Workspace},
    ledger::{Evidence, Ledger, Lookup, Source},
    matrix::Report,
    nextest,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::SystemTime,
};

#[derive(Default)]
pub struct Options {
    pub row: Option<String>,
    pub lane: Option<String>,
    pub no_reuse: bool,
    pub skip_heavy: bool,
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

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Build {
    pub features: String,
    pub heavy: bool,
}
impl std::fmt::Display for Build {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "cargo:{}/nextest:default/features:{}",
            if self.heavy {
                "release+ignored"
            } else {
                "test"
            },
            self.features
        )
    }
}

#[derive(Default, Deserialize)]
pub struct Row {
    pub id: String,
    #[serde(default)]
    kind: Kind,
    state: String,
    mode: Option<String>,
    lane: String,
    #[serde(default)]
    pub tests: Vec<Key>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    heavy: bool,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub packages: Vec<String>,
    external: Option<External>,
    #[serde(skip)]
    pub text: String,
}

#[derive(Deserialize)]
pub struct External {
    pub command: Option<String>,
    pub artifact: String,
    pub fields: Vec<String>,
    reuse: Option<bool>,
}

impl Row {
    pub fn command(&self) -> Option<&str> {
        self.external
            .as_ref()?
            .command
            .as_deref()
            .filter(|_| self.mode.as_deref() == Some("automated") && self.lane != "external")
    }

    pub fn required(&self) -> bool {
        self.state == "required"
    }

    pub fn build(&self) -> Build {
        let mut features = self.features.clone();
        features.sort();
        Build {
            features: features.join(","),
            heavy: self.heavy,
        }
    }
}

#[derive(Serialize)]
pub struct Outcome {
    pub id: String,
    pub kind: Kind,
    pub status: &'static str,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin_dirty: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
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
        report.add(code, &self.id, &self.reason);
    }

    fn block(&mut self, reason: String) {
        self.status = "BLOCKED";
        self.resolved = false;
        self.origin = None;
        self.origin_dirty = None;
        self.reason = reason;
    }
}

fn local(lane: &str, os: &str) -> bool {
    matches!(
        (lane, os),
        ("pr", _) | ("linux+macos", "linux" | "macos") | ("macos", "macos")
    )
}

fn inactive(row: &Row, explicit: bool) -> Option<String> {
    if !local(&row.lane, std::env::consts::OS)
        || row.tests.is_empty() && row.command().is_none() && row.required()
    {
        Some(format!("lane {} requires separate evidence", row.lane))
    } else if !row.required() && !(explicit && row.state == "planned" && row.command().is_some()) {
        Some(format!("{} ({})", row.state, row.lane))
    } else if let Some(mode) = &row.mode
        && mode != "automated"
    {
        Some(format!("{mode} judgment required"))
    } else {
        None
    }
}

fn parse(input: &str) -> Result<Vec<Row>> {
    #[derive(Deserialize)]
    struct Matrix {
        flows: Vec<toml::Spanned<toml::Value>>,
    }
    let matrix: Matrix = toml::from_str(input)?;
    // Deserialize each table independently. A schema error belongs to its
    // indexed row even when a field has the wrong TOML type.
    let mut entries = matrix.flows.into_iter().peekable();
    let mut rows = Vec::new();
    while let Some(entry) = entries.next() {
        let span = entry.span().start..entries.peek().map_or(input.len(), |e| e.span().start);
        let value = entry.into_inner();
        let mut row: Row = value.clone().try_into().unwrap_or_else(|_| Row {
            id: value
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("flows[{}]", rows.len() + 1)),
            lane: value
                .get("lane")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .into(),
            ..Row::default()
        });
        row.text = input[span].to_owned();
        rows.push(row);
    }
    Ok(rows)
}

struct Job<'a> {
    row: &'a Row,
    result: &'a mut Outcome,
    before: Fingerprint,
    executed: bool,
    command: Option<command::Run>,
}

fn select<'a>(
    rows: &'a [Row],
    opts: &Options,
    results: &'a mut Vec<Outcome>,
    report: &mut Report,
) -> Vec<(&'a Row, &'a mut Outcome)> {
    let mut selected = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if opts.row.as_ref().is_some_and(|id| *id != row.id)
            || opts.lane.as_ref().is_some_and(|lane| *lane != row.lane)
        {
            continue;
        }
        let inactive = inactive(row, opts.row.is_some());
        let mut result = Outcome {
            id: row.id.clone(),
            kind: row.kind,
            selected: inactive.is_none(),
            resolved: false,
            status: if inactive.is_some() {
                "NOT TESTED"
            } else {
                "BLOCKED"
            },
            reason: inactive.unwrap_or_else(|| "see findings".into()),
            invalid: false,
            origin: None,
            origin_dirty: None,
            fingerprint: None,
        };
        let prefix = format!("flows[{}]", i + 1);
        let issues = report
            .findings
            .iter()
            .filter(|f| {
                f.location.starts_with(&prefix)
                    || f.location == row.id
                    || f.location == "matrix" && (f.code != "environment" || result.selected)
            })
            .map(|f| format!("[{}] {}", f.code, f.message))
            .collect::<Vec<_>>();
        let mut runnable = None;
        if !issues.is_empty() {
            result.block(issues.join(", "));
        } else if result.selected && row.heavy && opts.skip_heavy {
            result.status = "SKIPPED";
            result.reason = "(--skip-heavy)".into();
        } else if result.selected {
            runnable = Some(row);
        }
        selected.push(runnable);
        results.push(result);
    }
    if results.is_empty() {
        report.add("selection", "matrix", "no matching row or lane");
    }

    selected
        .into_iter()
        .zip(results)
        .filter_map(|(row, result)| row.map(|row| (row, result)))
        .collect()
}

pub fn inspect(
    root: &Path,
    path: &Path,
    input: &str,
    options: Option<Options>,
    results: &mut Vec<Outcome>,
    report: &mut Report,
) -> Result<()> {
    // Match Cargo and the scanner even when the checkout itself is linked.
    let root = &root.canonicalize()?;
    let started = SystemTime::now();
    let rows = parse(input)?;
    let mut workspace = None;
    if rows
        .iter()
        .any(|row| !row.tests.is_empty() || row.command().is_some())
    {
        match Workspace::load(root, &rows) {
            Ok(ws) => {
                ws.lint(&rows, report);
                workspace = Some(ws);
            }
            Err(error) => report.add("environment", "matrix", error.to_string()),
        }
    }
    let Some(opts) = options else { return Ok(()) };
    let selected = select(&rows, &opts, results, report);
    if selected.is_empty() {
        return Ok(());
    }
    let Some(ws) = workspace.as_mut() else {
        return Ok(());
    };
    let source = Source::read(root)?;
    let ledger = Ledger::open(root)?;
    let mut groups = BTreeMap::<Build, Vec<Job>>::new();
    let mut commands = Vec::new();
    for (row, result) in selected {
        let before = match ws.fingerprint(row, &source) {
            Ok(fp) => fp,
            Err(error) => {
                result.issue(report, "environment", error.to_string());
                continue;
            }
        };
        result.fingerprint = Some(before.key());
        let job = Job {
            row,
            result,
            before,
            executed: false,
            command: None,
        };
        if row.command().is_some() {
            commands.push(job);
        } else {
            groups.entry(row.build()).or_default().push(job);
        }
    }
    let (command_dir, _claim) = if commands.is_empty() {
        (ledger.evidence.clone(), None)
    } else {
        ledger.command_dir()?
    };
    let mut completed = Vec::new();
    let mut context = Execution {
        started,
        root,
        input,
        rows: &rows,
        workspace: ws,
        command_dir: &command_dir,
        ledger,
        source: &source,
        no_reuse: opts.no_reuse,
    };
    for (build, mut jobs) in groups {
        match context.execute(&build, &mut jobs, report) {
            Ok(run) => completed.push((jobs, run)),
            Err(error) => {
                report.add("environment", "matrix", error.to_string());
                for job in &mut jobs {
                    job.result.block(error.to_string());
                }
                // A malformed or missing report after an execution attempt
                // must still invalidate earlier successes.
                if jobs.iter().any(|job| job.executed) {
                    completed.push((jobs, None));
                }
            }
        }
    }
    if !commands.is_empty() {
        match context.execute_commands(&mut commands, report) {
            Ok(()) => completed.push((commands, None)),
            Err(error) => {
                report.add("environment", "matrix", error.to_string());
                for job in commands {
                    job.result.block(error.to_string());
                }
            }
        }
    }
    if completed.is_empty() {
        return Ok(());
    }
    // Even a broken post-run workspace must not erase executed failures.
    if let Err(error) = context.finalize(path, &mut completed, report) {
        for (jobs, _) in completed {
            for job in jobs {
                if job.result.passed() {
                    job.result.block(error.to_string());
                }
            }
        }
        return Err(error);
    }
    Ok(())
}

impl Outcome {
    fn passed(&self) -> bool {
        matches!(self.status, "RAN PASS" | "REUSED PASS")
    }
}

struct Execution<'a> {
    started: SystemTime,
    root: &'a Path,
    input: &'a str,
    rows: &'a [Row],
    workspace: &'a Workspace<'a>,
    ledger: Ledger,
    command_dir: &'a Path,
    source: &'a Source,
    no_reuse: bool,
}

impl Execution<'_> {
    fn recheck_inputs(
        &self,
        path: &Path,
        completed: &mut [(Vec<Job>, Option<nextest::Run>)],
        report: &mut Report,
    ) -> Result<()> {
        let root = self.root;
        // Selection and lint depend on the entire matrix. Keep this check
        // out of the stored key so unrelated edits between runs stay local.
        if fs::read(path)? != self.input.as_bytes() {
            return Err("input changed during check: matrix".into());
        }
        let mut after = Workspace::load(root, self.rows)?;
        let now = Source::read(root)?;
        for (jobs, _) in completed.iter_mut() {
            for job in jobs {
                let changed = match after.fingerprint(job.row, &now) {
                    Ok(fp) => job.before.changed(&fp, &after, job.row),
                    Err(e) => Some(e.to_string()),
                };
                if let Some(name) = changed {
                    let reason = format!("input changed during check: {name}");
                    if job.result.passed() {
                        job.result.block(reason.clone());
                    } else {
                        job.result.reason.push_str(&format!(", {reason}"));
                    }
                    report.add("environment", &job.row.id, reason);
                }
            }
        }
        Ok(())
    }

    fn finalize(
        &self,
        path: &Path,
        completed: &mut [(Vec<Job>, Option<nextest::Run>)],
        report: &mut Report,
    ) -> Result<()> {
        let Self {
            root,
            source,
            ref ledger,
            ..
        } = *self;
        if let Err(error) = self.recheck_inputs(path, completed, report) {
            // A broken post-run workspace precludes a pass, but must not
            // prevent revocation or erase individual execution failures.
            report.add("environment", "matrix", error.to_string());
            for job in completed.iter_mut().flat_map(|(jobs, _)| jobs) {
                if job.result.passed() {
                    job.result.block(error.to_string());
                }
            }
        }
        let _lock = ledger.lock()?;
        if let Err(error) = self.publish(completed, report) {
            // A shared ledger or retention failure blocks all fresh passes.
            // Supersede command evidence and revoke any records already renamed
            // while still holding the publication lock.
            for job in completed.iter_mut().flat_map(|(jobs, _)| jobs) {
                if !job.executed {
                    continue;
                }
                let id = &job.row.id;
                let fp = job.result.fingerprint.as_deref().unwrap();
                if job.result.status == "RAN PASS"
                    && let Some(command) = &mut job.command
                {
                    command.verdict = "BLOCKED";
                    let external = job.row.external.as_ref().unwrap();
                    if let Err(e) =
                        command.publish(root, self.command_dir, id, external, source, fp)
                    {
                        report.add(
                            "environment",
                            id,
                            format!("cannot mark artifact blocked: {e}"),
                        );
                    }
                }
                if let Err(e) = ledger.revoke(id, fp) {
                    report.add("environment", id, format!("cannot revoke pass: {e}"));
                }
            }
            return Err(error);
        }
        Ok(())
    }

    fn publish(
        &self,
        completed: &mut [(Vec<Job>, Option<nextest::Run>)],
        report: &mut Report,
    ) -> Result<()> {
        let Self {
            root,
            source,
            ref ledger,
            ..
        } = *self;
        // Always revoke the fingerprint captured before execution, including
        // when the inputs changed and can later be restored.
        for job in completed.iter().flat_map(|(jobs, _)| jobs) {
            if job.executed && !job.result.passed() {
                ledger.revoke(&job.row.id, job.result.fingerprint.as_deref().unwrap())?;
            }
        }
        let mut pending = Vec::new();
        for (jobs, run) in completed.iter_mut() {
            for job in jobs {
                let fp = job.result.fingerprint.as_deref().unwrap();
                let evidence = if let Some(command) = &mut job.command {
                    command.verdict = job.result.status;
                    let external = job.row.external.as_ref().unwrap();
                    match command.publish(root, self.command_dir, &job.row.id, external, source, fp)
                    {
                        Ok((path, sha)) => {
                            if self.command_dir != ledger.evidence {
                                let suffix = path.strip_prefix(&ledger.evidence)?;
                                job.result
                                    .reason
                                    .push_str(&format!(", evidence/{}", suffix.display()));
                            }
                            Evidence::Command(path, sha)
                        }
                        Err(error) => {
                            let reason = format!("command evidence failed: {error}");
                            report.add("environment", &job.row.id, &reason);
                            job.result.block(format!("{}, {reason}", job.result.reason));
                            ledger
                                .revoke(&job.row.id, job.result.fingerprint.as_deref().unwrap())?;
                            continue;
                        }
                    }
                } else if let Some(run) = run {
                    Evidence::Junit(run)
                } else {
                    continue;
                };
                if job.result.status == "RAN PASS" && !job.result.invalid {
                    pending.push(ledger.prepare(&job.row.id, fp, source, evidence)?);
                }
            }
        }
        for record in pending {
            record.publish()?;
        }
        for run in completed.iter().filter_map(|(_, run)| run.as_ref()) {
            fs::write(run.path.with_file_name(".completed"), b"deve-acceptance")?;
        }
        nextest::prune(&ledger.evidence, self.started, &ledger.reports()?)
    }

    fn lookup(&mut self, jobs: &mut [Job], report: &mut Report) -> Result<()> {
        if !self.no_reuse {
            let _lock = self.ledger.lock()?;
            for Job { row, result, .. } in jobs.iter_mut() {
                if row
                    .external
                    .as_ref()
                    .is_some_and(|e| e.reuse == Some(false))
                {
                    continue;
                }
                match self
                    .ledger
                    .read(row, result.fingerprint.as_deref().unwrap(), self.source)?
                {
                    Lookup::Hit(origin, dirty) => {
                        result.resolved = true;
                        result.status = "REUSED PASS";
                        result.reason =
                            format!("from {origin}{}", if dirty { " (dirty)" } else { "" });
                        result.origin = Some(origin);
                        result.origin_dirty = Some(dirty);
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
        }
        Ok(())
    }

    fn execute_commands(&mut self, jobs: &mut [Job], report: &mut Report) -> Result<()> {
        self.lookup(jobs, report)?;
        for job in jobs {
            let result = &mut job.result;
            if result.origin.is_some() {
                continue;
            }
            let before = match command::tracked_state(self.root) {
                Ok(state) => state,
                Err(e) => {
                    result.issue(
                        report,
                        "environment",
                        format!("cannot snapshot tracked files: {e}"),
                    );
                    continue;
                }
            };
            let external = job.row.external.as_ref().unwrap();
            job.executed = true;
            match command::run(self.root, external, command::TIMEOUT) {
                Ok(run) => {
                    result.status = run.verdict;
                    result.resolved = run.spawned && run.verdict != "BLOCKED";
                    result.reason = run.reason.clone();
                    if !result.passed() {
                        report.add("execution", &job.row.id, &result.reason);
                    }
                    job.command = Some(run);
                }
                Err(e) => {
                    result.status = "NOT TESTED";
                    result.issue(report, "execution", format!("command capture failed: {e}"));
                }
            }
            let reason = match command::tracked_state(self.root) {
                Ok(after) if before == after => continue,
                Ok(_) => "command changed tracked files (index or working tree)".to_owned(),
                Err(e) => format!("cannot compare tracked files: {e}"),
            };
            report.add("execution", &job.row.id, &reason);
            if result.passed() {
                result.status = "NOT TESTED";
                result.reason = reason;
            } else {
                result.reason.push_str(&format!(", {reason}"));
            }
        }
        Ok(())
    }

    fn execute(
        &mut self,
        build: &Build,
        jobs: &mut Vec<Job>,
        report: &mut Report,
    ) -> Result<Option<nextest::Run>> {
        nextest::check_version(self.root)?;
        self.lookup(jobs, report)?;
        if build.heavy && jobs.iter().all(|job| job.result.origin.is_some()) {
            return Ok(None);
        }
        let targets = if build.heavy {
            let binaries = jobs
                .iter()
                .flat_map(|job| &job.row.tests)
                .map(|key| key.binary.as_str());
            self.workspace.release_targets(binaries).unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        {
            let list = nextest::discover(self.root, build, &targets)?;
            jobs.retain_mut(|job| {
                let issues = job
                    .row
                    .tests
                    .iter()
                    .filter_map(|key| list.issue(key, build.heavy))
                    .collect::<Vec<_>>();
                if issues.is_empty() {
                    return true;
                }
                job.result.block(issues.join(", "));
                report.add("discovery", &job.row.id, &job.result.reason);
                false
            });
        }
        let pending: BTreeSet<_> = jobs
            .iter()
            .filter(|job| job.result.origin.is_none())
            .flat_map(|job| job.row.tests.iter().cloned())
            .collect();
        let run = if pending.is_empty() {
            None
        } else {
            // A cache hit may share a test with a row that needs a fresh run.
            for job in jobs.iter_mut() {
                job.executed = job.row.tests.iter().any(|key| pending.contains(key));
            }
            Some(nextest::run(
                self.root,
                &self.ledger.evidence,
                build,
                &targets,
                &pending,
            )?)
        };
        for Job { row, result, .. } in jobs {
            if let Some(run) = &run
                && let Some((key, kind)) = row
                    .tests
                    .iter()
                    .find_map(|k| run.evidence.failures.get(k).map(|v| (k, *v)))
            {
                result.resolved = kind != "skipped";
                result.status = if kind == "skipped" {
                    "SKIPPED"
                } else {
                    "NOT TESTED"
                };
                result.origin = None;
                result.origin_dirty = None;
                result.issue(report, "execution", format!("{key} {kind}"));
            } else if result.origin.is_none() && run.is_some() {
                result.resolved = true;
                result.status = "RAN PASS";
                result.reason = format!(
                    "({} test{})",
                    row.tests.len(),
                    if row.tests.len() == 1 { "" } else { "s" }
                );
            }
        }
        Ok(run)
    }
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
