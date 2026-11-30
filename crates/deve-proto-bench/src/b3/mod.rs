//! B6.4: the B3 micro-benchmarks (`docs/work/1b-b6.md`, "Carry-overs
//! measured here", "From B3"; `docs/work/1b-b3.md`, open follow-ups). They
//! measure the costs the B3 reviews stated for the text kernel's undo
//! machinery, and do not gate.
//!
//! ```text
//! deve-proto-bench b3 --out PATH [--trace-dir DIR] [--quick] [--seed N]
//! ```
//!
//! - [`chain`]: a `Revert` chain with a typed edit between links (the
//!   Θ(L³) of the U2 review, finding 4).
//! - [`old_delete`]: undoing a delete `k` events back (the long replay of
//!   spec §3.3, "Equivalent representations").
//! - [`old_text`] (2b): undoing a fresh delete of the oldest visible text,
//!   `k` typed edits later, to separate the deleted text's age from `k`.
//! - [`retained`]: a retained internal state alive alongside a rebuild (the
//!   B3 fix-round review's doubled peak).
//! - [`intent_mem`]: memory per intent, one intent per transaction against
//!   one per op.
//!
//! Measurements 2–4 run on C2 (`DIR/C2.json`) when `--trace-dir` is given,
//! and on a synthetic document drawn from `--seed` otherwise (tests and
//! smoke runs); measurement 1 builds its own history. `--seed` drives only
//! the synthetic document: with `--trace-dir` nothing in a run is random.
//!
//! Every scenario asserts, from [`EgWalkerStats`], that the kernel took the
//! path the scenario is about (a rebuild, the fast path, a retained state).
//! A scenario that does not happen as intended is an error (measurements 1,
//! 2b, 3 and 4) or is recorded as such without numbers (a `k` of
//! measurement 2), never reported as a measurement.

pub mod chain;
pub mod intent_mem;
pub mod old_delete;
pub mod old_text;
pub mod retained;
pub mod sha256;
pub mod synth;
pub mod table;

use crate::alloc_count;
use crate::args::Args;
use crate::convert::{ConvertStats, convert};
use crate::host::{BuildInfo, HostInfo, build_info, host_info, now_utc};
use crate::run::sha_for;
use crate::trace::TraceFile;
use anyhow::{Context, Result, ensure};
use deve_crdt::ReplayError;
use deve_crdt::text::{EgWalkerStats, EgWalkerText, TextReplica};
use deve_model::{Frontier, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Artifact schema tag. v2 (B6 review, findings 16–18 and the delta
/// review's finding 14) adds `binary`, `low_power_mode`,
/// `document.sha256_manifest` and `sha256_matches_manifest`, measurement
/// 2's `label` and cover fields, and measurement 3's
/// `retained_alive_at_peak_bytes`; and `document.sha256` became the digest
/// of the bytes read. [`table::read`] still reads v1.
pub const SCHEMA: &str = "deve-proto-bench/b6-b3/v2";
/// The first schema, written up to commit `a46542b5c`.
pub const SCHEMA_V1: &str = "deve-proto-bench/b6-b3/v1";
/// The seed used when `--seed` is not given.
pub const DEFAULT_SEED: u64 = 0xB3;
/// The trace measurements 2–4 use with `--trace-dir`.
pub const TRACE: &str = "C2";

/// The parameters of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Params {
    /// Whether `--quick` selected the small parameters.
    pub quick: bool,
    /// `--seed`: drives the synthetic document only.
    pub seed: u64,
    /// Measurement 1: chain lengths `L` (number of control ops).
    pub chain_lengths: Vec<u32>,
    /// Measurement 1: fresh replays per length.
    pub chain_reps: usize,
    /// Measurement 2: distances `k` from the end.
    pub undo_ks: Vec<usize>,
    /// Measurement 2: fresh clones per `k`.
    pub undo_reps: usize,
    /// Measurement 2b: typed edits between the old-text delete and its
    /// `Undo` (fresh clones per `k`: `undo_reps`).
    pub old_text_ks: Vec<usize>,
    /// Events of the synthetic document, when no trace is given.
    pub synthetic_events: usize,
}

impl Params {
    /// The full parameters of `docs/work/1b-b6.md`.
    pub fn full(seed: u64) -> Self {
        Self {
            quick: false,
            seed,
            chain_lengths: vec![8, 16, 32, 64, 128],
            chain_reps: 5,
            undo_ks: vec![100, 1_000, 10_000, 100_000],
            undo_reps: 3,
            old_text_ks: vec![0, 100, 1_000, 10_000],
            synthetic_events: 20_000,
        }
    }

    /// Small parameters for smoke runs (`--quick`).
    pub fn quick(seed: u64) -> Self {
        Self {
            quick: true,
            seed,
            chain_lengths: vec![8, 16, 32],
            chain_reps: 2,
            undo_ks: vec![100, 1_000],
            undo_reps: 1,
            old_text_ks: vec![0, 100],
            synthetic_events: 2_000,
        }
    }
}

/// Where the document of measurements 2–4 came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentInfo {
    /// `trace` or `synthetic`.
    pub source: String,
    /// `C2`, or `synthetic`.
    pub name: String,
    /// The trace's file name (no directory), if any, e.g. `C2.json`.
    pub file: Option<String>,
    /// Size of the trace file in bytes.
    pub file_bytes: Option<u64>,
    /// SHA-256 of the bytes actually read and parsed ([`sha256`]).
    pub sha256: Option<String>,
    /// The digest pinned in `traces.sha256` next to the trace directory,
    /// if that manifest was found and lists the file.
    pub sha256_manifest: Option<String>,
    /// Whether `sha256` equals `sha256_manifest` (`None` without a
    /// manifest entry).
    pub sha256_matches_manifest: Option<bool>,
    /// Conversion counts (intent per transaction).
    pub convert: Option<ConvertStats>,
    /// The seed of the synthetic document.
    pub synthetic_seed: Option<u64>,
    /// Number of events.
    pub events: u64,
    /// Insert events.
    pub inserts: u64,
    /// Delete events.
    pub deletes: u64,
}

/// The events of measurements 2–4, with what describes them.
pub struct Document {
    /// Description recorded in the artifact.
    pub info: DocumentInfo,
    /// The events, in a causal order, one intent per transaction.
    pub events: Vec<TextEvent>,
    /// The trace's `endContent`, checked against the replay in
    /// measurement 4.
    pub end_content: Option<String>,
}

/// Reads `trace_dir/<name>.json` once and builds the document from those
/// bytes ([`document_from_bytes`]). The pinned digest is looked up in
/// `traces.sha256` next to `trace_dir`, as `run::run_file` does, and only
/// compared: the recorded digest is the one of the bytes read.
pub fn load_trace(trace_dir: &Path, name: &str) -> Result<Document> {
    let file = format!("{name}.json");
    let path = trace_dir.join(&file);
    let bytes = std::fs::read(&path).with_context(|| format!("reading {path:?}"))?;
    let manifest = trace_dir
        .parent()
        .map(|d| d.join("traces.sha256"))
        .and_then(|p| std::fs::read_to_string(p).ok());
    document_from_bytes(name, &file, bytes, manifest.as_deref())
}

/// Builds the document of trace `name` from the file's bytes: hashes them,
/// parses the same bytes, converts with [`convert`] (intent per
/// transaction). `manifest` is the text of `traces.sha256`, if found.
pub fn document_from_bytes(
    name: &str,
    file: &str,
    bytes: Vec<u8>,
    manifest: Option<&str>,
) -> Result<Document> {
    let file_bytes = bytes.len() as u64;
    let digest = sha256::hex(&bytes);
    let pinned = manifest.and_then(|t| sha_for(t, file));
    let json = String::from_utf8(bytes).context("the trace is not UTF-8")?;
    let trace = TraceFile::parse(&json).context("parsing the trace JSON")?;
    drop(json);
    let conv = convert(&trace).context("converting the trace")?;
    let end_content = trace.end_content.clone();
    drop(trace);
    let (inserts, deletes) = count_kinds(&conv.events);
    Ok(Document {
        info: DocumentInfo {
            source: "trace".to_string(),
            name: name.to_string(),
            file: Some(file.to_string()),
            file_bytes: Some(file_bytes),
            sha256_matches_manifest: pinned.as_deref().map(|p| p == digest),
            sha256: Some(digest),
            sha256_manifest: pinned,
            convert: Some(conv.stats.clone()),
            synthetic_seed: None,
            events: conv.events.len() as u64,
            inserts,
            deletes,
        },
        events: conv.events,
        end_content: Some(end_content),
    })
}

/// The synthetic document of [`synth::document`].
pub fn synthetic_document(seed: u64, events: usize) -> Document {
    let events = synth::document(seed, events);
    let (inserts, deletes) = count_kinds(&events);
    Document {
        info: DocumentInfo {
            source: "synthetic".to_string(),
            name: "synthetic".to_string(),
            file: None,
            file_bytes: None,
            sha256: None,
            sha256_manifest: None,
            sha256_matches_manifest: None,
            convert: None,
            synthetic_seed: Some(seed),
            events: events.len() as u64,
            inserts,
            deletes,
        },
        events,
        end_content: None,
    }
}

fn count_kinds(events: &[TextEvent]) -> (u64, u64) {
    let inserts = events
        .iter()
        .filter(|e| matches!(e.op, TextOp::Insert { .. }))
        .count() as u64;
    let deletes = events
        .iter()
        .filter(|e| matches!(e.op, TextOp::Delete { .. }))
        .count() as u64;
    (inserts, deletes)
}

/// The JSON artifact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct B3Artifact {
    /// Schema tag, [`SCHEMA`].
    pub schema: String,
    /// When the artifact was assembled (UTC, `YYYY-MM-DD`).
    pub generated_utc_date: String,
    /// When the artifact was assembled (Unix seconds).
    pub generated_unix_secs: u64,
    /// The machine.
    pub host: HostInfo,
    /// The build.
    pub build: BuildInfo,
    /// The executable that ran (`None` in a v1 artifact).
    #[serde(default)]
    pub binary: Option<BinaryInfo>,
    /// macOS Low Power Mode during the run (`pmset -g`, `lowpowermode`);
    /// `None` elsewhere, if unknown, or in a v1 artifact. It slows every
    /// timed figure (on the Mac, 2.3–2.8× in the B6 runs); counts and bytes
    /// do not depend on it.
    #[serde(default)]
    pub low_power_mode: Option<bool>,
    /// The parameters.
    pub params: Params,
    /// The document of measurements 2–4.
    pub document: DocumentInfo,
    /// Measurement 1.
    pub revert_chain: chain::ChainMeasurement,
    /// Measurement 2.
    pub old_delete_undo: old_delete::OldDeleteMeasurement,
    /// Measurement 2b.
    pub old_text_delete_undo: old_text::OldTextMeasurement,
    /// Measurement 3.
    pub retained_rebuild: retained::RetainedMeasurement,
    /// Measurement 4.
    pub memory_per_intent: intent_mem::IntentMemMeasurement,
    /// Method and caveats.
    pub notes: Vec<String>,
}

/// The executable that ran: its file name and the SHA-256 of its bytes,
/// read back through `std::env::current_exe()` (B6 review, finding 18).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryInfo {
    /// File name of the executable (no directory).
    pub file: Option<String>,
    /// Size in bytes.
    pub bytes: Option<u64>,
    /// SHA-256 of those bytes; `None` if it could not be read.
    pub sha256: Option<String>,
}

/// Collects [`BinaryInfo`]; every failure yields `None`.
pub fn binary_info() -> BinaryInfo {
    let exe = std::env::current_exe().ok();
    let data = exe.as_ref().and_then(|p| std::fs::read(p).ok());
    BinaryInfo {
        file: exe
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|f| f.to_string_lossy().into_owned()),
        bytes: data.as_ref().map(|d| d.len() as u64),
        sha256: data.as_deref().map(sha256::hex),
    }
}

/// macOS Low Power Mode from `pmset -g`; `None` off macOS or on failure.
pub fn low_power_mode() -> Option<bool> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("pmset")
        .arg("-g")
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let line = text
        .lines()
        .find(|l| l.split_whitespace().next() == Some("lowpowermode"))?;
    match line.split_whitespace().nth(1)? {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// B2's replica bytes for this document, if it is the exact C2 bytes B2
/// measured: recognised by the digest of the bytes read, never by name.
pub fn b2_reference(info: &DocumentInfo) -> Option<u64> {
    (info.sha256.as_deref() == Some(intent_mem::B2_C2_SHA256))
        .then_some(intent_mem::B2_C2_REPLICA_BYTES)
}

/// Runs the measurements. Measurement 4 runs first, while the process
/// holds nothing but the events, then 3, 2, 2b and 1.
pub fn run(params: &Params, doc: Document) -> Result<B3Artifact> {
    eprintln!("[b3] memory per intent on {}", doc.info.name);
    let b2 = b2_reference(&doc.info);
    let memory_per_intent = intent_mem::measure(&doc.events, doc.end_content.as_deref(), b2)?;
    eprintln!("[b3] retained state alongside a rebuild");
    let retained_rebuild = retained::measure(&doc.events)?;
    eprintln!("[b3] undo of an old delete");
    let old_delete_undo = old_delete::measure(&doc.events, &params.undo_ks, params.undo_reps)?;
    eprintln!("[b3] undo of a delete of old text");
    let old_text_delete_undo =
        old_text::measure(&doc.events, &params.old_text_ks, params.undo_reps)?;
    eprintln!("[b3] revert chain");
    let revert_chain = chain::measure(&params.chain_lengths, params.chain_reps)?;
    let (secs, today) = now_utc();
    Ok(B3Artifact {
        schema: SCHEMA.to_string(),
        generated_utc_date: today,
        generated_unix_secs: secs,
        host: host_info(),
        build: build_info(),
        binary: Some(binary_info()),
        low_power_mode: low_power_mode(),
        params: params.clone(),
        document: doc.info,
        revert_chain,
        old_delete_undo,
        old_text_delete_undo,
        retained_rebuild,
        memory_per_intent,
        notes: notes(),
    })
}

fn notes() -> Vec<String> {
    [
        "Indicative only and not a gate; the host run (docs/work/1b-b6.md, F14) is the one that counts.",
        "Times are wall-clock nanoseconds of one `apply` call, including one Instant::now()+elapsed() pair; every event is built before it is timed.",
        "Heap figures come from the counting global allocator (alloc_count): live_before is sampled, the peak is reset to it, the apply runs, then peak and live are read. peak_over_before = peak - live_before; live_delta = live_after - live_before. Bytes requested, not RSS; capacity slack of growing Vecs and maps counts.",
        "Stats deltas are EgWalkerStats after minus before the apply. Every scenario asserts the stats show the path it claims (see each measurement's `assertions`).",
        "--seed drives only the synthetic document used when no --trace-dir is given; with --trace-dir nothing is random.",
        "build.git_commit is HEAD when the run started. With build.git_source_dirty = true the binary was built from uncommitted changes on top of it, for example in a run made before the commit that adds this artifact. binary.sha256 is the SHA-256 of the executable that ran.",
        "document.sha256 is computed over the bytes actually read and parsed; sha256_manifest is the digest pinned in traces.sha256, only compared. The B2 comparison of measurement 4 is enabled by document.sha256, not by the file name.",
        "Result tables in docs are generated from this JSON: `deve-proto-bench b3 --table PATH`.",
    ]
    .iter()
    .map(ToString::to_string)
    .collect()
}

/// `deve-proto-bench b3 ...`: `--out PATH` (required), `--trace-dir DIR`,
/// `--quick`, `--seed N`. Or `--table PATH` alone: print the Markdown
/// result tables of an existing artifact ([`table::markdown`]) on stdout.
pub fn cmd(args: &[String]) -> Result<()> {
    let a = Args::parse(args, &["quick"])?;
    if let Some(path) = a.get("table") {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {path:?}"))?;
        print!("{}", table::markdown(&table::read(&text)?));
        return Ok(());
    }
    let seed: u64 = a.num("seed", DEFAULT_SEED)?;
    let params = if a.switch("quick") {
        Params::quick(seed)
    } else {
        Params::full(seed)
    };
    let out = PathBuf::from(a.get("out").context("`--out` is required")?);
    let doc = match a.get("trace-dir") {
        Some(dir) => load_trace(Path::new(dir), TRACE)?,
        None => synthetic_document(seed, params.synthetic_events),
    };
    let art = run(&params, doc)?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&out, serde_json::to_string_pretty(&art)? + "\n")
        .with_context(|| format!("writing {out:?}"))?;
    let f = &art.revert_chain.fit;
    eprintln!(
        "[b3] wrote {}: chain time exponent {:?}, edges {:?}, replayed {:?}",
        out.display(),
        f.time_exponent_all,
        f.control_edges_exponent,
        f.replayed_exponent
    );
    Ok(())
}

/// The difference of two [`EgWalkerStats`], field by field (`after -
/// before`), which is not `Serialize` itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsDelta {
    /// Events applied by the fast path.
    pub fast_path: u64,
    /// Events applied through the internal state.
    pub walked: u64,
    /// Internal-state rebuilds.
    pub rebuilds: u64,
    /// Events replayed during rebuilds.
    pub replayed: u64,
    /// Internal-state discards or set-asides.
    pub clears: u64,
    /// Retreat calls.
    pub retreats: u64,
    /// Advance calls.
    pub advances: u64,
    /// Bases the undo base check rejected.
    pub bases_rejected: u64,
    /// Characters a control op showed again.
    pub chars_shown: u64,
    /// Characters a control op hid.
    pub chars_hidden: u64,
    /// Control-list entries visited by undo propagation.
    pub control_edges: u64,
}

impl StatsDelta {
    /// `after - before`. The counters only grow (they saturate), so this
    /// does not underflow unless a counter saturated, and then it is 0.
    pub fn between(before: &EgWalkerStats, after: &EgWalkerStats) -> Self {
        let d = |a: u64, b: u64| a.saturating_sub(b);
        Self {
            fast_path: d(after.fast_path, before.fast_path),
            walked: d(after.walked, before.walked),
            rebuilds: d(after.rebuilds, before.rebuilds),
            replayed: d(after.replayed, before.replayed),
            clears: d(after.clears, before.clears),
            retreats: d(after.retreats, before.retreats),
            advances: d(after.advances, before.advances),
            bases_rejected: d(after.bases_rejected, before.bases_rejected),
            chars_shown: d(after.chars_shown, before.chars_shown),
            chars_hidden: d(after.chars_hidden, before.chars_hidden),
            control_edges: d(after.control_edges, before.control_edges),
        }
    }

    /// Field-by-field sum, saturating.
    pub fn add(&mut self, o: &Self) {
        let pairs = [
            (&mut self.fast_path, o.fast_path),
            (&mut self.walked, o.walked),
            (&mut self.rebuilds, o.rebuilds),
            (&mut self.replayed, o.replayed),
            (&mut self.clears, o.clears),
            (&mut self.retreats, o.retreats),
            (&mut self.advances, o.advances),
            (&mut self.bases_rejected, o.bases_rejected),
            (&mut self.chars_shown, o.chars_shown),
            (&mut self.chars_hidden, o.chars_hidden),
            (&mut self.control_edges, o.control_edges),
        ];
        for (f, n) in pairs {
            *f = f.saturating_add(n);
        }
    }
}

/// Heap around one measured call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeapWindow {
    /// Live bytes just before the call.
    pub live_before: u64,
    /// Highest live byte count during the call.
    pub peak: u64,
    /// Live bytes just after the call.
    pub live_after: u64,
    /// `peak - live_before`.
    pub peak_over_before: i64,
    /// `live_after - live_before`.
    pub live_delta: i64,
}

fn signed(a: u64, b: u64) -> i64 {
    i64::try_from(a).unwrap_or(i64::MAX) - i64::try_from(b).unwrap_or(i64::MAX)
}

/// Runs `f` between two heap samples, with the peak reset to the live
/// count just before it. The counters are process-wide: in a
/// multi-threaded test process other threads move them too.
pub fn heap_window<T>(f: impl FnOnce() -> T) -> (T, HeapWindow) {
    let live_before = alloc_count::live_bytes() as u64;
    alloc_count::reset_peak();
    let out = f();
    let peak = alloc_count::peak_bytes() as u64;
    let live_after = alloc_count::live_bytes() as u64;
    (
        out,
        HeapWindow {
            live_before,
            peak,
            live_after,
            peak_over_before: signed(peak, live_before),
            live_delta: signed(live_after, live_before),
        },
    )
}

/// Applies `e`, returning the wall time in nanoseconds and the stats delta.
pub fn timed_apply(r: &mut EgWalkerText, e: &TextEvent) -> Result<(u64, StatsDelta), ReplayError> {
    let before = r.stats();
    let t = Instant::now();
    r.apply(e)?;
    let ns = u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
    Ok((ns, StatsDelta::between(&before, &r.stats())))
}

/// Replays `events` in order into an optimized replica.
pub fn replay(events: &[TextEvent]) -> Result<EgWalkerText> {
    let mut r = EgWalkerText::new();
    for (i, e) in events.iter().enumerate() {
        r.apply(e)
            .map_err(|err| anyhow::anyhow!("event {i} ({:?}): {err:?}", e.id))?;
    }
    Ok(r)
}

/// The frontier of `events` (the ones no other event names as a parent).
pub fn heads(events: &[TextEvent]) -> Frontier {
    let mut f: BTreeSet<OpId> = BTreeSet::new();
    for e in events {
        for p in e.text_parents.iter() {
            f.remove(p);
        }
        f.insert(e.id);
    }
    f.into_iter().collect()
}

/// Fails unless `id` is unused by `events`.
pub(crate) fn ensure_fresh(events: &[TextEvent], id: OpId) -> Result<()> {
    ensure!(
        events.iter().all(|e| e.id != id),
        "the benchmark's own op ID {id:?} collides with the document"
    );
    Ok(())
}

/// Least-squares slope of `ln y` against `ln x`: the fitted exponent of
/// `y ∝ x^a`. `None` for fewer than two points, or if any coordinate is not
/// positive (no point is dropped).
pub fn loglog_slope(points: &[(f64, f64)]) -> Option<f64> {
    if points.len() < 2 || points.iter().any(|&(x, y)| x <= 0.0 || y <= 0.0) {
        return None;
    }
    let n = points.len() as f64;
    let (mx, my) = points.iter().fold((0.0, 0.0), |(a, b), &(x, y)| {
        (a + x.ln() / n, b + y.ln() / n)
    });
    let (sxx, sxy) = points.iter().fold((0.0, 0.0), |(a, b), &(x, y)| {
        let dx = x.ln() - mx;
        (a + dx * dx, b + dx * (y.ln() - my))
    });
    (sxx > 0.0).then(|| sxy / sxx)
}

/// Lower median (the `(n-1)/2`-th smallest), or `None` for no samples.
pub fn median(samples: &[u64]) -> Option<u64> {
    let mut s = samples.to_vec();
    s.sort_unstable();
    s.get(s.len().checked_sub(1)? / 2).copied()
}
