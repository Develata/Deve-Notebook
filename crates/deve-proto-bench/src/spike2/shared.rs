//! What the threads of `spike2-run` share: op metadata, the hosts' views
//! of the hot documents, the writer's two queues, and the clock.

use super::validate::Verified;
use deve_model::OpId;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The group an op belongs to (`docs/work/1b-b6.md`, "Gates").
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Class {
    /// A person keystroke: a one-character insert or delete.
    Keystroke,
    /// A person's `Undo` of a burst.
    Undo,
    /// A person's redo: a `Revert` of its undo.
    Redo,
    /// An agent block (1–4 KiB, one insert).
    AgentBlock,
    /// An agent block based on the version recorded at the end of the
    /// warm-up (the long-branch pattern).
    LongBranch,
    /// An agent's small edit.
    AgentEdit,
    /// An op of import `k`.
    Import(usize),
}

/// What travels with an op from its generator to the writer's decision.
#[derive(Clone, Copy, Debug)]
pub struct OpMeta {
    /// The client (people first, then agents); `u16::MAX` for an import.
    pub client: u16,
    /// The op's sequence number in its client, from 1 (0 for an import).
    pub seq: u32,
    /// The group.
    pub class: Class,
    /// The open-loop schedule's time for this op (latency starts here).
    pub scheduled: Instant,
    /// When the generator woke for it (the OS's share of a late send).
    pub woke: Instant,
    /// When the generator handed the signed frame to its verifier.
    pub sent: Instant,
    /// When the verifier finished stages 1–4 and 6.
    pub verified: Instant,
}

/// A committed version of a hot document, as the host publishes it after
/// materializing: its frontier and visible length at time `at`.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Shared viewer text for whole drafts in the engine workload only.
    #[cfg(feature = "engine")]
    pub text: Option<ropey::Rope>,
    /// When it was published.
    pub at: Instant,
    /// The frontier.
    pub frontier: Arc<Vec<OpId>>,
    /// Visible characters.
    pub len: u32,
}

/// The host's published versions of one hot document.
///
/// **Invariant:** `current` is the newest snapshot; `history` holds every
/// snapshot of the last [`HISTORY`], plus the newest one older than that
/// (the window's predecessor), ascending by `at`, and is never empty; `warm` is the newest snapshot published at or before the end
/// of the warm-up (the initial one if none was).
#[derive(Debug)]
pub struct HotView {
    /// The newest snapshot.
    pub current: Snapshot,
    /// Recent snapshots, ascending.
    pub history: VecDeque<Snapshot>,
    /// The version at the end of the warm-up.
    pub warm: Snapshot,
}

/// How long [`HotView::history`] reaches back: past the agents' largest
/// staleness, 10 s.
pub const HISTORY: Duration = Duration::from_secs(12);

impl HotView {
    /// A view whose only snapshot is `s`.
    pub fn new(s: Snapshot) -> Self {
        Self {
            current: s.clone(),
            history: VecDeque::from([s.clone()]),
            warm: s,
        }
    }

    /// Publishes `s` (newer than every published one); `warm_end` is the
    /// end of the warm-up.
    pub fn publish(&mut self, s: Snapshot, warm_end: Instant) {
        if s.at <= warm_end {
            self.warm = s.clone();
        }
        self.history.push_back(s.clone());
        // Keep the predecessor of the window: drop the oldest only while the
        // next one is itself older than the window, so a lookup at any time
        // in the window finds the version current then (B6 review 10).
        while self.history.len() > 1 && self.history[1].at + HISTORY <= s.at {
            self.history.pop_front();
        }
        self.current = s;
    }

    /// The newest snapshot published at or before `t`, and whether there is
    /// a gap: `true` when every kept snapshot is newer than `t`, in which
    /// case the oldest kept one is returned.
    pub fn at_or_before(&self, t: Instant) -> (Snapshot, bool) {
        match self.history.iter().rev().find(|s| s.at <= t) {
            Some(s) => (s.clone(), false),
            None => (self.history[0].clone(), true),
        }
    }
}

/// The run's clock: its start, the end of the warm-up, and the end.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    /// The start of the run (after the hot replicas are loaded).
    pub t0: Instant,
    /// The end of the warm-up and the start of the measurement window.
    pub warm_end: Instant,
    /// The end of the measurement window.
    pub end: Instant,
}

impl Clock {
    /// Whether `t` is in the measurement window `[warm_end, end)`.
    pub fn in_window(&self, t: Instant) -> bool {
        t >= self.warm_end && t < self.end
    }

    /// Nanoseconds from the start to `t`.
    pub fn rel_ns(&self, t: Instant) -> u64 {
        t.saturating_duration_since(self.t0).as_nanos() as u64
    }
}

/// State shared by every thread.
pub struct Shared {
    /// The clock.
    pub clock: Clock,
    /// One view per hot document, in setup order.
    pub hot: Vec<Mutex<HotView>>,
    /// Per client: ops resolved (admitted, rejected, a duplicate, or a
    /// refused copy). A client compares it with its own sent count to know
    /// whether an op is in flight.
    pub resolved: Vec<AtomicU64>,
    /// Set when a thread fails: every loop stops.
    pub failed: AtomicBool,
    /// The failure, for the artifact.
    pub failure: Mutex<Option<String>>,
    /// The generators' channel: frames sent and not yet received (a blocked
    /// send counts), and its high-water mark.
    pub interactive_chan: Level,
    /// The streamer's channel, likewise.
    pub bulk_chan: Level,
}

impl Shared {
    /// Records a failure and stops the run.
    pub fn fail(&self, why: String) {
        let mut f = self.failure.lock().expect("failure lock");
        if f.is_none() {
            *f = Some(why);
        }
        self.failed.store(true, Ordering::SeqCst);
    }

    /// Whether the run is stopping because of a failure.
    pub fn is_failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }

    /// Starts a new allocator peak window (an import's merge peak). The
    /// whole-run peak is `alloc_count::run_peak_bytes`, which the allocator
    /// updates on every allocation and no window reset touches.
    pub fn reset_window_peak(&self) {
        crate::alloc_count::reset_peak();
    }

    /// Sleeps until `t`, waking early only to notice a failure. Returns
    /// `false` if the run failed.
    ///
    /// The OS may oversleep by milliseconds (timer coalescing; measured
    /// 1.4 ms at the median on macOS for a plain sleep), which would show as
    /// host latency in the open-loop measurement. So it sleeps in short
    /// steps, and spends the last [`SPIN`] before `t` yielding.
    pub fn sleep_until(&self, t: Instant) -> bool {
        loop {
            if self.is_failed() {
                return false;
            }
            let now = Instant::now();
            if now >= t {
                return true;
            }
            let left = t - now;
            if left > SPIN {
                // Half the remaining time, at most 10 ms: the OS's slack grows
                // with the requested duration, so long sleeps overshoot.
                std::thread::sleep((left / 2).min(Duration::from_millis(10)));
            } else {
                std::thread::yield_now();
            }
        }
    }
}

/// How long before a scheduled time a generator stops sleeping and yields.
pub const SPIN: Duration = Duration::from_millis(2);

/// A queue level and its high-water mark.
#[derive(Debug, Default)]
pub struct Level {
    now: AtomicU64,
    max: AtomicU64,
}

impl Level {
    /// One more item.
    pub fn up(&self) {
        self.add(1);
    }

    /// One fewer.
    pub fn down(&self) {
        self.sub(1);
    }

    /// `n` more.
    pub fn add(&self, n: u64) {
        let now = self.now.fetch_add(n, Ordering::SeqCst) + n;
        self.max.fetch_max(now, Ordering::SeqCst);
    }

    /// `n` fewer.
    pub fn sub(&self, n: u64) {
        self.now.fetch_sub(n, Ordering::SeqCst);
    }

    /// The present level.
    pub fn now(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    /// The high-water mark.
    pub fn high_water(&self) -> u64 {
        self.max.load(Ordering::SeqCst)
    }
}

/// An item of the writer's queues.
///
/// Nearly every item is an op, so the size of the rare marker variant
/// does not matter; boxing the op would add an allocation per op.
#[allow(clippy::large_enum_variant)]
pub enum Item {
    /// A verified op.
    Op(Verified<OpMeta>),
    /// One generator request, to be verified by production settlement.
    #[cfg(feature = "metrics")]
    Entry(super::load::Submit),
    /// One peer frame, to be verified by production delivery.
    #[cfg(feature = "metrics")]
    Peer(Vec<u8>, OpMeta),
    /// The end of import `k`: every op of it is ahead in the bulk queue.
    ImportEnd(usize),
}

/// The writer's two FIFO queues. Both are bounded: a full queue blocks its
/// verifier, which blocks its channel's producers, so a slow writer shows as
/// generator lateness, which counts against the host (open loop), and the
/// import streamer is throttled instead of buffering a trace.
pub struct Queues<I = Item> {
    inner: Mutex<QInner<I>>,
    /// Signalled when an item arrives or a producer closes.
    ready: Condvar,
    /// Signalled when bulk space frees.
    space: Condvar,
    interactive_cap: usize,
    bulk_cap: usize,
}

/// The queues' contents.
pub struct QInner<I = Item> {
    /// Interactive ops (people and agents).
    pub interactive: VecDeque<I>,
    /// Bulk items (imports).
    pub bulk: VecDeque<Item>,
    /// The interactive producer is done.
    pub interactive_closed: bool,
    /// The bulk producer is done.
    pub bulk_closed: bool,
    /// The interactive queue's high-water mark.
    pub interactive_max: usize,
    /// The bulk queue's high-water mark.
    pub bulk_max: usize,
}

impl<I> Queues<I> {
    /// Empty queues with capacities of `interactive_cap` and `bulk_cap`
    /// items.
    pub fn new(interactive_cap: usize, bulk_cap: usize) -> Self {
        Self {
            inner: Mutex::new(QInner {
                interactive: VecDeque::new(),
                bulk: VecDeque::new(),
                interactive_closed: false,
                bulk_closed: false,
                interactive_max: 0,
                bulk_max: 0,
            }),
            ready: Condvar::new(),
            space: Condvar::new(),
            interactive_cap,
            bulk_cap,
        }
    }

    /// Appends an interactive item, waiting while the queue is full.
    /// Returns `false` if `shared` failed meanwhile.
    pub fn push_interactive(&self, item: I, shared: &Shared) -> bool {
        self.push(false, shared, |q| {
            q.interactive.push_back(item);
            q.interactive_max = q.interactive_max.max(q.interactive.len());
        })
    }

    /// Appends a bulk item, waiting while the queue is full. Returns `false`
    /// if `shared` failed meanwhile.
    pub fn push_bulk(&self, item: Item, shared: &Shared) -> bool {
        self.push(true, shared, |q| {
            q.bulk.push_back(item);
            q.bulk_max = q.bulk_max.max(q.bulk.len());
        })
    }

    fn push(&self, bulk: bool, shared: &Shared, put: impl FnOnce(&mut QInner<I>)) -> bool {
        let cap = if bulk {
            self.bulk_cap
        } else {
            self.interactive_cap
        };
        let mut q = self.inner.lock().expect("queue lock");
        loop {
            // The failure first: once the run failed, nothing is queued,
            // full queue or not (B6 fifth check 4).
            if shared.is_failed() {
                return false;
            }
            let len = if bulk {
                q.bulk.len()
            } else {
                q.interactive.len()
            };
            if len < cap {
                break;
            }
            q = self
                .space
                .wait_timeout(q, Duration::from_millis(100))
                .expect("queue lock")
                .0;
        }
        put(&mut q);
        drop(q);
        self.ready.notify_one();
        true
    }

    /// Wakes every waiter (B6 fourth check 3): producers waiting for space
    /// re-check the run's failure, the writer re-checks its queues.
    pub fn wake_all(&self) {
        self.ready.notify_all();
        self.space.notify_all();
    }

    /// Marks a producer done.
    pub fn close(&self, bulk: bool) {
        let mut q = self.inner.lock().expect("queue lock");
        if bulk {
            q.bulk_closed = true;
        } else {
            q.interactive_closed = true;
        }
        drop(q);
        self.ready.notify_all();
    }

    /// Runs `f` on the locked contents.
    pub fn with<R>(&self, f: impl FnOnce(&mut QInner<I>) -> R) -> R {
        let r = f(&mut self.inner.lock().expect("queue lock"));
        self.space.notify_all();
        r
    }

    /// Waits until an item is queued or both producers are done, or 100 ms
    /// pass. Returns `false` once both are closed and empty.
    pub fn wait(&self) -> bool {
        let q = self.inner.lock().expect("queue lock");
        if !q.interactive.is_empty() || !q.bulk.is_empty() {
            return true;
        }
        if q.interactive_closed && q.bulk_closed {
            return false;
        }
        let q = self
            .ready
            .wait_timeout(q, Duration::from_millis(100))
            .expect("queue lock")
            .0;
        !(q.interactive.is_empty() && q.bulk.is_empty() && q.interactive_closed && q.bulk_closed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn snap(t0: Instant, s: u64) -> Snapshot {
        Snapshot {
            #[cfg(feature = "engine")]
            text: None,
            at: t0 + Duration::from_secs(s),
            frontier: Arc::new(Vec::new()),
            len: s as u32,
        }
    }

    #[test]
    fn a_stale_lookup_finds_the_version_current_then() {
        let t0 = Instant::now();
        let mut v = HotView::new(snap(t0, 0));
        v.publish(snap(t0, 1), t0);
        // The next publication is 19 s later: the one at 1 s is older than
        // the window, but it is the window's predecessor and stays.
        v.publish(snap(t0, 20), t0);
        let (s, gap) = v.at_or_before(t0 + Duration::from_secs(15));
        assert_eq!((s.len, gap), (1, false), "the version current at 15 s");
        let (s, gap) = v.at_or_before(t0 + Duration::from_secs(20));
        assert_eq!((s.len, gap), (20, false));
        v.publish(snap(t0, 40), t0);
        let (s, gap) = v.at_or_before(t0 + Duration::from_secs(10));
        assert_eq!((s.len, gap), (20, true), "older than every kept one: a gap");
    }
}
