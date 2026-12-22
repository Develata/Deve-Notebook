//! The measured process of `spike2-run` (`docs/work/1b-b6.md`, "The run"):
//! the worker, which the launcher ([`super::harness`]) starts as a child in
//! the same cgroup (`spike2-run ... --worker --raw PATH`).
//!
//! # Threads
//!
//! - one generator per person and per agent, and the import streamer
//!   ([`super::load`]);
//! - two verifiers, interactive and bulk, each FIFO: stages 1–4 and 6;
//! - the writer ([`super::writer`]): stages 5 and 7–12, commits, the hot
//!   documents' viewer texts (ropes kept from the kernel's reported
//!   changes, B6.7), an import's final materialization;
//! - the reader: one cold open per second, materialized when opened,
//!   through read transactions, concurrently with the writer (MVCC), with an
//!   LRU of 16 replicas;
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
//! # The seal (B6 review, blocker 6)
//!
//! The worker writes the run-started marker before its first mutation,
//! runs and drains the load, runs the correctness checks, streams its raw
//! results to the raw file (one JSON line), frees everything it holds, and
//! only then reads its own `VmHWM` and appends it as the last line, the
//! seal. It prints `ready` before that reading (with its stdout and stdin
//! handles set up) and `sealed` after the seal is synced; after `sealed`
//! it only blocks on stdin until EOF and exits, so the launcher's read of
//! its `VmHWM` while it blocks is final.
//!
//! **No allocation path after `sealed`** (B6 fourth check 6). After the
//! flush of `sealed`, the worker runs only a loop of `Read::read` on the
//! `StdinLock` taken before the seal's reading, into a one-byte array on
//! the stack. `stdin()` built its `BufReader` (its 8 KiB buffer allocated
//! once, then) at that earlier call; a read smaller than that buffer goes
//! through `fill_buf`, a `read(2)` into the existing buffer. The launcher
//! never writes to the pipe, so the only result is EOF (0 bytes, nothing
//! written into the buffer's pages) or `EINTR`, which the loop retries
//! without allocating. On EOF the function returns `Ok(())`: the stdout
//! and stdin locks are dropped (no allocation), `main` returns, and the
//! runtime's exit flushes an already-empty stdout buffer. Only a read
//! error allocates (its `anyhow` error), and that run then ends with an
//! error exit. So, of the worker's resident memory, nothing grows after
//! the seal's reading except the seal's own serialization and the file
//! append before `sealed`, which the launcher's readings cover. This is an
//! argument from the source of Rust 1.97.0's `std::io::stdio`, not a
//! measurement. Percentiles, the artifact and its JSON are built by the report
//! (`spike2-run --mode report`), in another process outside the measured
//! cgroup, so the sealed `VmHWM` covers all of the worker's work and none
//! of the report's.

use super::corpus::{SetupMeta, client, parse_hex32, read_meta};
use super::harness::RunParams;
use super::ids::Repo;
use super::load::{self, BulkMsg, Ctx, GenReport, Section, StreamRec, Submit};
use super::rng::Rng;
use super::sample::{self, Sample};
use super::shared::{Class, Clock, HotView, Item, Level, OpMeta, Queues, Shared, Snapshot};
use super::store::{self, DOC_OPS, META, hex, load_doc};
use super::validate::{Counts, Validator, verify};
use super::writer::{self, WriterCtx, WriterReport};
use crate::args::Args;
use anyhow::{Context, Result, bail};
use deve_crdt::text::{EgWalkerText, TextReplica, to_string};
use deve_model::{DocId, NodeId, OpId};
use redb::{Database, ReadableDatabase, ReadableTable};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The `meta` key of the run-started marker (B6 review 13).
pub const RUN_STARTED: &str = "run-started";

/// Whether the database carries the run-started marker.
pub fn was_started(db: &Database) -> Result<bool> {
    let txn = db.begin_read()?;
    let m = txn.open_table(META)?;
    Ok(m.get(RUN_STARTED)?.is_some())
}

/// Writes the run-started marker in its own committed transaction, before
/// any mutation of the run, and refuses a database that carries one: a run
/// takes only an unused setup database (or a fresh copy of one).
pub fn mark_started(db: &Database) -> Result<()> {
    if was_started(db)? {
        bail!(
            "the database was already used by a run (meta `{RUN_STARTED}`): run spike2-setup again, or use a fresh copy"
        );
    }
    let txn = db.begin_write()?;
    {
        let mut m = txn.open_table(META)?;
        let (unix, _) = crate::host::now_utc();
        m.insert(RUN_STARTED, unix.to_be_bytes().as_slice())?;
    }
    txn.commit()?;
    Ok(())
}
/// One cold open.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Serialize, Deserialize)]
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

/// The hot documents' viewer texts (B6.7, D41): ropes kept from the
/// kernel's reported changes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ViewerRec {
    /// The allocator's live bytes after building the ropes at hot load
    /// minus before (each `visible()` used to build one is freed by then).
    pub build_alloc_delta_bytes: i64,
    /// At hot load, each rope equals its document's `visible()`.
    pub at_load: Vec<(String, bool)>,
    /// At the end of the run, after the window, each rope equals its
    /// document's `visible()`.
    pub at_end: Vec<(String, bool)>,
    /// Each rope's characters at the end.
    pub chars_at_end: Vec<(String, u64)>,
}

/// Everything the worker measured, as it hands it to the launcher: the raw
/// records, before any percentile.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RawRun {
    /// The run completed (every thread finished, every import completed).
    pub complete: bool,
    /// Why not.
    pub failure: Option<String>,
    /// The start of the measurement window, ns from the run's start.
    pub warm_end_ns: u64,
    /// The end of the window, ns from the run's start.
    pub end_ns: u64,
    /// The validator's counters.
    pub counts: Counts,
    /// Ops still parked at the end.
    pub parked_at_end: usize,
    /// The writer's records.
    pub writer: WriterReport,
    /// The streamer's records.
    pub stream: Vec<StreamRec>,
    /// Copies the interactive verifier refused.
    pub interactive_refused: Vec<String>,
    /// Copies the bulk verifier refused.
    pub bulk_refused: Vec<String>,
    /// Bulk verification time per import, ns.
    pub bulk_verify_ns: BTreeMap<usize, u64>,
    /// Bulk refusals per import.
    pub bulk_refused_by: BTreeMap<usize, u64>,
    /// Cold opens.
    pub cold: Vec<ColdRec>,
    /// The generators.
    pub generators: Vec<GenReport>,
    /// Each hot document replayed cold from redb equals the host's replica.
    pub round_trip: Vec<(String, bool)>,
    /// The hot documents' viewer texts (B6.7, D41).
    #[serde(default)]
    pub viewer: ViewerRec,
    /// Growth per hot document.
    pub growth: Vec<Growth>,
    /// Memory samples, once a second.
    pub samples: Vec<Sample>,
    /// Queue high-water marks.
    pub queues_hwm: serde_json::Value,
    /// The allocator's whole-run peak when the raw results were taken.
    pub allocator_run_peak_bytes: u64,
    /// The allocator's live bytes then.
    pub allocator_live_end_bytes: u64,
    /// The worker's identity and inputs.
    pub identity: WorkerIdentity,
    /// Phase-tagged memory readings, up to the drain.
    pub phases: Vec<PhaseReading>,
}

/// The worker's last line: its memory after everything it held was freed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seal {
    /// The run this seal belongs to (the launcher's run ID).
    pub run_id: String,
    /// The worker's cgroup path at the seal (`/proc/self/cgroup`).
    pub cgroup: Option<String>,
    /// `VmHWM`, bytes (Linux): the worker's resident high-water mark over
    /// its whole life, read after all its work.
    pub vm_hwm_bytes: Option<u64>,
    /// `VmRSS`, bytes, at the seal.
    pub vm_rss_bytes: Option<u64>,
    /// The allocator's whole-run peak at the seal.
    pub allocator_run_peak_bytes: u64,
    /// The allocator's live bytes at the seal.
    pub allocator_live_bytes: u64,
    /// The memory reading after the raw results were written and freed.
    pub phase: Option<PhaseReading>,
}

/// A phase-tagged memory reading of the worker (B6 delta review 15).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhaseReading {
    /// The phase: `before_db_open`, `after_recovery`, `after_hot_load`,
    /// `before_end_check` (production), `after_drain`, `after_raw_written`.
    pub phase: String,
    /// `VmRSS`, bytes (Linux).
    pub vm_rss_bytes: Option<u64>,
    /// `VmHWM`, bytes (Linux).
    pub vm_hwm_bytes: Option<u64>,
    /// The allocator's live bytes.
    pub alloc_live_bytes: u64,
    /// The allocator's window peak (reset only by imports).
    pub alloc_peak_bytes: u64,
    /// The allocator's whole-run peak.
    pub alloc_run_peak_bytes: u64,
}

/// A [`PhaseReading`] now.
pub fn phase(name: &str) -> PhaseReading {
    let h = crate::measure::heap_sample();
    PhaseReading {
        phase: name.to_string(),
        vm_rss_bytes: h.vm_rss_kb.map(|k| k * 1024),
        vm_hwm_bytes: h.vm_hwm_kb.map(|k| k * 1024),
        alloc_live_bytes: crate::alloc_count::live_bytes() as u64,
        alloc_peak_bytes: crate::alloc_count::peak_bytes() as u64,
        alloc_run_peak_bytes: crate::alloc_count::run_peak_bytes() as u64,
    }
}

/// Who the worker is and what it ran, as it records it: the launcher checks
/// each field against its own (B6 delta review 2 and 6).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerIdentity {
    /// The launcher's run ID, as the worker was given it.
    pub run_id: String,
    /// The worker's cgroup path at its start.
    pub cgroup: Option<String>,
    /// The canonical path of the database it opened.
    pub db: String,
    /// The frame file's `(device, inode)` it opened, every time.
    pub frames_file: Option<(u64, u64)>,
    /// The start of the measurement window, ns from the run's start.
    pub warm_end_ns: u64,
    /// Its end.
    pub end_ns: u64,
    /// Generators started: people, agents.
    pub generators: (usize, usize),
}
/// The reader thread (module docs).
pub(crate) enum ColdSource {
    Prototype(Arc<Database>),
    #[cfg(feature = "metrics")]
    Ledger(deve_ledger::store::MetricsReader),
}

enum RunStore {
    Prototype(Box<Validator<OpMeta>>),
    #[cfg(feature = "metrics")]
    Ledger(Box<deve_ledger::store::Store>, Vec<[u8; 32]>, [u64; 2]),
}

pub(crate) fn reader(
    shared: Arc<Shared>,
    source: ColdSource,
    cold: Vec<DocId>,
    interval: Duration,
    cap: usize,
    seed: u64,
) -> Result<Vec<ColdRec>> {
    let clock = shared.clock;
    let mut rng = Rng::derive(seed, "run-reader");
    let mut lru: VecDeque<(DocId, EgWalkerText, u32, u64)> = VecDeque::new();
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
            let (text, ops, chars, mat, lat, charge) = match &source {
                ColdSource::Prototype(db) => {
                    let txn = db.begin_read()?;
                    let l = load_doc(&txn.open_table(DOC_OPS)?, d)?;
                    let t2 = Instant::now();
                    let visible = l.text.visible();
                    let end = Instant::now();
                    let chars = std::hint::black_box(&visible).len() as u64;
                    (
                        l.text,
                        l.ops,
                        chars,
                        (end - t2).as_nanos() as u64,
                        (end - t1).as_nanos() as u64,
                        0,
                    )
                }
                #[cfg(feature = "metrics")]
                ColdSource::Ledger(reader) => {
                    let (text, ops) = reader.load(d)?.context("cold corpus document")?;
                    let t2 = Instant::now();
                    let visible = text.visible();
                    let end = Instant::now();
                    let chars = std::hint::black_box(&visible).len() as u64;
                    let charge = 600 * ops + 8 * chars + 4096;
                    (
                        text,
                        ops.try_into()?,
                        chars,
                        (end - t2).as_nanos() as u64,
                        (end - t1).as_nanos() as u64,
                        charge,
                    )
                }
            };
            lru.push_back((d, text, ops, charge));
            while lru.len() > cap || lru.iter().map(|r| r.3).sum::<u64>() > text_budget() {
                lru.pop_front();
            }
            ColdRec {
                scheduled_ns: clock.rel_ns(t),
                latency_ns: lat,
                chars,
                ops,
                lru_hit: false,
                materialize_ns: mat,
            }
        };
        out.push(rec);
    }
    Ok(out)
}

pub(crate) fn text_budget() -> u64 {
    #[cfg(feature = "metrics")]
    return super::production::TEXT_BUDGET;
    #[cfg(not(feature = "metrics"))]
    u64::MAX
}

enum HotLoad {
    Prototype,
    #[cfg(feature = "metrics")]
    Ledger,
}

/// Verifier statistics.
#[derive(Default)]
struct VerifierOut {
    refused: Vec<String>,
    verify_ns: BTreeMap<usize, u64>,
    refused_by: BTreeMap<usize, u64>,
}

/// Runs the load on an open setup database, drains it, runs the
/// correctness checks, and returns the raw results. The database must carry
/// the run-started marker (`mark_started`), and `db` is the only handle.
pub fn run(
    params: &RunParams,
    db: Arc<Database>,
    frames: &std::path::Path,
    meta: &SetupMeta,
    phases: Vec<PhaseReading>,
    expected_frames: Option<(u64, u64)>,
) -> Result<RawRun> {
    let v = Validator::open(db)?;
    run_with(
        params,
        RunStore::Prototype(Box::new(v)),
        frames,
        meta,
        phases,
        expected_frames,
    )
}

fn run_with(
    params: &RunParams,
    run_store: RunStore,
    frames: &Path,
    meta: &SetupMeta,
    mut phases: Vec<PhaseReading>,
    expected_frames: Option<(u64, u64)>,
) -> Result<RawRun> {
    let seed = meta.params.seed;
    let repo = Repo::from_seed(seed);
    phases.push(phase("after_recovery"));
    // Hot replicas, loaded before the clock starts; their load size.
    let hot: Vec<DocId> = meta
        .hot
        .iter()
        .map(|h| parse_hex32(&h.doc).map(NodeId))
        .collect::<Result<_>>()?;
    if hot.is_empty() {
        bail!("the setup has no hot document");
    }
    let mut run_store = run_store;
    let mut loads = Vec::new();
    let mut initial = Vec::new();
    let mut viewer = ViewerRec::default();
    let mut ropes = Vec::with_capacity(hot.len());
    let (cold, source, load) = match &mut run_store {
        RunStore::Prototype(v) => {
            anyhow::ensure!(v.repo() == repo.id, "setup seed repository mismatch");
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
            // The viewer texts (B6.7, D41): one rope per hot document, built from
            // and checked against `visible()`; from now on the hot documents'
            // applies report their changes.
            let before = crate::alloc_count::live_bytes() as i64;
            for (i, d) in hot.iter().enumerate() {
                let visible = v.resident(d).context("hot replica")?.text.visible();
                let rope = super::viewer::rope_of(&visible);
                viewer.at_load.push((
                    meta.hot[i].label.clone(),
                    super::viewer::rope_equals(&rope, &visible),
                ));
                drop(visible);
                ropes.push(rope);
            }
            viewer.build_alloc_delta_bytes = crate::alloc_count::live_bytes() as i64 - before;
            v.report_changes(hot.iter().copied());
            let cold: Vec<DocId> = {
                let db = v.db();
                let txn = db.begin_read()?;
                let m = txn.open_table(META)?;
                let b = m.get("cold-docs")?.context("no cold-docs in meta")?;
                b.value()
                    .chunks_exact(32)
                    .map(|c| NodeId(c.try_into().expect("32 bytes")))
                    .collect()
            };
            (
                cold,
                ColdSource::Prototype(v.db().clone()),
                HotLoad::Prototype,
            )
        }
        #[cfg(feature = "metrics")]
        RunStore::Ledger(store, cold_ids, control) => {
            use deve_model::{BranchId, Target};
            let reader = store.metrics_reader();
            let [_, misses] = store.metrics_cache_reads();
            // The first cold open touches uncached pages. Repeating it reads
            // pages just populated by that replay.
            let probe = cold_ids.last().copied().map(NodeId).unwrap_or(hot[0]);
            reader.text(probe)?.context("cache-control document")?;
            let [middle_hits, middle_misses] = store.metrics_cache_reads();
            reader.text(probe)?.context("cache-control reread")?;
            let [end_hits, _] = store.metrics_cache_reads();
            *control = [end_hits - middle_hits, middle_misses - misses];
            let before = crate::alloc_count::live_bytes() as i64;
            for (i, &doc) in hot.iter().enumerate() {
                let text = reader.text(doc)?.context("hot initial production text")?;
                let rope = ropey::Rope::from_str(&text);
                let heads = store.heads(Target::Doc(doc), BranchId::MAIN)?;
                viewer.at_load.push((
                    meta.hot[i].label.clone(),
                    rope == text.as_str()
                        && rope.len_chars() as u64 == meta.hot[i].chars
                        && rope.len_bytes() as u64 == meta.hot[i].bytes,
                ));
                initial.push((heads, rope.len_chars().try_into()?));
                ropes.push(rope);
            }
            viewer.build_alloc_delta_bytes = crate::alloc_count::live_bytes() as i64 - before;
            (
                std::mem::take(cold_ids).into_iter().map(NodeId).collect(),
                ColdSource::Ledger(reader),
                HotLoad::Ledger,
            )
        }
    };
    let _production = !matches!(load, HotLoad::Prototype);
    phases.push(phase("after_hot_load"));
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

    // A database that was used by a run is refused before this point (the
    // marker); an import already present would also mean that.
    for (d, name) in &import_docs {
        let state = match &run_store {
            RunStore::Prototype(v) => v.state(&OpId(d.0))?,
            #[cfg(feature = "metrics")]
            RunStore::Ledger(store, _, _) => store.state(&OpId(d.0))?,
        };
        if state.is_some() {
            bail!("import {name} is already in the database: run spike2-setup again");
        }
    }

    let shared = start(params, initial, people.len() + agents.len());
    let clock = shared.clock;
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
        let sh = shared.clone();
        let iv = Duration::from_millis(params.cold_open_ms.max(1));
        let cap = params.lru;
        std::thread::Builder::new()
            .name("reader".into())
            .spawn(move || reader(sh, source, cold, iv, cap, seed))?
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
                    #[cfg(feature = "metrics")]
                    if _production {
                        if !q.push_interactive(Item::Entry(s), &sh) {
                            break;
                        }
                        continue;
                    }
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
                                seq: 0,
                                class: Class::Import(k),
                                scheduled: sent,
                                woke: sent,
                                sent,
                                verified: sent,
                            };
                            #[cfg(feature = "metrics")]
                            if _production {
                                if !q.push_bulk(Item::Peer(frame, meta), &sh) {
                                    break;
                                }
                                continue;
                            }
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
    #[cfg(feature = "metrics")]
    let import_ops = meta.imports.iter().map(|sec| sec.frames as usize).sum();
    let (done_tx, done_rx) = mpsc::channel::<(usize, Instant)>();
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
    let writer_h =
        std::thread::Builder::new()
            .name("writer".into())
            .spawn(move || match run_store {
                RunStore::Prototype(v) => {
                    let (v, report, ropes, result) = writer::run(wctx, *v, ropes);
                    (RunStore::Prototype(Box::new(v)), report, ropes, result)
                }
                #[cfg(feature = "metrics")]
                RunStore::Ledger(store, cold_ids, cache_control) => {
                    let (store, report, ropes, result) = super::production::run_writer(
                        wctx,
                        *store,
                        ropes,
                        seed,
                        import_ops,
                        cache_control,
                    );
                    (
                        RunStore::Ledger(Box::new(store), cold_ids, cache_control),
                        report,
                        ropes,
                        result,
                    )
                }
            })?;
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
            .spawn(move || {
                load::streamer(
                    sh,
                    frames,
                    sections,
                    at,
                    chunk,
                    expected_frames,
                    btx,
                    done_rx,
                )
            })?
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
        long_branch_every: Duration::from_secs_f64(params.long_branch_every_s.max(0.001)),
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
    // A writer panic has already failed the run and woken every queue
    // waiter (`writer::WriterGuard`); the worker then ends with an error,
    // and the report builds the failure artifact from the receipt.
    let Ok((run_store, wrep, ropes, wres)) = writer_h.join() else {
        bail!(
            "the writer panicked: {:?}",
            shared.failure.lock().expect("lock")
        );
    };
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
    let (counts, parked_at_end) = match run_store {
        RunStore::Prototype(mut v) => {
            for (i, d) in hot.iter().enumerate() {
                let label = meta.hot[i].label.clone();
                let host_visible = v.resident(d).context("hot replica")?.text.visible();
                // The viewer text against `visible()`, after the window (B6.7).
                if let Some(rope) = ropes.get(i) {
                    viewer.at_end.push((
                        label.clone(),
                        super::viewer::rope_equals(rope, &host_visible),
                    ));
                    viewer
                        .chars_at_end
                        .push((label.clone(), rope.len_chars() as u64));
                }
                let host = to_string(&host_visible);
                drop(host_visible);
                let cold_text = {
                    let txn = v.db().begin_read()?;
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
            (v.counts().clone(), v.parked_len())
        }
        #[cfg(feature = "metrics")]
        RunStore::Ledger(store, _, _) => {
            phases.push(phase("before_end_check"));
            let reader = store.metrics_reader();
            for (i, &d) in hot.iter().enumerate() {
                let label = meta.hot[i].label.clone();
                let same = match reader.text(d) {
                    Ok(Some(cold)) => ropes[i] == cold.as_str(),
                    result => {
                        shared.fail(format!("hot final production replay {label}: {result:?}"));
                        false
                    }
                };
                viewer.at_end.push((label.clone(), same));
                viewer
                    .chars_at_end
                    .push((label, ropes[i].len_chars() as u64));
            }
            let pending = match store.metrics_pending() {
                Ok(pending) => pending.try_into()?,
                Err(e) => {
                    shared.fail(format!("final pending-frame count: {e}"));
                    0
                }
            };
            let counts = wrep
                .production
                .as_ref()
                .context("production writer report")?
                .counts
                .clone();
            if let Err(e) = store.close() {
                shared.fail(format!("closing production store: {e}"));
            }
            (counts, pending)
        }
    };
    stop.store(true, Ordering::SeqCst);
    let samples = sampler.join().expect("the sampler panicked");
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
    phases.push(phase("after_drain"));
    let identity = WorkerIdentity {
        frames_file: stream.first().and_then(|s| s.file_id),
        warm_end_ns: clock.rel_ns(clock.warm_end),
        end_ns: clock.rel_ns(clock.end),
        generators: (
            generators
                .iter()
                .filter(|g| g.label.starts_with("person-"))
                .count(),
            generators
                .iter()
                .filter(|g| g.label.starts_with("agent-"))
                .count(),
        ),
        ..WorkerIdentity::default()
    };
    Ok(RawRun {
        identity,
        phases,
        complete,
        failure,
        warm_end_ns: clock.rel_ns(clock.warm_end),
        end_ns: clock.rel_ns(clock.end),
        counts,
        parked_at_end,
        writer: wrep,
        stream,
        interactive_refused: iv.refused,
        bulk_refused: bv.refused,
        bulk_verify_ns: bv.verify_ns,
        bulk_refused_by: bv.refused_by,
        cold: cold_recs,
        generators,
        round_trip,
        viewer,
        growth,
        samples,
        queues_hwm,
        allocator_run_peak_bytes: crate::alloc_count::run_peak_bytes() as u64,
        allocator_live_end_bytes: crate::alloc_count::live_bytes() as u64,
    })
}

/// The worker's entry: `spike2-run ... --worker --raw PATH`. It opens the
/// database, writes the run-started marker, runs the load, writes the raw
/// results to `PATH`, frees them, and appends the seal (module docs).
///
/// # Errors
///
/// A database that was used by a run, setup errors before the load, and
/// I/O errors on the raw file. A failure during the load is not an error:
/// it is recorded in the raw results (`complete = false`).
pub fn main(args: &Args) -> Result<()> {
    let phases = vec![phase("before_db_open")];
    let cgroup_at_start = sample::cgroup_path();
    let paths = super::harness::Paths::of(args);
    let raw_path = PathBuf::from(args.get("raw").context("the worker needs `--raw PATH`")?);
    let run_id = args
        .get("run-id")
        .context("the worker needs `--run-id ID`")?
        .to_string();
    let db_canonical = paths.db.canonicalize()?.display().to_string();
    let expected_frames = match (args.get("frames-dev"), args.get("frames-ino")) {
        (Some(d), Some(i)) => Some((d.parse()?, i.parse()?)),
        _ => None,
    };
    let (meta, mut raw) = match super::production_requested(args)? {
        #[cfg(feature = "metrics")]
        true => {
            let (meta, cold) = super::production::read_worker_setup(&paths.db)?;
            let params = RunParams::from_args(args, meta.imports.len())?;
            let dir = super::production::directory(&paths.db)?;
            let marker = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dir.join("ledger-run-started"))
                .context("claiming an unused production setup")?;
            (&marker).write_all(run_id.as_bytes())?;
            marker.sync_all()?;
            super::harness::sync_parent(&dir.join("ledger-run-started"))?;
            let repo = Repo::from_seed(meta.params.seed);
            let store = deve_ledger::store::Store::open(
                dir,
                repo.id,
                super::production::options(params.replica_budget),
                &super::production::clock,
            )?;
            let raw = run_with(
                &params,
                RunStore::Ledger(Box::new(store), cold, [0; 2]),
                &paths.frames,
                &meta,
                phases,
                expected_frames,
            )?;
            (meta, raw)
        }
        _ => {
            let db = Arc::new(store::open(&paths.db)?);
            let meta = read_meta(&db)?;
            let params = RunParams::from_args(args, meta.imports.len())?;
            mark_started(&db)?;
            let raw = run(&params, db, &paths.frames, &meta, phases, expected_frames)?;
            (meta, raw)
        }
    };
    raw.identity.run_id = run_id.clone();
    raw.identity.cgroup = cgroup_at_start;
    raw.identity.db = db_canonical;
    write_raw(&raw_path, &raw)?;
    drop(raw);
    drop(meta);
    // The handshake's handles, set up before the seal's reading (B6 third
    // check 4): stdout's buffer is allocated and touched by a first line,
    // stdin's is allocated and locked, and the read buffer is on the stack.
    let mut out = std::io::stdout().lock();
    out.write_all(b"ready\n")?;
    out.flush()?;
    let mut input = std::io::stdin().lock();
    let mut byte = [0u8; 1];
    let after = phase("after_raw_written");
    let seal = Seal {
        run_id,
        cgroup: sample::cgroup_path(),
        vm_hwm_bytes: after.vm_hwm_bytes,
        vm_rss_bytes: after.vm_rss_bytes,
        allocator_run_peak_bytes: after.alloc_run_peak_bytes,
        allocator_live_bytes: after.alloc_live_bytes,
        phase: Some(after),
    };
    let mut f = std::fs::OpenOptions::new().append(true).open(&raw_path)?;
    f.write_all(serde_json::to_string(&seal)?.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    drop(f);
    // The handshake (B6 delta review 9, third check 4): tell the launcher
    // the seal is written, then do nothing but block on stdin until EOF and
    // return, so the launcher's read of `/proc/<pid>/status` comes after
    // all of this process's work. Nothing below allocates or touches new
    // memory: the loop reads into the stack byte through the handle set up
    // above, and returning only frees.
    out.write_all(b"sealed\n")?;
    out.flush()?;
    loop {
        match std::io::Read::read(&mut input, &mut byte) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Streams `raw` to `path` as one JSON line, synced.
fn write_raw(path: &Path, raw: &RawRun) -> Result<()> {
    let f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    let mut w = std::io::BufWriter::new(f);
    serde_json::to_writer(&mut w, raw)?;
    w.write_all(b"\n")?;
    let f = w.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()?;
    Ok(())
}

/// Reads the raw file tolerantly, streaming it (no whole-file `String`):
/// the raw results and the seal, each, or why it could not be read. A
/// missing, truncated or undecodable file is reported, never an error.
pub fn read_raw(path: &Path) -> (Result<RawRun, String>, Result<Seal, String>) {
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            let why = format!("raw file {}: {e}", path.display());
            return (Err(why.clone()), Err(why));
        }
    };
    let mut de = serde_json::Deserializer::from_reader(std::io::BufReader::new(f));
    let raw = RawRun::deserialize(&mut de).map_err(|e| format!("raw results: {e}"));
    let seal = if raw.is_ok() {
        Seal::deserialize(&mut de).map_err(|e| format!("seal: {e}"))
    } else {
        Err("seal: unreadable after the raw results".to_string())
    };
    (raw, seal)
}

pub(crate) fn start(
    params: &RunParams,
    initial: Vec<(Vec<OpId>, u32)>,
    n_clients: usize,
) -> Arc<Shared> {
    let t0 = Instant::now();
    let warm_end = t0 + Duration::from_secs_f64(params.warmup_secs);
    let clock = Clock {
        t0,
        warm_end,
        end: warm_end + Duration::from_secs_f64(params.minutes * 60.0),
    };
    Arc::new(Shared {
        clock,
        hot: initial
            .into_iter()
            .map(|(f, len)| {
                Mutex::new(HotView::new(Snapshot {
                    #[cfg(feature = "engine")]
                    text: None,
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
    })
}
