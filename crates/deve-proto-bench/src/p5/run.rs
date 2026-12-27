use super::{
    a3, charge, covers, diff, evidence, hidden_order,
    journal::Journal,
    load::{self, corpus},
    peaks, tables, v1_rerun,
};
use crate::{
    alloc_count as heap,
    args::Args,
    p2d::{distribution, ns},
};
use anyhow::{Context, Result, bail, ensure};
use deve_core::{HookCounts, Point, take_hook_counts, with_hook_counts, with_point_observer};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

/// Walks of the test kit's shadow oracle in this process's measured calls.
/// The store has no getter for the setting, but every such walk counts.
static SHADOW_WALKS: AtomicU64 = AtomicU64::new(0);

// Exhaustive field list: adding a testkit counter must also update the receipt.
// Use numeric accumulators only in callbacks, including the million-frame case.
macro_rules! counters {
    ($($field:ident),* $(,)?) => {
        fn add(total: &mut HookCounts, delta: HookCounts) {
            $(total.$field += delta.$field;)*
        }
        fn hooks(counts: &HookCounts) -> Value {
            let HookCounts { $($field),* } = counts;
            let mut values = serde_json::Map::new();
            $(values.insert(stringify!($field).into(), Value::from(*$field));)*
            Value::Object(values)
        }
    }
}
counters! {
    op_encodings,
    op_id_hashes,
    stored_grants,
    request_lookups,
    signatures,
    verifications,
    key_checks,
    trie_nodes,
    read_bodies,
    parent_heights,
    parent_keys,
    reach_rows,
    reach_nodes,
    frontier_builds,
    barriers,
    boundaries,
    counting_load,
    counting_judgment,
    profile_active,
    crash_configure,
    crash_armed,
    crash_begin,
    crash_content,
    crash_ended,
    crash_commit,
    crash_committed,
    crash_primary_written,
    crash_synced,
    crash_row,
    check_live_cut_fault,
    check_view_update_fault,
    dependency_frame,
    load_frame,
    kernel_replay,
    stored_row_predicate,
    trusted_replay,
    kernel_load_counters,
    replay_past_read,
    judgment_kernel,
    judgment_error,
    chunk_access,
    observations_update,
    observations_without_counts,
    observations_begin_judgment,
    observations_load,
    profile_run,
    profile_query,
    profile_decode,
    profile_materialize,
    profile_log_range,
    forced_parked,
    observe_header,
    metrics_open_timed,
    metrics_open_configure,
    metrics_open_primary_counts,
    metrics_rebuild_count,
    metrics_rebuild_counting,
    fault_check,
    diff_calls,
    splices,
    admission_copies,
    diff_since,
    diff_since_named,
}
fn boundary(p: Point) -> Option<(Point, bool)> {
    use Point::*;
    Some(match p {
        CommandPreflightBegin | CommandPreflightEnd => {
            (CommandPreflightBegin, p == CommandPreflightBegin)
        }
        TrialBegin | TrialEnd => (TrialBegin, p == TrialBegin),
        AuthorizationBegin | AuthorizationEnd => (AuthorizationBegin, p == AuthorizationBegin),
        SignBegin | SignEnd => (SignBegin, p == SignBegin),
        JudgmentBegin | JudgmentEnd => (JudgmentBegin, p == JudgmentBegin),
        IndexAdmissionBegin | IndexAdmissionEnd => (IndexAdmissionBegin, p == IndexAdmissionBegin),
        ReceiptBegin | ReceiptEnd => (ReceiptBegin, p == ReceiptBegin),
        CommitInfoBegin | CommitInfoEnd => (CommitInfoBegin, p == CommitInfoBegin),
        CommitBegin | CommitEnd => (CommitBegin, p == CommitBegin),
        EventsBegin | EventsEnd => (EventsBegin, p == EventsBegin),
        ViewLoadBegin | ViewLoadEnd => (ViewLoadBegin, p == ViewLoadBegin),
        ViewReplayBegin | ViewReplayEnd => (ViewReplayBegin, p == ViewReplayBegin),
        DiffTrimBegin | DiffTrimEnd => (DiffTrimBegin, p == DiffTrimBegin),
        DiffMiddlesBegin | DiffMiddlesEnd => (DiffMiddlesBegin, p == DiffMiddlesBegin),
        DiffSearchBegin | DiffSearchEnd => (DiffSearchBegin, p == DiffSearchBegin),
        DiffBacktrackBegin | DiffBacktrackEnd => (DiffBacktrackBegin, p == DiffBacktrackBegin),
        DiffSlideBegin | DiffSlideEnd => (DiffSlideBegin, p == DiffSlideBegin),
        DiffReplayBegin | DiffReplayEnd => (DiffReplayBegin, p == DiffReplayBegin),
        SinceBegin | SinceEnd => (SinceBegin, p == SinceBegin),
        SinceNamedBegin | SinceNamedEnd => (SinceNamedBegin, p == SinceNamedBegin),
        _ => return None,
    })
}
#[derive(Default)]
struct Phase {
    calls: u64,
    elapsed: u64,
    nested: u64,
    peak: usize,
    growth: usize,
    transient: usize,
    counts: HookCounts,
}
impl Phase {
    fn value(&self) -> Value {
        json!({"calls":self.calls,"ns":self.elapsed,"exclusive_ns":self.elapsed-self.nested,
            "peak_bytes":self.peak,"peak_over_end_bytes":self.transient,"peak_growth_bytes":self.growth,"hooks":hooks(&self.counts)})
    }
    fn merge(&mut self, other: &Self) {
        self.calls += other.calls;
        self.elapsed += other.elapsed;
        self.nested += other.nested;
        self.peak = self.peak.max(other.peak);
        self.growth = self.growth.max(other.growth);
        self.transient = self.transient.max(other.transient);
        add(&mut self.counts, other.counts);
    }
}
struct Open {
    id: Point,
    start: Instant,
    live: usize,
    phase: Phase,
}
#[derive(Default)]
pub(super) struct Report {
    whole: Phase,
    phases: BTreeMap<Point, Phase>,
    command_samples: BTreeMap<Point, Vec<u64>>,
    first: Option<Instant>,
    holds: Vec<u64>,
    samples: Vec<u64>,
    pub restores: usize,
    command: bool,
    stack: Vec<Open>,
}
impl Report {
    fn segment(&mut self, counts: HookCounts) {
        let peak = heap::peak_bytes();
        self.whole.peak = self.whole.peak.max(peak);
        add(&mut self.whole.counts, counts);
        for frame in &mut self.stack {
            frame.phase.peak = frame.phase.peak.max(peak);
            add(&mut frame.phase.counts, counts);
        }
    }
    fn finish(&mut self, id: Point, now: Instant) {
        let Open {
            id: start_id,
            start,
            live,
            mut phase,
        } = self.stack.pop().expect("phase Begin");
        assert_eq!(start_id, id);
        phase.elapsed = ns(now.duration_since(start));
        phase.calls = 1;
        phase.growth = phase.peak.saturating_sub(live);
        phase.transient = phase.peak.saturating_sub(heap::live_bytes());
        if let Some(parent) = self.stack.last_mut() {
            parent.phase.nested += phase.elapsed;
        } else {
            self.whole.nested += phase.elapsed;
        }
        self.phases.entry(id).or_default().merge(&phase);
    }
    fn observe(&mut self, p: Point) {
        use Point::*;
        if self.first.is_none() {
            self.first = Some(Instant::now());
        }
        if p == RestoreTreeInstall {
            self.restores += 1;
        }
        // No narrower points exist for preparation or tree replay. Use
        // existing barriers, keeping the endpoints explicit in the report.
        let (id, begin) = match p {
            SavepointAfter if self.command => (p, true),
            RestoreAfter if self.command => (p, true),
            RestoreTreeInstall if self.command => (RestoreAfter, false),
            RestoreBefore if self.command => (p, false),
            _ => match boundary(p) {
                Some(pair) => pair,
                None => return,
            },
        };
        let now = Instant::now();
        let mut counts = take_hook_counts();
        let mut start_counts = HookCounts::default();
        if begin {
            if boundary(p).is_some() {
                counts.boundaries -= 1;
                start_counts.boundaries = 1;
            } else {
                counts.barriers -= 1;
                start_counts.barriers = 1;
            }
        }
        self.segment(counts);
        if matches!(p, CommandPreflightBegin | RestoreBefore | ReceiptBegin)
            && self.stack.last().is_some_and(|f| f.id == SavepointAfter)
        {
            self.finish(SavepointAfter, now);
        }
        if p == ReceiptBegin && self.stack.last().is_some_and(|f| f.id == RestoreAfter) {
            // Restore without a tree install. This is not a tree rebuild.
            self.stack.pop();
        }
        if begin {
            self.stack.push(Open {
                id,
                start: now,
                live: heap::live_bytes(),
                phase: Phase::default(),
            });
            // Only the ancestors own the segment preceding this Begin.
            heap::reset_peak();
            self.segment(start_counts);
        } else if p != RestoreBefore {
            self.finish(id, now);
            if p == CommitEnd {
                self.holds.push(ns(now.duration_since(self.first.unwrap())));
            }
        }
        if !begin {
            heap::reset_peak();
        }
    }
    pub fn merge(&mut self, other: &Self) {
        self.whole.merge(&other.whole);
        for (&id, phase) in &other.phases {
            self.phases.entry(id).or_default().merge(phase);
            if other.command {
                self.command_samples
                    .entry(id)
                    .or_default()
                    .push(phase.elapsed);
            }
        }
        self.holds.extend(&other.holds);
        self.samples.extend(&other.samples);
        self.restores += other.restores;
    }
    pub fn value(&self) -> Value {
        let phases: BTreeMap<_, _> = self
            .phases
            .iter()
            .map(|(id, p)| {
                let name = match id {
                    Point::SavepointAfter => "BuildAndLookup".to_owned(),
                    Point::RestoreAfter => "TreeRebuild".to_owned(),
                    _ => format!("{id:?}"),
                };
                let mut value = p.value();
                if let Some(samples) = self.command_samples.get(id) {
                    value["per_command_ns"] = distribution(samples);
                }
                (name.trim_end_matches("Begin").to_owned(), value)
            })
            .collect();
        json!({"whole":self.whole.value(),"elapsed_ns":distribution(&self.samples),
            "writer_hold_ns":distribution(&self.holds),"phases":phases,"tree_restores":self.restores})
    }
    pub fn phase_ns(&self, id: Point) -> Option<u64> {
        self.phases.get(&id).map(|p| p.elapsed)
    }
    pub fn counts(&self) -> HookCounts {
        self.whole.counts
    }
    // Keep both middles in the working set. Search alone starts after they
    // are allocated. The command also owns unrelated resident replicas.
    pub fn diff_working_peak(&self) -> Option<usize> {
        let middles = self.phases.get(&Point::DiffMiddlesBegin)?;
        let search = self.phases.get(&Point::DiffSearchBegin)?;
        // The single diff call has one window per phase. Its peak includes
        // live bytes at Begin, so peak - growth recovers the entry level.
        let entry = middles.peak - middles.growth;
        Some(middles.peak.max(search.peak).saturating_sub(entry))
    }
    pub fn check_command(&self) -> Result<()> {
        ensure!(self.holds.len() == 1, "command did not reach CommitEnd");
        Ok(())
    }
}

pub(super) fn measure<T>(f: impl FnOnce() -> T) -> (T, Report) {
    observe(false, f)
}
pub(super) fn command<T>(f: impl FnOnce() -> T) -> (T, Report) {
    observe(true, f)
}
fn observe<T>(command: bool, f: impl FnOnce() -> T) -> (T, Report) {
    let report = Rc::new(RefCell::new(Report {
        command,
        stack: Vec::with_capacity(8),
        ..Default::default()
    }));
    let sink = report.clone();
    let live = heap::live_bytes();
    heap::reset_peak();
    let start = Instant::now();
    let (result, tail) =
        with_hook_counts(|| with_point_observer(move |p, _| sink.borrow_mut().observe(p), f));
    let elapsed = ns(start.elapsed());
    let mut report = Rc::into_inner(report).unwrap().into_inner();
    assert!(report.stack.is_empty());
    report.segment(tail);
    SHADOW_WALKS.fetch_add(
        report.whole.counts.observations_without_counts,
        Ordering::Relaxed,
    );
    report.whole.calls = 1;
    report.whole.elapsed = elapsed;
    report.whole.transient = report.whole.peak.saturating_sub(heap::live_bytes());
    report.whole.growth = report.whole.peak.saturating_sub(live);
    report.samples.push(elapsed);
    (result, report)
}

/// Bytes reported by Darwin time(1) -l. Unlike Linux proc, no KiB conversion.
pub fn parse_maxrss(stderr: &str) -> Option<u64> {
    stderr.lines().find_map(|line| {
        line.trim()
            .strip_suffix("maximum resident set size")?
            .trim()
            .parse()
            .ok()
    })
}

#[derive(Clone, Copy)]
pub(super) struct Case<'a> {
    pub name: &'a str,
    pub smoke: bool,
    pub judge: u64,
    pub view: u64,
    pub mutant: Option<&'a str>,
    /// `D_max` and `W_max` of a plain `diff`. None is the grid.
    pub limits: Option<(u32, u64)>,
    pub traces: &'a Path,
    /// The real corpus under a short load, to try a runner. No evidence.
    pub rehearse: bool,
}
impl Case<'_> {
    pub fn size(self, full: usize, small: usize) -> usize {
        if self.smoke { small } else { full }
    }
}
/// The pair of a plain `diff` has no default: which one is meant is the owner's
/// decision, and the evidence names it.
fn limits(scenario: &str, grid: bool, args: &Args) -> Result<Option<(u32, u64)>> {
    let pair = (args.get("d-max"), args.get("w-max"));
    if scenario == "v1-rerun" && !args.switch("smoke") {
        ensure!(pair == (None, None), "a rerun takes the signed pair");
        return Ok(Some(v1_rerun::SIGNED));
    }
    if !matches!(scenario, "diff" | "v1-rerun") || grid {
        ensure!(pair == (None, None), "--d-max and --w-max are for diff");
        return Ok(None);
    }
    let (Some(d), Some(w)) = pair else {
        bail!("{scenario} needs --d-max and --w-max, or --grid");
    };
    let pair = (
        d.parse().context("bad --d-max")?,
        w.parse().context("bad --w-max")?,
    );
    diff::check_pair(pair)?;
    Ok(Some(pair))
}

fn cases(name: &str, smoke: bool, limits: Option<(u32, u64)>) -> Result<Vec<String>> {
    Ok(match name {
        "a3" => a3::cases(smoke),
        "charge" => charge::cases(smoke),
        "covers" => covers::CASES.map(String::from).into(),
        "peaks" => peaks::CASES.iter().map(|s| s.to_string()).collect(),
        "diff" => diff::cases(limits, smoke),
        "hidden_order" => hidden_order::cases(smoke),
        "tables" => vec!["rebuild".into()],
        // Its steps are no child cases.
        "v1-rerun" => vec![],
        "keystroke" | "nv1" => vec!["spike2".into()],
        _ => bail!("unknown scenario {name}"),
    })
}

fn child(scenario: &str, name: &str, args: &Args) -> Result<Value> {
    let mutant = args.get("mutant");
    let budget = if scenario == "a3" {
        if name.starts_with("cold") || mutant == Some("forced-cold") {
            0
        } else {
            u64::MAX
        }
    } else {
        96 << 20
    };
    let mut case = Case {
        name,
        smoke: args.switch("smoke"),
        // The tables job builds a million-event document before the
        // rebuild. Keep that one judging replica resident across batches.
        judge: if scenario == "tables" {
            192 << 20
        } else {
            budget
        },
        view: if matches!(scenario, "tables" | "covers") {
            0
        } else {
            budget
        },
        mutant,
        limits: limits(scenario, args.switch("grid"), args)?,
        traces: diff::trace_dir(args),
        rehearse: args.switch("rehearse"),
    };
    if matches!(scenario, "keystroke" | "nv1") {
        (case.judge, case.view) = corpus::budgets(args)?;
    }
    let mut data = match scenario {
        "keystroke" | "nv1" => load::run(
            case,
            Path::new(args.get("corpus").context("missing corpus")?),
            scenario == "nv1",
        ),
        "a3" => a3::run(case),
        "charge" => charge::run(case),
        "covers" => covers::run(case),
        "peaks" => peaks::run(case),
        "diff" => diff::run(case),
        "hidden_order" => hidden_order::run(case),
        "tables" => tables::run(case),
        _ => unreachable!(),
    }
    .with_context(|| format!("{scenario}/{name}"))?;
    let shadow = SHADOW_WALKS.load(Ordering::Relaxed) > 0;
    ensure!(!shadow, "the shadow oracle ran inside a measured call");
    data["case"] = json!(name);
    data["pid"] = json!(std::process::id());
    data["cache"] = json!({"replica_budget":case.judge,"view_budget":case.view,"main_tree_exempt":true,
        "redb_bytes":deve_ledger::store::Store::METRICS_REDB_CACHE_BYTES,"os_page_cache":"not dropped","shadow_oracle":shadow,
        "a3_counting":scenario=="a3"});
    data["allocator_run_peak_bytes"] = json!(heap::run_peak_bytes());
    if cfg!(target_os = "linux") {
        data["VmHWM"] = json!(
            crate::spike2::sample::parse_proc_memory(&std::fs::read_to_string(
                "/proc/self/status"
            )?)
            .0
            .context("VmHWM unavailable")?
        );
    }
    Ok(data)
}

fn launch(exe: &Path, scenario: &str, name: &str, raw: &[String]) -> Result<(Value, i32)> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut cmd = std::process::Command::new("/usr/bin/time");
        cmd.arg("-l").arg(exe);
        cmd
    } else {
        std::process::Command::new(exe)
    };
    let output = cmd
        .args([scenario, "--case", name, "--child"])
        .args(raw)
        .output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(
        output.status.success(),
        "{scenario}/{name} {}: {stderr}",
        output.status
    );
    let mut result: Value = serde_json::from_slice(&output.stdout)?;
    if cfg!(target_os = "macos") {
        result["ru_maxrss"] = json!(parse_maxrss(&stderr).context("missing Darwin peak")?);
    }
    Ok((
        result,
        output.status.code().context("missing child exit code")?,
    ))
}

pub(super) fn workspace() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace/crates/deve-proto-bench")
}

fn evidence_root(repo: &Path) -> Result<PathBuf> {
    let git_dir = git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = Path::new(&git_dir);
    ensure!(common.is_absolute(), "missing Git common directory");
    Ok(common.canonicalize()?.join("deve/evidence"))
}

/// Default evidence location for a validated build SHA and scenario.
pub fn artifact_path(sha: &str, scenario: &str) -> Result<PathBuf> {
    artifact_in(workspace(), sha, scenario)
}

fn artifact_in(repo: &Path, sha: &str, scenario: &str) -> Result<PathBuf> {
    let path = evidence_root(repo)?
        .join(sha)
        .join("p5")
        .join(format!("{scenario}.json"));
    ensure!(
        !path.ancestors().any(Path::is_symlink),
        "redirected evidence path"
    );
    Ok(path)
}

/// `trial`: a smoke or a rehearsal, no evidence.
fn default_path(sha: &str, scenario: &str, trial: bool, grid: bool) -> Result<PathBuf> {
    let stem = if grid { "diff-grid" } else { scenario };
    if trial {
        Ok(workspace()
            .join("target/p5-smoke")
            .join(sha)
            .join(format!("{stem}.json")))
    } else {
        artifact_path(sha, stem)
    }
}

fn reject_legacy(path: &Path, repo: &Path) -> Result<()> {
    let legacy = repo.join("target/acceptance");
    if legacy.try_exists()? {
        let parent = path.parent().context("missing output directory")?;
        ensure!(
            !parent.canonicalize()?.starts_with(legacy.canonicalize()?),
            "cannot publish in the legacy acceptance directory"
        );
    }
    Ok(())
}

// Check explicit destinations too, including ../ and symlinked parents.
fn check_smoke_path(path: &Path, acceptance: &Path) -> Result<Option<std::fs::Metadata>> {
    let parent = path.parent().context("missing output directory")?;
    let dir = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    // The parent must already exist when we look for the evidence root.
    // Another publisher may create both directories before we open the journal.
    let dir = dir.canonicalize()?;
    if acceptance.try_exists()? {
        ensure!(
            !dir.starts_with(acceptance.canonicalize()?),
            "a smoke or rehearsal cannot write acceptance evidence"
        );
    }
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(meta.is_file(), "expected regular smoke output file");
    #[cfg(unix)]
    ensure!(
        std::os::unix::fs::MetadataExt::nlink(&meta) == 1,
        "linked smoke output file"
    );
    Ok(Some(meta))
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        // Inspect this checkout even when invoked from a hook in another one.
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .output()?;
    ensure!(out.status.success(), "git {args:?}: {}", out.status);
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// Evidence names a commit, but the build only repeats what it was told. So the
/// checkout must be at that commit and unchanged when a run starts. It cannot
/// show that a binary was built from changes since undone.
pub(super) fn check_checkout(sha: &str) -> Result<()> {
    let head = git(workspace(), &["rev-parse", "HEAD"])?;
    ensure!(
        sha == head,
        "the checkout is at {head}, this binary says {sha}"
    );
    check_clean(workspace())
}

fn check_clean(dir: &Path) -> Result<()> {
    let dirty = git(dir, &["status", "--porcelain", "--untracked-files=all"])?;
    ensure!(dirty.is_empty(), "the checkout has changes:\n{dirty}");
    Ok(())
}

fn source_commit(source: &Value, trial: bool) -> Result<&str> {
    let sha = source["commit"].as_str().context("missing source commit")?;
    ensure!(
        sha.len() == 40 && sha.bytes().all(|c| c.is_ascii_hexdigit()),
        "expected full SHA in DEVE_BUILD_COMMIT"
    );
    ensure!(
        trial || source.get("working_tree_diff_sha256") == Some(&Value::Null),
        "a diagnostic source overlay cannot qualify for a full run"
    );
    Ok(sha)
}

/// Run one launcher or private child invocation.
pub fn run() -> Result<()> {
    let mut cli = std::env::args().skip(1);
    let scenario = cli
        .next()
        .context("p5 <scenario> --seed 182 [--out FILE] [--smoke]")?;
    let raw = cli.collect::<Vec<_>>();
    if scenario == "host-check" {
        let args = Args::parse(&raw, &[])?;
        return crate::spike2::host_check::check(
            Path::new(args.get("host-evidence").context("--host-evidence DIR")?),
            crate::spike2::host_check::Held::Limited,
        );
    }
    for arg in raw.iter().filter(|arg| arg.starts_with("--")) {
        ensure!(
            matches!(
                arg.as_str(),
                "--smoke"
                    | "--grid"
                    | "--child"
                    | "--rehearse"
                    | "--d-max"
                    | "--w-max"
                    | "--traces"
                    | "--case"
                    | "--seed"
                    | "--mutant"
                    | "--out"
                    | "--corpus"
                    | "--judging-budget"
                    | "--view-budget"
            ),
            "unknown flag {arg}"
        );
    }
    let args = Args::parse(&raw, &["smoke", "grid", "child", "rehearse"])?;
    let smoke = args.switch("smoke");
    let grid = args.switch("grid");
    let rehearse = args.switch("rehearse");
    let pair = limits(&scenario, grid, &args)?;
    let names = cases(&scenario, smoke, pair)?;
    ensure!(args.get("seed") == Some("182"), "expected --seed 182");
    ensure!(!grid || scenario == "diff", "--grid is for diff");
    let replays = matches!(scenario.as_str(), "diff" | "v1-rerun");
    ensure!(
        args.get("traces").is_none() || replays && !smoke,
        "--traces is for a full diff; a smoke replays its own fixture"
    );
    ensure!(
        !rehearse || matches!(scenario.as_str(), "keystroke" | "nv1") && !smoke,
        "--rehearse is for spike 2 with its --corpus"
    );
    ensure!(
        matches!(
            (scenario.as_str(), grid, args.get("mutant")),
            (_, _, None)
                | (
                    "a3",
                    false,
                    Some("forced-cold" | "warmup-read" | "drop-stale" | "wrong-pin")
                )
                | (
                    "keystroke" | "nv1",
                    false,
                    Some(
                        "drop-viewer"
                            | "replace-block"
                            | "extra-answer"
                            | "shadow-oracle"
                            | "lose-history"
                            | "panic-generator"
                            | "unknown-base"
                    )
                )
                | ("diff", true, Some("cap-w" | "inflate-peak"))
        ),
        "invalid mutant"
    );
    ensure!(
        cfg!(any(target_os = "macos", target_os = "linux")),
        "unsupported peak source"
    );
    corpus::validate(&scenario, &args)?;
    let source = crate::p2d::source_identity()?;
    let sha = source_commit(&source, smoke || rehearse)?;
    if args.switch("child") {
        let name = args.get("case").context("missing --case")?;
        if matches!(scenario.as_str(), "keystroke" | "nv1") && smoke && name == "setup" {
            return corpus::prepare(Path::new(args.get("corpus").unwrap()));
        }
        ensure!(names.iter().any(|n| n == name), "invalid case {name}");
        println!("{}", child(&scenario, name, &args)?);
        return Ok(());
    }
    ensure!(args.get("case").is_none(), "--case needs --child");
    // Before the first case: hours later is too late to miss an input.
    if replays && !smoke {
        diff::check_traces(diff::trace_dir(&args))?;
    }
    let path = match args.get("out") {
        Some(path) => {
            ensure!(
                !path.is_empty() && !path.starts_with("--"),
                "invalid output path"
            );
            PathBuf::from(path)
        }
        None => {
            let path = default_path(sha, &scenario, smoke || rehearse, grid)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            path
        }
    };
    // The rerun's steps run elsewhere.
    let path = std::path::absolute(path)?;
    reject_legacy(&path, workspace())?;
    let previous = if smoke || rehearse {
        check_smoke_path(&path, &evidence_root(workspace())?)?
    } else {
        // One measurement for a commit. A second would hide the first, and a
        // failed one would leave the first in place.
        ensure!(
            !path.exists(),
            "{} exists: move it away to measure again",
            path.display()
        );
        ensure!(
            env!("DEVE_P2D_PROFILE") == "release",
            "a full run needs a release build"
        );
        check_checkout(sha)?;
        None
    };
    let machine = crate::p2d::machine()?;
    let os = machine["os"].as_str().context("missing operating system")?;
    let hardware = machine["hardware"].as_str().context("missing hardware")?;
    let exe = std::env::current_exe()?;
    let binary_identity = crate::spike2::store::hex(&crate::b3::sha256::digest_reader(
        std::fs::File::open(&exe)?,
    )?);
    let mut features = vec![
        "engine",
        "metrics",
        "deve-core/testkit",
        "deve-crdt/testkit",
        "deve-ledger/store-metrics",
        "deve-ledger/testkit",
    ];
    if cfg!(feature = "measurement-fixtures") {
        features.push("measurement-fixtures");
    }
    let scale = match (smoke, rehearse) {
        (true, _) => "smoke",
        (_, true) => "rehearsal",
        _ => "full",
    };
    let build = json!({"rustc":env!("DEVE_P2D_RUSTC"),"profile":env!("DEVE_P2D_PROFILE"),"features":features});
    let mut output = json!({
        "scenario":scenario, "source":source, "machine":machine, "seed":182, "scale":scale,
        "build":build, "source_sha":sha, "binary_identity":binary_identity,
        "os":os, "hardware":hardware, "toolchain":build["rustc"], "profile":build["profile"],
        "command":std::env::args().collect::<Vec<_>>(),
    });
    if scenario == "v1-rerun" {
        let pair = pair.context("missing pair")?;
        let traces = std::path::absolute(diff::trace_dir(&args))?;
        return v1_rerun::run(output, &path, &exe, pair, &traces, smoke, previous);
    }
    let mut journal = Journal::create(&path, &output, previous)?;
    let mut results = Vec::new();
    let mut inputs = BTreeMap::new();
    let mut statuses = BTreeMap::new();
    for name in names {
        let answer = if matches!(scenario.as_str(), "keystroke" | "nv1") {
            corpus::with_copy(&exe, &args, &raw, |worker| {
                launch(&exe, &scenario, &name, worker)
            })
        } else {
            launch(&exe, &scenario, &name, &raw)
        };
        // The cases are independent: the rest still runs after a failure.
        let Some((case, status)) = journal.record(&name, answer)? else {
            continue;
        };
        statuses.insert(name, status);
        if let Some(files) = case["inputs_sha256"].as_object() {
            for (file, hash) in files {
                if let Some(old) = inputs.insert(file.clone(), hash.clone()) {
                    ensure!(old == *hash, "input changed: {file}");
                }
            }
        }
        results.push(case);
    }
    journal.check()?;
    // Successful publication is the launcher's last fallible step. Ok(()) exits 0.
    output["exit_code"] = json!(0);
    output["inputs_sha256"] = json!(inputs);
    output["child_exit_codes"] = json!(statuses);
    if scenario == "diff" {
        output["grid"] = json!(grid);
    }
    evidence::summarize(&mut output, &scenario, &results)?;
    output["cases"] = Value::Array(results);
    journal.publish(&output)
}

// Exercise a competing smoke at a precise point in another run, without a load.
#[cfg(test)]
pub(super) fn publish_smoke(path: &Path) -> Result<()> {
    let acceptance = path.parent().unwrap().join("acceptance");
    let previous = check_smoke_path(path, &acceptance)?;
    Journal::create(path, &json!({"run":"B"}), previous)?.publish(&json!({"result":"B"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_rejects_explicit_evidence_destination() {
        // Use existing directories as stand-ins, without creating an artifact.
        let output = workspace().join("crates/../docs/acceptance/a3.json");
        assert!(check_smoke_path(&output, &workspace().join("docs")).is_err());
    }

    #[test]
    fn a_publisher_can_create_the_evidence_directory_after_the_trial_checks() -> Result<()> {
        let scratch = crate::test_dir::TestDir::create("late-parent")?;
        let acceptance = scratch.path().join("acceptance");
        let folder = acceptance.join("other/p5");
        let output = folder.join("a3.json");
        let checked = check_smoke_path(&output, &acceptance);
        // Another run creates the default directory before the trial claims its journal.
        std::fs::create_dir_all(&folder)?;
        let result = checked.and_then(|previous| {
            Journal::create(&output, &json!({}), previous)?.publish(&json!({"trial":true}))
        });
        let failure = result.expect_err("trial must stop before it can publish");
        assert_eq!(
            failure
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(std::io::ErrorKind::NotFound),
            "{failure:#}"
        );
        assert!(!output.try_exists()?);
        assert_eq!(std::fs::read_dir(folder)?.count(), 0);
        Ok(())
    }

    #[test]
    fn another_commit_is_refused() {
        let error = check_checkout(&"0".repeat(40)).unwrap_err().to_string();
        assert!(error.contains("this binary says 000"), "{error}");
    }

    #[test]
    fn hidden_untracked_inputs_make_the_checkout_dirty() -> Result<()> {
        let scratch = crate::test_dir::TestDir::create("dirty")?;
        let dir = scratch.path();
        git(dir, &["init", "--quiet", "--template="])?;
        git(
            dir,
            &["config", "--local", "status.showUntrackedFiles", "no"],
        )?;
        check_clean(dir)?;
        std::fs::write(dir.join("input.rs"), b"untracked")?;
        assert!(git(dir, &["status", "--porcelain"])?.is_empty());
        let err = check_clean(dir).unwrap_err().to_string();
        assert!(err.contains("input.rs"), "{err}");
        Ok(())
    }

    #[test]
    fn diagnostic_source_is_for_trials_only() -> Result<()> {
        let sha = "a".repeat(40);
        let mut source = json!({"commit":sha, "working_tree_diff_sha256":null});
        assert_eq!(source_commit(&source, false)?, sha);
        for mark in ["", "diagnostic"] {
            source["working_tree_diff_sha256"] = json!(mark);
            assert_eq!(source_commit(&source, true)?, sha);
            assert!(source_commit(&source, false).is_err());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_trial_reuses_only_the_regular_output_it_saw() -> Result<()> {
        use std::fs;
        let dir = crate::test_dir::TestDir::create("repeat-trial")?;
        let acceptance = dir.path().join("acceptance");
        let path = dir.path().join("out.json");
        let start = || Journal::create(&path, &json!({}), check_smoke_path(&path, &acceptance)?);

        // Also support callers that reserve an empty output before the smoke.
        fs::File::create_new(&path)?;
        for i in 0..2 {
            start()?.publish(&json!(i))?;
            assert_eq!(fs::read(&path)?, serde_json::to_vec_pretty(&i)?);
        }

        let other = dir.path().join("other");
        fs::hard_link(&path, &other)?;
        assert!(start().is_err());
        fs::remove_file(&other)?;

        let previous = check_smoke_path(&path, &acceptance)?;
        fs::write(&path, b"changed")?;
        assert!(Journal::create(&path, &json!({}), previous).is_err());
        assert!(!super::super::journal_path(&path).exists());
        assert_eq!(fs::read(&path)?, b"changed");

        let rerun = start()?;
        fs::write(&other, b"another")?;
        fs::rename(&other, &path)?;
        assert!(rerun.publish(&json!(4)).is_err());
        assert_eq!(fs::read(&path)?, b"another");
        assert!(super::super::journal_path(&path).exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn linked_smokes_protect_both_locations() -> Result<()> {
        use std::{fs, os::unix::fs::symlink};
        let scratch = crate::test_dir::TestDir::create("evidence")?;
        let primary = scratch.path().canonicalize()?;
        git(&primary, &["init", "--quiet", "--template="])?;
        git(
            &primary,
            &[
                "worktree", "add", "--quiet", "--orphan", "-b", "test", "linked",
            ],
        )?;
        let repo = primary.join("linked");
        let shared = evidence_root(&repo)?;
        assert_eq!(shared, primary.join(".git/deve/evidence"));
        let old = repo.join("target/acceptance");
        for (root, name) in [(&shared, "new"), (&old, "old")] {
            fs::create_dir_all(root)?;
            symlink(root, repo.join(name))?;
        }
        let output = |name: &str| repo.join(name).join("case.json");
        assert!(check_smoke_path(&output("new"), &shared).is_err());
        assert!(reject_legacy(&output("old"), &repo).is_err());
        assert!(check_smoke_path(&output("."), &shared)?.is_none());
        reject_legacy(&output("."), &repo)?;
        assert!(evidence_root(&repo.join("missing")).is_err());
        symlink(&old, shared.join("sha"))?;
        assert!(artifact_in(&repo, "sha", "case").is_err());
        assert!(!old.join("p5").exists());
        Ok(())
    }

    #[test]
    fn distinct_default_paths() {
        let common = git(
            workspace(),
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .unwrap();
        for (smoke, grid, relative) in [
            (false, false, "deve/evidence/sha/p5/diff.json"),
            (false, true, "deve/evidence/sha/p5/diff-grid.json"),
            (true, false, "target/p5-smoke/sha/diff.json"),
            (true, true, "target/p5-smoke/sha/diff-grid.json"),
        ] {
            assert_eq!(
                default_path("sha", "diff", smoke, grid).unwrap(),
                if smoke {
                    workspace().join(relative)
                } else {
                    Path::new(&common).join(relative)
                }
            );
        }
        assert_eq!(
            default_path("sha", "a3", true, false).unwrap(),
            workspace().join("target/p5-smoke/sha/a3.json")
        );
    }
}
