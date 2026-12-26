//! Frozen whole-draft diff for doc.edit v1 (P5-6, Text 6b).

#[cfg(feature = "testkit")]
use crate::Point;
use std::ops::Range;

// Until the store-side intake is connected, only the comparisons call this.
#[allow(dead_code)]
pub(crate) mod lines;
mod path;

/// Search limits belonging to a version of `doc.edit`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiffLimits {
    d_max: u32,
    w_max: u64,
}

impl DiffLimits {
    /// The signed whole-text algorithm at method version 1 (S2 §2.2).
    /// Changing either threshold changes which scalar identities survive.
    pub const V1: Self = Self {
        d_max: 10_000,
        w_max: 10_000_000,
    };

    /// Read the product thresholds for the P5 rerun without a second source.
    #[cfg(feature = "testkit")]
    pub const fn thresholds(self) -> (u32, u64) {
        (self.d_max, self.w_max)
    }

    /// Inject both thresholds for differential tests.
    #[cfg(feature = "testkit")]
    pub fn for_tests(d_max: u32, w_max: u64) -> Self {
        Self { d_max, w_max }
    }
}

#[cfg(feature = "testkit")]
thread_local! {
    static CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Calls of [`diff_v1`] on this thread, so a test can show that a path runs
/// no diff (`engine_whole_before_v1`).
#[cfg(feature = "testkit")]
pub fn calls_on_this_thread() -> u64 {
    CALLS.with(|n| n.get())
}

/// Why the search stopped or was bypassed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopReason {
    /// Both middles are empty.
    Equal,
    /// Pure insertion or deletion.
    OneSided,
    /// The length difference alone exceeds the distance limit.
    Precheck,
    /// The next round exceeds the distance limit.
    DMax,
    /// The next unit exceeds the work limit.
    WMax,
    /// The search reached the end of both middles.
    Myers,
}

/// A splice in Unicode scalar coordinates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hunk {
    /// Start in the base.
    pub pos: u32,
    /// Number of base scalars removed.
    pub del: u32,
    /// Half-open insertion range in the draft, including after sliding.
    pub ins: Range<u32>,
}

/// The observable decisions of v1 before sliding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trace {
    /// Outcome of trimming, pre-check and search.
    pub reason: StopReason,
    /// Indel distance, only for a completed search.
    pub d: Option<u32>,
    /// Stopping round, only for DMax and WMax.
    pub d_stop: Option<u32>,
    /// Stopping diagonal, only for WMax.
    pub k_stop: Option<i64>,
    /// Visited diagonals plus matched snake steps.
    pub w: u64,
    /// Hunks before sliding.
    pub raw: Vec<Hunk>,
}

/// The final splices and the evidence needed to compare them to the reference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffResult {
    /// Leftmost placements in base order.
    pub hunks: Vec<Hunk>,
    /// Inclusive base start ranges, one per hunk. Only a mutant returns None.
    pub ranges: Vec<Option<(u32, u32)>>,
    /// Search outcome and pre-slide splices.
    pub trace: Trace,
}

/// An internal invariant failed while computing or replaying the diff.
#[derive(Debug, thiserror::Error)]
#[error("DiffDefect: {0}")]
pub struct DiffDefect(pub(crate) &'static str);

/// Forward access to the base view's visible text.
#[cfg_attr(
    feature = "testkit",
    expect(
        clippy::len_without_is_empty,
        reason = "fixed two-method view interface"
    )
)]
pub trait BaseText {
    /// Length in Unicode scalars.
    fn len(&self) -> u32;
    /// All scalars starting at this scalar offset, which may equal the length.
    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_;
}

impl BaseText for str {
    fn len(&self) -> u32 {
        // Trim rejects any extra scalars beyond this coordinate range.
        self.chars().count().try_into().unwrap_or(u32::MAX)
    }

    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self.chars().skip(start as usize)
    }
}

#[cfg(feature = "testkit")]
impl BaseText for [char] {
    fn len(&self) -> u32 {
        self.len().try_into().unwrap_or(u32::MAX)
    }

    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self[start as usize..].iter().copied()
    }
}

/// Trim prefix first. The trailing run of equal pairs in the remaining
/// aligned tails is the longest suffix that does not overlap that prefix.
fn trim<B: BaseText + ?Sized>(
    base: &B,
    draft: &str,
    n: u32,
    m: u32,
) -> Result<(u32, u32), DiffDefect> {
    let p = base
        .scalars_from(0)
        .take(n.min(m) as usize)
        .zip(draft.chars())
        .take_while(|(x, y)| x == y)
        .count() as u32;
    let r = n.min(m) - p;
    // Only p is known to exist. A stale length could make a direct seek
    // to n - r index past the last run, so skip the excess in the iterator.
    let mut tail = base.scalars_from(p).skip((n - p - r) as usize);
    let mut s = 0;
    for y in draft.scalars_from(m - r) {
        let x = tail.next().ok_or(DiffDefect("short base tail"))?;
        s = if x == y { s + 1 } else { 0 };
    }
    if tail.next().is_some() {
        return Err(DiffDefect("long base tail"));
    }
    Ok((p, s))
}

/// Compute the v1 splices, including the slide on every fallback.
///
/// Time O(N + M + W_max). Only nonempty middles passing the length check
/// are collected (4 bytes per scalar). W <= W_max. Round buffers hold at
/// most min((D_max+1)(D_max+2)/2, W_max) four-byte values, plus one lo,
/// pointer and length per round (that vector grows by doubling, so O(D)
/// words at most). Backtracking uses O(D) output space.
/// Sliding and replay stream the inputs and never copy a window.
pub fn diff_v1<B: BaseText + ?Sized>(
    base: &B,
    draft: &str,
    limits: DiffLimits,
) -> Result<DiffResult, DiffDefect> {
    #[cfg(feature = "testkit")]
    crate::HookCounts::record_diff();
    #[cfg(feature = "testkit")]
    CALLS.with(|n| n.set(n.get() + 1));
    #[cfg(feature = "testkit")]
    let trim_phase = Point::DiffTrimBegin.enter();
    let n = base.len();
    let m = u32::try_from(draft.chars().count()).map_err(|_| DiffDefect("draft exceeds u32"))?;
    let (p, s) = trim(base, draft, n, m)?;
    #[cfg(feature = "testkit")]
    drop(trim_phase);
    let (na, nb) = (n - p - s, m - p - s);
    let mut trace = Trace {
        reason: StopReason::Equal,
        d: None,
        d_stop: None,
        k_stop: None,
        w: 0,
        raw: Vec::new(),
    };
    if na == 0 && nb == 0 {
        return Ok(DiffResult {
            hunks: vec![],
            ranges: vec![],
            trace,
        });
    }
    trace.reason = if na == 0 || nb == 0 {
        StopReason::OneSided
    } else if na.abs_diff(nb) > limits.d_max {
        StopReason::Precheck
    } else {
        #[cfg(feature = "testkit")]
        let middles = Point::DiffMiddlesBegin.enter();
        let mut a = Vec::with_capacity(na as usize);
        let mut b = Vec::with_capacity(nb as usize);
        a.extend(base.scalars_from(p).take(na as usize));
        if a.len() != na as usize {
            return Err(DiffDefect("short base middle"));
        }
        b.extend(draft.scalars_from(p).take(nb as usize));
        #[cfg(feature = "testkit")]
        drop(middles);
        search::<false>(na, nb, p, limits, &mut trace, |x, y, cap| {
            a[x as usize..]
                .iter()
                .zip(&b[y as usize..])
                .take(cap as usize)
                .take_while(|(l, r)| l == r)
                .count() as u32
        })?
    };
    if trace.reason != StopReason::Myers {
        trace.raw.push(Hunk {
            pos: p,
            del: na,
            ins: p..m - s,
        });
    }
    let (hunks, ranges) = slide(base, draft, n, &trace.raw)?;
    check_replay(base, draft, hunks.iter().cloned())?;
    Ok(DiffResult {
        hunks,
        ranges,
        trace,
    })
}

/// Values at lo, lo+2, ... in one completed round.
struct Round {
    lo: i64,
    values: Box<[u32]>,
}

// For k > 0 a point has x >= k >= 1. For k <= 0, x = u32::MAX forces
// k = 0, y = m and x = n: the end point, never read as a predecessor.
fn no_point(k: i64) -> u32 {
    if k > 0 { 0 } else { u32::MAX }
}

struct Move {
    prev_x: u32,
    prev_k: i64,
    x: u32,
}

impl Round {
    /// The same predecessor choice drives both search and backtrack. Only
    /// the preceding round is visible, so +/-d have at most one predecessor.
    fn step(&self, k: i64, n: u32, m: u32) -> Option<Move> {
        let point = |diag: i64| {
            // k +/- 1 has the previous round's parity. A negative offset
            // or an index beyond this slice means an out-of-range diagonal.
            let i = usize::try_from((diag - self.lo) / 2).ok()?;
            self.values.get(i).copied().filter(|&x| x != no_point(diag))
        };
        let right = point(k - 1).filter(|&x| x < n);
        let down = point(k + 1).filter(|&x| i64::from(x) - (k + 1) < i64::from(m));
        if let Some(xd) = down
            && right.is_none_or(|xr| xr < xd)
        {
            Some(Move {
                prev_x: xd,
                prev_k: k + 1,
                x: xd,
            })
        } else {
            right.map(|xr| Move {
                prev_x: xr,
                prev_k: k - 1,
                x: xr + 1,
            })
        }
    }
}

impl Trace {
    /// Charge before the probe (even with no point) and before each snake step.
    fn unit(&mut self, limit: u64, d: u32, k: i64) -> bool {
        if self.w == limit {
            self.d_stop = Some(d);
            self.k_stop = Some(k);
            return false;
        }
        self.w += 1;
        true
    }
}

/// The grid and predecessor choice belong to both methods. The folder can
/// spend more than W_max in one gap, so it saves only the direction bits.
/// Match at most `cap` consecutive items starting at (x, y).
fn search<const PACKED: bool>(
    n: u32,
    m: u32,
    p: u32,
    limits: DiffLimits,
    trace: &mut Trace,
    snake: impl Fn(u32, u32, u32) -> u32,
) -> Result<StopReason, DiffDefect> {
    // Slice lengths came from the u32 middle lengths. All k and k +/- 1
    // are within +/- (u32::MAX + 1), so signed differences fit i64.
    #[cfg(feature = "testkit")]
    let search_phase = Point::DiffSearchBegin.enter();
    let mut path = path::Path::default();
    let mut rounds: Vec<Round> = Vec::new();
    for d in 0..=u32::MAX {
        if d > limits.d_max {
            trace.d_stop = Some(d);
            #[cfg(feature = "testkit")]
            drop(rounds);
            return Ok(StopReason::DMax);
        }
        let radius = i64::from(d);
        let mut lo = -radius.min(i64::from(m));
        lo += (lo + radius) % 2;
        let hi = radius.min(i64::from(n));
        // Each push costs at least one unit. Even the last partial round
        // fits the remaining budget and never grows its buffer.
        let width = ((hi - lo) / 2 + 1) as u64;
        let capacity = usize::try_from(width.min(limits.w_max - trace.w))
            .map_err(|_| DiffDefect("round width exceeds usize"))?;
        let mut values = Vec::with_capacity(capacity);
        if PACKED {
            path.begin(lo, capacity);
        }
        for k in (lo..=hi).step_by(2) {
            if !trace.unit(limits.w_max, d, k) {
                #[cfg(feature = "testkit")]
                drop(rounds);
                return Ok(StopReason::WMax);
            }
            let mut x = if let Some(prev) = rounds.last() {
                let Some(mv) = prev.step(k, n, m) else {
                    values.push(no_point(k));
                    continue;
                };
                if PACKED && mv.prev_k > k {
                    path.down(k);
                }
                mv.x
            } else {
                0
            };
            // Every usable predecessor stays in the grid, hence 0 <= x-k <= m.
            let y = (i64::from(x) - k) as u32;
            // Inspect at most one matching item beyond the remaining work.
            // That item, like a failed charge in unit(), is not counted.
            let remaining = limits.w_max - trace.w;
            let cap = remaining.saturating_add(1).min(u64::from(u32::MAX)) as u32;
            let same = snake(x, y, cap);
            if u64::from(same) > remaining {
                trace.w = limits.w_max;
                trace.d_stop = Some(d);
                trace.k_stop = Some(k);
                return Ok(StopReason::WMax);
            }
            trace.w += u64::from(same);
            x += same;
            values.push(x);
            if x == n && y + same == m {
                trace.d = Some(d);
                trace.raw = if PACKED {
                    path.replay(k, &snake)
                } else {
                    backtrack(&rounds, p, n, m)?
                };
                #[cfg(feature = "testkit")]
                {
                    drop(values);
                    drop(rounds);
                    drop(search_phase);
                }
                return Ok(StopReason::Myers);
            }
        }
        if PACKED {
            rounds.clear();
        }
        rounds.push(Round {
            lo,
            values: values.into_boxed_slice(),
        });
    }
    Err(DiffDefect("search exhausted u32 rounds"))
}

/// Walk backwards over edits, skipping each whole snake at once. A nonempty
/// snake separates runs. Otherwise extend the current hunk toward the origin.
fn backtrack(rounds: &[Round], p: u32, n: u32, m: u32) -> Result<Vec<Hunk>, DiffDefect> {
    #[cfg(feature = "testkit")]
    let _phase = Point::DiffBacktrackBegin.enter();
    let mut raw: Vec<Hunk> = Vec::new();
    let (mut x, mut k) = (n, i64::from(n) - i64::from(m));
    for prev in rounds.iter().rev() {
        let mv = prev
            .step(k, n, m)
            .ok_or(DiffDefect("stored point has no predecessor"))?;
        // Both endpoints are in-grid, so y fits u32 and adding the trimmed
        // prefix to either coordinate stays within its original text.
        let y = (i64::from(mv.x) - k) as u32;
        let prev_y = (i64::from(mv.prev_x) - mv.prev_k) as u32;
        if x == mv.x
            && let Some(h) = raw.last_mut()
        {
            h.pos = p + mv.prev_x;
            h.del += mv.x - mv.prev_x;
            h.ins.start = p + prev_y;
        } else {
            raw.push(Hunk {
                pos: p + mv.prev_x,
                del: mv.x - mv.prev_x,
                ins: p + prev_y..p + y,
            });
        }
        (x, k) = (mv.prev_x, mv.prev_k);
    }
    raw.reverse();
    Ok(raw)
}

/// Monotone scalar windows. Track actual consumption because a prefix
/// comparison may stop at the first mismatch.
struct Cursor<I> {
    chars: I,
    pos: u32,
}

impl<I: Iterator<Item = char>> Cursor<I> {
    fn new(chars: I) -> Self {
        Self { chars, pos: 0 }
    }

    fn window(
        &mut self,
        start: u32,
        len: u32,
    ) -> Result<impl Iterator<Item = char> + '_, DiffDefect> {
        if start < self.pos {
            return Err(DiffDefect("cursor moved backwards"));
        }
        if start > self.pos {
            self.chars
                .nth((start - self.pos - 1) as usize)
                .ok_or(DiffDefect("cursor start past end"))?;
            self.pos = start;
        }
        Ok(self
            .chars
            .by_ref()
            .take(len as usize)
            .inspect(|_| self.pos += 1))
    }
}

type SlideRanges = Vec<Option<(u32, u32)>>;

/// U is the base between raw neighbours. V is the corresponding draft
/// interval, since the raw script replays exactly. Let L and R be the
/// unchanged lengths before and after this edit. Then |U|-del = L+R.
/// The first L prefix pairs and last R suffix pairs already agree. Thus
/// hi = pos + (additional prefix capped at R), and
/// lo = pos - (additional suffix capped at L). Both comparisons advance
/// monotonically across hunks, even when the raw windows overlap.
fn slide<B: BaseText + ?Sized>(
    base: &B,
    draft: &str,
    n: u32,
    raw: &[Hunk],
) -> Result<(Vec<Hunk>, SlideRanges), DiffDefect> {
    #[cfg(feature = "testkit")]
    let _phase = Point::DiffSlideBegin.enter();
    let mut hunks = Vec::with_capacity(raw.len());
    let mut ranges = Vec::with_capacity(raw.len());
    slide_to(base, draft, n, raw.iter().cloned(), |h, hi| {
        ranges.push(Some((h.pos, hi)));
        hunks.push(h);
    })?;
    Ok((hunks, ranges))
}

fn slide_to<B: BaseText + ?Sized>(
    base: &B,
    draft: &str,
    n: u32,
    raw: impl Iterator<Item = Hunk>,
    mut put: impl FnMut(Hunk, u32),
) -> Result<(), DiffDefect> {
    let mut prefix_base = Cursor::new(base.scalars_from(0));
    let mut prefix_draft = Cursor::new(draft.chars());
    let mut suffix_base = Cursor::new(base.scalars_from(0));
    let mut suffix_draft = Cursor::new(draft.chars());
    let mut left = 0;
    let mut raw = raw.peekable();
    while let Some(h) = raw.next() {
        let right = raw.peek().map_or(n, |next| next.pos);
        let before = h.pos - left;
        let after = right - (h.pos + h.del);
        let extra_prefix = prefix_base
            .window(h.pos, after)?
            .zip(prefix_draft.window(h.ins.start, after)?)
            .take_while(|(x, y)| x == y)
            .count() as u32;
        let shift = suffix_base
            .window(left + h.del, before)?
            .zip(suffix_draft.window(h.ins.end - before, before)?)
            .fold(0, |run, (x, y)| if x == y { run + 1 } else { 0 });
        let lo = h.pos - shift;
        put(
            Hunk {
                pos: lo,
                del: h.del,
                ins: h.ins.start - shift..h.ins.end - shift,
            },
            h.pos + extra_prefix,
        );
        left = h.pos + h.del;
    }
    Ok(())
}

/// Insertions already reference the draft. Check their offsets and compare
/// every remaining (unchanged) scalar, including the final tail.
fn check_replay<B: BaseText + ?Sized>(
    base: &B,
    draft: &str,
    hunks: impl Iterator<Item = Hunk>,
) -> Result<(), DiffDefect> {
    #[cfg(feature = "testkit")]
    let _phase = Point::DiffReplayBegin.enter();
    let mut a = base.scalars_from(0);
    let mut b = draft.chars();
    let (mut x, mut y) = (0, 0);
    for h in hunks {
        if h.pos < x || h.ins.start < y || h.ins.end < h.ins.start {
            return Err(DiffDefect("replay offsets out of order"));
        }
        let gap = (h.pos - x) as usize;
        if gap != (h.ins.start - y) as usize || !a.by_ref().take(gap).eq(b.by_ref().take(gap)) {
            return Err(DiffDefect("replay gap mismatch"));
        }
        if a.by_ref().take(h.del as usize).count() != h.del as usize {
            return Err(DiffDefect("replay deletion past base"));
        }
        if b.by_ref().take(h.ins.len()).count() != h.ins.len() {
            return Err(DiffDefect("replay insertion past draft"));
        }
        (x, y) = (h.pos + h.del, h.ins.end);
    }
    if !a.eq(b) {
        return Err(DiffDefect("replay tail mismatch"));
    }
    Ok(())
}
