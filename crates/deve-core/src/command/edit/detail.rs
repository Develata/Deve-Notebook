//! Re-traverse compact ID runs on each S1 pass. No hunk list, character
//! array, candidate list or serialized detail is retained.
use super::compare::{Changes, Delta, Slot};
use deve_ledger::store::{
    Result,
    codec::{
        Anchor, BaseConflict, CommandDetail, Detail, DetailWriter, HunkFields, Missing, Overlap,
        RangeReason, SegmentsWriter,
    },
};

// S1 prefixes every sequence with a count. Its writer checks the declared
// length against the actual number emitted on each pass.
struct Counted<I>(I, usize);
impl<I: Iterator> Iterator for Counted<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<I::Item> {
        let item = self.0.next()?;
        self.1 = self.1.saturating_sub(1);
        Some(item)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.1, Some(self.1))
    }
}
impl<I: Iterator> ExactSizeIterator for Counted<I> {}

impl Delta {
    fn anchors(&self, lo: u32, hi: u32) -> (Anchor, Anchor) {
        let left = self.touching(lo, lo).first().map_or(lo, |s| s.lo);
        let right = self.touching(hi, hi).first().map_or(hi, |s| s.hi);
        (
            left.checked_sub(1)
                .and_then(|p| self.b.id(p))
                .map_or(Anchor::Start, Anchor::Char),
            self.b.id(right).map_or(Anchor::End, Anchor::Char),
        )
    }

    fn missing(&self, r: Overlap) -> impl Iterator<Item = Missing> + Clone + '_ {
        let (lo, hi) = if r.lo == r.hi {
            (
                r.lo.saturating_sub(1),
                r.hi.saturating_add(1).min(self.b.len),
            )
        } else {
            (r.lo, r.hi)
        };
        self.touching(lo, hi).iter().flat_map(move |s| {
            let (left, right) = self.anchors(s.lo, s.hi);
            self.b
                .slice(s.lo.max(lo), s.hi.min(hi))
                .map(move |run| Missing { run, left, right })
        })
    }

    // Project the ends of a B interval into C, excluding all new IDs
    // at either end. A deletion with no intruders does not split a segment.
    fn surviving(&self, lo: u32, hi: u32) -> impl Iterator<Item = (u32, u32)> + Clone + '_ {
        let project = |p: u32, right: bool| {
            let i = self.slots.partition_point(|s| s.lo <= p);
            if i == 0 {
                return p;
            }
            let s = self.slots[i - 1];
            if p <= s.hi {
                if right { s.start } else { s.end }
            } else {
                s.end + (p - s.hi)
            }
        };
        let start = project(lo, false);
        let end = project(hi, true);
        self.touching(lo, hi)
            .iter()
            .filter(move |s| s.start < s.end && s.lo > lo && s.hi < hi)
            .map(|s| (s.start, s.end))
            .chain([(end, end)])
            .scan(start, |at, (next, after)| {
                let prev = *at;
                *at = after;
                Some((prev, next))
            })
            .filter(|(a, b)| a < b)
    }

    fn segments(
        &self,
        out: &mut SegmentsWriter<'_, '_>,
        segments: impl Iterator<Item = (u32, u32)>,
    ) -> Result<()> {
        for (lo, hi) in segments {
            out.segment(lo, hi, self.c.slice(lo, hi))?
        }
        Ok(())
    }
}

impl<'a> Changes<'a> {
    pub fn success(self) -> CommandDetail<'a> {
        let count = self.ranges().count();
        if count == 0 {
            return Detail::None.into();
        }
        CommandDetail::Stream(Box::new(move |w: &mut DetailWriter<'_>| {
            w.overlaps(Counted(self.ranges().map(|(_, r)| r), count))
        }))
    }

    pub fn conflict(self, fields: BaseConflict) -> CommandDetail<'a> {
        let (mut splices, mut hunks, mut prev) = (0, 0, None);
        for (e, _) in self.ranges() {
            if prev != Some(e.index) {
                splices += 1;
                prev = Some(e.index)
            }
            hunks += 1;
        }
        CommandDetail::Stream(Box::new(move |w: &mut DetailWriter<'_>| {
            let d = &self.delta;
            let frontiers = [
                &fields.base,
                &fields.current,
                &fields.text_heads,
                &fields.tree_heads,
            ];
            w.conflict_ranges(
                fields.doc,
                frontiers.map(|f| f.iter().copied()),
                splices,
                |out| {
                    let mut prev = None;
                    for (e, r) in self.ranges() {
                        if prev == Some(e.index) {
                            continue;
                        }
                        prev = Some(e.index);
                        let hi = if r.reason == RangeReason::AmbiguousSlide {
                            r.hi
                        } else {
                            e.end
                        };
                        let spans = d.surviving(e.pos, hi);
                        out.splice(e.index, spans.clone().count() as u64, |w| {
                            d.segments(w, spans)
                        })?;
                    }
                    Ok(())
                },
                hunks,
                |out| {
                    // Starts never decrease. If anchor intervals overlap, all
                    // new IDs in the overlap were already attributed.
                    let mut through = 0;
                    for (e, r) in self.ranges() {
                        let slots = d.touching(r.lo, r.hi);
                        let new = slots
                            .iter()
                            .filter(|s| s.start >= through && s.start < s.end)
                            .map(|s| (s.start, s.end));
                        let missing = d.missing(r);
                        let n = missing.clone().count();
                        let starts = if r.reason == RangeReason::AmbiguousSlide {
                            e.pos as usize..e.last as usize + 1
                        } else {
                            0..0
                        };
                        out.hunk(
                            HunkFields {
                                range: r,
                                splice: (e.pos, e.end),
                                anchors: d.anchors(r.lo, r.hi),
                            },
                            new.clone().count() as u64,
                            |w| d.segments(w, new),
                            Counted(missing, n),
                            starts.map(|p| p as u32),
                        )?;
                        if let Some(Slot { end, .. }) = slots.last() {
                            through = through.max(*end)
                        }
                    }
                    Ok(())
                },
            )
        }))
    }
}
