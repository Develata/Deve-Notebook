//! Frozen whole-draft diff for doc.edit v1 (P5-6, Text 6b).

use std::ops::Range;

/// Search limits. The product values are reserved for P5-7.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiffLimits {
    d_max: u32,
    w_max: u64,
}

impl DiffLimits {
    /// Inject both thresholds for differential tests.
    #[cfg(feature = "testkit")]
    pub fn for_tests(d_max: u32, w_max: u64) -> Self {
        Self { d_max, w_max }
    }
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
        self.chars()
            .count()
            .try_into()
            .expect("scalar length fits u32")
    }

    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self.chars().skip(start as usize)
    }
}

impl BaseText for [char] {
    fn len(&self) -> u32 {
        self.len().try_into().expect("scalar length fits u32")
    }

    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self[start as usize..].iter().copied()
    }
}

/// Trim prefix first. The trailing run of equal pairs in the remaining
/// aligned tails is the longest suffix that does not overlap that prefix.
fn trim<B: BaseText + ?Sized>(base: &B, draft: &str, n: u32, m: u32) -> (u32, u32) {
    let p = base
        .scalars_from(0)
        .take(n.min(m) as usize)
        .zip(draft.chars())
        .take_while(|(x, y)| x == y)
        .count() as u32;
    let r = n.min(m) - p;
    let s = base
        .scalars_from(n - r)
        .zip(draft.scalars_from(m - r))
        .fold(0, |run, (x, y)| if x == y { run + 1 } else { 0 });
    (p, s)
}

/// Compute the v1 splices, including the slide on every fallback.
///
/// Time O(N + M + W_max). Only nonempty middles passing the length check
/// are collected (4 bytes per scalar). W <= W_max. The flat table holds
/// at most min((D_max+1)(D_max+2)/2, W_max) four-byte values, plus one
/// offset and first diagonal per round. Backtracking uses O(D) output space.
/// Sliding and replay stream the inputs and never copy a window.
pub fn diff_v1<B: BaseText + ?Sized>(base: &B, draft: &str, limits: DiffLimits) -> DiffResult {
    let (n, m) = (base.len(), BaseText::len(draft));
    let (p, s) = trim(base, draft, n, m);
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
        return DiffResult {
            hunks: vec![],
            ranges: vec![],
            trace,
        };
    }
    trace.reason = if na == 0 || nb == 0 {
        StopReason::OneSided
    } else if na.abs_diff(nb) > limits.d_max {
        StopReason::Precheck
    } else {
        let mut a = Vec::with_capacity(na as usize);
        let mut b = Vec::with_capacity(nb as usize);
        a.extend(base.scalars_from(p).take(na as usize));
        b.extend(draft.scalars_from(p).take(nb as usize));
        search(&a, &b, p, limits, &mut trace)
    };
    if trace.reason != StopReason::Myers {
        trace.raw.push(Hunk {
            pos: p,
            del: na,
            ins: p..m - s,
        });
    }
    let (hunks, ranges) = slide(base, draft, n, &trace.raw);
    check_replay(base, draft, &hunks);
    DiffResult {
        hunks,
        ranges,
        trace,
    }
}

/// Values at lo, lo+2, ... occupy one contiguous slice of the shared table.
struct Round {
    lo: i64,
    offset: usize,
}

// x >= k and x <= M' + k. Thus zero is impossible for positive k,
// and u32::MAX is impossible otherwise (draft <= 16 MiB).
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
    fn step(&self, values: &[u32], k: i64, n: u32, m: u32) -> Option<Move> {
        let point = |diag: i64| {
            // k +/- 1 has the previous round's parity. A negative offset
            // or an index beyond this slice means an out-of-range diagonal.
            let i = usize::try_from((diag - self.lo) / 2).ok()?;
            values.get(i).copied().filter(|&x| x != no_point(diag))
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

fn search(a: &[char], b: &[char], p: u32, limits: DiffLimits, trace: &mut Trace) -> StopReason {
    // Slice lengths came from the u32 middle lengths. All k and k +/- 1
    // are within +/- (u32::MAX + 1), so signed differences fit i64.
    let (n, m) = (a.len() as u32, b.len() as u32);
    // Even an unlimited test budget must not overflow the intermediate
    // product. Grow on demand, capping geometric growth at the probe bound
    // so a last short round need not double an already large allocation.
    let count = u128::from(limits.d_max) + 1;
    let bound = (count * (count + 1) / 2).min(u128::from(limits.w_max));
    let max_values = usize::try_from(bound).unwrap_or(usize::MAX);
    let mut values = Vec::new();
    let mut rounds: Vec<Round> = Vec::new();
    for d in 0..=u32::MAX {
        if d > limits.d_max {
            trace.d_stop = Some(d);
            return StopReason::DMax;
        }
        let radius = i64::from(d);
        let mut lo = -radius.min(i64::from(m));
        lo += (lo + radius) % 2;
        let hi = radius.min(i64::from(n));
        let offset = values.len();
        // lo and hi have the same parity or hi is one past the last k.
        let width = usize::try_from((hi - lo) / 2 + 1).unwrap();
        let needed = offset.saturating_add(width).min(max_values);
        if needed > values.capacity() {
            let capacity = needed
                .max(values.capacity().saturating_mul(2))
                .min(max_values);
            values.reserve_exact(capacity - offset);
        }
        for k in (lo..=hi).step_by(2) {
            if !trace.unit(limits.w_max, d, k) {
                return StopReason::WMax;
            }
            let mut x = if let Some(prev) = rounds.last() {
                let Some(mv) = prev.step(&values[prev.offset..offset], k, n, m) else {
                    values.push(no_point(k));
                    continue;
                };
                mv.x
            } else {
                0
            };
            // Every usable predecessor stays in the grid, hence 0 <= x-k <= m.
            let mut y = (i64::from(x) - k) as u32;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                if !trace.unit(limits.w_max, d, k) {
                    values.push(x);
                    return StopReason::WMax;
                }
                x += 1;
                y += 1;
            }
            values.push(x);
            if x == n && y == m {
                rounds.push(Round { lo, offset });
                trace.d = Some(d);
                trace.raw = backtrack(&rounds, &values, p, n, m);
                return StopReason::Myers;
            }
        }
        rounds.push(Round { lo, offset });
    }
    unreachable!("the end is reachable in at most n + m edits")
}

/// Walk backwards over edits, skipping each whole snake at once. A nonempty
/// snake separates runs. Otherwise extend the current hunk toward the origin.
fn backtrack(rounds: &[Round], values: &[u32], p: u32, n: u32, m: u32) -> Vec<Hunk> {
    let mut raw: Vec<Hunk> = Vec::new();
    let (mut x, mut k) = (n, i64::from(n) - i64::from(m));
    for pair in rounds.windows(2).rev() {
        let prev = &pair[0];
        let mv = prev
            .step(&values[prev.offset..pair[1].offset], k, n, m)
            .expect("stored point has a predecessor");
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
    raw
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

    fn window(&mut self, start: u32, len: u32) -> impl Iterator<Item = char> + '_ {
        assert!(start >= self.pos);
        if start > self.pos {
            self.chars.nth((start - self.pos - 1) as usize).unwrap();
            self.pos = start;
        }
        self.chars
            .by_ref()
            .take(len as usize)
            .inspect(|_| self.pos += 1)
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
) -> (Vec<Hunk>, SlideRanges) {
    let mut hunks = Vec::with_capacity(raw.len());
    let mut ranges = Vec::with_capacity(raw.len());
    let mut prefix_base = Cursor::new(base.scalars_from(0));
    let mut prefix_draft = Cursor::new(draft.chars());
    let mut suffix_base = Cursor::new(base.scalars_from(0));
    let mut suffix_draft = Cursor::new(draft.chars());
    let mut left = 0;
    for (i, h) in raw.iter().enumerate() {
        let right = raw.get(i + 1).map_or(n, |next| next.pos);
        let before = h.pos - left;
        let after = right - (h.pos + h.del);
        let extra_prefix = prefix_base
            .window(h.pos, after)
            .zip(prefix_draft.window(h.ins.start, after))
            .take_while(|(x, y)| x == y)
            .count() as u32;
        let shift = suffix_base
            .window(left + h.del, before)
            .zip(suffix_draft.window(h.ins.end - before, before))
            .fold(0, |run, (x, y)| if x == y { run + 1 } else { 0 });
        let lo = h.pos - shift;
        ranges.push(Some((lo, h.pos + extra_prefix)));
        hunks.push(Hunk {
            pos: lo,
            del: h.del,
            ins: h.ins.start - shift..h.ins.end - shift,
        });
        left = h.pos + h.del;
    }
    (hunks, ranges)
}

/// Insertions already reference the draft. Check their offsets and compare
/// every remaining (unchanged) scalar, including the final tail.
fn check_replay<B: BaseText + ?Sized>(base: &B, draft: &str, hunks: &[Hunk]) {
    let mut a = base.scalars_from(0);
    let mut b = draft.chars();
    let (mut x, mut y) = (0, 0);
    for h in hunks {
        assert!(h.pos >= x && h.ins.start >= y);
        let gap = (h.pos - x) as usize;
        assert_eq!(gap, (h.ins.start - y) as usize);
        assert!(a.by_ref().take(gap).eq(b.by_ref().take(gap)));
        assert_eq!(a.by_ref().take(h.del as usize).count(), h.del as usize);
        assert_eq!(b.by_ref().take(h.ins.len()).count(), h.ins.len());
        (x, y) = (h.pos + h.del, h.ins.end);
    }
    assert!(a.eq(b));
}
