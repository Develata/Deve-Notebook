//! Replay measurements: latency, total time, heap, and correctness against
//! `endContent`.
//!
//! Method (recorded in every artifact):
//!
//! - Pass 1 replays from empty with `apply` only. It owns the latency
//!   distributions of `apply`, the total time, the heap numbers and the
//!   kernel statistics. Per-event samples go into vectors allocated before
//!   the heap baseline is taken, so they never count as replay growth.
//! - Pass 2 replays again on a fresh replica and, on every k-th event, calls
//!   `visible()` right after `apply` and times both. `visible()` copies the
//!   whole document (about 72 bytes per character), so doing it inside pass 1
//!   would inflate the peak heap; pass 2's heap is reported separately.
//! - Only after pass 1's heap is sampled is `visible()` called once, for the
//!   `endContent` comparison.

use crate::alloc_count;
use crate::convert::IdScheme;
use crate::stats::{Percentiles, percentiles, percentiles_where};
use deve_crdt::text::{EgWalkerStats, EgWalkerText, ReferenceText, TextReplica, VisibleChar};
use deve_model::TextEvent;
use serde::{Deserialize, Serialize};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// Heap and process memory at one point of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeapSample {
    /// Live heap bytes from the counting allocator.
    pub live_bytes: u64,
    /// Peak heap bytes since the last peak reset.
    pub peak_bytes: u64,
    /// `VmRSS` in kB (Linux only).
    pub vm_rss_kb: Option<u64>,
    /// `VmHWM` in kB (Linux only): the process-lifetime resident peak.
    pub vm_hwm_kb: Option<u64>,
}

/// Samples the allocator counters and, on Linux, `/proc/self/status`.
pub fn heap_sample() -> HeapSample {
    let (rss, hwm) = proc_status();
    HeapSample {
        live_bytes: alloc_count::live_bytes() as u64,
        peak_bytes: alloc_count::peak_bytes() as u64,
        vm_rss_kb: rss,
        vm_hwm_kb: hwm,
    }
}

fn proc_status() -> (Option<u64>, Option<u64>) {
    if !cfg!(target_os = "linux") {
        return (None, None);
    }
    let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
        return (None, None);
    };
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|r| r.trim().strip_suffix("kB"))
            .and_then(|r| r.trim().parse::<u64>().ok())
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Limits and sampling for a run.
#[derive(Clone, Copy, Debug)]
pub struct ReplayOptions {
    /// Wall-clock cap per replay pass.
    pub cap: Duration,
    /// Pass 2 calls `visible()` on every `visible_every`-th event.
    pub visible_every: usize,
    /// Live-heap growth cap for the reference replay.
    pub mem_cap_bytes: u64,
    /// How event IDs are assigned during conversion.
    pub id_scheme: IdScheme,
}

/// A mirror of [`EgWalkerStats`], which is not `Serialize`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsRecord {
    /// Events applied by the fast path.
    pub fast_path: u64,
    /// Events applied through the internal state.
    pub walked: u64,
    /// Internal-state rebuilds.
    pub rebuilds: u64,
    /// Events replayed during rebuilds.
    pub replayed: u64,
    /// Internal-state discards.
    pub clears: u64,
    /// Retreat calls.
    pub retreats: u64,
    /// Advance calls.
    pub advances: u64,
    /// The `Debug` text of the kernel's own struct.
    pub debug: String,
}

impl From<EgWalkerStats> for StatsRecord {
    fn from(s: EgWalkerStats) -> Self {
        Self {
            fast_path: s.fast_path,
            walked: s.walked,
            rebuilds: s.rebuilds,
            replayed: s.replayed,
            clears: s.clears,
            retreats: s.retreats,
            advances: s.advances,
            debug: format!("{s:?}"),
        }
    }
}

/// Where two texts first differ.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstDiff {
    /// Index (in scalar values) of the first difference.
    pub char_index: u64,
    /// Up to 30 expected characters either side, `Debug`-escaped.
    pub expected_context: String,
    /// The same window of the actual text.
    pub actual_context: String,
}

/// Replayed text against `endContent`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndContentCheck {
    /// Whether the replay completed, so a comparison was possible. When
    /// false, `matched` is null: "not reached".
    pub reached: bool,
    /// Whether the texts are equal.
    pub matched: Option<bool>,
    /// Length of `endContent` in scalar values.
    pub expected_chars: u64,
    /// Length of the replayed text in scalar values.
    pub actual_chars: Option<u64>,
    /// First difference, on a mismatch.
    pub first_diff: Option<FirstDiff>,
    /// On a mismatch of two texts of equal length: how many positions
    /// differ, and the index of the last one.
    #[serde(default)]
    pub differing_positions: Option<u64>,
    /// See `differing_positions`.
    #[serde(default)]
    pub last_diff_index: Option<u64>,
    /// On a mismatch: whether both texts have the same multiset of
    /// characters (a pure ordering difference, e.g. a tie-break).
    pub same_char_multiset: Option<bool>,
    /// On a mismatch: whether `EgWalkerText::without_optimizations()` yields
    /// exactly the same visible sequence as the optimized replay (`None` if
    /// it did not finish under the cap).
    pub unoptimized_agrees: Option<bool>,
}

fn window(chars: &[char], at: usize) -> String {
    let lo = at.saturating_sub(30);
    let hi = (at + 30).min(chars.len());
    format!("{:?}", chars[lo..hi].iter().collect::<String>())
}

/// Compares the visible text with `end_content`. `replay_unoptimized` is
/// called only on a mismatch.
pub fn check_end_content(
    visible: &[VisibleChar],
    end_content: &str,
    unoptimized: impl FnOnce() -> Option<Vec<VisibleChar>>,
) -> EndContentCheck {
    let expected: Vec<char> = end_content.chars().collect();
    let actual: Vec<char> = visible.iter().map(|c| c.value).collect();
    let mut check = EndContentCheck {
        reached: true,
        matched: Some(expected == actual),
        expected_chars: expected.len() as u64,
        actual_chars: Some(actual.len() as u64),
        first_diff: None,
        differing_positions: None,
        last_diff_index: None,
        same_char_multiset: None,
        unoptimized_agrees: None,
    };
    if expected != actual {
        if expected.len() == actual.len() {
            let diffs: Vec<usize> = (0..expected.len())
                .filter(|&i| expected[i] != actual[i])
                .collect();
            check.differing_positions = Some(diffs.len() as u64);
            check.last_diff_index = diffs.last().map(|&i| i as u64);
        }
        let at = expected
            .iter()
            .zip(&actual)
            .position(|(a, b)| a != b)
            .unwrap_or(expected.len().min(actual.len()));
        check.first_diff = Some(FirstDiff {
            char_index: at as u64,
            expected_context: window(&expected, at),
            actual_context: window(&actual, at),
        });
        let (mut e, mut a) = (expected, actual);
        e.sort_unstable();
        a.sort_unstable();
        check.same_char_multiset = Some(e == a);
        check.unoptimized_agrees = unoptimized().map(|u| u == visible);
    }
    check
}

fn not_reached(end_content: &str) -> EndContentCheck {
    EndContentCheck {
        reached: false,
        matched: None,
        expected_chars: end_content.chars().count() as u64,
        actual_chars: None,
        first_diff: None,
        differing_positions: None,
        last_diff_index: None,
        same_char_multiset: None,
        unoptimized_agrees: None,
    }
}

/// Pass 1: `apply` alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApplyPass {
    /// Events in the trace.
    pub events_total: u64,
    /// Events applied before the pass ended.
    pub events_reached: u64,
    /// Whether every event was applied.
    pub completed: bool,
    /// `completed`, `time_cap` or `apply_error: ...`.
    pub stop_reason: String,
    /// The cap that applied, in seconds.
    pub cap_secs: f64,
    /// Wall time from the first to the last applied event, timer and sample
    /// bookkeeping included.
    pub total_replay_ns: u64,
    /// `apply` over all events reached.
    pub apply_all: Option<Percentiles>,
    /// `apply` over local-like events.
    pub apply_local_like: Option<Percentiles>,
    /// `apply` over merge-like events.
    pub apply_merge_like: Option<Percentiles>,
    /// Heap after dropping the parsed trace and allocating sample buffers,
    /// before the first event; the peak was reset here.
    pub baseline: HeapSample,
    /// Heap right after the last applied event (before any `visible()`).
    pub after_replay: HeapSample,
    /// `after_replay.live - baseline.live`: what the replica holds.
    pub replica_live_bytes: u64,
    /// `after_replay.peak - baseline.live`: the growth peak of the replay.
    pub replica_peak_over_baseline_bytes: u64,
    /// Kernel counters after the pass.
    pub kernel_stats: StatsRecord,
    /// The replayed text against `endContent`.
    pub end_content: EndContentCheck,
}

/// Pass 2: `apply` plus `visible()` on sampled events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisiblePass {
    /// `visible()` was called after every k-th event (index `i` with
    /// `i % k == 0`).
    pub sample_every: u64,
    /// The pass replays only the prefix that pass 1 reached; its length.
    pub events_limit: u64,
    /// Events applied before the pass ended.
    pub events_reached: u64,
    /// Whether every event was applied.
    pub completed: bool,
    /// `completed`, `time_cap` or `apply_error: ...`.
    pub stop_reason: String,
    /// `apply` + `visible()` on the sampled events.
    pub apply_plus_visible: Option<Percentiles>,
    /// `visible()` alone on the sampled events.
    pub visible_alone: Option<Percentiles>,
    /// `apply` + `visible()` on sampled local-like events.
    pub apply_plus_visible_local_like: Option<Percentiles>,
    /// `apply` + `visible()` on sampled merge-like events.
    pub apply_plus_visible_merge_like: Option<Percentiles>,
    /// Peak heap growth over this pass's baseline, including the transient
    /// copies `visible()` makes (informational; not used by T3).
    pub peak_over_baseline_bytes: u64,
}

/// Everything measured for `EgWalkerText` on one trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EgWalkerRun {
    /// Pass 1.
    pub apply_pass: ApplyPass,
    /// Pass 2 (absent when pass 1 reached no event).
    pub visible_pass: Option<VisiblePass>,
    /// Mean cost of one `Instant::now()` + `elapsed()` pair, in
    /// nanoseconds; the same pair is inside every per-event sample.
    pub timer_pair_ns: u64,
}

fn timer_pair_ns() -> u64 {
    // The macOS clock ticks every ~41 ns, so a single pair often reads 0;
    // the mean over many pairs is the honest per-pair cost.
    const N: u64 = 1_000_000;
    let start = Instant::now();
    for _ in 0..N {
        let t = Instant::now();
        black_box(t.elapsed());
    }
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX) / N
}

fn elapsed_ns(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// How often the wall clock is checked against the cap, in events.
const CAP_CHECK_MASK: usize = 15;

/// Replays `events` into `EgWalkerText` and measures it (both passes).
///
/// Preconditions: `is_local.len() == events.len()`, `events` in a causal
/// order. The caller should already have dropped the parsed trace, so the
/// baseline is clean.
pub fn run_egwalker(
    events: &[TextEvent],
    is_local: &[bool],
    end_content: &str,
    opts: &ReplayOptions,
) -> EgWalkerRun {
    let n = events.len();
    // Allocated before the baseline: sample storage must not look like
    // replay growth.
    let mut samples: Vec<u64> = Vec::with_capacity(n);
    alloc_count::reset_peak();
    let baseline = heap_sample();

    let mut replica = EgWalkerText::new();
    let mut stop = String::from("completed");
    let start = Instant::now();
    for (i, ev) in events.iter().enumerate() {
        if i & CAP_CHECK_MASK == 0 && start.elapsed() >= opts.cap {
            stop = "time_cap".into();
            break;
        }
        let t = Instant::now();
        let r = replica.apply(ev);
        let dt = elapsed_ns(t);
        if let Err(e) = r {
            stop = format!("apply_error at event {i}: {e}");
            break;
        }
        samples.push(dt);
    }
    let total_replay_ns = elapsed_ns(start);
    let reached = samples.len();
    let after_replay = heap_sample();
    let kernel_stats = StatsRecord::from(replica.stats());
    let completed = reached == n;

    let end_content_check = if completed {
        let visible = replica.visible();
        check_end_content(&visible, end_content, || {
            replay_unoptimized(events, opts.cap)
        })
    } else {
        not_reached(end_content)
    };
    drop(replica);

    let flags = &is_local[..reached];
    let apply_pass = ApplyPass {
        events_total: n as u64,
        events_reached: reached as u64,
        completed,
        stop_reason: stop,
        cap_secs: opts.cap.as_secs_f64(),
        total_replay_ns,
        apply_all: percentiles(&samples),
        apply_local_like: percentiles_where(&samples, flags, true),
        apply_merge_like: percentiles_where(&samples, flags, false),
        replica_live_bytes: after_replay.live_bytes.saturating_sub(baseline.live_bytes),
        replica_peak_over_baseline_bytes: after_replay
            .peak_bytes
            .saturating_sub(baseline.live_bytes),
        baseline,
        after_replay,
        kernel_stats,
        end_content: end_content_check,
    };
    drop(samples);

    let visible_pass = (reached > 0).then(|| run_visible_pass(&events[..reached], is_local, opts));
    EgWalkerRun {
        apply_pass,
        visible_pass,
        timer_pair_ns: timer_pair_ns(),
    }
}

fn run_visible_pass(events: &[TextEvent], is_local: &[bool], opts: &ReplayOptions) -> VisiblePass {
    let k = opts.visible_every.max(1);
    let cap_samples = events.len() / k + 1;
    // Preallocated for the same reason as in pass 1.
    let mut both: Vec<u64> = Vec::with_capacity(cap_samples);
    let mut vis: Vec<u64> = Vec::with_capacity(cap_samples);
    let mut local: Vec<bool> = Vec::with_capacity(cap_samples);
    alloc_count::reset_peak();
    let baseline = alloc_count::live_bytes() as u64;

    let mut replica = EgWalkerText::new();
    let mut stop = String::from("completed");
    let mut applied = 0usize;
    let start = Instant::now();
    for (i, ev) in events.iter().enumerate() {
        if i & CAP_CHECK_MASK == 0 && start.elapsed() >= opts.cap {
            stop = "time_cap".into();
            break;
        }
        let t0 = Instant::now();
        let r = replica.apply(ev);
        if let Err(e) = r {
            stop = format!("apply_error at event {i}: {e}");
            break;
        }
        applied = i + 1;
        if i % k == 0 {
            let t1 = Instant::now();
            let v = replica.visible();
            let t2 = Instant::now();
            black_box(&v);
            both.push(u64::try_from((t2 - t0).as_nanos()).unwrap_or(u64::MAX));
            vis.push(u64::try_from((t2 - t1).as_nanos()).unwrap_or(u64::MAX));
            local.push(is_local[i]);
            // `v` is dropped here, outside the timed region.
        }
    }
    let peak = alloc_count::peak_bytes() as u64;
    VisiblePass {
        sample_every: k as u64,
        events_limit: events.len() as u64,
        events_reached: applied as u64,
        completed: applied == events.len(),
        stop_reason: stop,
        apply_plus_visible: percentiles(&both),
        visible_alone: percentiles(&vis),
        apply_plus_visible_local_like: percentiles_where(&both, &local, true),
        apply_plus_visible_merge_like: percentiles_where(&both, &local, false),
        peak_over_baseline_bytes: peak.saturating_sub(baseline),
    }
}

/// Replays with `EgWalkerText::without_optimizations()`; `None` if the cap
/// hit or an event failed.
fn replay_unoptimized(events: &[TextEvent], cap: Duration) -> Option<Vec<VisibleChar>> {
    let mut r = EgWalkerText::without_optimizations();
    let start = Instant::now();
    for (i, ev) in events.iter().enumerate() {
        if i & CAP_CHECK_MASK == 0 && start.elapsed() >= cap {
            return None;
        }
        r.apply(ev).ok()?;
    }
    Some(r.visible())
}

/// `ReferenceText` replay, compared with `EgWalkerText` on the same prefix.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceRun {
    /// Events in the trace.
    pub events_total: u64,
    /// Events the reference replica applied.
    pub events_reached: u64,
    /// Whether every event was applied.
    pub completed: bool,
    /// `completed`, `time_cap`, `heap_cap` or `apply_error: ...`.
    pub stop_reason: String,
    /// Wall-clock cap, in seconds.
    pub cap_secs: f64,
    /// Live-heap growth cap, in bytes.
    pub mem_cap_bytes: u64,
    /// Time spent applying, in nanoseconds.
    pub elapsed_ns: u64,
    /// Live-heap growth when the replay stopped.
    pub live_over_baseline_bytes: u64,
    /// Peak heap growth.
    pub peak_over_baseline_bytes: u64,
    /// The prefix length on which the two replicas were compared.
    pub compared_events: u64,
    /// `visible()` of both replicas equal (including `CharId` and author)
    /// on that prefix; `None` if nothing was compared.
    pub equal_to_egwalker: Option<bool>,
    /// First differing index of the two visible sequences, if unequal.
    pub first_difference_index: Option<u64>,
    /// With `completed`: the reference text against `endContent`.
    pub end_content: Option<EndContentCheck>,
}

/// Replays `events` into `ReferenceText` under a time cap and a live-heap
/// growth cap, then compares the visible sequence with `EgWalkerText` on the
/// same prefix. The reference keeps a causal closure per event, so memory
/// grows quadratically and the heap cap is expected to bind on real traces.
pub fn run_reference(
    events: &[TextEvent],
    end_content: &str,
    opts: &ReplayOptions,
) -> ReferenceRun {
    alloc_count::reset_peak();
    let baseline = alloc_count::live_bytes() as u64;
    let mut replica = ReferenceText::default();
    let mut stop = String::from("completed");
    let mut reached = 0usize;
    let start = Instant::now();
    for (i, ev) in events.iter().enumerate() {
        if start.elapsed() >= opts.cap {
            stop = "time_cap".into();
            break;
        }
        let live = (alloc_count::live_bytes() as u64).saturating_sub(baseline);
        if live >= opts.mem_cap_bytes {
            stop = "heap_cap".into();
            break;
        }
        if let Err(e) = replica.apply(ev) {
            stop = format!("apply_error at event {i}: {e}");
            break;
        }
        reached = i + 1;
    }
    let elapsed = elapsed_ns(start);
    let live_end = (alloc_count::live_bytes() as u64).saturating_sub(baseline);
    let peak_end = (alloc_count::peak_bytes() as u64).saturating_sub(baseline);
    let ref_visible = replica.visible();
    drop(replica);

    let mut eg = EgWalkerText::new();
    for ev in &events[..reached] {
        eg.apply(ev)
            .expect("EgWalkerText must accept a causal prefix");
    }
    let eg_visible = eg.visible();
    let equal = (reached > 0).then(|| ref_visible == eg_visible);
    let first_diff = (equal == Some(false)).then(|| {
        ref_visible
            .iter()
            .zip(&eg_visible)
            .position(|(a, b)| a != b)
            .unwrap_or(ref_visible.len().min(eg_visible.len())) as u64
    });
    let completed = reached == events.len();
    let end = completed.then(|| check_end_content(&ref_visible, end_content, || None));
    ReferenceRun {
        events_total: events.len() as u64,
        events_reached: reached as u64,
        completed,
        stop_reason: stop,
        cap_secs: opts.cap.as_secs_f64(),
        mem_cap_bytes: opts.mem_cap_bytes,
        elapsed_ns: elapsed,
        live_over_baseline_bytes: live_end,
        peak_over_baseline_bytes: peak_end,
        compared_events: reached as u64,
        equal_to_egwalker: equal,
        first_difference_index: first_diff,
        end_content: end,
    }
}
