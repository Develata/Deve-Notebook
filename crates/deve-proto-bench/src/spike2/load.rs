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
//! - **After a control op** (`Undo`, `Revert`) the client keeps its causal
//!   head: the next op's parents are the control op, or a later sync's
//!   frontier, which covers it. The length after a control op is unknown
//!   without a kernel, so before its next primary op a person waits until
//!   its ops are all resolved and syncs ([`person`]); the op keeps its
//!   scheduled time.
//! - **Stale views** come from the published history ([`super::shared::HotView`]),
//!   which keeps the latest snapshot at or before any time in its window.
//!   Each generator counts the ops whose parents lagged the host's current
//!   frontier and those that merge several heads, so the run's concurrency
//!   is visible.

use super::corpus::gen_text;
use super::frames::ChunkReader;
use super::ids::{self, Repo, Writer};
use super::rng::Rng;
use super::shared::{Class, OpMeta, Shared, Snapshot};
use deve_model::{DocId, Frontier, IntentKey, OpId, Payload};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// A signed frame on its way to a verifier.
pub struct Submit {
    /// The frame.
    pub frame: Vec<u8>,
    #[cfg(feature = "metrics")]
    pub(super) id: OpId,
    #[cfg(feature = "metrics")]
    pub(super) target: deve_model::Target,
    #[cfg(feature = "metrics")]
    pub(super) signer: deve_model::SignerKey,
    #[cfg(feature = "metrics")]
    pub(super) following: Vec<ids::Signed>,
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
    /// The period of the long-branch pattern (the plan: 60 s).
    pub long_branch_every: Duration,
}

/// One generator's counts.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct GenReport {
    /// The client's label.
    pub label: String,
    /// The client's index (people first, then agents).
    pub client: u16,
    /// Each keystroke scheduled in the window: its sequence number (per
    /// client, from 1) and its hot document's index.
    pub window_keys: Vec<(u32, u16)>,
    /// Ops whose parents are not the host's current frontier when the op is
    /// made: the view lagged.
    pub stale_parents: u64,
    /// Ops whose parents merge two or more heads.
    pub multi_head_parents: u64,
    /// Agent blocks whose requested stale version was older than every
    /// kept snapshot.
    pub snapshot_gaps: u64,
    /// Keystrokes that first waited for the host's version to cover the
    /// person's own control op.
    pub cover_waits: u64,
    /// Waits that gave up: the generator stopped there (none is expected).
    pub cover_timeouts: u64,
    /// Why the generator stopped before the end of its schedule, if it did:
    /// its load is incomplete (B6 delta review 10).
    pub incomplete: Option<String>,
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
struct View<H> {
    synced: Arc<Vec<OpId>>,
    synced_len: u32,
    /// The client's causal head since the sync: its last own op, with the
    /// length of the version it ends, or `None` for the length after a
    /// control op (unknown without a kernel). `None` when there is no own op
    /// since the sync.
    head: Option<(H, Option<u32>)>,
}

impl<H: Copy> View<H> {
    fn of(s: &Snapshot) -> Self {
        Self {
            synced: s.frontier.clone(),
            synced_len: s.len,
            head: None,
        }
    }

    /// The parents that keep the client's causal head.
    fn parents(&self) -> Base<H> {
        match self.head {
            Some((id, _)) => Base::Own(id),
            None => Base::Published(self.synced.clone()),
        }
    }

    /// The length of the version [`View::parents`] names, if known.
    fn len(&self) -> Option<u32> {
        match self.head {
            Some((_, len)) => len,
            None => Some(self.synced_len),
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

// A signed sender knows the head immediately. An engine sender can
// refer to an earlier request in the same FIFO until its receipt arrives.
pub(crate) enum Base<H> {
    Own(H),
    Published(Arc<Vec<OpId>>),
    Block(Snapshot),
}

pub(crate) enum Action<H> {
    Op(Payload),
    Redo(H),
}

pub(crate) struct Draft<H> {
    pub hot: usize,
    pub intent: deve_model::IntentId,
    pub base: Base<H>,
    pub action: Action<H>,
    pub class: Class,
    pub scheduled: Instant,
    pub woke: Instant,
    pub seq: u32,
}

pub(crate) fn stamp(
    scheduled: Instant,
    woke: Instant,
    seq: u32,
    class: Class,
    r: &mut GenReport,
) -> OpMeta {
    let client = r.client;
    let now = Instant::now();
    r.sent += 1;
    r.max_send_delay_ns = r
        .max_send_delay_ns
        .max(now.saturating_duration_since(scheduled).as_nanos() as u64);
    OpMeta {
        client,
        seq,
        class,
        scheduled,
        woke,
        sent: now,
        verified: now,
    }
}

pub(crate) trait Sender {
    type Head: Copy;
    const SIGNED: bool;
    // Observe feedback before a draw. Queued successors keep their head.
    fn refresh(&self, _head: Option<Self::Head>) -> bool {
        false
    }
    fn corrected_len(&self, _head: Self::Head) -> Option<u32> {
        None
    }
    fn submit(
        &self,
        ctx: &Ctx,
        w: &Writer,
        draft: Draft<Self::Head>,
        r: &mut GenReport,
    ) -> Option<Self::Head>;
}

impl Sender for SyncSender<Submit> {
    type Head = OpId;
    const SIGNED: bool = true;
    fn submit(&self, ctx: &Ctx, w: &Writer, draft: Draft<OpId>, r: &mut GenReport) -> Option<OpId> {
        let sh = &ctx.shared;
        let parents: Frontier = match &draft.base {
            Base::Published(ids) => ids.iter().copied().collect(),
            Base::Block(s) => s.frontier.iter().copied().collect(),
            Base::Own(id) => [*id].into(),
        };
        if parents.len() > 1 {
            r.multi_head_parents += 1;
        }
        let current = sh.hot[draft.hot]
            .lock()
            .expect("hot view")
            .current
            .frontier
            .clone();
        if !parents.iter().eq(current.iter()) {
            r.stale_parents += 1;
        }
        let Draft {
            hot,
            intent,
            action,
            ..
        } = draft;
        let payload = match action {
            Action::Op(op) => op,
            Action::Redo(id) => Payload::Revert { targets: vec![id] },
        };
        let signed = w.text(&ctx.repo, ctx.hot[hot], intent, parents, payload);
        let meta = stamp(draft.scheduled, draft.woke, draft.seq, draft.class, r);
        // Counted before the send, so a send blocked on a full channel shows in
        // the level.
        sh.interactive_chan.up();
        self.send(Submit {
            frame: signed.frame,
            #[cfg(feature = "metrics")]
            id: signed.id,
            #[cfg(feature = "metrics")]
            target: signed.op.target,
            #[cfg(feature = "metrics")]
            signer: signed.op.signer,
            #[cfg(feature = "metrics")]
            following: Vec::new(),
            meta,
        })
        .ok()?;
        Some(signed.id)
    }
}

/// One event of a person's schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonEv {
    /// A sync tick.
    Sync,
    /// A burst begins (at the previous burst's last event, when its pause
    /// is drawn); `switch`: the person moves to another hot document.
    Burst {
        /// Whether the person switches documents first.
        switch: bool,
    },
    /// Keystroke `k` of burst `burst`.
    Key {
        /// The burst.
        burst: u32,
        /// Its position in the burst.
        k: u32,
    },
    /// The undo of burst `burst`.
    Undo {
        /// The burst.
        burst: u32,
    },
    /// The redo of burst `burst`'s undo.
    Redo {
        /// The burst.
        burst: u32,
    },
}

/// The schedule parameters of a person.
#[derive(Clone, Copy, Debug)]
pub struct PersonSchedule {
    /// Hot documents (a switch needs two).
    pub n_hot: usize,
    /// The end of the window, from the run's start.
    pub end: Duration,
    /// Keystrokes per burst, smallest and largest.
    pub burst_keys: (u64, u64),
    /// The share of bursts undone.
    pub undo_p: f64,
    /// The share of undos redone.
    pub redo_p: f64,
}

/// The whole schedule of person `i` (module docs, "The open-loop
/// schedule"): a pure function of the seed, `i` and `p`, so it can be
/// checked offline (the fixed-seed regression of B6 review 9).
///
/// **Postcondition:** the times, offsets from the run's start, are
/// non-decreasing, and every keystroke, undo and redo is before `p.end`.
/// The draws are those of one stream (`run-person-<i>-time`) in this order:
/// the first switch, sync and burst times; then per burst the switch, its
/// length, each gap with the syncs due before it, the undo and redo
/// decisions and gaps, and the pause.
pub fn person_plan(seed: u64, i: usize, p: &PersonSchedule) -> Vec<(Duration, PersonEv)> {
    let mut rt = Rng::derive(seed, &format!("run-person-{i}-time"));
    let mut out = Vec::new();
    let end = p.end;
    let mut next_switch = dur(rt.uniform(100.0, 140.0));
    let mut next_sync = dur(rt.uniform(0.05, 0.3));
    let mut burst_start = dur(rt.uniform(0.0, 2.0));
    let mut last = Duration::ZERO;
    let mut burst = 0u32;
    let mut syncs_until = |t: Duration, rt: &mut Rng, out: &mut Vec<(Duration, PersonEv)>| {
        while next_sync <= t && next_sync < end {
            out.push((next_sync, PersonEv::Sync));
            next_sync += dur(rt.uniform(0.05, 0.3));
        }
    };
    let (lo, hi) = (
        p.burst_keys.0.max(1),
        p.burst_keys.1.max(p.burst_keys.0.max(1)),
    );
    while burst_start < end {
        let switch = burst_start >= next_switch && p.n_hot > 1;
        if switch {
            next_switch += dur(rt.uniform(100.0, 140.0));
        }
        out.push((last, PersonEv::Burst { switch }));
        let n = rt.range(lo, hi);
        let mut t = burst_start;
        let mut typed = 0;
        for k in 0..n {
            if k > 0 {
                t += dur(rt.exp(0.2));
            }
            if t >= end {
                break;
            }
            syncs_until(t, &mut rt, &mut out);
            out.push((t, PersonEv::Key { burst, k: k as u32 }));
            typed += 1;
        }
        if typed > 0 && rt.chance(p.undo_p) {
            t += dur(rt.exp(0.2));
            if t < end {
                syncs_until(t, &mut rt, &mut out);
                out.push((t, PersonEv::Undo { burst }));
                if rt.chance(p.redo_p) {
                    t += dur(rt.exp(0.2));
                    if t < end {
                        syncs_until(t, &mut rt, &mut out);
                        out.push((t, PersonEv::Redo { burst }));
                    }
                }
            }
        }
        last = t;
        burst_start = t + dur(rt.uniform(2.0, 20.0));
        burst += 1;
    }
    out
}

/// A person: bursts of 20–200 keystrokes at about 5 per second (exponential
/// gaps of mean 200 ms), about 10 % backspaces, then a 2–20 s pause; one
/// intent per burst; 2 % of bursts undone at their end, a quarter of those
/// redone (`Ctx::undo_p`, `Ctx::redo_p`); a move to another hot document
/// about every 2 minutes (every 100–140 s, at a burst start); a sync every
/// 50–300 ms. The schedule is [`person_plan`]; content draws come from a
/// second stream.
///
/// **After a control op** the person keeps its causal head: the next op's
/// parents are the control op (or a later sync's frontier, which covers
/// it). A primary op needs the length of its parent version, unknown after
/// a control op, so the person first waits until its ops are all resolved
/// and syncs to the host's version, which then covers its head; the op
/// keeps its scheduled time, so the wait counts as latency.
pub fn person(ctx: Ctx, i: usize, client: u16, w: Writer, tx: SyncSender<Submit>) -> GenReport {
    person_to(ctx, i, client, w, tx)
}

pub(crate) fn person_to<S: Sender>(ctx: Ctx, i: usize, client: u16, w: Writer, tx: S) -> GenReport {
    let sh = &ctx.shared;
    let clock = sh.clock;
    let plan = person_plan(
        ctx.seed,
        i,
        &PersonSchedule {
            n_hot: ctx.hot.len(),
            end: clock.end - clock.t0,
            burst_keys: ctx.burst_keys,
            undo_p: ctx.undo_p,
            redo_p: ctx.redo_p,
        },
    );
    let mut rc = Rng::derive(ctx.seed, &format!("run-person-{i}-content"));
    let mut r = GenReport {
        label: format!("person-{i}"),
        client,
        ..GenReport::default()
    };
    let n_hot = ctx.hot.len();
    let mut doc = rc.index(n_hot);
    let current = |doc: usize| sh.hot[doc].lock().expect("hot view").current.clone();
    let mut view = View::of(&current(doc));
    let refresh = |view: &mut View<S::Head>, doc| {
        if tx.refresh(view.head.map(|(id, _)| id)) {
            *view = View::of(&current(doc));
        } else if let Some((id, Some(len))) = &mut view.head
            && let Some(corrected) = tx.corrected_len(*id)
        {
            *len = corrected;
        }
    };
    let mut sent = 0u64;
    let mut seq = 0u32;
    let mut cursor: u32 = 0;
    // Set at each burst's start, which precedes its keystrokes; no draw
    // here, so the content stream starts with the first burst's intent.
    let mut intent = deve_model::IntentId([0; 16]);
    let mut undo_of: Option<S::Head> = None;
    let resolved = |sent: u64| sh.resolved[client as usize].load(Ordering::SeqCst) == sent;
    for (off, ev) in plan {
        let t = clock.t0 + off;
        match ev {
            PersonEv::Sync => {
                if !sh.sleep_until(t) {
                    return r;
                }
                if resolved(sent) {
                    view = View::of(&current(doc));
                    cursor = cursor.min(view.synced_len);
                    r.syncs += 1;
                } else {
                    r.syncs_deferred += 1;
                }
            }
            PersonEv::Burst { switch } => {
                if switch {
                    doc = (doc + 1 + rc.index(n_hot - 1)) % n_hot;
                    // Another document: its view is independent of in-flight
                    // ops on the old one.
                    view = View::of(&current(doc));
                    r.switches += 1;
                }
                intent = ids::intent(&mut rc);
                r.bursts += 1;
                cursor = rc.range(0, u64::from(view.len().unwrap_or(0))) as u32;
            }
            PersonEv::Key { .. } => {
                // Registered when the schedule reaches it, before anything
                // is built or sent (B6 delta review 7): a keystroke the
                // generator fails to make is still counted as planned.
                if clock.in_window(t) {
                    r.keystrokes_in_window += 1;
                    if S::SIGNED {
                        r.window_keys.push((seq + 1, doc as u16));
                    }
                }
                if !sh.sleep_until(t) {
                    return r;
                }
                let woke = Instant::now();
                refresh(&mut view, doc);
                if view.len().is_none() {
                    // Wait for the host's version to cover the head (above).
                    r.cover_waits += 1;
                    let give_up = clock.end + Duration::from_secs(60);
                    while !resolved(sent) {
                        if sh.is_failed() {
                            return r;
                        }
                        if S::SIGNED && Instant::now() > give_up {
                            // Dropping the head would make a keystroke
                            // concurrent with the person's own ops: the load
                            // is incomplete, and the person stops.
                            r.cover_timeouts += 1;
                            r.incomplete = Some(format!(
                                "person {i}: its own ops were not resolved within 60 s after the window"
                            ));
                            return r;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    view = View::of(&current(doc));
                }
                let len = view.len().expect("a known length");
                let parents = view.parents();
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
                sent += 1;
                seq += 1;
                r.keystrokes += 1;
                let draft = Draft {
                    hot: doc,
                    intent,
                    base: parents,
                    action: Action::Op(payload),
                    class: Class::Keystroke,
                    scheduled: t,
                    woke,
                    seq,
                };
                let Some(head) = tx.submit(&ctx, &w, draft, &mut r) else {
                    return r;
                };
                view.head = Some((head, Some(new_len)));
            }
            PersonEv::Undo { .. } | PersonEv::Redo { .. } => {
                if !sh.sleep_until(t) {
                    return r;
                }
                let woke = Instant::now();
                refresh(&mut view, doc);
                // The burst's ops are all in the past of the head: the head
                // is its last keystroke, or a later sync that covers it.
                let parents = view.parents();
                let (payload, class) = match (ev, undo_of) {
                    (PersonEv::Redo { .. }, Some(u)) => (Action::Redo(u), Class::Redo),
                    (PersonEv::Redo { .. }, None) => continue,
                    _ => (
                        Action::Op(Payload::Undo {
                            target: IntentKey {
                                author: w.author,
                                intent,
                            },
                        }),
                        Class::Undo,
                    ),
                };
                sent += 1;
                seq += 1;
                let draft = Draft {
                    hot: doc,
                    intent: ids::intent(&mut rc),
                    base: parents,
                    action: payload,
                    class,
                    scheduled: t,
                    woke,
                    seq,
                };
                let Some(head) = tx.submit(&ctx, &w, draft, &mut r) else {
                    return r;
                };
                view.head = Some((head, None));
                if class == Class::Undo {
                    undo_of = Some(head);
                    r.undos += 1;
                } else {
                    undo_of = None;
                    r.redos += 1;
                }
            }
        }
    }
    r
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AgentEv {
    Block,
    Edit,
    Long,
}

impl AgentEv {
    pub(super) fn class(self) -> Class {
        match self {
            Self::Block => Class::AgentBlock,
            Self::Edit => Class::AgentEdit,
            Self::Long => Class::LongBranch,
        }
    }
}

/// Open-loop agent schedule, independent of content, viewer and writer.
pub(super) fn agent_plan(
    seed: u64,
    i: usize,
    n_agents: usize,
    warm_end: Duration,
    end: Duration,
    every: Duration,
) -> Vec<(Duration, AgentEv)> {
    let every = every.max(Duration::from_millis(1));
    let mut rt = Rng::derive(seed, &format!("run-agent-{i}-time"));
    let first = rt.uniform(10.0, 20.0);
    let mut next = dur(rt.uniform(0.0, first));
    let mut events = Vec::new();
    while next < end {
        let gap = rt.uniform(10.0, 20.0);
        events.push((next, AgentEv::Block));
        let mut edits: Vec<_> = (0..rt.range(1, 5))
            .map(|_| next + dur(rt.uniform(0.0, gap)))
            .filter(|&t| t < end)
            .collect();
        edits.sort();
        events.extend(edits.into_iter().map(|t| (t, AgentEv::Edit)));
        next += dur(gap);
    }
    // A coincident long branch preceded the block/edit in B6's merge.
    let mut plan: Vec<_> = (1..)
        .map(|k: u32| (k, warm_end + every * k))
        .take_while(|&(_, t)| t < end)
        .filter(|&(k, _)| (k as usize - 1) % n_agents == i)
        .map(|(_, t)| (t, AgentEv::Long))
        .collect();
    plan.extend(events);
    plan.sort_by_key(|&(t, _)| t);
    plan
}

/// An agent on hot document `i mod n`: a 1–4 KiB block every 10–20 s as
/// one insert, computed against a view 0–10 s stale; 1–5 small edits of
/// 1–20 characters between blocks; and the long-branch pattern: at each
/// `long_branch_every` (the plan: each minute) `k ≥ 1` of the window, agent
/// `(k − 1) mod agents` writes an extra block based on the version recorded
/// at the end of the warm-up.
///
/// **Stale views.** A block's view is the newest published version at or
/// before `t − s` (`HotView::at_or_before`, which keeps the predecessor of
/// its window); when none is that old, the oldest kept is used and the gap
/// is counted.
pub fn agent(
    ctx: Ctx,
    i: usize,
    n_agents: usize,
    client: u16,
    w: Writer,
    tx: SyncSender<Submit>,
) -> GenReport {
    agent_to(ctx, i, n_agents, client, w, tx)
}

pub(crate) fn agent_to<S: Sender>(
    ctx: Ctx,
    i: usize,
    n_agents: usize,
    client: u16,
    w: Writer,
    tx: S,
) -> GenReport {
    let sh = &ctx.shared;
    let clock = sh.clock;
    let mut rc = Rng::derive(ctx.seed, &format!("run-agent-{i}-content"));
    let mut r = GenReport {
        label: format!("agent-{i}"),
        client,
        ..GenReport::default()
    };
    let h = i % ctx.hot.len();
    let mut tip: Option<(S::Head, u32)> = None;
    for (seq, (offset, ev)) in agent_plan(
        ctx.seed,
        i,
        n_agents,
        clock.warm_end - clock.t0,
        clock.end - clock.t0,
        ctx.long_branch_every,
    )
    .into_iter()
    .enumerate()
    {
        let t = clock.t0 + offset;
        if !sh.sleep_until(t) {
            return r;
        }
        let woke = Instant::now();
        if tx.refresh(tip.map(|(id, _)| id)) {
            tip = None;
        } else if let Some((id, len)) = &mut tip
            && let Some(corrected) = tx.corrected_len(*id)
        {
            *len = corrected;
        }
        let (parents, len, class) = match ev {
            AgentEv::Block | AgentEv::Long => {
                let (snap, gap) = {
                    let v = sh.hot[h].lock().expect("hot view");
                    if ev == AgentEv::Long {
                        (v.warm.clone(), false)
                    } else {
                        let stale = dur(rc.uniform(0.0, 10.0)).min(t - clock.t0);
                        v.at_or_before(t - stale)
                    }
                };
                if gap {
                    // The requested stale version is not kept: a newer one
                    // would hide the intended concurrency. The load is
                    // incomplete, and the agent stops.
                    r.snapshot_gaps += 1;
                    let why = format!("agent {i}: no published version at its staleness");
                    if !S::SIGNED {
                        // The engine run stops at once. The older back ends
                        // finish their schedule and report the gap.
                        sh.fail(why.clone());
                    }
                    r.incomplete = Some(why);
                    return r;
                }
                let class = ev.class();
                let len = snap.len;
                (Base::Block(snap), len, class)
            }
            AgentEv::Edit => match tip {
                Some((id, len)) => (Base::Own(id), len, Class::AgentEdit),
                None => {
                    let c = sh.hot[h].lock().expect("hot view").current.clone();
                    (Base::Published(c.frontier), c.len, Class::AgentEdit)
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
        let draft = Draft {
            hot: h,
            intent: ids::intent(&mut rc),
            base: parents,
            action: Action::Op(payload),
            class,
            scheduled: t,
            woke,
            seq: seq as u32 + 1,
        };
        let Some(head) = tx.submit(&ctx, &w, draft, &mut r) else {
            return r;
        };
        match class {
            Class::LongBranch => r.long_branch += 1,
            Class::AgentBlock => {
                r.blocks += 1;
                tip = Some((head, new_len));
            }
            _ => {
                r.edits += 1;
                tip = Some((head, new_len));
            }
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
    /// When the streamer started it: its scheduled time, or later if the
    /// previous import completed later (blocked) or the streamer woke late.
    pub start_ns: u64,
    /// When the writer completed it, stamped by the writer at the
    /// completion point, ns from the run's start.
    pub completed_ns: u64,
    /// When the streamer received that report (a diagnostic: it includes the
    /// streamer's own scheduling delay).
    pub end_ns: u64,
    /// Frames streamed.
    pub frames: u64,
    /// When its first frame was enqueued for the bulk verifier, ns from the
    /// run's start.
    pub first_enqueued_ns: Option<u64>,
    /// Live heap bytes just before it started (after the peak reset).
    pub live_before: u64,
    /// The frame file's `(device, inode)` this import opened.
    pub file_id: Option<(u64, u64)>,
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
    expected_file: Option<(u64, u64)>,
    tx: SyncSender<BulkMsg>,
    done: Receiver<(usize, Instant)>,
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
        // The file the launcher hashed, not another at the same path.
        if expected_file.is_some() && reader.id != expected_file {
            anyhow::bail!(
                "the frame file is {:?}, not the {:?} the launcher verified",
                reader.id,
                expected_file
            );
        }
        let mut n = 0u64;
        let mut first_enqueued = None;
        while let Some(chunk) = reader.next_chunk()? {
            let sent = Instant::now();
            for frame in chunk {
                n += 1;
                shared.bulk_chan.up();
                if tx.send(BulkMsg::Frame { frame, k, sent }).is_err() {
                    if shared.is_failed() {
                        return Ok(out);
                    }
                    anyhow::bail!(
                        "import {k}: the bulk verifier is gone (its receiver disconnected)"
                    );
                }
                if first_enqueued.is_none() {
                    first_enqueued = Some(clock.rel_ns(Instant::now()));
                }
            }
            if shared.is_failed() {
                return Ok(out);
            }
        }
        if tx.send(BulkMsg::End(k)).is_err() {
            if shared.is_failed() {
                return Ok(out);
            }
            anyhow::bail!("import {k}: the bulk verifier is gone (its receiver disconnected)");
        }
        let completed = loop {
            match done.recv_timeout(Duration::from_millis(200)) {
                Ok((j, at)) if j == k => break at,
                Ok((j, _)) => anyhow::bail!("import {j} completed while {k} streamed"),
                Err(_) if shared.is_failed() => return Ok(out),
                Err(RecvTimeoutError::Timeout) => {}
                // The writer's sender is gone (it ended, or panicked)
                // without completing this import: the run fails, no retry
                // (B6 third check 7).
                Err(RecvTimeoutError::Disconnected) => anyhow::bail!(
                    "import {k}: the writer disconnected before reporting its completion"
                ),
            }
        };
        out.push(StreamRec {
            k,
            scheduled_ns: clock.rel_ns(scheduled),
            start_ns: clock.rel_ns(start),
            completed_ns: clock.rel_ns(completed),
            end_ns: clock.rel_ns(Instant::now()),
            frames: n,
            first_enqueued_ns: first_enqueued,
            live_before,
            file_id: reader.id,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[test]
fn signed_schedule_frames() {
    use super::shared::{Clock, HotView};
    use std::sync::{Mutex, mpsc};
    // Fixed publication and no acknowledgements. Stop at the first redo
    // so there is no post-control sync. Run both schedules in the past.
    let seed = 182;
    let t0 = Instant::now() - Duration::from_secs(60);
    let schedule = PersonSchedule {
        n_hot: 1,
        end: Duration::from_secs(60),
        burst_keys: (20, 20),
        undo_p: 1.,
        redo_p: 1.,
    };
    let end = person_plan(seed, 0, &schedule)
        .into_iter()
        .find(|(_, e)| matches!(e, PersonEv::Redo { .. }))
        .unwrap()
        .0
        + Duration::from_nanos(1);
    let mut frames = Vec::new();
    for (i, duration) in [end, Duration::from_secs(25)].into_iter().enumerate() {
        let shared = Arc::new(Shared {
            clock: Clock {
                t0,
                warm_end: t0,
                end: t0 + duration,
            },
            hot: vec![Mutex::new(HotView::new(Snapshot {
                #[cfg(feature = "engine")]
                text: None,
                at: t0,
                frontier: Arc::new(vec![OpId::from_u64(1)]),
                len: 100,
            }))],
            resolved: vec![0.into()],
            failed: false.into(),
            failure: Mutex::default(),
            interactive_chan: Default::default(),
            bulk_chan: Default::default(),
        });
        let ctx = Ctx {
            shared,
            repo: Repo::from_seed(seed),
            hot: vec![deve_model::NodeId([2; 32])],
            seed,
            undo_p: 1.,
            redo_p: 1.,
            burst_keys: schedule.burst_keys,
            long_branch_every: Duration::from_secs(5),
        };
        let writer = super::corpus::client(seed, "fixture", OpId::from_u64(3));
        let (tx, rx) = mpsc::sync_channel(64);
        if i == 0 {
            assert_eq!(person(ctx, 0, 0, writer, tx).redos, 1);
        } else {
            assert!(agent(ctx, 0, 1, 0, writer, tx).blocks > 0);
        }
        for s in rx {
            frames.extend(s.frame);
        }
    }
    assert_eq!(
        crate::b3::sha256::hex(&frames),
        "e92db0897e43106b50888f1debd51738b5121c2bc947878c6dc025babf6a8c2f"
    );
}

/// What the test above leaves out: a sync after a resolution, a move to
/// another document, the wait after a control, and the counters.
#[cfg(test)]
#[test]
fn signed_schedule_counters() {
    use super::shared::{Clock, HotView};
    use std::sync::{Mutex, mpsc};
    let seed = 182;
    let mut schedule = PersonSchedule {
        n_hot: 2,
        end: Duration::from_secs(600),
        burst_keys: (60, 60),
        undo_p: 0.5,
        redo_p: 0.,
    };
    // Stop five keys after the first move, and run it all in the past.
    let mut plan = person_plan(seed, 0, &schedule).into_iter();
    plan.by_ref()
        .find(|(_, e)| matches!(e, PersonEv::Burst { switch: true }))
        .unwrap();
    let last = plan
        .filter(|(_, e)| matches!(e, PersonEv::Key { .. }))
        .nth(4)
        .unwrap();
    schedule.end = last.0 + Duration::from_nanos(1);
    let t0 = Instant::now() - schedule.end;
    // The host resolves the first op that a sync follows, and each undo
    // that the next key waits on. The rest stays unresolved, so no sync
    // depends on the timing.
    let mut sent = 0;
    let mut undone = None;
    let mut synced = None;
    let mut waits = vec![];
    for (_, e) in person_plan(seed, 0, &schedule) {
        match e {
            PersonEv::Sync if sent > 0 => synced = synced.or(Some(sent)),
            PersonEv::Sync => {}
            PersonEv::Burst { switch } => {
                let undo = undone.take();
                waits.extend(undo.filter(|_| !switch));
            }
            PersonEv::Key { .. } => sent += 1,
            PersonEv::Undo { .. } | PersonEv::Redo { .. } => {
                sent += 1;
                undone = Some(sent);
            }
        }
    }
    let snapshot = |frontier, len| Snapshot {
        #[cfg(feature = "engine")]
        text: None,
        at: t0,
        frontier: Arc::new(vec![OpId::from_u64(frontier)]),
        len,
    };
    let mut frames = Vec::new();
    let mut counters = Vec::new();
    for (i, end) in [schedule.end, Duration::from_secs(25)]
        .into_iter()
        .enumerate()
    {
        let shared = Arc::new(Shared {
            clock: Clock {
                t0,
                warm_end: t0,
                end: t0 + end,
            },
            hot: vec![
                Mutex::new(HotView::new(snapshot(1, 100))),
                Mutex::new(HotView::new(snapshot(2, 50))),
            ],
            resolved: vec![synced.unwrap().into()],
            failed: false.into(),
            failure: Mutex::default(),
            interactive_chan: Default::default(),
            bulk_chan: Default::default(),
        });
        let ctx = Ctx {
            shared: shared.clone(),
            repo: Repo::from_seed(seed),
            hot: vec![deve_model::NodeId([2; 32]), deve_model::NodeId([4; 32])],
            seed,
            undo_p: schedule.undo_p,
            redo_p: schedule.redo_p,
            burst_keys: schedule.burst_keys,
            long_branch_every: Duration::from_secs(5),
        };
        let writer = super::corpus::client(seed, "fixture", OpId::from_u64(3));
        let (tx, rx) = mpsc::sync_channel(64);
        let generator = std::thread::spawn(move || {
            if i == 0 {
                person(ctx, 0, 0, writer, tx)
            } else {
                agent(ctx, 0, 1, 0, writer, tx)
            }
        });
        let mut n = 0;
        for s in rx {
            frames.extend(s.frame);
            n += 1;
            if i == 0 && waits.contains(&n) {
                // The syncs before the wait must find the undo in flight.
                std::thread::sleep(Duration::from_millis(500));
                for (j, hot) in shared.hot.iter().enumerate() {
                    let s = snapshot(10 * n + j as u64, 200 + n as u32);
                    hot.lock().unwrap().publish(s, t0);
                }
                shared.resolved[0].store(n, Ordering::SeqCst);
            }
        }
        let r = generator.join().unwrap();
        assert_eq!(r.incomplete, None);
        counters.push([
            r.sent,
            r.keystrokes,
            r.keystrokes_in_window,
            r.window_keys.len() as u64,
            r.bursts,
            r.undos,
            r.redos,
            r.syncs,
            r.syncs_deferred,
            r.switches,
            r.cover_waits,
            r.blocks,
            r.edits,
            r.long_branch,
            r.stale_parents,
            r.multi_head_parents,
        ]);
    }
    let [person, agent] = counters[..] else {
        unreachable!()
    };
    assert!(person[7] > 0 && person[8] > 0 && person[9] == 1);
    assert!(person[10] > 0 && person[10] == waits.len() as u64);
    assert!(agent[11] > 0 && agent[12] > 0 && agent[13] > 0);
    assert_eq!(
        person,
        [308, 305, 305, 305, 6, 3, 0, 3, 589, 1, 2, 0, 0, 0, 303, 0]
    );
    assert_eq!(agent, [9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 3, 4, 3, 0]);
    assert_eq!(
        crate::b3::sha256::hex(&frames),
        "ac8273e2923380b2fd89b0ddccbb7eff7be631b24f2684d9a84fedf712f64411"
    );
}
