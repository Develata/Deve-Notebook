//! The load generators of `spike2-run` (`docs/work/1b-b6.md`, "The run"):
//! people, agents and the import streamer, each on its own open-loop
//! schedule.
//!
//! # The open-loop schedule
//!
//! Each generator draws its event times from its own RNG stream, as a
//! function of the seed and of earlier draws only, never of the host's
//! responses. It sleeps until an event's scheduled time, then builds, signs
//! and sends the op, and stamps it with that scheduled time. A generator
//! that wakes late, or a host that is slow, therefore shows as latency: the
//! measurement starts at the schedule, not at the send.
//!
//! **Precondition:** the times of one generator are non-decreasing.
//! **Postcondition:** every op whose scheduled time is before the end of
//! the window is sent; none after it.
//!
//! # Views (validity by construction)
//!
//! Every client edits against its own view: a committed version the host
//! published (frontier and visible length, [`super::shared::Snapshot`]),
//! plus the client's own ops since, which form one chain on it. The next
//! op's parents are the last own op if its resulting length is known, else
//! the synced frontier; its positions are drawn inside the length of exactly
//! that parent version. So every generated op is valid at its parents, and
//! concurrency comes from views that lag the host.
//!
//! - **People** sync every 50–300 ms. A sync replaces the view with the
//!   host's current version, but only when none of the person's ops is in
//!   flight (all resolved by the writer): otherwise the view's own chain
//!   would be dropped while its ops are not in the host version yet. A
//!   deferred sync is retried at the next tick (conservative reading,
//!   reported).
//! - **Agents** sync before each block, to a version 0–10 s stale, then
//!   chain their small edits on the block.
//! - **After a control op** (`Undo`, `Revert`) the length of the client's
//!   version is unknown without a kernel, so the next primary op goes back
//!   to the synced frontier, whose length is known.

use super::corpus::gen_text;
use super::frames::ChunkReader;
use super::ids::{self, Repo, Writer};
use super::rng::Rng;
use super::shared::{Class, OpMeta, Shared, Snapshot};
use deve_model::{DocId, Frontier, IntentKey, OpId, Payload};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::{Duration, Instant};

/// A signed frame on its way to a verifier.
pub struct Submit {
    /// The frame.
    pub frame: Vec<u8>,
    /// Its metadata.
    pub meta: OpMeta,
}

/// What every generator needs.
#[derive(Clone)]
pub struct Ctx {
    /// Shared state.
    pub shared: Arc<Shared>,
    /// The repository.
    pub repo: Repo,
    /// The hot documents, in setup order.
    pub hot: Vec<DocId>,
    /// The run's seed.
    pub seed: u64,
    /// The share of bursts undone at their end (the plan: 0.02).
    pub undo_p: f64,
    /// The share of undos redone (the plan: 0.25).
    pub redo_p: f64,
    /// Keystrokes per burst, smallest and largest (the plan: 20 and 200).
    pub burst_keys: (u64, u64),
}

/// One generator's counts.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct GenReport {
    /// The client's label.
    pub label: String,
    /// Ops sent.
    pub sent: u64,
    /// Keystrokes sent, and those scheduled in the window.
    pub keystrokes: u64,
    /// Keystrokes scheduled in the measurement window.
    pub keystrokes_in_window: u64,
    /// Bursts started.
    pub bursts: u64,
    /// Bursts undone.
    pub undos: u64,
    /// Undos redone with a `Revert`.
    pub redos: u64,
    /// Syncs done.
    pub syncs: u64,
    /// Syncs deferred because an op was in flight.
    pub syncs_deferred: u64,
    /// Moves to another hot document.
    pub switches: u64,
    /// Agent blocks.
    pub blocks: u64,
    /// Long-branch blocks.
    pub long_branch: u64,
    /// Agent small edits.
    pub edits: u64,
    /// The largest delay from a scheduled time to the send, ns.
    pub max_send_delay_ns: u64,
}

/// A client's view of one document (module docs, "Views").
struct View {
    synced: Arc<Vec<OpId>>,
    synced_len: u32,
    /// The client's last own op since the sync and the length after it;
    /// `None` when there is none, or after a control op.
    tip: Option<(OpId, u32)>,
}

impl View {
    fn of(s: &Snapshot) -> Self {
        Self {
            synced: s.frontier.clone(),
            synced_len: s.len,
            tip: None,
        }
    }

    /// The parents of the next op and the length of that version.
    fn base(&self) -> (Frontier, u32) {
        match self.tip {
            Some((id, len)) => ([id].into_iter().collect(), len),
            None => (self.synced.iter().copied().collect(), self.synced_len),
        }
    }
}

fn dur(secs: f64) -> Duration {
    Duration::from_secs_f64(secs.max(0.0))
}

/// One character as a person types it: ASCII mostly, some CJK and non-BMP.
fn keystroke_char(rng: &mut Rng) -> String {
    super::corpus::gen_char(rng).to_string()
}

/// Sends `s`, stamped with `scheduled`. Returns `false` if the verifier is
/// gone.
#[allow(clippy::too_many_arguments)]
fn send(
    tx: &SyncSender<Submit>,
    sh: &Shared,
    woke: Instant,
    client: u16,
    class: Class,
    scheduled: Instant,
    frame: Vec<u8>,
    r: &mut GenReport,
) -> bool {
    let now = Instant::now();
    r.sent += 1;
    r.max_send_delay_ns = r
        .max_send_delay_ns
        .max(now.saturating_duration_since(scheduled).as_nanos() as u64);
    let meta = OpMeta {
        client,
        class,
        scheduled,
        woke,
        sent: now,
        verified: now,
    };
    // Counted before the send, so a send blocked on a full channel shows in
    // the level.
    sh.interactive_chan.up();
    tx.send(Submit { frame, meta }).is_ok()
}

/// A person: bursts of 20–200 keystrokes at about 5 per second (exponential
/// gaps of mean 200 ms), about 10 % backspaces, then a 2–20 s pause; one
/// intent per burst; 2 % of bursts undone at their end, a quarter of those
/// redone (`Ctx::undo_p`, `Ctx::redo_p`); a move to another hot document about every 2 minutes (every
/// 100–140 s, at a burst start); a sync every 50–300 ms.
pub fn person(ctx: Ctx, i: usize, client: u16, w: Writer, tx: SyncSender<Submit>) -> GenReport {
    let sh = &ctx.shared;
    let clock = sh.clock;
    // Two streams: `rt` draws the schedule (times, burst lengths, which
    // bursts are undone), `rc` the content. A content draw may depend on
    // host state (a backspace needs a character before the cursor); the
    // schedule never does.
    let mut rt = Rng::derive(ctx.seed, &format!("run-person-{i}-time"));
    let mut rc = Rng::derive(ctx.seed, &format!("run-person-{i}-content"));
    let mut r = GenReport {
        label: format!("person-{i}"),
        ..GenReport::default()
    };
    let n_hot = ctx.hot.len();
    let mut doc = rc.index(n_hot);
    let current = |doc: usize| sh.hot[doc].lock().expect("hot view").current.clone();
    let mut view = View::of(&current(doc));
    let mut sent = 0u64;
    let mut cursor: u32;
    let mut next_switch = clock.t0 + dur(rt.uniform(100.0, 140.0));
    let mut next_sync = clock.t0 + dur(rt.uniform(0.05, 0.3));
    let mut burst_start = clock.t0 + dur(rt.uniform(0.0, 2.0));

    // Runs every sync due up to `t` (module docs, "Views").
    macro_rules! syncs_until {
        ($t:expr) => {
            while next_sync <= $t && next_sync < clock.end {
                if !sh.sleep_until(next_sync) {
                    return r;
                }
                if sh.resolved[client as usize].load(Ordering::SeqCst) == sent {
                    view = View::of(&current(doc));
                    cursor = cursor.min(view.synced_len);
                    r.syncs += 1;
                } else {
                    r.syncs_deferred += 1;
                }
                next_sync += dur(rt.uniform(0.05, 0.3));
            }
        };
    }

    while burst_start < clock.end {
        if burst_start >= next_switch && n_hot > 1 {
            doc = (doc + 1 + rc.index(n_hot - 1)) % n_hot;
            // Another document: its view is independent of in-flight ops on
            // the old one.
            view = View::of(&current(doc));
            r.switches += 1;
            next_switch += dur(rt.uniform(100.0, 140.0));
        }
        let d = ctx.hot[doc];
        let intent = ids::intent(&mut rc);
        let n = rt.range(
            ctx.burst_keys.0.max(1),
            ctx.burst_keys.1.max(ctx.burst_keys.0.max(1)),
        );
        r.bursts += 1;
        let mut t = burst_start;
        cursor = rc.range(0, u64::from(view.base().1)) as u32;
        let mut typed = 0;
        for k in 0..n {
            if k > 0 {
                t += dur(rt.exp(0.2));
            }
            if t >= clock.end {
                break;
            }
            syncs_until!(t);
            if !sh.sleep_until(t) {
                return r;
            }
            let woke = Instant::now();
            let (parents, len) = view.base();
            cursor = cursor.min(len);
            let (payload, new_len) = if cursor > 0 && rc.chance(0.1) {
                cursor -= 1;
                (
                    Payload::Delete {
                        pos: cursor,
                        len: 1,
                    },
                    len - 1,
                )
            } else {
                let text = keystroke_char(&mut rc);
                cursor += 1;
                (
                    Payload::Insert {
                        pos: cursor - 1,
                        text,
                    },
                    len + 1,
                )
            };
            let s = w.text(&ctx.repo, d, intent, parents, payload);
            view.tip = Some((s.id, new_len));
            sent += 1;
            r.keystrokes += 1;
            if clock.in_window(t) {
                r.keystrokes_in_window += 1;
            }
            typed += 1;
            if !send(&tx, sh, woke, client, Class::Keystroke, t, s.frame, &mut r) {
                return r;
            }
        }
        if typed > 0 && rt.chance(ctx.undo_p) {
            // The burst's ops are all in the past of the base: the base is
            // its last keystroke, or a later sync that covers it.
            t += dur(rt.exp(0.2));
            if t < clock.end {
                syncs_until!(t);
                if !sh.sleep_until(t) {
                    return r;
                }
                let woke = Instant::now();
                let (parents, _) = view.base();
                let undo = w.text(
                    &ctx.repo,
                    d,
                    ids::intent(&mut rc),
                    parents,
                    Payload::Undo {
                        target: IntentKey {
                            author: w.author,
                            intent,
                        },
                    },
                );
                view.tip = None;
                sent += 1;
                r.undos += 1;
                let undo_id = undo.id;
                if !send(&tx, sh, woke, client, Class::Control, t, undo.frame, &mut r) {
                    return r;
                }
                if rt.chance(ctx.redo_p) {
                    t += dur(rt.exp(0.2));
                    if t < clock.end {
                        syncs_until!(t);
                        if !sh.sleep_until(t) {
                            return r;
                        }
                        let woke = Instant::now();
                        let redo = w.text(
                            &ctx.repo,
                            d,
                            ids::intent(&mut rc),
                            [undo_id].into_iter().collect(),
                            Payload::Revert {
                                targets: vec![undo_id],
                            },
                        );
                        sent += 1;
                        r.redos += 1;
                        if !send(&tx, sh, woke, client, Class::Control, t, redo.frame, &mut r) {
                            return r;
                        }
                    }
                }
            }
        }
        burst_start = t + dur(rt.uniform(2.0, 20.0));
    }
    r
}

/// An agent on hot document `i mod n`: a 1–4 KiB block every 10–20 s as
/// one insert, computed against a view 0–10 s stale; 1–5 small edits of
/// 1–20 characters between blocks; and the long-branch pattern: at each
/// minute `k ≥ 1` of the window, agent `(k − 1) mod agents` writes an extra
/// block based on the version recorded at the end of the warm-up.
pub fn agent(
    ctx: Ctx,
    i: usize,
    n_agents: usize,
    client: u16,
    w: Writer,
    tx: SyncSender<Submit>,
) -> GenReport {
    let sh = &ctx.shared;
    let clock = sh.clock;
    // The schedule (`rt`) and the content (`rc`) draw from separate streams,
    // as for a person.
    let mut rt = Rng::derive(ctx.seed, &format!("run-agent-{i}-time"));
    let mut rc = Rng::derive(ctx.seed, &format!("run-agent-{i}-content"));
    let mut r = GenReport {
        label: format!("agent-{i}"),
        ..GenReport::default()
    };
    let h = i % ctx.hot.len();
    let d = ctx.hot[h];
    // Every scheduled event, merged in time order: blocks with their edits
    // are planned one interval ahead; long-branch blocks are fixed.
    #[derive(Clone, Copy, PartialEq)]
    enum Ev {
        Block,
        Edit,
        Long,
    }
    let mut long: Vec<Instant> = (1..)
        .map(|k: u32| (k, clock.warm_end + Duration::from_secs(60 * u64::from(k))))
        .take_while(|&(_, t)| t < clock.end)
        .filter(|&(k, _)| (k as usize - 1) % n_agents == i)
        .map(|(_, t)| t)
        .collect();
    long.reverse();
    let mut planned: Vec<(Instant, Ev)> = Vec::new();
    let first = rt.uniform(10.0, 20.0);
    let mut next_block = clock.t0 + dur(rt.uniform(0.0, first));
    // Before the first block, edits go against the current version.
    let mut tip: Option<(OpId, u32)> = None;
    loop {
        if planned.is_empty() {
            if next_block >= clock.end {
                break;
            }
            let gap = rt.uniform(10.0, 20.0);
            let after = next_block + dur(gap);
            let mut edits: Vec<Instant> = (0..rt.range(1, 5))
                .map(|_| next_block + dur(rt.uniform(0.0, gap)))
                .collect();
            edits.sort();
            planned.push((next_block, Ev::Block));
            planned.extend(edits.into_iter().map(|t| (t, Ev::Edit)));
            planned.reverse();
            next_block = after;
        }
        let (mut t, mut ev) = *planned.last().expect("non-empty");
        if let Some(&lt) = long.last()
            && lt <= t
        {
            (t, ev) = (lt, Ev::Long);
            long.pop();
        } else {
            planned.pop();
        }
        if t >= clock.end {
            if ev == Ev::Long {
                continue;
            }
            break;
        }
        if !sh.sleep_until(t) {
            return r;
        }
        let woke = Instant::now();
        let (parents, len, class) = match ev {
            Ev::Block | Ev::Long => {
                let snap = {
                    let v = sh.hot[h].lock().expect("hot view");
                    if ev == Ev::Long {
                        v.warm.clone()
                    } else {
                        v.at_or_before(t - dur(rc.uniform(0.0, 10.0)).min(t - clock.t0))
                    }
                };
                let class = if ev == Ev::Long {
                    Class::LongBranch
                } else {
                    Class::AgentBlock
                };
                (
                    snap.frontier.iter().copied().collect::<Frontier>(),
                    snap.len,
                    class,
                )
            }
            Ev::Edit => match tip {
                Some((id, len)) => ([id].into_iter().collect(), len, Class::AgentEdit),
                None => {
                    let c = sh.hot[h].lock().expect("hot view").current.clone();
                    (
                        c.frontier.iter().copied().collect(),
                        c.len,
                        Class::AgentEdit,
                    )
                }
            },
        };
        let (payload, new_len) = match class {
            Class::AgentEdit if len >= 1 && rc.chance(0.5) => {
                let n = rc.range(1, 20.min(u64::from(len))) as u32;
                let pos = rc.range(0, u64::from(len - n)) as u32;
                (Payload::Delete { pos, len: n }, len - n)
            }
            Class::AgentEdit => {
                let n = rc.range(1, 20) as usize;
                let text: String = gen_text(&mut rc, n).chars().take(n).collect();
                let k = text.chars().count() as u32;
                let pos = rc.range(0, u64::from(len)) as u32;
                (Payload::Insert { pos, text }, len + k)
            }
            _ => {
                let bytes = rc.range(1024, 4096) as usize;
                let text = gen_text(&mut rc, bytes);
                let k = text.chars().count() as u32;
                let pos = rc.range(0, u64::from(len)) as u32;
                (Payload::Insert { pos, text }, len + k)
            }
        };
        let s = w.text(&ctx.repo, d, ids::intent(&mut rc), parents, payload);
        match class {
            Class::LongBranch => r.long_branch += 1,
            Class::AgentBlock => {
                r.blocks += 1;
                tip = Some((s.id, new_len));
            }
            _ => {
                r.edits += 1;
                tip = Some((s.id, new_len));
            }
        }
        if !send(&tx, sh, woke, client, class, t, s.frame, &mut r) {
            return r;
        }
    }
    r
}

/// A message to the bulk verifier.
pub enum BulkMsg {
    /// A frame of import `k`, sent at `sent`.
    Frame {
        /// The frame.
        frame: Vec<u8>,
        /// The import.
        k: usize,
        /// When the streamer queued it.
        sent: Instant,
    },
    /// The end of import `k`.
    End(usize),
}

/// One import as the streamer saw it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct StreamRec {
    /// The import's index.
    pub k: usize,
    /// Its scheduled start, ns from the run's start.
    pub scheduled_ns: u64,
    /// Its actual start (the previous import may run late).
    pub start_ns: u64,
    /// When the writer reported it complete.
    pub end_ns: u64,
    /// Frames streamed.
    pub frames: u64,
    /// Live heap bytes just before it started (after the peak reset).
    pub live_before: u64,
}

/// An import section to stream.
#[derive(Clone, Debug)]
pub struct Section {
    /// Byte offset in the frame file.
    pub offset: u64,
    /// Byte length.
    pub len: u64,
}

/// The import streamer: at each time of `at` (from the start of the
/// window), streams one section from the frame file in chunks of
/// `chunk_frames` onto the bulk queue, then waits until the writer reports
/// the import complete. Imports never overlap: one that is due while the
/// previous runs starts when it ends (its lateness is recorded).
///
/// Before each import the allocator's peak is folded into the run peak and
/// reset, so the writer can read the import's own peak at its end.
#[allow(clippy::too_many_arguments)]
pub fn streamer(
    shared: Arc<Shared>,
    frames: PathBuf,
    sections: Vec<Section>,
    at: Vec<Duration>,
    chunk_frames: usize,
    tx: SyncSender<BulkMsg>,
    done: Receiver<usize>,
) -> anyhow::Result<Vec<StreamRec>> {
    let clock = shared.clock;
    let mut out = Vec::new();
    for (k, (sec, off)) in sections.iter().zip(at).enumerate() {
        let scheduled = clock.warm_end + off;
        if !shared.sleep_until(scheduled) {
            break;
        }
        shared.reset_window_peak();
        let live_before = crate::alloc_count::live_bytes() as u64;
        let start = Instant::now();
        let mut reader = ChunkReader::open(&frames, sec.offset, sec.len, chunk_frames)?;
        let mut n = 0u64;
        while let Some(chunk) = reader.next_chunk()? {
            let sent = Instant::now();
            for frame in chunk {
                n += 1;
                shared.bulk_chan.up();
                if tx.send(BulkMsg::Frame { frame, k, sent }).is_err() {
                    return Ok(out);
                }
            }
            if shared.is_failed() {
                return Ok(out);
            }
        }
        if tx.send(BulkMsg::End(k)).is_err() {
            return Ok(out);
        }
        loop {
            match done.recv_timeout(Duration::from_millis(200)) {
                Ok(j) if j == k => break,
                Ok(j) => anyhow::bail!("import {j} completed while {k} streamed"),
                Err(_) if shared.is_failed() => return Ok(out),
                Err(_) => {}
            }
        }
        out.push(StreamRec {
            k,
            scheduled_ns: clock.rel_ns(scheduled),
            start_ns: clock.rel_ns(start),
            end_ns: clock.rel_ns(Instant::now()),
            frames: n,
            live_before,
        });
    }
    Ok(out)
}
