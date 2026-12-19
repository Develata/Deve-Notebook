//! The complement of common visible ID intervals gives disjoint slots.
//! A slot replaces B[lo..hi] with C[start..end]. Empty sides are allowed.
//! Both replicas preserve the order of IDs visible in both versions.
use super::Change;
use deve_ledger::store::{
    Result, SlotRun, StoreError, TextView,
    codec::{Overlap, RangeReason, Run},
};
use deve_model::{CharId, code::Code};
use std::rc::Rc;

fn query_slot(
    order: &deve_ledger::store::FullOrder<'_>,
    left: Option<CharId>,
    right: Option<CharId>,
    out: &mut Vec<SlotRun>,
) {
    #[cfg(test)]
    super::tests::QUERIES.set(super::tests::QUERIES.get() + 1);
    order.order_in_slot(left, right, out);
}

#[derive(Default)]
pub(super) struct Runs {
    rows: Vec<(u32, Run)>,
    pub len: u32,
}

impl Runs {
    fn new(text: &TextView) -> Self {
        let mut runs = Self::default();
        for (op, offset, len) in text.visible_runs() {
            if let Some((_, last)) = runs.rows.last_mut()
                && last.op == op
                && last.offset + last.len == offset
            {
                last.len += len;
            } else {
                runs.rows.push((runs.len, Run { op, offset, len }));
            }
            runs.len += len;
        }
        runs
    }

    pub fn id(&self, p: u32) -> Option<CharId> {
        if p >= self.len {
            return None;
        }
        let (at, r) = self.rows[self.rows.partition_point(|(at, _)| *at <= p) - 1];
        Some(CharId {
            op: r.op,
            offset: r.offset + (p - at),
        })
    }

    pub fn slice(&self, lo: u32, hi: u32) -> impl ExactSizeIterator<Item = Run> + Clone + '_ {
        let i = self.rows.partition_point(|(at, r)| *at + r.len <= lo);
        let j = self.rows.partition_point(|(at, _)| *at < hi);
        self.rows[i..if lo < hi { j } else { i }]
            .iter()
            .map(move |&(at, mut r)| {
                let start = at.max(lo);
                r.offset += start - at;
                r.len = (at + r.len).min(hi) - start;
                r
            })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub lo: u32,
    pub hi: u32,
    pub start: u32,
    pub end: u32,
}

#[derive(Default)]
pub(super) struct Delta {
    pub b: Runs,
    pub c: Runs,
    pub slots: Vec<Slot>,
    // Old gap positions containing at least one new ID, in B order.
    gaps: Vec<u32>,
}

impl Delta {
    fn between(b: Runs, c: Runs) -> Result<Self> {
        let mut order: Vec<_> = (0..b.rows.len()).collect();
        order.sort_unstable_by_key(|&i| {
            let r = b.rows[i].1;
            (r.op, r.offset)
        });
        let mut slots = vec![];
        let (mut x, mut y) = (0, 0);
        for &(at, r) in &c.rows {
            let i = order.partition_point(|&i| {
                let old = b.rows[i].1;
                (old.op, old.offset + old.len) <= (r.op, r.offset)
            });
            for &i in &order[i..] {
                let (pos, old) = b.rows[i];
                if old.op != r.op || old.offset >= r.offset + r.len {
                    break;
                }
                let shared = old.offset.max(r.offset);
                let n = (old.offset + old.len).min(r.offset + r.len) - shared;
                let hi = pos + (shared - old.offset);
                let end = at + (shared - r.offset);
                if hi < x || end < y {
                    return Err(StoreError::StoreCorrupt("common character order"));
                }
                if x != hi || y != end {
                    slots.push(Slot {
                        lo: x,
                        hi,
                        start: y,
                        end,
                    })
                }
                (x, y) = (hi + n, end + n);
            }
        }
        if x != b.len || y != c.len {
            slots.push(Slot {
                lo: x,
                hi: b.len,
                start: y,
                end: c.len,
            })
        }
        Ok(Self {
            b,
            c,
            slots,
            gaps: vec![],
        })
    }

    pub fn touching(&self, lo: u32, hi: u32) -> &[Slot] {
        let i = self.slots.partition_point(|s| s.hi < lo);
        let j = self.slots.partition_point(|s| s.lo <= hi);
        &self.slots[i..j]
    }

    pub fn dirty(&self, p: u32) -> bool {
        !self.touching(p, p).is_empty()
    }

    pub fn ambiguous(&self, e: Change<'_>) -> bool {
        e.last > e.pos && !self.touching(e.pos, e.slide_end()).is_empty()
    }

    fn locate_gaps(&mut self, edits: &[Change<'_>], now: &TextView) -> Result<()> {
        let mut order = None;
        let mut out = Vec::new();
        let mut runs = edits
            .iter()
            .copied()
            .filter(|e| e.width() > 1 && !self.ambiguous(*e))
            .peekable();
        let mut gaps = Vec::new();
        for slot in &self.slots {
            if slot.start == slot.end {
                continue;
            }
            while runs.peek().is_some_and(|e| e.end <= slot.lo) {
                runs.next();
            }
            if runs.peek().is_none_or(|e| e.pos >= slot.hi) {
                continue;
            }
            if slot.lo == slot.hi {
                gaps.push(slot.lo);
                continue;
            }
            // The run has an inner gap in this slot and at least one
            // hidden target. One query serves all runs sharing the slot.
            let left = slot.lo.checked_sub(1).and_then(|p| self.b.id(p));
            let right = self.b.id(slot.hi);
            query_slot(
                order.get_or_insert_with(|| now.full_order()),
                left,
                right,
                &mut out,
            );
            let mut gap = slot.lo;
            for r in &out {
                if r.visible {
                    if gaps.last() != Some(&gap) {
                        gaps.push(gap)
                    }
                    continue;
                }
                // Pass the run's targets by interval. Its other characters
                // were already hidden in B, or never in it.
                let (mut at, end) = (r.offset, r.offset + r.len);
                while gap < slot.hi
                    && at < end
                    && let Some(t) = self.b.slice(gap, slot.hi).next()
                    && t.op == r.op
                    && (at..end).contains(&t.offset)
                {
                    let n = t.len.min(end - t.offset);
                    gap += n;
                    at = t.offset + n;
                }
            }
            if gap != slot.hi {
                return Err(StoreError::StoreCorrupt("missing hidden targets"));
            }
        }
        self.gaps = gaps;
        Ok(())
    }

    pub fn gap(&self, e: Change<'_>) -> u32 {
        if e.width() >= 2 || (e.width() == 1 && self.dirty(e.pos) && !self.dirty(e.end)) {
            e.pos + 1
        } else {
            e.pos
        }
    }

    // Merge two independently sorted streams. At an equal start the
    // zero-width gap sorts before the missing run.
    fn ranges<'a>(
        &'a self,
        e: Change<'a>,
        slides_only: bool,
    ) -> impl Iterator<Item = Overlap> + 'a {
        let range = move |lo, hi, reason| Overlap {
            splice_index: e.index,
            lo,
            hi,
            reason,
        };
        let slide = self.ambiguous(e);
        let single = if slide {
            Some(range(e.pos, e.slide_end(), RangeReason::AmbiguousSlide))
        } else if !slides_only
            && !e.text.is_empty()
            && e.width() <= 1
            && self.dirty(e.pos)
            && self.dirty(e.end)
        {
            Some(range(e.pos, e.pos, RangeReason::GapBroken))
        } else {
            None
        };
        let mut lost = self
            .touching(e.pos, e.end)
            .iter()
            .filter_map(move |s| {
                let (lo, hi) = (s.lo.max(e.pos), s.hi.min(e.end));
                (lo < hi).then_some(range(lo, hi, RangeReason::RunBroken))
            })
            .peekable();
        let i = self.gaps.partition_point(|&p| p <= e.pos);
        let mut inner = self.gaps[i..]
            .iter()
            .copied()
            .take_while(move |&p| p < e.end)
            .map(move |p| range(p, p, RangeReason::RunBroken))
            .peekable();
        single.into_iter().chain(std::iter::from_fn(move || {
            if slide || slides_only || e.width() == 0 {
                return None;
            }
            match (lost.peek(), inner.peek()) {
                (Some(a), Some(b)) if a < b => lost.next(),
                (_, Some(_)) => inner.next(),
                _ => lost.next(),
            }
        }))
    }
}

pub(super) struct Changes<'a> {
    pub edits: Rc<Vec<Change<'a>>>,
    pub delta: Delta,
    slides_only: bool,
    merge: bool,
}

impl<'a> Changes<'a> {
    pub fn clean(edits: Vec<Change<'a>>) -> Self {
        Self {
            edits: edits.into(),
            delta: Delta::default(),
            slides_only: false,
            merge: false,
        }
    }

    pub fn compare(
        edits: Vec<Change<'a>>,
        before: &TextView,
        now: &TextView,
        merge: bool,
    ) -> Result<Self> {
        let mut delta = Delta::between(Runs::new(before), Runs::new(now))?;
        let slides_only = merge && edits.iter().any(|&e| delta.ambiguous(e));
        if !slides_only {
            delta.locate_gaps(&edits, now)?
        }
        Ok(Self {
            edits: edits.into(),
            delta,
            slides_only,
            merge,
        })
    }

    pub fn ranges(&self) -> impl Iterator<Item = (Change<'a>, Overlap)> + '_ {
        self.edits
            .iter()
            .copied()
            .flat_map(|e| self.delta.ranges(e, self.slides_only).map(move |r| (e, r)))
    }

    pub fn refusal(&self) -> Option<Code> {
        if self.merge && !self.slides_only {
            return None;
        }
        let (_, range) = self.ranges().next()?;
        Some(match range.reason {
            RangeReason::RunBroken => Code::BaseConflictRunBroken,
            RangeReason::GapBroken => Code::BaseConflictGapBroken,
            RangeReason::AmbiguousSlide => Code::BaseConflictAmbiguousSlide,
        })
    }
}
