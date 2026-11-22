//! One measured run of one trace in one mode, and the artifact built from
//! the runs of a trace.

use crate::alloc_count;
use crate::convert::{ConvertStats, convert_with};
use crate::host::{BuildInfo, HostInfo, build_info, host_info, now_utc};
use crate::measure::{
    EgWalkerRun, HeapSample, ReferenceRun, ReplayOptions, heap_sample, run_egwalker, run_reference,
};
use crate::trace::TraceFile;
use crate::triggers::{Trigger, any_fires, evaluate};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Artifact schema tag.
pub const SCHEMA: &str = "deve-proto-bench/b1/v1";
/// The 1a pass record the artifacts reference.
pub const REF_1A_PASS: &str = "docs/work/1a.md Status (commit a475238af)";

/// Which replica a run exercises.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// `EgWalkerText`: latency, memory and correctness.
    EgWalker,
    /// `ReferenceText`, compared with `EgWalkerText` on the prefix it reaches.
    Reference,
}

impl Mode {
    /// Parses the CLI spelling.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "egwalker" => Ok(Self::EgWalker),
            "reference" => Ok(Self::Reference),
            other => anyhow::bail!("unknown mode `{other}` (egwalker | reference)"),
        }
    }
}

/// What identifies and describes a trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceInfo {
    /// Short name, e.g. `S1`.
    pub name: String,
    /// File name, e.g. `S1.json`.
    pub file: String,
    /// Size of the file in bytes.
    pub file_bytes: u64,
    /// `concurrent` or `sequential`.
    pub format: String,
    /// SHA-256 as pinned in `traces.sha256` (not recomputed in Rust).
    pub sha256: Option<String>,
    /// Where `sha256` came from.
    pub sha256_source: String,
    /// How event IDs were assigned (`trace` unless investigating).
    pub id_scheme: String,
    /// Conversion counts.
    pub convert: ConvertStats,
    /// Length of `endContent` in scalar values.
    pub end_content_chars: u64,
}

/// The result of one process: one trace, one mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModeOutput {
    /// The trace.
    pub trace: TraceInfo,
    /// Heap after parsing the JSON (the file text already dropped).
    pub heap_after_parse: HeapSample,
    /// Heap after conversion, with the parsed trace still alive.
    pub heap_after_conversion: HeapSample,
    /// `EgWalkerText` measurements (mode `egwalker`).
    pub egwalker: Option<EgWalkerRun>,
    /// `ReferenceText` measurements (mode `reference`).
    pub reference: Option<ReferenceRun>,
}

/// Looks up `traces/<file>` in the text of `traces.sha256`.
pub fn sha_for(sha_text: &str, file: &str) -> Option<String> {
    let want = format!("traces/{file}");
    sha_text.lines().find_map(|l| {
        let (hash, path) = l.split_once(char::is_whitespace)?;
        (path.trim() == want).then(|| hash.to_string())
    })
}

/// Runs one trace in one mode. `json` is consumed so the file text can be
/// dropped before the first heap sample.
///
/// Order of events, for the heap numbers: parse (text dropped), sample;
/// convert, sample; drop the parsed trace; replay. The kernel's numbers
/// therefore do not include the parsed JSON.
pub fn run_text(
    name: &str,
    file: &str,
    json: String,
    sha_text: Option<&str>,
    mode: Mode,
    opts: &ReplayOptions,
) -> Result<ModeOutput> {
    let file_bytes = json.len() as u64;
    let trace = TraceFile::parse(&json).context("parsing the trace JSON")?;
    drop(json);
    let heap_after_parse = heap_sample();
    let format = trace.format()?;
    let conv = convert_with(&trace, opts.id_scheme).context("converting the trace to events")?;
    let heap_after_conversion = heap_sample();
    let end_content = trace.end_content.clone();
    drop(trace);

    let info = TraceInfo {
        name: name.to_string(),
        file: file.to_string(),
        file_bytes,
        format: format.name().to_string(),
        sha256: sha_text.and_then(|t| sha_for(t, file)),
        sha256_source: "crates/deve-proto-bench/traces.sha256 (verified with `shasum -a 256 -c`; not recomputed in Rust)"
            .to_string(),
        id_scheme: opts.id_scheme.name().to_string(),
        convert: conv.stats.clone(),
        end_content_chars: end_content.chars().count() as u64,
    };
    let (egwalker, reference) = match mode {
        Mode::EgWalker => (
            Some(run_egwalker(
                &conv.events,
                &conv.is_local,
                &end_content,
                opts,
            )),
            None,
        ),
        Mode::Reference => (None, Some(run_reference(&conv.events, &end_content, opts))),
    };
    // Keep the counters honest if a caller runs several modes in one
    // process (tests do): nothing here retains a reference to them.
    alloc_count::reset_peak();
    Ok(ModeOutput {
        trace: info,
        heap_after_parse,
        heap_after_conversion,
        egwalker,
        reference,
    })
}

/// Reads a trace file and runs it. The pinned checksum is looked up in
/// `sha_file` if given, else in `traces.sha256` next to the `traces/`
/// directory.
pub fn run_file(
    path: &Path,
    name: &str,
    sha_file: Option<&Path>,
    mode: Mode,
    opts: &ReplayOptions,
) -> Result<ModeOutput> {
    let json = std::fs::read_to_string(path).with_context(|| format!("reading {path:?}"))?;
    let default_sha = path
        .parent()
        .and_then(Path::parent)
        .map(|d| d.join("traces.sha256"));
    let sha_text = sha_file
        .map(Path::to_path_buf)
        .or(default_sha)
        .and_then(|p| std::fs::read_to_string(p).ok());
    let file = path
        .file_name()
        .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
    run_text(name, &file, json, sha_text.as_deref(), mode, opts)
}

/// The JSON artifact written to `docs/research/` for one trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    /// Schema tag.
    pub schema: String,
    /// When the artifact was assembled (UTC, `YYYY-MM-DD`).
    pub generated_utc_date: String,
    /// When the artifact was assembled (Unix seconds).
    pub generated_unix_secs: u64,
    /// The machine.
    pub host: HostInfo,
    /// The build.
    pub build: BuildInfo,
    /// False for a debug build: the verdicts then do not count for B2.
    pub valid_for_b2: bool,
    /// The trace.
    pub trace: TraceInfo,
    /// Heap after parsing, in the `egwalker` process.
    pub heap_after_parse: HeapSample,
    /// Heap after conversion, parsed trace still alive.
    pub heap_after_conversion: HeapSample,
    /// `EgWalkerText` measurements.
    pub egwalker: EgWalkerRun,
    /// `ReferenceText` measurements, if that mode was run.
    pub reference: Option<ReferenceRun>,
    /// T1, T1b, T2, T3 for this trace.
    pub thresholds: Vec<Trigger>,
    /// Whether any trigger fires on this trace.
    pub b2_triggered_on_this_trace: bool,
    /// The 1a pass record this run builds on.
    pub ref_1a_pass: String,
    /// Method and caveats.
    pub notes: Vec<String>,
}

/// Assembles the artifact of a trace from its `egwalker` run and an optional
/// `reference` run.
pub fn build_artifact(
    eg: ModeOutput,
    reference: Option<ModeOutput>,
    date_override: Option<&str>,
) -> Result<Artifact> {
    let egwalker = eg
        .egwalker
        .context("the egwalker output has no egwalker run")?;
    let reference = reference.and_then(|r| r.reference);
    let thresholds = evaluate(&egwalker);
    let build = build_info();
    let (secs, today) = now_utc();
    let b2 = any_fires(&thresholds);
    let notes = vec![
        "Numbers from this Mac are indicative; spike 2 reruns on the Debian host (F14).".to_string(),
        "Verdicts: `pass` = the trigger does not fire on this trace; `fail` = it fires; `not_evaluated` = undecidable (capped run below the threshold, or no samples).".to_string(),
        "Pass 1 (apply_pass) replays with apply only; latency, total time, heap and kernel stats come from it. Pass 2 (visible_pass) replays again and calls visible() after every k-th apply.".to_string(),
        "Per-event latency includes one Instant::now()+elapsed() pair (timer_pair_ns). Sample vectors are preallocated before the heap baseline.".to_string(),
        "Heap baseline = live bytes after dropping the parsed trace and allocating the sample buffers; the converted events are still alive and are in the baseline. T3 clause 1 = live-after-replay minus baseline; clause 2 = peak-since-baseline minus baseline.".to_string(),
        "Decimal megabytes (1 MB = 10^6 bytes) are used for T3.".to_string(),
        "vm_rss_kb / vm_hwm_kb are Linux-only (null elsewhere); VmHWM is a process-lifetime peak that includes the JSON parse.".to_string(),
        "local-like = the event's text_parents equal the replay frontier before it (pure pre-pass over the events); a second root or an event on a branch while another branch tip is open is merge-like.".to_string(),
        "ReferenceText keeps a causal closure per event, so memory grows quadratically; it runs under a time cap and a live-heap growth cap and is compared with EgWalkerText on the prefix it reaches.".to_string(),
    ];
    Ok(Artifact {
        schema: SCHEMA.to_string(),
        generated_utc_date: date_override.map_or(today, str::to_string),
        generated_unix_secs: secs,
        host: host_info(),
        valid_for_b2: !cfg!(debug_assertions),
        build,
        trace: eg.trace,
        heap_after_parse: eg.heap_after_parse,
        heap_after_conversion: eg.heap_after_conversion,
        egwalker,
        reference,
        b2_triggered_on_this_trace: b2,
        thresholds,
        ref_1a_pass: REF_1A_PASS.to_string(),
        notes,
    })
}
