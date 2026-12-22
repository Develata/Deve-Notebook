//! The writer of `spike2-run` (`docs/work/1b-b6.md`, "Threads"): batching,
//! the validator, commits, the hot documents' viewer texts, and the per-op
//! records.
//!
//! # Batching
//!
//! Each round takes one of two kinds of transaction:
//!
//! - **Interactive**, whenever an interactive op waits: every waiting
//!   interactive op, up to 256 ops or 4 MiB of frames, in FIFO order.
//! - **Bulk**, only when no interactive op waits: bulk ops in FIFO order.
//!   The first frame is always taken (it is dequeued before the transaction
//!   opens, so no transaction is ever empty). Each later frame is taken only
//!   if the queue holds an op (not an import's end marker), the projected
//!   total stays at most 64 KiB, and the transaction has used less than
//!   4 ms of writer time (from its start). A first frame over 64 KiB is
//!   therefore committed alone, and counted as a single-frame exception.
//!   The 256-op and 4 MiB bounds are the interactive rule only. The byte
//!   cut bounds a bulk commit's fsync, which the time cut does not
//!   (coordinator decision after the Mac run of `8c0e81172`).
//!
//! **Invariants.** Every op is in exactly one committed transaction; ops
//! of one queue are judged in queue order; an import's end marker is handled
//! only after every op before it has committed.
//!
//! # After each commit
//!
//! Only hot documents have a viewer text (B6.7, D41): a rope
//! ([`super::viewer`]) kept from the changes the kernel reported for the
//! batch's applies (`apply_reporting`). Each hot document the batch touched
//! has its changes applied to its rope, once, in apply order, after which
//! its new frontier and length are published to the clients' views. An
//! imported document has no viewer while it streams: it is materialized
//! once (`visible()`), when its import completes, for the oracle check.
//! (Cold documents are materialized by the reader when opened.) An op's
//! latency starts at its scheduled time and ends right after its
//! document's rope update, which follows the commit's return, or, for a
//! document with no viewer, when the commit returns.

use super::shared::{Class, Item, OpMeta, Queues, Shared, Snapshot};
use super::store::META;
use super::validate::{Decision, Event, Validator, Verified};
use anyhow::{Context, Result};
use deve_crdt::text::{TextReplica, to_string};
use deve_ledger::State;
use deve_model::DocId;
use redb::{ReadableDatabase, ReadableTable};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use ropey::Rope;

/// Interactive transaction bound: ops.
pub const MAX_OPS: usize = 256;
/// Interactive transaction bound: frame bytes.
pub const MAX_BYTES: usize = 4 << 20;
/// Bulk transaction bound: writer time.
pub const BULK_SLICE: Duration = Duration::from_millis(4);
/// Bulk transaction bound: frame bytes.
pub const BULK_BYTES: usize = 64 << 10;

/// Whether a bulk transaction that holds `taken` bytes of frames and has
/// used `elapsed` of writer time takes a next frame of `len` bytes: the
/// projected total stays within [`BULK_BYTES`] and the time within
/// [`BULK_SLICE`]. The first frame is taken unconditionally (module docs).
pub fn bulk_takes(taken: usize, len: usize, elapsed: Duration) -> bool {
    elapsed < BULK_SLICE && taken + len <= BULK_BYTES
}

/// One committed transaction.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BatchRec {
    /// Bulk or interactive.
    pub bulk: bool,
    /// Its start, ns from the run's start.
    pub start_ns: u64,
    /// Ops.
    pub ops: u32,
    /// Frame bytes.
    pub bytes: u32,
    /// Validate and apply (stages 5–12, index writes).
    pub apply_ns: u64,
    /// The commit with `Durability::Immediate`.
    pub commit_ns: u64,
    /// After the commit: updating the touched hot documents' viewer texts
    /// and publishing their views (B6.7, D41; was a full `visible()`).
    pub materialize_ns: u64,
    /// Documents touched.
    pub docs: u16,
    /// A bulk transaction of one frame over the 64 KiB cut.
    pub oversize: bool,
    /// Production import section, when this is a production delivery slice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<usize>,
    /// Timing on the production import path.
    #[cfg(feature = "metrics")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) slice_timing: Option<SliceRec>,
}

impl BatchRec {
    pub(super) fn import_commit_ns(&self) -> Option<u64> {
        #[cfg(feature = "metrics")]
        return self
            .slice_timing
            .filter(|t| t.commit_returned_ns.is_some())
            .map(|t| t.commit_ns);
        #[cfg(not(feature = "metrics"))]
        None
    }
}

#[cfg(feature = "metrics")]
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct SliceRec {
    pub offered_frames: usize,
    pub cut_ns: u64,
    pub finalize_ns: u64,
    pub commit_ns: u64,
    pub commit_returned_ns: Option<u64>,
    pub writer_ns: u64,
}

/// One completed keystroke: when it was scheduled and where its time went.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct KeyRec {
    /// Its scheduled time, ns from the run's start.
    pub scheduled_ns: u64,
    /// Scheduled time to the end of its document's viewer-text update
    /// (D41), which follows the commit's return.
    pub latency_ns: u64,
    /// Scheduled time to the send: the generator's delay, encode and sign.
    pub generate_ns: u64,
    /// Scheduled time to the generator's wake-up: the OS's part of
    /// `generate_ns`.
    pub wake_ns: u64,
    /// Send to the end of stages 1–4 and 6: the verifier's queue and work.
    pub verify_ns: u64,
    /// Verified to the start of its transaction: the writer's queue.
    pub queue_ns: u64,
    /// Its transaction's start to the end of its viewer-text update.
    pub batch_ns: u64,
    /// Its hot document's index (setup order).
    pub hot: u16,
    /// Its client.
    pub client: u16,
    /// Its sequence number in the client.
    pub seq: u32,
}

/// One completed op of another group: scheduled time and latency.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct OpRec {
    /// Its scheduled time, ns from the run's start.
    pub scheduled_ns: u64,
    /// Latency, ns.
    pub latency_ns: u64,
}

/// One import as the writer saw it.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ImportRec {
    /// The import's index.
    pub k: usize,
    /// Ops admitted.
    pub admitted: u64,
    /// Writer time in its transactions (apply, commit, materialize) and in
    /// its completion (`finish_ns`), ns.
    pub writer_ns: u64,
    /// The completion alone: the final materialization, the oracle
    /// comparison and the eviction, ns.
    pub finish_ns: Option<u64>,
    /// Its transactions.
    pub batches: u64,
    /// The host's text equals the setup oracle's replay of the same events.
    pub text_matches_oracle: bool,
    /// Characters of the host's text.
    pub chars: Option<u64>,
    /// The allocator's peak over the import (reset at its start).
    pub peak_bytes: Option<u64>,
    /// Live heap just before its replica was evicted.
    pub live_before_evict: Option<u64>,
    /// Live heap just after.
    pub live_after_evict: Option<u64>,
}

/// An op that was not admitted on its first judgement, or a duplicate:
/// generators only produce valid, new ops, so each is a bug.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Anomaly {
    /// The group.
    pub class: String,
    /// What happened.
    pub event: String,
}

/// Everything the writer recorded.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct WriterReport {
    /// Every transaction.
    pub batches: Vec<BatchRec>,
    /// Completed keystrokes.
    pub keystrokes: Vec<KeyRec>,
    /// Completed ops of the other groups, by group name.
    pub groups: BTreeMap<String, Vec<OpRec>>,
    /// Imports.
    pub imports: Vec<ImportRec>,
    /// Anomalies.
    pub anomalies: Vec<Anomaly>,
    /// Keystrokes admitted without their document's viewer-text update, as
    /// `(client, seq)` (a bug; none is expected).
    pub keystrokes_unmaterialized: Vec<(u16, u32)>,
    /// Each viewer-text update, by class (`viewer_update_hot_long` for S1
    /// and C2, `viewer_update_hot_short`): its start (ns from the run's
    /// start) and duration, from taking the batch's reported changes to the
    /// end of their application to the rope (B6.7, D41).
    #[serde(default)]
    pub viewer_update: BTreeMap<String, Vec<(u64, u64)>>,
    /// Each materialization, by class (`import_final`): its start (ns from
    /// the run's start) and duration, which ends when `visible()` returns,
    /// before its result
    /// is freed.
    pub materialize: BTreeMap<String, Vec<(u64, u64)>>,
    #[cfg(feature = "metrics")]
    #[serde(default)]
    pub(super) production: Option<super::production::RunEvidence>,
}

/// The group name of a class.
pub fn group(c: Class) -> String {
    match c {
        Class::Keystroke => "keystroke".into(),
        Class::Undo => "undo".into(),
        Class::Redo => "redo".into(),
        Class::AgentBlock => "agent_block".into(),
        Class::LongBranch => "agent_long_branch".into(),
        Class::AgentEdit => "agent_edit".into(),
        Class::Import(_) => "import_op".into(),
    }
}

/// The writer's fixed inputs.
pub struct WriterCtx {
    /// Shared state.
    pub shared: Arc<Shared>,
    /// The queues.
    pub queues: Arc<Queues>,
    /// Hot documents and their view index.
    pub hot: HashMap<DocId, usize>,
    /// Whether each hot document (setup order) has a long history.
    pub hot_long: Vec<bool>,
    /// Each import's document and name.
    pub imports: Vec<(DocId, String)>,
    /// Signals the streamer that import `k` is complete.
    pub done: Sender<(usize, Instant)>,
}

/// Runs the writer until both queues are closed and drained. Returns the
/// validator (with its replicas) and the records. A failed commit or an
/// unsupported op ends the run with an error.
///
/// `ropes` holds each hot document's viewer text (setup order); they are
/// returned for the end-of-run check.
pub fn run(
    cx: WriterCtx,
    mut v: Validator<OpMeta>,
    mut ropes: Vec<Rope>,
) -> (Validator<OpMeta>, WriterReport, Vec<Rope>, Result<()>) {
    let mut guard = WriterGuard::new(cx.shared.clone(), cx.queues.clone());
    let mut rep = WriterReport::default();
    let r = run_inner(&cx, &mut v, &mut ropes, &mut rep);
    if let Err(e) = &r {
        cx.shared.fail(format!("writer: {e:#}"));
        cx.queues.wake_all();
    }
    guard.returned = true;
    (v, rep, ropes, r)
}

/// Ends the run if the writer ends without returning (a panic): it sets
/// the shared failure and wakes every queue waiter, so the verifiers stop
/// pushing (their `push` returns `false` once the run failed, full queue
/// or not), drop their channels, and the streamer's blocked `send` returns
/// (B6 fourth check 3). Nothing then waits on a writer that is gone.
pub struct WriterGuard<I = Item> {
    shared: Arc<Shared>,
    queues: Arc<Queues<I>>,
    /// Set when the writer returns normally.
    pub returned: bool,
}

impl<I> WriterGuard<I> {
    /// A guard for a writer over `shared` and `queues`.
    pub fn new(shared: Arc<Shared>, queues: Arc<Queues<I>>) -> Self {
        Self {
            shared,
            queues,
            returned: false,
        }
    }
}

impl<I> Drop for WriterGuard<I> {
    fn drop(&mut self) {
        if std::thread::panicking() || !self.returned {
            self.shared.fail(if std::thread::panicking() {
                "writer: panicked".to_string()
            } else {
                "writer: ended without returning".to_string()
            });
            self.queues.wake_all();
        }
    }
}

fn run_inner(
    cx: &WriterCtx,
    v: &mut Validator<OpMeta>,
    ropes: &mut [Rope],
    rep: &mut WriterReport,
) -> Result<()> {
    let sh = &cx.shared;
    let clock = sh.clock;
    let mut out: Vec<Decision<OpMeta>> = Vec::new();
    let mut import_recs: BTreeMap<usize, ImportRec> = BTreeMap::new();
    while cx.queues.wait() {
        if sh.is_failed() {
            break;
        }
        // Interactive first; else an import's end marker at the bulk front;
        // else a bulk transaction.
        // One value per round, never stored: the size of the variants is
        // irrelevant.
        #[allow(clippy::large_enum_variant)]
        enum Round {
            Interactive(Vec<Verified<OpMeta>>),
            Marker(usize),
            Bulk(Verified<OpMeta>),
            Idle,
        }
        let round = cx.queues.with(|q| {
            if !q.interactive.is_empty() {
                let (mut ops, mut bytes) = (Vec::new(), 0usize);
                while let Some(Item::Op(o)) = q.interactive.front() {
                    if ops.len() == MAX_OPS
                        || (!ops.is_empty() && bytes + o.frame.len() > MAX_BYTES)
                    {
                        break;
                    }
                    bytes += o.frame.len();
                    let Some(Item::Op(o)) = q.interactive.pop_front() else {
                        unreachable!()
                    };
                    ops.push(o);
                }
                Round::Interactive(ops)
            } else {
                match q.bulk.front() {
                    Some(Item::ImportEnd(k)) => {
                        let k = *k;
                        q.bulk.pop_front();
                        Round::Marker(k)
                    }
                    Some(Item::Op(_)) => match q.bulk.pop_front() {
                        Some(Item::Op(o)) => Round::Bulk(o),
                        _ => unreachable!(),
                    },
                    #[cfg(feature = "metrics")]
                    Some(Item::Entry(_) | Item::Peer(_, _)) => unreachable!("prototype queue"),
                    None => Round::Idle,
                }
            }
        });
        let start = Instant::now();
        out.clear();
        let mut oversize = false;
        let (stats, bulk) = match round {
            Round::Idle => continue,
            Round::Marker(k) => {
                finish_import(cx, v, k, import_recs.entry(k).or_default(), rep)?;
                continue;
            }
            Round::Interactive(ops) => {
                let mut it = ops.into_iter();
                (v.batch(|| it.next(), &mut out)?, false)
            }
            Round::Bulk(first) => {
                let queues = &cx.queues;
                let mut taken = first.frame.len();
                oversize = taken > BULK_BYTES;
                let mut first = Some(first);
                let next = || {
                    if let Some(f) = first.take() {
                        return Some(f);
                    }
                    queues.with(|q| match q.bulk.front() {
                        Some(Item::Op(o)) if bulk_takes(taken, o.frame.len(), start.elapsed()) => {
                            taken += o.frame.len();
                            match q.bulk.pop_front() {
                                Some(Item::Op(o)) => Some(o),
                                _ => unreachable!(),
                            }
                        }
                        _ => None,
                    })
                };
                (v.batch(next, &mut out)?, true)
            }
        };
        // Apply each touched hot document's reported changes to its viewer
        // text once, and publish its view (B6.7, D41).
        let t_commit = Instant::now();
        let mut done_at: HashMap<DocId, Instant> = HashMap::new();
        for d in &stats.touched {
            let Some(&h) = cx.hot.get(d) else {
                continue;
            };
            let t = Instant::now();
            let changes = v.take_reported(d);
            let rope = ropes.get_mut(h).context("a hot document's viewer text")?;
            super::viewer::apply_changes(rope, &changes)
                .with_context(|| format!("the viewer text of hot document {h}"))?;
            let at = Instant::now();
            let len = rope.len_chars() as u32;
            drop(changes);
            let r = v.resident(d).context("a touched document is resident")?;
            let class = if cx.hot_long[h] {
                "viewer_update_hot_long"
            } else {
                "viewer_update_hot_short"
            };
            rep.viewer_update
                .entry(class.into())
                .or_default()
                .push((clock.rel_ns(t), (at - t).as_nanos() as u64));
            done_at.insert(*d, at);
            {
                let s = Snapshot {
                    #[cfg(feature = "engine")]
                    text: None,
                    at,
                    frontier: Arc::new(r.frontier.iter().copied().collect()),
                    len,
                };
                sh.hot[h]
                    .lock()
                    .expect("hot view")
                    .publish(s, clock.warm_end);
            }
        }
        let end = Instant::now();
        let materialize_ns = (end - t_commit).as_nanos() as u64;
        rep.batches.push(BatchRec {
            bulk,
            start_ns: clock.rel_ns(start),
            ops: stats.ops as u32,
            bytes: stats.bytes as u32,
            apply_ns: stats.apply_ns,
            commit_ns: stats.commit_ns,
            materialize_ns,
            docs: stats.touched.len() as u16,
            oversize,
            import: None,
            #[cfg(feature = "metrics")]
            slice_timing: None,
        });
        if bulk
            && let Some(Decision { meta, .. }) = out.first()
            && let Class::Import(k) = meta.class
        {
            let ir = import_recs.entry(k).or_default();
            ir.writer_ns += (end - start).as_nanos() as u64;
            ir.batches += 1;
        }
        for d in out.drain(..) {
            let m = d.meta;
            let terminal = match d.event {
                Event::New(State::Admitted) | Event::Woken(State::Admitted) => {
                    let hot = d
                        .doc
                        .and_then(|x| cx.hot.get(&x).copied())
                        .map_or(u16::MAX, |h| h as u16);
                    let done = d.doc.and_then(|x| done_at.get(&x).copied());
                    match (m.class, done) {
                        // An op on a document with a viewer ends at that
                        // document's own viewer-text update.
                        (_, Some(fin)) => record(rep, &m, fin, start, &clock, hot),
                        // A keystroke is always on a hot document: a missing
                        // completion time is a bug, never a fallback.
                        (Class::Keystroke, None) => {
                            rep.keystrokes_unmaterialized.push((m.client, m.seq));
                            rep.anomalies.push(Anomaly {
                                class: group(m.class),
                                event: "admitted without its document's viewer-text update".into(),
                            });
                        }
                        // No viewer (an import op, a creating move): the op
                        // is done when its commit returns.
                        (_, None) => record(rep, &m, t_commit, start, &clock, hot),
                    }
                    if let Class::Import(k) = m.class {
                        import_recs.entry(k).or_default().admitted += 1;
                    }
                    if matches!(d.event, Event::Woken(_)) {
                        rep.anomalies.push(Anomaly {
                            class: group(m.class),
                            event: "admitted after parking".into(),
                        });
                    }
                    true
                }
                Event::New(State::Parked) => {
                    rep.anomalies.push(Anomaly {
                        class: group(m.class),
                        event: "parked: MissingDependency".into(),
                    });
                    false
                }
                Event::New(st) | Event::Woken(st) => {
                    rep.anomalies.push(Anomaly {
                        class: group(m.class),
                        event: format!("{st}"),
                    });
                    !st.is_pending()
                }
                Event::Duplicate(st) => {
                    rep.anomalies.push(Anomaly {
                        class: group(m.class),
                        event: format!("duplicate:{st}"),
                    });
                    true
                }
            };
            if terminal && let Some(c) = sh.resolved.get(m.client as usize) {
                c.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
    rep.imports = import_recs.into_values().collect();
    Ok(())
}

/// Records one admitted op's latency in its group.
pub(super) fn record(
    rep: &mut WriterReport,
    m: &OpMeta,
    fin: Instant,
    batch_start: Instant,
    clock: &super::shared::Clock,
    hot: u16,
) {
    let lat = fin.saturating_duration_since(m.scheduled).as_nanos() as u64;
    let scheduled_ns = clock.rel_ns(m.scheduled);
    if m.class == Class::Keystroke {
        rep.keystrokes.push(KeyRec {
            scheduled_ns,
            latency_ns: lat,
            generate_ns: m.sent.saturating_duration_since(m.scheduled).as_nanos() as u64,
            wake_ns: m.woke.saturating_duration_since(m.scheduled).as_nanos() as u64,
            verify_ns: m.verified.saturating_duration_since(m.sent).as_nanos() as u64,
            queue_ns: batch_start.saturating_duration_since(m.verified).as_nanos() as u64,
            batch_ns: fin.saturating_duration_since(batch_start).as_nanos() as u64,
            hot,
            client: m.client,
            seq: m.seq,
        });
    } else {
        rep.groups.entry(group(m.class)).or_default().push(OpRec {
            scheduled_ns,
            latency_ns: lat,
        });
    }
}

/// Import `k` is complete: materialize its document once and compare the
/// text with the setup oracle's replay, read the import's allocator peak,
/// evict its replica (the memory policy), and tell the streamer.
fn finish_import(
    cx: &WriterCtx,
    v: &mut Validator<OpMeta>,
    k: usize,
    ir: &mut ImportRec,
    rep: &mut WriterReport,
) -> Result<()> {
    let (doc, name) = &cx.imports[k];
    ir.k = k;
    let t = Instant::now();
    let chars = v
        .resident(doc)
        .context("an imported document is resident")?
        .text
        .visible();
    let at = Instant::now();
    std::hint::black_box(&chars);
    rep.materialize
        .entry("import_final".into())
        .or_default()
        .push((cx.shared.clock.rel_ns(t), (at - t).as_nanos() as u64));
    let text = to_string(&chars);
    drop(chars);
    let want = {
        let txn = v.db().begin_read()?;
        let m = txn.open_table(META)?;
        let key = format!("import-text:{name}");
        let g = m
            .get(key.as_str())?
            .context("no oracle text for an import")?;
        g.value() == text.as_bytes()
    };
    ir.text_matches_oracle = want;
    ir.chars = Some(text.chars().count() as u64);
    drop(text);
    ir.peak_bytes = Some(crate::alloc_count::peak_bytes() as u64);
    cx.shared.reset_window_peak();
    ir.live_before_evict = Some(crate::alloc_count::live_bytes() as u64);
    drop(v.evict(doc));
    ir.live_after_evict = Some(crate::alloc_count::live_bytes() as u64);
    // The completion runs on the only writer, so it is writer time.
    let finish_ns = t.elapsed().as_nanos() as u64;
    ir.finish_ns = Some(finish_ns);
    ir.writer_ns += finish_ns;
    // The completion time is stamped here, on the writer, at the completion
    // point (B6 second delta review 3), not when the streamer receives it.
    let _ = cx.done.send((k, Instant::now()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::{Mutex, mpsc};

    /// B6 fourth check 3: a writer that panics while the bulk queue is full
    /// must not hang the verifier blocked in `push_bulk`, nor the streamer
    /// blocked in its `send` behind it.
    #[test]
    fn a_writer_panic_wakes_a_full_bulk_queue() {
        let now = Instant::now();
        let shared = Arc::new(Shared {
            clock: super::super::shared::Clock {
                t0: now,
                warm_end: now,
                end: now,
            },
            hot: Vec::new(),
            resolved: Vec::<AtomicU64>::new(),
            failed: AtomicBool::new(false),
            failure: Mutex::new(None),
            interactive_chan: Default::default(),
            bulk_chan: Default::default(),
        });
        let queues = Arc::new(Queues::<Item>::new(4, 1));
        assert!(
            queues.push_bulk(Item::ImportEnd(0), &shared),
            "the queue is now full"
        );
        let (tx, rx) = mpsc::sync_channel::<usize>(1);
        let (done_tx, done_rx) = mpsc::channel::<&'static str>();
        // The bulk verifier: blocks in `push_bulk` on the full queue.
        let verifier = {
            let (sh, q, d) = (shared.clone(), queues.clone(), done_tx.clone());
            std::thread::spawn(move || {
                while let Ok(k) = rx.recv() {
                    if !q.push_bulk(Item::ImportEnd(k), &sh) {
                        break;
                    }
                }
                let _ = d.send("verifier");
            })
        };
        // The streamer: blocks in `send` once the channel is full.
        let streamer = {
            let d = done_tx.clone();
            std::thread::spawn(move || {
                for k in 1..100 {
                    if tx.send(k).is_err() {
                        break;
                    }
                }
                let _ = d.send("streamer");
            })
        };
        std::thread::sleep(Duration::from_millis(300));
        assert!(done_rx.try_recv().is_err(), "both are blocked");
        // The writer panics.
        let writer = {
            let (sh, q) = (shared.clone(), queues.clone());
            std::thread::spawn(move || {
                let _g = WriterGuard::new(sh, q);
                panic!("injected writer failure");
            })
        };
        assert!(writer.join().is_err());
        let mut done = Vec::new();
        for _ in 0..2 {
            done.push(
                done_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("a producer still waits on the dead writer"),
            );
        }
        done.sort_unstable();
        assert_eq!(done, ["streamer", "verifier"]);
        verifier.join().unwrap();
        streamer.join().unwrap();
        assert!(shared.is_failed());
        assert_eq!(
            shared.failure.lock().unwrap().as_deref(),
            Some("writer: panicked")
        );
    }

    #[test]
    fn the_bulk_cut_checks_the_projected_size_and_the_time() {
        let fresh = Duration::ZERO;
        assert!(bulk_takes(0, BULK_BYTES, fresh));
        assert!(bulk_takes(63 << 10, 1 << 10, fresh), "exactly 64 KiB fits");
        assert!(
            !bulk_takes(63 << 10, 10 << 10, fresh),
            "63 KiB then 10 KiB would exceed the cut"
        );
        assert!(!bulk_takes(10, 10, BULK_SLICE), "4 ms used: cut");
        assert!(
            !bulk_takes(BULK_BYTES + 1, 0, fresh),
            "an oversize first frame stays alone"
        );
    }
}
