use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use toml::{Table, Value};

use crate::source::{self, Sources, legacy_ids, valid_repository_path};

#[path = "obligations.rs"]
mod obligations;

pub const PRODUCTION: &str = "docs/acceptance/flows.toml";

const SURFACES: &[&str] = &[
    "library", "engine", "ipc", "cli", "mcp", "ws", "desktop", "browser", "android", "ios",
    "external",
];
const AUDIENCES: &[&str] = &["agent", "human", "both"];
const PHASES: &[&str] = &[
    "1a", "1b", "2", "3", "4", "5", "5b", "6a", "6b", "7", "8", "9",
];
const STATES: &[&str] = &["planned", "required", "conditional"];
const MODES: &[&str] = &["automated", "agent", "review", "manual"];
pub const LANES: &[&str] = &["pr", "linux+macos", "macos", "external"];
const FLOW_FIELDS: &[&str] = &[
    "id",
    "outcome",
    "surface",
    "audience",
    "phase",
    "due",
    "spec",
    "quote",
    "covers",
    "kind",
    "state",
    "condition",
    "mode",
    "mode_reason",
    "lane",
    "tests",
    "external",
    "features",
    "heavy",
    "inputs",
    "packages",
    "control",
    "legacy",
];

#[derive(Default, serde::Serialize)]
pub struct Counts {
    pub planned: usize,
    pub required: usize,
    pub conditional: usize,
}

#[cfg(test)]
#[path = "matrix_tests.rs"]
mod tests;

#[derive(Debug, serde::Serialize)]
pub struct Finding {
    pub code: &'static str,
    pub location: String,
    pub message: String,
}

#[derive(Default)]
pub struct Report {
    pub counts: Counts,
    pub findings: Vec<Finding>,
    pub warnings: Vec<String>,
}

impl Report {
    pub fn from_finding(finding: Finding) -> Self {
        Self {
            findings: vec![finding],
            ..Self::default()
        }
    }

    pub fn add(&mut self, code: &'static str, location: &str, message: impl Into<String>) {
        self.findings.push(Finding {
            code,
            location: location.into(),
            message: message.into(),
        });
    }
}

pub fn lint(input: &str, repo: &Path, matrix: &Path) -> Report {
    let document = match input.parse::<Table>() {
        Ok(document) => document,
        Err(error) => {
            return Report::from_finding(Finding {
                code: "toml_parse",
                location: "matrix".into(),
                message: error.to_string(),
            });
        }
    };
    let mut report = Report::default();
    let mut top = Fields::new(&document, "matrix", &mut report);
    top.reject_unknown(&["due", "closed", "flows", "obligations"]);
    let due = top.strings("due", true);
    let closed = top.strings("closed", true);
    for item in &closed {
        if !due.contains(item) {
            top.add(
                "unknown_closed",
                format!("closed work item {item:?} is not in due"),
            );
        }
    }
    let rows = top.array("flows", true).unwrap_or_default();

    let root = match repo.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            report.add("repository_read", "matrix", error.to_string());
            return report;
        }
    };
    let mut sources = Sources::new(&root, matrix);
    let plans = work_items(&mut sources);
    for item in &due {
        if !plans.contains_key(base(item)) {
            report.add(
                "unknown_work_item",
                "due",
                format!("no phase plan defines {item:?}"),
            );
        }
    }
    let mut covered = BTreeSet::new();
    let legacy = match legacy_ids(&root) {
        Ok(legacy) => legacy,
        Err(error) => {
            report.add("legacy_registry", "matrix", error);
            None
        }
    };
    let mut artifacts = BTreeSet::new();
    let mut ids = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let indexed = format!("flows[{}]", index + 1);
        let Some(table) = row.as_table() else {
            report.add("invalid_type", &indexed, "row must be a table");
            continue;
        };
        let location = match table.get("id").and_then(Value::as_str) {
            Some(id) if valid_id(id) => format!("{indexed} ({id})"),
            _ => indexed,
        };
        let mut flow = Fields::new(table, &location, &mut report);
        flow.reject_unknown(FLOW_FIELDS);
        if let Some(id) = flow.string("id", true) {
            let state = table
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("<missing>");
            if !valid_id(id) {
                flow.add("invalid_id", format!("id {id:?} must match [a-z0-9_]+"));
            } else if ids.insert(id, state).is_some() {
                flow.add("duplicate_id", format!("duplicate id {id:?}"));
            }
        }
        flow.string("outcome", true);
        let surface = flow.choice("surface", SURFACES);
        flow.choice("audience", AUDIENCES);
        let phase = flow.choice("phase", PHASES);
        let item = flow.choice("due", &due);
        if let (Some(phase), Some(item)) = (phase, item)
            && let Some(phases) = plans.get(base(item))
            && !phases.contains(&phase)
        {
            flow.add(
                "phase_mismatch",
                format!(
                    "{item} is defined in phase {}, not {phase}",
                    phases.join(" or ")
                ),
            );
        }
        let executable = table.get("lane").and_then(Value::as_str) != Some("external")
            && table.get("mode").and_then(Value::as_str) == Some("automated")
            && table
                .get("external")
                .and_then(|e| e.get("command"))
                .is_some();
        let packages = flow.strings("packages", false);
        if executable {
            if packages.is_empty() && !table.contains_key("inputs") {
                flow.add("missing_inputs", "command requires packages or inputs");
            }
        } else if table.contains_key("packages") {
            flow.add(
                "packages_without_command",
                "packages require an automated command",
            );
        }
        // Future commands can refer to scripts due with their implementation.
        let future = executable && table.get("state").and_then(Value::as_str) != Some("required");
        for path in flow.strings("inputs", false) {
            if !valid_repository_path(path)
                || match root.join(path).canonicalize() {
                    Ok(p) => {
                        !p.starts_with(&root)
                            || p.starts_with(root.join(".git"))
                            || !(p.is_file() || executable && p.is_dir() && p == root.join(path))
                    }
                    Err(e) => !future || e.kind() != std::io::ErrorKind::NotFound,
                }
            {
                flow.add(
                    "invalid_input",
                    format!("invalid repository file or directory: {path:?}"),
                );
            }
        }
        flow.choice("lane", LANES);
        for key in flow.strings("covers", true) {
            let family = obligations::family(key);
            covered.insert((family, None));
            covered.insert((family, surface));
        }
        if let Some(value) = flow.value("control", false) {
            if let Some(table) = value.as_table() {
                let name = format!("{location}.control");
                let mut control = Fields::new(table, &name, flow.report);
                control.reject_unknown(&["spec", "quote"]);
                if !table.contains_key("quote") {
                    control.add("missing_field", "control requires quote");
                }
                check_anchor(&mut control, &mut sources);
            } else {
                flow.add("invalid_type", "control must be a spec reference");
            }
        }
        for feature in flow.strings("features", false) {
            let qualified = feature.split_once('/').is_some_and(|(package, name)| {
                !package.is_empty() && !name.is_empty() && !name.contains('/')
            });
            if !qualified || feature.chars().any(char::is_whitespace) {
                flow.add(
                    "invalid_feature",
                    format!("feature {feature:?} must use package/feature form"),
                );
            }
        }
        check_anchor(&mut flow, &mut sources);
        for key in flow.strings("legacy", false) {
            if legacy.as_ref().is_some_and(|ids| !ids.contains(key)) {
                flow.add(
                    "legacy_id",
                    format!("unknown legacy requirement_id or case_id {key:?}"),
                );
            }
        }
        if let Some(path) = table
            .get("external")
            .and_then(|v| v.get("artifact"))
            .and_then(Value::as_str)
            && !artifacts.insert(path)
        {
            flow.add(
                "duplicate_artifact",
                format!("artifact {path:?} already belongs to another row"),
            );
        }
        check_evidence(
            &mut flow,
            item.filter(|item| closed.contains(item)),
            executable,
        );
    }
    if sources.production() {
        check_ids(ids, &mut sources, &mut report);
    }
    obligations::check(
        document.get("obligations"),
        &covered,
        &mut sources,
        &mut report,
    );
    report
}

fn check_ids(mut ids: BTreeMap<&str, &str>, sources: &mut Sources<'_>, report: &mut Report) {
    let text = match sources.row_ids() {
        Ok(text) => text,
        Err(error) => {
            report.add("row_inventory", "matrix", error);
            return;
        }
    };
    let mut last = "";
    for line in text.lines() {
        let (id, state) = line.split_once(' ').unwrap_or_default();
        if !valid_id(id) || !STATES.contains(&state) || last >= id {
            report.add("row_inventory", "matrix",
                format!("row-ids.txt requires <id> <state> in strictly increasing ID order, found {line:?}"));
            continue;
        }
        last = id;
        match ids.remove(id) {
            None => report.add(
                "missing_row",
                "row-ids.txt",
                format!("missing matrix row {id:?} (row-ids.txt {state})"),
            ),
            Some(actual) if actual != state => report.add(
                "row_state",
                id,
                format!("{id}: matrix {actual}, row-ids.txt {state}"),
            ),
            Some(_) => {}
        }
    }
    for (id, state) in ids {
        report.add(
            "unlisted_row",
            id,
            format!("{id}: matrix {state}, missing from row-ids.txt"),
        );
    }
}

fn base(item: &str) -> &str {
    item.split('-').next().unwrap()
}

fn work_items(sources: &mut Sources<'_>) -> BTreeMap<String, Vec<&'static str>> {
    let mut items = BTreeMap::<String, Vec<_>>::new();
    for &phase in PHASES {
        let Ok(plan) = sources.document(&format!("docs/work/{phase}.md")) else {
            continue;
        };
        let first_cells = source::tables(plan).flat_map(|table| table.column(0));
        for title in source::headings(plan).chain(first_cells) {
            let name = title.split(' ').next().unwrap();
            if name.is_empty() {
                continue;
            }
            let phases = items.entry(name.to_owned()).or_default();
            if !phases.contains(&phase) {
                phases.push(phase);
            }
        }
    }
    items
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn check_anchor(fields: &mut Fields<'_, '_>, sources: &mut Sources<'_>) {
    let quote = fields.string("quote", false);
    if let Some(spec) = fields.string("spec", true)
        && let Err((code, message)) = sources.check_spec(spec, quote)
    {
        fields.add(code, message);
    }
}

fn check_evidence(flow: &mut Fields<'_, '_>, closed_item: Option<&str>, executable: bool) {
    let kind = if flow.table.contains_key("kind") {
        flow.choice("kind", &["gate", "observation"])
    } else {
        Some("gate")
    };
    let mode = flow.choice("mode", MODES);
    match mode {
        Some("review" | "manual") => {
            flow.string("mode_reason", true);
        }
        Some(mode) if flow.table.contains_key("mode_reason") => {
            flow.add(
                "unexpected_mode_reason",
                format!("{mode} rows must omit mode_reason"),
            );
        }
        _ => {}
    }
    let state = flow.choice("state", STATES);
    let has_tests = flow.table.contains_key("tests");
    let has_external = flow.table.contains_key("external");
    flow.string("condition", state == Some("conditional"));
    if state != Some("conditional") && flow.table.contains_key("condition") {
        flow.add(
            "unexpected_condition",
            "only conditional rows may specify condition",
        );
    }
    if has_tests && matches!(mode, Some("agent" | "review" | "manual")) {
        flow.add("tests_mode", "tests require automated mode");
    }
    if has_tests && flow.table.get("lane").and_then(Value::as_str) == Some("external") {
        flow.add("tests_lane", "external lane cannot run tests");
    }
    if !has_tests && flow.table.contains_key("features") {
        flow.add("features_without_tests", "features require tests");
    }
    if let Some(value) = flow.value("heavy", false) {
        if !value.is_bool() {
            flow.add("invalid_type", "heavy must be a boolean");
        }
        if !has_tests {
            flow.add("heavy_without_tests", "heavy requires tests");
        }
    }
    if has_tests && kind == Some("observation") {
        flow.add("observation_tests", "observations cannot bind tests");
    }
    if has_external
        && !has_tests
        && !executable
        && state == Some("required")
        && flow.table.get("lane").and_then(Value::as_str) == Some("pr")
    {
        flow.add(
            "external_lane",
            "required pr rows need tests or an automated command",
        );
    }
    match state {
        Some("planned") => {
            flow.report.counts.planned += 1;
            if let Some(item) = closed_item {
                flow.add(
                    "overdue",
                    format!("planned row is due in closed work item {item}"),
                );
            }
            if has_tests {
                flow.add("planned_tests", "planned rows must omit tests");
            }
        }
        Some("required") => {
            flow.report.counts.required += 1;
            if !has_tests && !has_external {
                flow.add(
                    "missing_evidence",
                    "required rows need tests or external evidence",
                );
            }
        }
        Some("conditional") => flow.report.counts.conditional += 1,
        _ => {}
    }
    if has_tests && has_external {
        flow.add("conflicting_evidence", "choose tests or external evidence");
    }
    check_tests(flow);
    check_external(flow, kind, mode, executable);
}

/// Unit tests share their package's source-based regression paths. Only
/// integration tests have a target name that can narrow that set.
pub struct BinaryId<'a> {
    pub package: &'a str,
    pub integration: Option<&'a str>,
}

impl<'a> BinaryId<'a> {
    pub fn parse(id: &'a str) -> Option<Self> {
        let valid = |s: &str| {
            !s.is_empty() && !s.contains([':', '/', '\\']) && !s.contains(char::is_whitespace)
        };
        let (package, integration) = match id.split_once("::") {
            None => (id, None),
            Some((package, target)) => match target.strip_prefix("bin/") {
                Some(bin) if valid(bin) => (package, None),
                None if valid(target) => (package, Some(target)),
                _ => return None,
            },
        };
        valid(package).then_some(Self {
            package,
            integration,
        })
    }
}

fn check_tests(flow: &mut Fields<'_, '_>) {
    if let Some(tests) = flow.array("tests", false) {
        let mut keys = BTreeSet::new();
        for (index, test) in tests.iter().enumerate() {
            let location = format!("{}.tests[{}]", flow.location, index + 1);
            let Some(table) = test.as_table() else {
                flow.report
                    .add("invalid_type", &location, "test entry must be a table");
                continue;
            };
            let mut test = Fields::new(table, &location, flow.report);
            test.reject_unknown(&["binary", "test"]);
            if let (Some(binary), Some(name)) =
                (test.string("binary", true), test.string("test", true))
            {
                if BinaryId::parse(binary).is_none() {
                    test.add(
                        "invalid_binary",
                        "expected package, package::bin/name or package::target",
                    );
                }
                if keys.insert((binary, name)) {
                    continue;
                }
                test.add(
                    "duplicate_test",
                    format!("duplicate test key {binary}::{name}"),
                );
            }
        }
    }
}

fn check_external(
    flow: &mut Fields<'_, '_>,
    kind: Option<&str>,
    mode: Option<&str>,
    executable: bool,
) {
    if let Some(external) = flow.value("external", false) {
        let location = format!("{}.external", flow.location);
        if let Some(table) = external.as_table() {
            let mut external = Fields::new(table, &location, flow.report);
            external.reject_unknown(&["artifact", "fields", "command", "reuse"]);
            if let Some(reuse) = external.value("reuse", false)
                && (!executable || !reuse.is_bool())
            {
                external.add(
                    "invalid_reuse",
                    "reuse must be a boolean on an executable command",
                );
            }
            if let Some(path) = external.string("artifact", true) {
                let literal = path.replace("{source_sha}", "sha").replace("{os}", "os");
                if !path.starts_with("target/acceptance/")
                    || literal.contains(['{', '}'])
                    || !valid_repository_path(&literal)
                {
                    external.add(
                        "artifact_path",
                        "expected a relative artifact path under target/acceptance/ using only {source_sha} and {os}",
                    );
                }
            }
            let command = external.string("command", false);
            let fields = external.strings("fields", true);
            if fields.is_empty() {
                return;
            }
            let mut required = vec!["source_sha", "toolchain", "os"];
            if kind == Some("gate") {
                required.push("verdict");
            }
            if matches!(mode, Some("review" | "manual")) {
                required.push("owner_receipt");
            }
            if flow.table.get("due").and_then(Value::as_str) == Some("P6")
                && (kind == Some("observation") || fields.contains(&"binary_identity"))
            {
                required.extend(["inputs_sha256", "seed", "workload"]);
            }
            if mode == Some("agent") {
                required.extend(["reviewer_1", "verdict_1", "reviewer_2", "verdict_2"]);
            }
            if fields.contains(&"selections") || fields.contains(&"dependency_trees") {
                required.extend(["selections", "dependency_trees"]);
                for field in ["script_exit_code", "dependency_tree"] {
                    if fields.contains(&field) {
                        external.add(
                            "evidence_field",
                            format!(
                                "selections and dependency_trees cannot be combined with {field}"
                            ),
                        );
                    }
                }
            }
            if command.is_some() {
                required.push("command");
                if executable {
                    for field in &fields {
                        if !crate::command::FIELDS.contains(field) {
                            external
                                .add("evidence_field", format!("command does not record {field}"));
                        }
                    }
                }
            }
            for field in required {
                if !fields.contains(&field) {
                    external.add(
                        "evidence_field",
                        format!("external fields must include {field}"),
                    );
                }
            }
        } else {
            flow.report.add(
                "invalid_type",
                &location,
                "external evidence must be a table",
            );
        }
    }
}

struct Fields<'table, 'report> {
    table: &'table Table,
    location: &'report str,
    report: &'report mut Report,
}

impl<'table, 'report> Fields<'table, 'report> {
    fn new(table: &'table Table, location: &'report str, report: &'report mut Report) -> Self {
        Self {
            table,
            location,
            report,
        }
    }

    fn add(&mut self, code: &'static str, message: impl Into<String>) {
        self.report.add(code, self.location, message);
    }

    fn reject_unknown(&mut self, allowed: &[&str]) {
        for key in self
            .table
            .keys()
            .filter(|key| !allowed.contains(&key.as_str()))
        {
            self.add("unknown_field", format!("unknown field {key:?}"));
        }
    }

    fn value(&mut self, key: &str, required: bool) -> Option<&'table Value> {
        let value = self.table.get(key);
        if value.is_none() && required {
            self.add("missing_field", format!("missing field {key:?}"));
        }
        value
    }

    fn string_value(&mut self, key: &str, value: &'table Value) -> Option<&'table str> {
        let text = value.as_str().filter(|text| !text.trim().is_empty());
        if text.is_none() {
            self.add("invalid_type", format!("{key} must be a non-blank string"));
        }
        text
    }

    fn string(&mut self, key: &str, required: bool) -> Option<&'table str> {
        let value = self.value(key, required)?;
        self.string_value(key, value)
    }

    fn array(&mut self, key: &str, required: bool) -> Option<&'table [Value]> {
        let value = self.value(key, required)?;
        match value.as_array() {
            Some(items) if key == "closed" || !items.is_empty() => Some(items),
            _ => {
                self.add("invalid_type", format!("{key} must be a non-empty array"));
                None
            }
        }
    }

    fn strings(&mut self, key: &str, required: bool) -> Vec<&'table str> {
        let mut strings = Vec::new();
        let mut unique = BTreeSet::new();
        for (i, value) in self.array(key, required).into_iter().flatten().enumerate() {
            if let Some(text) = self.string_value(&format!("{key}[{}]", i + 1), value) {
                if unique.insert(text) {
                    strings.push(text);
                } else {
                    self.add("duplicate_value", format!("{key} repeats {text:?}"));
                }
            }
        }
        strings
    }

    fn choice(&mut self, key: &str, allowed: &[&str]) -> Option<&'table str> {
        let value = self.string(key, true)?;
        if allowed.contains(&value) {
            Some(value)
        } else {
            self.add(
                "invalid_choice",
                format!(
                    "{key} value {value:?} must be one of {}",
                    allowed.join(", ")
                ),
            );
            None
        }
    }
}
