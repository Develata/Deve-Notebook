//! B6.3: `spike2-run`, the measured process (`docs/work/1b-b6.md`, "The
//! run", "Gates", "Correctness checks"), and its artifact.
//!
//! # Threads
//!
//! - one generator per person and per agent, and the import streamer
//!   ([`super::load`]);
//! - two verifiers, interactive and bulk, each FIFO: stages 1–4 and 6;
//! - the writer ([`super::writer`]): stages 5 and 7–12, commits,
//!   materialization;
//! - the reader: one cold open per second, materialized when opened, through read transactions,
//!   concurrently with the writer (MVCC), with an LRU of 16 replicas;
//! - the sampler: memory once a second.
//!
//! # Memory policy
//!
//! The hot replicas stay resident; opened cold documents stay in the
//! reader's LRU of 16, oldest evicted; an imported document is evicted when
//! its import completes; the tree replica holds every node. Nothing reads
//! the frame file or the corpus whole: imports stream in chunks, and cold
//! documents are replayed one at a time.
//!
//! # Peaks
//!
//! The whole-run allocator peak (`memory.allocator_whole_run_peak_bytes`)
//! is `alloc_count::run_peak_bytes`, a maximum the allocator updates on
//! every allocation and no window resets. Each import's own merge peak, the
//! allocator's window peak since that import's start
//! (`Shared::reset_window_peak`), is reported under `imports`.
//!
//! # Verdicts (conservative readings, reported)
//!
//! A gate shows `pass` or `fail` only for a complete run under the plan's
//! load: the default setup and run parameters, every correctness check
//! passed, and every keystroke scheduled in the window completed. Otherwise
//! it shows its measured value with `not_evaluated` and the reasons. The
//! memory gate is also `not_evaluated` off Linux or without the cgroup the
//! plan fixes (`memory.max` 768000000, `memory.swap.max` 0); a breach of the
//! peak, an OOM kill or swap use shows `fail` whenever it is measured.

use super::corpus::{SetupParams, client, parse_hex32, read_meta};
use super::ids::Repo;
use super::load::{self, BulkMsg, Ctx, GenReport, Section, StreamRec, Submit};
use super::rng::Rng;
use super::sample::{self, Final, Sample};
use super::shared::{Class, Clock, HotView, Item, Level, OpMeta, Queues, Shared, Snapshot};
use super::store::{self, DOC_OPS, META, hex, load_doc};
use super::validate::{Counts, Validator, verify};
use super::writer::{self, BatchRec, ImportRec, KeyRec, WriterCtx, WriterReport};
use crate::args::Args;
use crate::host::{BuildInfo, HostInfo, build_info, host_info, now_utc};
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, bail};
use deve_crdt::text::{EgWalkerText, TextReplica, to_string};
use deve_model::{DocId, NodeId, OpId};
use redb::{Database, ReadableDatabase, ReadableTable};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The artifact's schema.
pub const SCHEMA: &str = "deve-proto-bench/b6-spike2/v1";

/// The plan's statement of what a PASS certifies, verbatim
/// (`docs/work/1b-b6.md`, "Scope").
pub const CERTIFIES: &str = "Under the load below, Op v1 frames that are:\n\n- signed and validated by the path in (a);\n- stored in redb with `Durability::Immediate`;\n- served from hot replicas in memory, with cold documents replayed from redb;\n\nfit the two gates. A PASS certifies neither `deve_ledger::Ledger` at scale nor the Phase 2 host.";

/// The keystroke gate, as fixed by the plan.
pub const KEYSTROKE_GATE: &str = "Keystroke materialization, p95 ≤ 16 ms. The set: every person keystroke, a one-character Insert or Delete, in the measurement window. Agent blocks, control ops and imports are reported as separate groups. Start: the keystroke's scheduled time in the open-loop schedule. A late generator therefore counts against the host. End: the transaction holding the op has committed with `Durability::Immediate`, and its document's `visible()` has been produced at a version that includes the op. Inside the interval: encode and sign, queueing, stages 1–12, the kernel apply, the fsync and the materialization.";

/// The memory gate, as fixed by the plan.
pub const MEMORY_GATE: &str = "Whole-process peak ≤ 600 MB. The cgroup: a systemd scope with `MemoryMax=768000000` (768 MB, decimal) and `MemorySwapMax=0`. Pass: the measured process's `VmHWM` is at most 600,000,000 bytes; `memory.events` shows `oom_kill 0`; no swap is used.";

/// The keystroke gate's threshold.
pub const KEYSTROKE_P95_NS: u64 = 16_000_000;
/// The memory gate's threshold.
pub const PEAK_BYTES: u64 = 600_000_000;
/// The cgroup the plan fixes.
pub const CGROUP_MAX: u64 = 768_000_000;

/// The run's parameters.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RunParams {
    /// Warm-up, seconds.
    pub warmup_secs: f64,
    /// Measurement window, minutes.
    pub minutes: f64,
    /// Interval between cold opens, ms.
    pub cold_open_ms: u64,
    /// The reader's LRU capacity.
    pub lru: usize,
    /// Frames per import chunk.
    pub chunk_frames: usize,
    /// Each import's start, seconds into the window.
    pub import_at_s: Vec<f64>,
    /// People in the run.
    pub people: usize,
    /// Agents in the run.
    pub agents: usize,
    /// The share of bursts undone (the plan: 0.02).
    pub undo_p: f64,
    /// The share of undos redone (the plan: 0.25).
    pub redo_p: f64,
    /// Keystrokes per burst, smallest and largest (the plan: 20 and 200).
    pub burst_keys: (u64, u64),
}

/// The default import times: at `k / (n + 1)` of the window for import
/// `k = 1..n`, which is minutes 5, 10, 15, 20 and 25 of 30 for the plan's
/// five imports (interpretation, reported: the plan's minutes are read as
/// minutes of the measurement window, and scale with a shorter one).
pub fn default_import_at(window_s: f64, n: usize) -> Vec<f64> {
    (1..=n)
        .map(|k| window_s * k as f64 / (n + 1) as f64)
        .collect()
}

/// Gate verdicts.
#[derive(Clone, Debug, Serialize)]
pub struct Gate {
    /// The fixed definition.
    pub definition: &'static str,
    /// The threshold.
    pub threshold: u64,
    /// The measured value (ns or bytes), if any.
    pub measured: Option<u64>,
    /// `pass`, `fail` or `not_evaluated`.
    pub verdict: &'static str,
    /// Why a verdict is `not_evaluated` or `fail`.
    pub reasons: Vec<String>,
}

/// One cold open.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ColdRec {
    /// Scheduled, ns from the run's start.
    pub scheduled_ns: u64,
    /// Start of the read transaction to `visible()`, or for an LRU hit the
    /// `visible()` call alone.
    pub latency_ns: u64,
    /// Characters.
    pub chars: u64,
    /// Ops replayed.
    pub ops: u32,
    /// Served from the LRU.
    pub lru_hit: bool,
    /// The `visible()` call alone (the cold document's materialization).
    pub materialize_ns: u64,
}

/// One hot document's growth (`docs/work/1b-b6.md`, "Recorded alongside").
#[derive(Clone, Debug, Serialize)]
pub struct Growth {
    /// The setup label.
    pub label: String,
    /// The document.
    pub doc: String,
    /// Heap released by dropping a freshly loaded copy at the start: the
    /// replica's size at load, measured as `released_bytes` is.
    pub load_bytes: i64,
    /// The raw heap delta of its first load, which also holds what redb's
    /// read cache kept (diagnostic).
    pub load_delta_bytes: i64,
    /// Heap released by evicting it at the end.
    pub released_bytes: i64,
    /// Ops at the start.
    pub ops_at_load: u32,
    /// Ops at the end.
    pub ops_at_end: u32,
    /// Visible characters at the end.
    pub chars_at_end: u64,
    /// `(released_bytes − load_bytes) / (ops_at_end − ops_at_load)`.
    pub bytes_per_op_added: Option<f64>,
}

/// One import, joined from the streamer, the bulk verifier and the writer.
#[derive(Clone, Debug, Serialize)]
pub struct ImportOut {
    /// The trace.
    pub name: String,
    /// The streamer's view.
    pub stream: Option<StreamRec>,
    /// Verification time in the bulk verifier, ns.
    pub verify_ns: u64,
    /// Copies refused by the bulk verifier.
    pub refused: u64,
    /// The writer's view.
    pub writer: Option<ImportRec>,
    /// Peak heap added over the live heap before it: `peak − live_before`.
    pub merge_peak_added_bytes: Option<i64>,
    /// Keystrokes scheduled during it (window only).
    pub keystrokes: Option<Percentiles>,
    /// The setup's endContent rule and result for this trace.
    pub end_content_rule: String,
    /// Whether endContent matched at setup.
    pub end_content_matched: bool,
}

/// The correctness results.
#[derive(Clone, Debug, Serialize)]
pub struct Correctness {
    /// Every check passed.
    pub passed: bool,
    /// The validator's counters (rejections by code, parked, walks).
    pub validator: Counts,
    /// Ops not admitted on first judgement, duplicates.
    pub anomalies: Vec<writer::Anomaly>,
    /// Copies refused by a verifier.
    pub refused: Vec<String>,
    /// Ops still parked at the end.
    pub parked_at_end: usize,
    /// Each hot document replayed cold from redb equals the host's replica.
    pub round_trip: Vec<(String, bool)>,
    /// Each import's text equals the setup oracle's in-memory replay.
    pub import_oracle: Vec<(String, bool)>,
    /// endContent results that are required or expected and failed.
    pub end_content_failures: Vec<String>,
    /// Exact past walks in the run (the load's ops never need one).
    pub past_walks: u64,
}

/// The run artifact.
#[derive(Clone, Debug, Serialize)]
pub struct Artifact {
    /// [`SCHEMA`].
    pub schema: &'static str,
    /// UTC date and Unix seconds.
    pub generated_utc_date: String,
    /// Unix seconds.
    pub generated_unix: u64,
    /// The machine.
    pub host: HostInfo,
    /// The build.
    pub build: BuildInfo,
    /// Whether the run completed.
    pub complete: bool,
    /// Why not.
    pub failure: Option<String>,
    /// The run parameters.
    pub params: RunParams,
    /// The setup parameters.
    pub setup: SetupParams,
    /// Whether every parameter is the plan's.
    pub plan_defaults: bool,
    /// What a PASS certifies.
    pub certifies: &'static str,
    /// The gates.
    pub gates: BTreeMap<&'static str, Gate>,
    /// Every group's percentiles (ns); `null` for an empty group.
    pub groups: BTreeMap<String, Option<Percentiles>>,
    /// Breakdowns (ns).
    pub breakdowns: BTreeMap<String, Option<Percentiles>>,
    /// Sums of the interactive transactions in the window: apply, commit,
    /// materialize, and the commit's share.
    pub fsync_share: serde_json::Value,
    /// Keystrokes scheduled in the window, completed, and not completed.
    pub keystroke_counts: serde_json::Value,
    /// Memory: samples, the end state, the allocator's peak.
    pub memory: serde_json::Value,
    /// Cold loads, each with its size and op count.
    pub cold_loads: Vec<ColdRec>,
    /// Growth per hot document.
    pub hot_growth: Vec<Growth>,
    /// Imports.
    pub imports: Vec<ImportOut>,
    /// Correctness.
    pub correctness: Correctness,
    /// Generators.
    pub generators: Vec<GenReport>,
    /// Batches by kind: count, ops.
    pub batch_counts: serde_json::Value,
    /// Materializations per class, queue high-water marks, the cuts.
    pub host_internals: serde_json::Value,
}

fn ns_list<T>(v: &[T], f: impl Fn(&T) -> u64) -> Vec<u64> {
    v.iter().map(f).collect()
}

/// The reader thread (module docs).
fn reader(
    shared: Arc<Shared>,
    db: Arc<Database>,
    cold: Vec<DocId>,
    interval: Duration,
    cap: usize,
    seed: u64,
) -> Result<Vec<ColdRec>> {
    let clock = shared.clock;
    let mut rng = Rng::derive(seed, "run-reader");
    let mut lru: VecDeque<(DocId, EgWalkerText, u32)> = VecDeque::new();
    let mut out = Vec::new();
    if cold.is_empty() {
        return Ok(out);
    }
    for k in 0u32.. {
        let t = clock.t0 + interval * k;
        if t >= clock.end || !shared.sleep_until(t) {
            break;
        }
        let d = cold[rng.index(cold.len())];
        let rec = if let Some(i) = lru.iter().position(|x| x.0 == d) {
            let e = lru.remove(i).expect("found");
            let t1 = Instant::now();
            let visible = e.1.visible();
            let lat = t1.elapsed().as_nanos() as u64;
            let chars = std::hint::black_box(&visible).len() as u64;
            drop(visible);
            let ops = e.2;
            lru.push_back(e);
            ColdRec {
                scheduled_ns: clock.rel_ns(t),
                latency_ns: lat,
                chars,
                ops,
                lru_hit: true,
                materialize_ns: lat,
            }
        } else {
            let t1 = Instant::now();
            let txn = db.begin_read()?;
            let l = load_doc(&txn.open_table(DOC_OPS)?, d)?;
            let t2 = Instant::now();
            let visible = l.text.visible();
            let end = Instant::now();
            let chars = std::hint::black_box(&visible).len() as u64;
            drop(visible);
            let mat = (end - t2).as_nanos() as u64;
            let lat = (end - t1).as_nanos() as u64;
            drop(txn);
            lru.push_back((d, l.text, l.ops));
            if lru.len() > cap {
                lru.pop_front();
            }
            ColdRec {
                scheduled_ns: clock.rel_ns(t),
                latency_ns: lat,
                chars,
                ops: l.ops,
                lru_hit: false,
                materialize_ns: mat,
            }
        };
        out.push(rec);
    }
    Ok(out)
}

/// Verifier statistics.
#[derive(Default)]
struct VerifierOut {
    refused: Vec<String>,
    verify_ns: BTreeMap<usize, u64>,
    refused_by: BTreeMap<usize, u64>,
}

/// `deve-proto-bench spike2-run [--out-dir DIR] [--db PATH] [--frames
/// PATH] [--out PATH] [--warmup-secs S] [--minutes M] [--import-at
/// S1,S2,..] [--cold-open-ms MS] [--lru N] [--chunk-frames N]`.
pub fn cmd(args: &[String]) -> Result<()> {
    let args = Args::parse(args, &[])?;
    let out_dir = PathBuf::from(args.get("out-dir").unwrap_or("target/spike2"));
    let db_path = args
        .get("db")
        .map_or_else(|| out_dir.join("spike2.redb"), PathBuf::from);
    let frames = args
        .get("frames")
        .map_or_else(|| out_dir.join("imports.frames"), PathBuf::from);
    let out = args
        .get("out")
        .map_or_else(|| out_dir.join("spike2-run.json"), PathBuf::from);
    let db = Arc::new(store::open(&db_path)?);
    let meta = read_meta(&db)?;
    let warmup_secs: f64 = args.num("warmup-secs", 120.0)?;
    let minutes: f64 = args.num("minutes", 30.0)?;
    let window = minutes * 60.0;
    let import_at_s = match args.get("import-at") {
        Some(s) => s
            .split(',')
            .filter(|x| !x.is_empty())
            .map(|x| x.parse::<f64>().context("bad --import-at"))
            .collect::<Result<Vec<_>>>()?,
        None => default_import_at(window, meta.imports.len()),
    };
    if import_at_s.len() != meta.imports.len() {
        bail!(
            "--import-at lists {} times for {} imports",
            import_at_s.len(),
            meta.imports.len()
        );
    }
    let params = RunParams {
        warmup_secs,
        minutes,
        cold_open_ms: args.num("cold-open-ms", 1000)?,
        lru: args.num("lru", 16)?,
        chunk_frames: args.num("chunk-frames", 1024)?,
        import_at_s,
        people: meta.people.len(),
        agents: meta.agents.len(),
        undo_p: args.num("undo-p", 0.02)?,
        redo_p: args.num("redo-p", 0.25)?,
        burst_keys: (args.num("burst-min", 20)?, args.num("burst-max", 200)?),
    };
    let art = run(&params, db, &frames, &meta)?;
    std::fs::write(&out, serde_json::to_string_pretty(&art)? + "\n")
        .with_context(|| format!("writing {}", out.display()))?;
    eprintln!("[run] wrote {}", out.display());
    if !art.complete {
        bail!("the run did not complete: {:?}", art.failure);
    }
    Ok(())
}

/// Runs the measured process on an open setup database and returns the
/// artifact.
pub fn run(
    params: &RunParams,
    db: Arc<Database>,
    frames: &std::path::Path,
    meta: &super::corpus::SetupMeta,
) -> Result<Artifact> {
    let seed = meta.params.seed;
    let repo = Repo::from_seed(seed);
    let mut v: Validator<OpMeta> = Validator::open(db.clone())?;
    if v.repo() != repo.id {
        bail!("the database's repository is not the setup seed's");
    }
    // Hot replicas, loaded before the clock starts; their load size.
    let hot: Vec<DocId> = meta
        .hot
        .iter()
        .map(|h| parse_hex32(&h.doc).map(NodeId))
        .collect::<Result<_>>()?;
    if hot.is_empty() {
        bail!("the setup has no hot document");
    }
    let mut loads = Vec::new();
    let mut initial = Vec::new();
    for d in &hot {
        // The heap a replica holds at load is measured as at the end: the
        // heap released by dropping it. The first load's raw delta also holds
        // what redb's read cache kept, so the replica is loaded, dropped
        // (measured), and loaded again.
        let before = crate::alloc_count::live_bytes() as i64;
        v.load_resident(*d)?;
        let raw = crate::alloc_count::live_bytes() as i64 - before;
        let held = crate::alloc_count::live_bytes() as i64;
        drop(v.evict(d));
        let released = held - crate::alloc_count::live_bytes() as i64;
        let r = v.load_resident(*d)?;
        loads.push((released, raw, r.ops));
        initial.push((
            r.frontier.iter().copied().collect::<Vec<OpId>>(),
            r.text.visible().len() as u32,
        ));
    }
    let cold: Vec<DocId> = {
        let txn = db.begin_read()?;
        let m = txn.open_table(META)?;
        let b = m.get("cold-docs")?.context("no cold-docs in meta")?;
        b.value()
            .chunks_exact(32)
            .map(|c| NodeId(c.try_into().expect("32 bytes")))
            .collect()
    };
    let people: Vec<_> = meta
        .people
        .iter()
        .map(|c| Ok(client(seed, &c.label, OpId(parse_hex32(&c.grant)?))))
        .collect::<Result<_>>()?;
    let agents: Vec<_> = meta
        .agents
        .iter()
        .map(|c| Ok(client(seed, &c.label, OpId(parse_hex32(&c.grant)?))))
        .collect::<Result<_>>()?;
    let sections: Vec<Section> = meta
        .imports
        .iter()
        .map(|s| Section {
            offset: s.offset,
            len: s.len,
        })
        .collect();
    let import_docs: Vec<(DocId, String)> = meta
        .imports
        .iter()
        .map(|s| Ok((NodeId(parse_hex32(&s.doc)?), s.name.clone())))
        .collect::<Result<_>>()?;

    // The run writes to the database: a second run on it would see its
    // imports as duplicates.
    for (d, name) in &import_docs {
        if v.state(&OpId(d.0))?.is_some() {
            bail!(
                "import {name} is already in the database: it was used by a run; run spike2-setup again"
            );
        }
    }

    let t0 = Instant::now();
    let warm_end = t0 + Duration::from_secs_f64(params.warmup_secs);
    let clock = Clock {
        t0,
        warm_end,
        end: warm_end + Duration::from_secs_f64(params.minutes * 60.0),
    };
    let n_clients = people.len() + agents.len();
    let shared = Arc::new(Shared {
        clock,
        hot: initial
            .into_iter()
            .map(|(f, len)| {
                Mutex::new(HotView::new(Snapshot {
                    at: t0,
                    frontier: Arc::new(f),
                    len,
                }))
            })
            .collect(),
        resolved: (0..n_clients).map(|_| AtomicU64::new(0)).collect(),
        failed: AtomicBool::new(false),
        failure: Mutex::new(None),
        interactive_chan: Level::default(),
        bulk_chan: Level::default(),
    });
    // Both writer queues and both channels are bounded (writer module
    // docs): 4096 interactive items, 8192 bulk items, 4096 frames per
    // channel.
    let queues = Arc::new(Queues::new(4096, 8192));
    let cg = sample::cgroup_dir();
    eprintln!(
        "[run] {} hot, {} cold documents; warm-up {} s, window {} min; cgroup {:?}",
        hot.len(),
        cold.len(),
        params.warmup_secs,
        params.minutes,
        cg
    );

    // Sampler.
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (stop, sh, cg) = (stop.clone(), shared.clone(), cg.clone());
        std::thread::Builder::new()
            .name("sampler".into())
            .spawn(move || {
                let mut out: Vec<Sample> = Vec::new();
                let mut k = 0u32;
                while !stop.load(Ordering::SeqCst) {
                    out.push(sample::sample(&cg, sh.clock.t0.elapsed().as_secs_f64()));
                    k += 1;
                    let next = sh.clock.t0 + Duration::from_secs(u64::from(k));
                    while Instant::now() < next && !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                out
            })?
    };
    // Reader.
    let reader_h = {
        let (sh, db) = (shared.clone(), db.clone());
        let iv = Duration::from_millis(params.cold_open_ms.max(1));
        let cap = params.lru;
        std::thread::Builder::new()
            .name("reader".into())
            .spawn(move || reader(sh, db, cold, iv, cap, seed))?
    };
    // Verifiers.
    let (itx, irx) = mpsc::sync_channel::<Submit>(4096);
    let iver = {
        let (sh, q, id, root) = (shared.clone(), queues.clone(), repo.id, repo.root_key());
        std::thread::Builder::new()
            .name("verify-interactive".into())
            .spawn(move || {
                let mut o = VerifierOut::default();
                for s in irx {
                    sh.interactive_chan.down();
                    match verify(s.frame, &id, &root, s.meta) {
                        Ok(mut x) => {
                            x.meta.verified = Instant::now();
                            if !q.push_interactive(Item::Op(x), &sh) {
                                break;
                            }
                        }
                        Err(e) => {
                            o.refused.push(format!("{e:?}"));
                            if let Some(c) = sh.resolved.get(s.meta.client as usize) {
                                c.fetch_add(1, Ordering::SeqCst);
                            }
                        }
                    }
                }
                q.close(false);
                o
            })?
    };
    let (btx, brx) = mpsc::sync_channel::<BulkMsg>(4096);
    let bver = {
        let (sh, q, id, root) = (shared.clone(), queues.clone(), repo.id, repo.root_key());
        std::thread::Builder::new()
            .name("verify-bulk".into())
            .spawn(move || {
                let mut o = VerifierOut::default();
                for m in brx {
                    match m {
                        BulkMsg::Frame { frame, k, sent } => {
                            sh.bulk_chan.down();
                            let t = Instant::now();
                            let meta = OpMeta {
                                client: u16::MAX,
                                class: Class::Import(k),
                                scheduled: sent,
                                woke: sent,
                                sent,
                                verified: sent,
                            };
                            let r = verify(frame, &id, &root, meta);
                            *o.verify_ns.entry(k).or_default() += t.elapsed().as_nanos() as u64;
                            match r {
                                Ok(mut x) => {
                                    x.meta.verified = Instant::now();
                                    if !q.push_bulk(Item::Op(x), &sh) {
                                        break;
                                    }
                                }
                                Err(e) => {
                                    o.refused.push(format!("import {k}: {e:?}"));
                                    *o.refused_by.entry(k).or_default() += 1;
                                }
                            }
                        }
                        BulkMsg::End(k) => {
                            if !q.push_bulk(Item::ImportEnd(k), &sh) {
                                break;
                            }
                        }
                    }
                }
                q.close(true);
                o
            })?
    };
    // Writer.
    let (done_tx, done_rx) = mpsc::channel::<usize>();
    let wctx = WriterCtx {
        shared: shared.clone(),
        queues: queues.clone(),
        hot: hot.iter().enumerate().map(|(i, d)| (*d, i)).collect(),
        hot_long: meta
            .hot
            .iter()
            .map(|h| h.label.starts_with("trace:"))
            .collect(),
        imports: import_docs.clone(),
        done: done_tx,
    };
    let writer_h = std::thread::Builder::new()
        .name("writer".into())
        .spawn(move || writer::run(wctx, v))?;
    // Streamer.
    let streamer_h = {
        let sh = shared.clone();
        let frames = frames.to_path_buf();
        let at: Vec<Duration> = params
            .import_at_s
            .iter()
            .map(|&s| Duration::from_secs_f64(s.max(0.0)))
            .collect();
        let chunk = params.chunk_frames;
        std::thread::Builder::new()
            .name("streamer".into())
            .spawn(move || load::streamer(sh, frames, sections, at, chunk, btx, done_rx))?
    };
    // Generators.
    let ctx = Ctx {
        shared: shared.clone(),
        repo: repo.clone(),
        hot: hot.clone(),
        seed,
        undo_p: params.undo_p,
        redo_p: params.redo_p,
        burst_keys: params.burst_keys,
    };
    let mut gens = Vec::new();
    for (i, w) in people.into_iter().enumerate() {
        let (c, tx) = (ctx.clone(), itx.clone());
        gens.push(
            std::thread::Builder::new()
                .name(format!("person-{i}"))
                .spawn(move || load::person(c, i, i as u16, w, tx))?,
        );
    }
    let n_people = meta.people.len();
    let n_agents = agents.len();
    for (i, w) in agents.into_iter().enumerate() {
        let (c, tx) = (ctx.clone(), itx.clone());
        gens.push(
            std::thread::Builder::new()
                .name(format!("agent-{i}"))
                .spawn(move || load::agent(c, i, n_agents, (n_people + i) as u16, w, tx))?,
        );
    }
    drop(itx);
    drop(ctx);

    // Shutdown, in dependency order.
    let generators: Vec<GenReport> = gens
        .into_iter()
        .map(|h| h.join().expect("a generator panicked"))
        .collect();
    let stream = match streamer_h.join().expect("the streamer panicked") {
        Ok(s) => s,
        Err(e) => {
            shared.fail(format!("streamer: {e:#}"));
            Vec::new()
        }
    };
    let iv = iver.join().expect("the interactive verifier panicked");
    let bv = bver.join().expect("the bulk verifier panicked");
    let (mut v, wrep, wres) = writer_h.join().expect("the writer panicked");
    let cold_recs = match reader_h.join().expect("the reader panicked") {
        Ok(r) => r,
        Err(e) => {
            shared.fail(format!("reader: {e:#}"));
            Vec::new()
        }
    };
    if wres.is_err() {
        eprintln!(
            "[run] writer failed: {:?}",
            shared.failure.lock().expect("lock")
        );
    }

    // Correctness at the end: each hot document replayed cold from redb
    // must equal the host's replica; then its eviction measures growth.
    let mut round_trip = Vec::new();
    let mut growth = Vec::new();
    for (i, d) in hot.iter().enumerate() {
        let label = meta.hot[i].label.clone();
        let host = to_string(&v.resident(d).context("hot replica")?.text.visible());
        let cold_text = {
            let txn = db.begin_read()?;
            let l = load_doc(&txn.open_table(DOC_OPS)?, *d)?;
            to_string(&l.text.visible())
        };
        round_trip.push((label.clone(), host == cold_text));
        let chars_at_end = host.chars().count() as u64;
        drop((host, cold_text));
        let before = crate::alloc_count::live_bytes() as i64;
        let r = v.evict(d).context("hot replica")?;
        let ops_at_end = r.ops;
        drop(r);
        let released = before - crate::alloc_count::live_bytes() as i64;
        let (load_bytes, load_delta_bytes, ops_at_load) = loads[i];
        let added = ops_at_end.saturating_sub(ops_at_load);
        growth.push(Growth {
            label,
            doc: hex(&d.0),
            load_bytes,
            load_delta_bytes,
            released_bytes: released,
            ops_at_load,
            ops_at_end,
            chars_at_end,
            bytes_per_op_added: (added > 0)
                .then(|| (released - load_bytes) as f64 / f64::from(added)),
        });
    }
    stop.store(true, Ordering::SeqCst);
    let samples = sampler.join().expect("the sampler panicked");
    let fin = sample::final_sample(&cg);
    let complete = !shared.is_failed() && wres.is_ok() && stream.len() == meta.imports.len();
    let failure = shared.failure.lock().expect("lock").clone().or_else(|| {
        (stream.len() != meta.imports.len()).then(|| {
            format!(
                "{} of {} imports completed",
                stream.len(),
                meta.imports.len()
            )
        })
    });
    let (qi, qb) = queues.with(|q| (q.interactive_max, q.bulk_max));
    let queues_hwm = serde_json::json!({
        "interactive_channel": shared.interactive_chan.high_water(),
        "interactive_channel_cap": 4096,
        "interactive_queue": qi,
        "interactive_queue_cap": 4096,
        "bulk_channel": shared.bulk_chan.high_water(),
        "bulk_channel_cap": 4096,
        "bulk_queue": qb,
        "bulk_queue_cap": 8192,
        "note": "high-water marks; a channel's level counts a send blocked on a full channel",
    });
    Ok(assemble(
        params, meta, &clock, complete, failure, &v, wrep, stream, iv, bv, cold_recs, generators,
        round_trip, growth, samples, fin, queues_hwm,
    ))
}

/// What the two verdicts depend on.
#[derive(Clone, Debug, Default)]
pub struct GateInputs {
    /// Why the setup or run parameters are not the plan's (empty if they
    /// are).
    pub plan_reasons: Vec<String>,
    /// The run completed.
    pub complete: bool,
    /// Its failure, if any.
    pub failure: Option<String>,
    /// Every correctness check passed.
    pub correctness_passed: bool,
    /// The p95 of the window's keystrokes.
    pub keystroke_p95_ns: Option<u64>,
    /// Keystrokes scheduled in the window that did not complete.
    pub keystrokes_missing: u64,
    /// The process runs in a cgroup v2 (Linux).
    pub cgroup: bool,
    /// `memory.max`.
    pub memory_max: Option<u64>,
    /// `memory.swap.max`.
    pub memory_swap_max: Option<u64>,
    /// `VmHWM`, bytes.
    pub vm_hwm_bytes: Option<u64>,
    /// `memory.events` `oom_kill`.
    pub oom_kill: Option<u64>,
    /// The most swap seen (samples, `memory.swap.peak`, the end).
    pub swap_used: u64,
}

/// The two gates' verdicts (module docs, "Verdicts").
///
/// - Keystroke: `not_evaluated` unless the run is complete, under the plan's
///   parameters, every correctness check passed, every keystroke scheduled
///   in the window completed, and there is one; then `pass` iff p95 ≤ 16 ms.
/// - Memory: `fail` on a measured breach (`VmHWM` over 600,000,000 bytes,
///   an OOM kill, or swap use), whatever else holds; else `not_evaluated`
///   unless the run is complete, under the plan's parameters, every
///   correctness check passed, the process is in a cgroup with `memory.max`
///   768000000 and `memory.swap.max` 0, and `VmHWM` was read; else `pass`.
pub fn gate_verdicts(g: &GateInputs) -> (Gate, Gate) {
    let mut common = g.plan_reasons.clone();
    if !g.complete {
        common.push(format!("the run did not complete: {:?}", g.failure));
    }
    if !g.correctness_passed {
        common.push("a correctness check failed".to_string());
    }
    let mut kr = common.clone();
    if g.keystrokes_missing > 0 {
        kr.push(format!(
            "{} keystrokes scheduled in the window did not complete",
            g.keystrokes_missing
        ));
    }
    if g.keystroke_p95_ns.is_none() {
        kr.push("no keystroke in the window".to_string());
    }
    let kv = if !kr.is_empty() {
        "not_evaluated"
    } else if g.keystroke_p95_ns.is_some_and(|p| p <= KEYSTROKE_P95_NS) {
        "pass"
    } else {
        kr.push(format!(
            "p95 {:?} ns > {KEYSTROKE_P95_NS}",
            g.keystroke_p95_ns
        ));
        "fail"
    };
    let keystroke = Gate {
        definition: KEYSTROKE_GATE,
        threshold: KEYSTROKE_P95_NS,
        measured: g.keystroke_p95_ns,
        verdict: kv,
        reasons: kr,
    };
    let mut mr = common;
    if g.cgroup {
        if g.memory_max != Some(CGROUP_MAX) {
            mr.push(format!(
                "memory.max is {:?}, not {CGROUP_MAX}",
                g.memory_max
            ));
        }
        if g.memory_swap_max != Some(0) {
            mr.push(format!("memory.swap.max is {:?}, not 0", g.memory_swap_max));
        }
    } else {
        mr.push("no cgroup v2 (off Linux, or not in a scope)".to_string());
    }
    if g.vm_hwm_bytes.is_none() {
        mr.push("VmHWM is not available".to_string());
    }
    let mut breach = Vec::new();
    if let Some(h) = g.vm_hwm_bytes
        && h > PEAK_BYTES
    {
        breach.push(format!("VmHWM {h} > {PEAK_BYTES}"));
    }
    if g.oom_kill.is_some_and(|k| k > 0) {
        breach.push(format!("oom_kill {:?}", g.oom_kill));
    }
    if g.swap_used > 0 {
        breach.push(format!("swap used: {} bytes", g.swap_used));
    }
    let mv = if !breach.is_empty() {
        mr = breach;
        "fail"
    } else if !mr.is_empty() {
        "not_evaluated"
    } else {
        "pass"
    };
    let memory = Gate {
        definition: MEMORY_GATE,
        threshold: PEAK_BYTES,
        measured: g.vm_hwm_bytes,
        verdict: mv,
        reasons: mr,
    };
    (keystroke, memory)
}

/// Builds the artifact from the threads' records.
#[allow(clippy::too_many_arguments)]
fn assemble(
    params: &RunParams,
    meta: &super::corpus::SetupMeta,
    clock: &Clock,
    complete: bool,
    failure: Option<String>,
    v: &Validator<OpMeta>,
    wrep: WriterReport,
    stream: Vec<StreamRec>,
    iv: VerifierOut,
    bv: VerifierOut,
    cold: Vec<ColdRec>,
    generators: Vec<GenReport>,
    round_trip: Vec<(String, bool)>,
    hot_growth: Vec<Growth>,
    samples: Vec<Sample>,
    fin: Final,
    queues_hwm: serde_json::Value,
) -> Artifact {
    let win = |ns: u64| ns >= clock.rel_ns(clock.warm_end) && ns < clock.rel_ns(clock.end);
    let during: Vec<(u64, u64)> = stream.iter().map(|s| (s.start_ns, s.end_ns)).collect();
    let in_import = |ns: u64| during.iter().any(|&(a, b)| ns >= a && ns <= b);
    let ks: Vec<&KeyRec> = wrep
        .keystrokes
        .iter()
        .filter(|k| win(k.scheduled_ns))
        .collect();
    let lat = |v: &[&KeyRec]| percentiles(&v.iter().map(|k| k.latency_ns).collect::<Vec<_>>());

    let mut groups: BTreeMap<String, Option<Percentiles>> = BTreeMap::new();
    groups.insert("keystroke".into(), lat(&ks));
    let warm: Vec<&KeyRec> = wrep
        .keystrokes
        .iter()
        .filter(|k| !win(k.scheduled_ns))
        .collect();
    groups.insert("keystroke_warmup".into(), lat(&warm));
    let ki: Vec<&KeyRec> = ks
        .iter()
        .copied()
        .filter(|k| in_import(k.scheduled_ns))
        .collect();
    groups.insert("keystroke_during_import".into(), lat(&ki));
    // By document: each hot document, and long histories (S1, C2) against
    // short ones.
    let long = |h: u16| {
        meta.hot
            .get(usize::from(h))
            .is_some_and(|d| d.label.starts_with("trace:"))
    };
    for (i, d) in meta.hot.iter().enumerate() {
        let v: Vec<&KeyRec> = ks
            .iter()
            .copied()
            .filter(|k| usize::from(k.hot) == i)
            .collect();
        groups.insert(format!("keystroke_doc:{}", d.label), lat(&v));
    }
    let kl: Vec<&KeyRec> = ks.iter().copied().filter(|k| long(k.hot)).collect();
    groups.insert("keystroke_long_history".into(), lat(&kl));
    let kshort: Vec<&KeyRec> = ks.iter().copied().filter(|k| !long(k.hot)).collect();
    groups.insert("keystroke_short_history".into(), lat(&kshort));
    for g in ["control", "agent_block", "agent_long_branch", "agent_edit"] {
        let v: Vec<u64> = wrep.groups.get(g).map_or_else(Vec::new, |x| {
            x.iter()
                .filter(|o| win(o.scheduled_ns))
                .map(|o| o.latency_ns)
                .collect()
        });
        groups.insert(g.into(), percentiles(&v));
    }
    // Imports may drain past the window, so their ops are reported over the
    // whole run, and named so.
    let imp: Vec<u64> = wrep
        .groups
        .get("import_op")
        .map_or_else(Vec::new, |x| ns_list(x, |o| o.latency_ns));
    groups.insert("import_op_whole_run".into(), percentiles(&imp));
    let cl: Vec<u64> = cold
        .iter()
        .filter(|c| !c.lru_hit && win(c.scheduled_ns))
        .map(|c| c.latency_ns)
        .collect();
    groups.insert("cold_load".into(), percentiles(&cl));
    let hits: Vec<u64> = cold
        .iter()
        .filter(|c| c.lru_hit && win(c.scheduled_ns))
        .map(|c| c.latency_ns)
        .collect();
    groups.insert("cold_open_lru_hit".into(), percentiles(&hits));

    let mut breakdowns: BTreeMap<String, Option<Percentiles>> = BTreeMap::new();
    breakdowns.insert(
        "keystroke_generate".into(),
        percentiles(&ks.iter().map(|k| k.generate_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_wake".into(),
        percentiles(&ks.iter().map(|k| k.wake_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_verify".into(),
        percentiles(&ks.iter().map(|k| k.verify_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_writer_queue".into(),
        percentiles(&ks.iter().map(|k| k.queue_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_batch".into(),
        percentiles(&ks.iter().map(|k| k.batch_ns).collect::<Vec<_>>()),
    );
    // Every breakdown covers transactions that started in the window; bulk
    // transactions are split into normal ones and single frames over the
    // 64 KiB cut.
    for (bulk, oversize, name) in [
        (false, false, "interactive"),
        (true, false, "bulk"),
        (true, true, "bulk_oversize"),
    ] {
        let b: Vec<&BatchRec> = wrep
            .batches
            .iter()
            .filter(|b| b.bulk == bulk && b.oversize == oversize && win(b.start_ns))
            .collect();
        breakdowns.insert(
            format!("batch_{name}_bytes"),
            percentiles(&b.iter().map(|x| u64::from(x.bytes)).collect::<Vec<_>>()),
        );
        breakdowns.insert(
            format!("batch_{name}_apply"),
            percentiles(&b.iter().map(|x| x.apply_ns).collect::<Vec<_>>()),
        );
        breakdowns.insert(
            format!("batch_{name}_commit"),
            percentiles(&b.iter().map(|x| x.commit_ns).collect::<Vec<_>>()),
        );
        breakdowns.insert(
            format!("batch_{name}_materialize"),
            percentiles(&b.iter().map(|x| x.materialize_ns).collect::<Vec<_>>()),
        );
        breakdowns.insert(
            format!("batch_{name}_ops"),
            percentiles(&b.iter().map(|x| u64::from(x.ops)).collect::<Vec<_>>()),
        );
    }
    let iw: Vec<&BatchRec> = wrep
        .batches
        .iter()
        .filter(|b| !b.bulk && win(b.start_ns))
        .collect();
    let (sa, sc, sm) = iw.iter().fold((0u64, 0u64, 0u64), |a, b| {
        (a.0 + b.apply_ns, a.1 + b.commit_ns, a.2 + b.materialize_ns)
    });
    let fsync_share = serde_json::json!({
        "apply_ns": sa, "commit_ns": sc, "materialize_ns": sm,
        "commit_share": if sa + sc + sm > 0 { Some(sc as f64 / (sa + sc + sm) as f64) } else { None },
        "note": "interactive transactions started in the window; commit is the Durability::Immediate commit, fsync included",
    });
    // Hot materializations by the window rule; an import's single final one
    // over the whole run.
    for (class, v) in &wrep.materialize {
        let (name, d): (String, Vec<u64>) = if class == "import_final" {
            (
                format!("materialize_{class}_whole_run"),
                v.iter().map(|x| x.1).collect(),
            )
        } else {
            (
                format!("materialize_{class}"),
                v.iter().filter(|x| win(x.0)).map(|x| x.1).collect(),
            )
        };
        breakdowns.insert(name, percentiles(&d));
    }
    let cold_mat: Vec<u64> = cold
        .iter()
        .filter(|c| win(c.scheduled_ns))
        .map(|c| c.materialize_ns)
        .collect();
    breakdowns.insert("materialize_cold_open".into(), percentiles(&cold_mat));
    let mut materializations: BTreeMap<String, usize> = wrep
        .materialize
        .iter()
        .map(|(k, v)| (format!("{k}_whole_run"), v.len()))
        .collect();
    materializations.insert("cold_open_whole_run".into(), cold.len());
    let host_internals = serde_json::json!({
        "materializations": materializations,
        "queues_high_water": queues_hwm,
        "bulk_cut": { "bytes": writer::BULK_BYTES, "writer_time_ns": writer::BULK_SLICE.as_nanos() as u64 },
        "interactive_cut": { "ops": writer::MAX_OPS, "bytes": writer::MAX_BYTES },
    });
    let batch_counts = serde_json::json!({
        "interactive_whole_run": wrep.batches.iter().filter(|b| !b.bulk).count(),
        "bulk_whole_run": wrep.batches.iter().filter(|b| b.bulk).count(),
        "bulk_oversize_whole_run": wrep.batches.iter().filter(|b| b.oversize).count(),
        "ops": wrep.batches.iter().map(|b| u64::from(b.ops)).sum::<u64>(),
    });

    // Keystrokes scheduled in the window but not completed: never dropped.
    let sent_in_window: u64 = generators.iter().map(|g| g.keystrokes_in_window).sum();
    let done_in_window = ks.len() as u64;
    let missing = sent_in_window.saturating_sub(done_in_window);
    let keystroke_counts = serde_json::json!({
        "scheduled_in_window": sent_in_window,
        "completed_in_window": done_in_window,
        "not_completed_in_window": missing,
        "completed_warmup": warm.len(),
    });

    // Imports.
    let mut imports = Vec::new();
    for (k, sec) in meta.imports.iter().enumerate() {
        let s = stream.iter().find(|s| s.k == k).cloned();
        let w = wrep.imports.iter().find(|w| w.k == k).cloned();
        let keys = s.as_ref().and_then(|s| {
            percentiles(
                &ks.iter()
                    .filter(|x| x.scheduled_ns >= s.start_ns && x.scheduled_ns <= s.end_ns)
                    .map(|x| x.latency_ns)
                    .collect::<Vec<_>>(),
            )
        });
        imports.push(ImportOut {
            name: sec.name.clone(),
            merge_peak_added_bytes: match (&s, &w) {
                (Some(s), Some(w)) => Some(w.peak_bytes as i64 - s.live_before as i64),
                _ => None,
            },
            stream: s,
            verify_ns: bv.verify_ns.get(&k).copied().unwrap_or(0),
            refused: bv.refused_by.get(&k).copied().unwrap_or(0),
            writer: w,
            keystrokes: keys,
            end_content_rule: sec.oracle.end_content_rule.clone(),
            end_content_matched: sec.oracle.end_content_matched,
        });
    }

    // Correctness.
    let counts = v.counts().clone();
    let mut refused = iv.refused;
    refused.extend(bv.refused);
    let import_oracle: Vec<(String, bool)> = imports
        .iter()
        .map(|i| {
            (
                i.name.clone(),
                i.writer.as_ref().is_some_and(|w| w.text_matches_oracle),
            )
        })
        .collect();
    let end_content_failures: Vec<String> = meta
        .hot_oracles
        .iter()
        .chain(meta.imports.iter().map(|i| &i.oracle))
        .filter(|o| o.end_content_rule != "reported" && !o.end_content_matched)
        .map(|o| format!("{} ({})", o.trace, o.end_content_rule))
        .collect();
    let passed = counts.rejected.is_empty()
        && counts.parked == 0
        && counts.duplicates == 0
        && wrep.anomalies.is_empty()
        && refused.is_empty()
        && v.parked_len() == 0
        && round_trip.iter().all(|r| r.1)
        && import_oracle.iter().all(|r| r.1)
        && end_content_failures.is_empty()
        && counts.past_walks == 0;
    let correctness = Correctness {
        passed,
        past_walks: counts.past_walks,
        validator: counts,
        anomalies: wrep.anomalies,
        refused,
        parked_at_end: v.parked_len(),
        round_trip,
        import_oracle,
        end_content_failures,
    };

    // Gates.
    let defaults = SetupParams::default();
    let mut plan_reasons = Vec::new();
    if meta.params != defaults {
        plan_reasons.push("setup parameters differ from the plan's".to_string());
    }
    let n = meta.imports.len();
    let window = 30.0 * 60.0;
    let plan_run = RunParams {
        warmup_secs: 120.0,
        minutes: 30.0,
        cold_open_ms: 1000,
        lru: 16,
        chunk_frames: params.chunk_frames,
        import_at_s: default_import_at(window, n),
        people: defaults.people,
        agents: defaults.agents,
        undo_p: 0.02,
        redo_p: 0.25,
        burst_keys: (20, 200),
    };
    if *params != plan_run {
        plan_reasons.push("run parameters differ from the plan's (warm-up 120 s, 30 min, imports at minutes 5–25, cold open 1/s, LRU 16, bursts of 20–200, undo 2 %, redo 25 %)".to_string());
    }
    let plan_defaults = plan_reasons.is_empty();
    let swap_used = samples
        .iter()
        .filter_map(|s| s.cgroup_swap_bytes)
        .max()
        .unwrap_or(0)
        .max(fin.memory_swap_peak.unwrap_or(0))
        .max(fin.memory_swap_current.unwrap_or(0));
    let (keystroke, memory_gate) = gate_verdicts(&GateInputs {
        plan_reasons,
        complete,
        failure: failure.clone(),
        correctness_passed: correctness.passed,
        keystroke_p95_ns: groups["keystroke"].as_ref().map(|p| p.p95_ns),
        keystrokes_missing: missing,
        cgroup: fin.cgroup.is_some(),
        memory_max: fin.memory_max,
        memory_swap_max: fin.memory_swap_max,
        vm_hwm_bytes: fin.vm_hwm_bytes,
        oom_kill: fin.oom_kill,
        swap_used,
    });
    let mut gates = BTreeMap::new();
    gates.insert("keystroke_materialization_p95", keystroke);
    gates.insert("whole_process_peak", memory_gate);

    let memory = serde_json::json!({
        "allocator_whole_run_peak_bytes": crate::alloc_count::run_peak_bytes(),
        "allocator_whole_run_peak_note": "alloc_count::run_peak_bytes: updated on every allocation, never reset; each import's own window peak is under imports",
        "allocator_live_end_bytes": crate::alloc_count::live_bytes(),
        "vm_rss_max_sampled_bytes": samples.iter().filter_map(|s| s.vm_rss_bytes).max(),
        "final": fin,
        "samples": samples,
        "redb_cache_bytes": store::CACHE_BYTES,
    });
    let (unix, date) = now_utc();
    Artifact {
        schema: SCHEMA,
        generated_utc_date: date,
        generated_unix: unix,
        host: host_info(),
        build: build_info(),
        complete,
        failure,
        params: params.clone(),
        setup: meta.params.clone(),
        plan_defaults,
        certifies: CERTIFIES,
        gates,
        groups,
        breakdowns,
        fsync_share,
        keystroke_counts,
        memory,
        cold_loads: cold,
        hot_growth,
        imports,
        correctness,
        generators,
        batch_counts,
        host_internals,
    }
}

#[cfg(test)]
mod verdict_tests {
    use super::*;

    /// A complete plan run on the host that meets both gates.
    fn clean() -> GateInputs {
        GateInputs {
            plan_reasons: Vec::new(),
            complete: true,
            failure: None,
            correctness_passed: true,
            keystroke_p95_ns: Some(9_000_000),
            keystrokes_missing: 0,
            cgroup: true,
            memory_max: Some(CGROUP_MAX),
            memory_swap_max: Some(0),
            vm_hwm_bytes: Some(400_000_000),
            oom_kill: Some(0),
            swap_used: 0,
        }
    }

    fn verdicts(g: &GateInputs) -> (&'static str, &'static str) {
        let (k, m) = gate_verdicts(g);
        (k.verdict, m.verdict)
    }

    #[test]
    fn the_verdict_table() {
        type Case = (
            &'static str,
            fn(&mut GateInputs),
            (&'static str, &'static str),
        );
        let cases: [Case; 13] = [
            ("clean", |_| {}, ("pass", "pass")),
            (
                "slow keystrokes",
                |g| g.keystroke_p95_ns = Some(16_000_001),
                ("fail", "pass"),
            ),
            (
                "p95 at the threshold",
                |g| g.keystroke_p95_ns = Some(16_000_000),
                ("pass", "pass"),
            ),
            (
                "incomplete",
                |g| g.complete = false,
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "not the plan's load",
                |g| g.plan_reasons.push("minutes".into()),
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "a correctness failure",
                |g| g.correctness_passed = false,
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "an unfinished keystroke",
                |g| g.keystrokes_missing = 1,
                ("not_evaluated", "pass"),
            ),
            (
                "no keystroke",
                |g| g.keystroke_p95_ns = None,
                ("not_evaluated", "pass"),
            ),
            (
                "off Linux",
                |g| {
                    g.cgroup = false;
                    g.memory_max = None;
                    g.memory_swap_max = None;
                    g.vm_hwm_bytes = None;
                    g.oom_kill = None;
                },
                ("pass", "not_evaluated"),
            ),
            (
                "a wrong memory.max",
                |g| g.memory_max = Some(u64::MAX),
                ("pass", "not_evaluated"),
            ),
            (
                "VmHWM over",
                |g| g.vm_hwm_bytes = Some(600_000_001),
                ("pass", "fail"),
            ),
            ("an OOM kill", |g| g.oom_kill = Some(1), ("pass", "fail")),
            (
                "swap used, in an incomplete run",
                |g| {
                    g.swap_used = 4096;
                    g.complete = false;
                },
                ("not_evaluated", "fail"),
            ),
        ];
        for (name, edit, want) in cases {
            let mut g = clean();
            edit(&mut g);
            assert_eq!(verdicts(&g), want, "{name}");
        }
        // A not_evaluated or failing verdict says why.
        let mut g = clean();
        g.complete = false;
        let (k, m) = gate_verdicts(&g);
        assert!(!k.reasons.is_empty() && !m.reasons.is_empty());
    }
}
