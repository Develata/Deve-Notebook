//! The complement of common visible ID intervals gives disjoint slots.
//! A slot replaces B[lo..hi] with C[start..end]. Empty sides are allowed.
//!
//! The slots come from the kernel's list of runs between B and C
//! (`TextView::diff_since`, D93): a slot is a maximal stretch of runs that
//! are not `Same`. Positions suffice for every answer but a refusal's
//! detail, which reads identities only over the positions its ranges reach.
use super::Change;
use crate::command::document::maximal_runs;
use deve_ledger::store::{
    DiffRun, Result, StoreError, TextView,
    codec::{Overlap, RangeReason, Run},
};
use deve_model::{CharId, OpId, code::Code};
use std::{ops::Range, rc::Rc};

/// Maximal runs over positions `start..len`; outside them it knows nothing.
#[derive(Default)]
pub(super) struct Runs {
    rows: Vec<(u32, Run)>,
    pub len: u32,
}

impl Runs {
    fn over(start: u32, runs: impl Iterator<Item = Run>) -> Self {
        let mut out = Self {
            rows: vec![],
            len: start,
        };
        for run in runs {
            out.rows.push((out.len, run));
            out.len += run.len;
        }
        out
    }

    pub fn id(&self, p: u32) -> Option<CharId> {
        if p >= self.len {
            return None;
        }
        let i = self
            .rows
            .partition_point(|(at, _)| *at <= p)
            .checked_sub(1)?;
        let (at, r) = self.rows[i];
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub lo: u32,
    pub hi: u32,
    pub start: u32,
    pub end: u32,
}

#[derive(Default)]
pub(super) struct Delta {
    /// B's identities; from the list, only where a refusal's detail reads.
    pub b: Runs,
    /// C's identities, likewise.
    pub c: Runs,
    pub b_len: u32,
    pub slots: Vec<Slot>,
    // Old gap positions containing at least one new ID, in B order.
    gaps: Vec<u32>,
}

/// B's characters at positions `lo..hi`, as `(op, offset, len)`, from the
/// list and C's view. A `Lost` run there must be named.
pub(super) fn b_chars<'v>(
    now: &'v TextView,
    list: &'v [DiffRun],
    lo: u32,
    hi: u32,
) -> impl Iterator<Item = (OpId, u32, u32)> + 'v {
    // A common run's identities are C's at its C positions; a lost run's
    // are its name's. A nameless lost run gives nothing: a refusal checks
    // the length (`Changes::name`), and a whole text reads the named list,
    // which has no nameless run.
    enum Part {
        Same(Range<u32>),
        Lost(Option<(OpId, u32, u32)>),
    }
    let (mut b, mut c) = (0, 0);
    list.iter()
        .map_while(move |run| {
            let (at, from) = (b, c);
            if at >= hi {
                return None;
            }
            match *run {
                DiffRun::Same { len } => (b, c) = (b + len, c + len),
                DiffRun::Lost { len, .. } => b += len,
                DiffRun::New { len } => c += len,
            }
            let (x, y) = (at.max(lo), b.min(hi));
            Some(match *run {
                _ if x >= y => None,
                DiffRun::Same { .. } => Some(Part::Same(from + (x - at)..from + (y - at))),
                DiffRun::Lost { first, .. } => Some(Part::Lost(
                    first.map(|f| (f.op, f.offset + (x - at), y - x)),
                )),
                DiffRun::New { .. } => None,
            })
        })
        .flatten()
        .flat_map(move |part| {
            let (same, lost) = match part {
                Part::Same(range) => (Some(now.visible_runs_in(range)), None),
                Part::Lost(lost) => (None, lost),
            };
            same.into_iter().flatten().chain(lost)
        })
}

impl Delta {
    /// The slots and B's length from the list, with each slot's runs.
    fn from_list(list: &[DiffRun]) -> Result<(Self, Vec<Range<usize>>)> {
        let (mut b, mut c) = (0u32, 0u32);
        let (mut slots, mut parts) = (vec![], vec![]);
        let mut open = None;
        let add = |n: u32, len| {
            n.checked_add(len)
                .ok_or(StoreError::StoreCorrupt("text since"))
        };
        for (i, run) in list.iter().enumerate() {
            match *run {
                DiffRun::Same { len } => {
                    if let Some((j, lo, start)) = open.take() {
                        slots.push(Slot {
                            lo,
                            hi: b,
                            start,
                            end: c,
                        });
                        parts.push(j..i);
                    }
                    (b, c) = (add(b, len)?, add(c, len)?);
                }
                DiffRun::Lost { len, .. } => {
                    open.get_or_insert((i, b, c));
                    b = add(b, len)?;
                }
                DiffRun::New { len } => {
                    open.get_or_insert((i, b, c));
                    c = add(c, len)?;
                }
            }
        }
        if let Some((j, lo, start)) = open {
            slots.push(Slot {
                lo,
                hi: b,
                start,
                end: c,
            });
            parts.push(j..list.len());
        }
        let delta = Self {
            b_len: b,
            slots,
            ..Self::default()
        };
        Ok((delta, parts))
    }

    /// The inner gaps from the order of `Lost` and `New` inside a slot.
    fn gaps_from(&mut self, edits: &[Change<'_>], list: &[DiffRun], parts: &[Range<usize>]) {
        let mut runs = edits
            .iter()
            .copied()
            .filter(|e| e.width() > 1 && !self.ambiguous(*e))
            .peekable();
        let mut gaps = Vec::new();
        for (slot, part) in self.slots.iter().zip(parts) {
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
            let mut gap = slot.lo;
            for run in &list[part.clone()] {
                match *run {
                    DiffRun::New { .. } if gaps.last() != Some(&gap) => gaps.push(gap),
                    DiffRun::Lost { len, .. } => gap += len,
                    _ => {}
                }
            }
        }
        self.gaps = gaps;
    }

    /// B positions `lo..hi` widened to whole slots and one common character
    /// beyond, and the C positions they project to.
    fn hull(&self, list: &[DiffRun], lo: u32, hi: u32) -> Result<(Range<u32>, Range<u32>)> {
        let lo = match self.touching(lo, lo).first() {
            Some(s) => s.lo.saturating_sub(1),
            None => lo,
        };
        let hi = match self.touching(hi, hi).last() {
            Some(s) => s.hi.saturating_add(1).min(self.b_len),
            None => hi,
        };
        let (mut b, mut c) = (0, 0);
        let (mut start, mut end) = ((lo == 0).then_some(0), None);
        for run in list {
            match *run {
                DiffRun::Same { len } => {
                    if start.is_none() && (b..b + len).contains(&lo) {
                        start = Some(c + (lo - b));
                    }
                    if end.is_none() && hi > b && hi <= b + len {
                        end = Some(c + (hi - b));
                    }
                    (b, c) = (b + len, c + len);
                }
                DiffRun::Lost { len, .. } => b += len,
                DiffRun::New { len } => c += len,
            }
        }
        let end = if hi == self.b_len { Some(c) } else { end };
        match (start, end) {
            (Some(start), Some(end)) => Ok((lo..hi, start..end)),
            _ => Err(StoreError::StoreCorrupt("text since: hull")),
        }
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

    /// The comparison from the kernel's list between B and C.
    pub fn since(edits: Vec<Change<'a>>, list: &[DiffRun], merge: bool) -> Result<Self> {
        let (mut delta, parts) = Delta::from_list(list)?;
        let slides_only = merge && edits.iter().any(|&e| delta.ambiguous(e));
        if !slides_only {
            delta.gaps_from(&edits, list, &parts);
        }
        Ok(Self {
            edits: edits.into(),
            delta,
            slides_only,
            merge,
        })
    }

    /// Before a refusal's detail: the identities it reads, over the B
    /// positions its ranges reach and their projection into C. Names the
    /// lost characters there with `named` only if the list has a nameless
    /// `Lost` run among them.
    pub fn name(
        &mut self,
        now: &TextView,
        list: &[DiffRun],
        named: impl FnOnce() -> Result<Vec<DiffRun>>,
    ) -> Result<()> {
        let (mut lo, mut hi) = (u32::MAX, 0);
        for (e, r) in self.ranges() {
            lo = lo.min(e.pos.min(r.lo));
            hi = hi.max(e.end.max(r.hi));
        }
        if lo > hi {
            return Ok(());
        }
        let d = &mut self.delta;
        let (lo, hi) = (lo.saturating_sub(1), hi.saturating_add(1).min(d.b_len));
        let (bs, cs) = d.hull(list, lo, hi)?;
        let (mut at, mut nameless) = (0u32, false);
        for run in list {
            if let DiffRun::Lost { first, len } = *run {
                nameless |= first.is_none() && at < bs.end && at + len > bs.start;
            }
            if let DiffRun::Same { len } | DiffRun::Lost { len, .. } = *run {
                at += len;
            }
        }
        let owned;
        let list = if nameless {
            owned = named()?;
            &owned[..]
        } else {
            list
        };
        d.b = Runs::over(bs.start, maximal_runs(b_chars(now, list, bs.start, bs.end)));
        d.c = Runs::over(cs.start, maximal_runs(now.visible_runs_in(cs.clone())));
        if d.b.len != bs.end || d.c.len != cs.end {
            return Err(StoreError::StoreCorrupt("text since: names"));
        }
        Ok(())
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
