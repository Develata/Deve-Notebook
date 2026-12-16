//! Canonical command details composed from re-traversable input runs.

use super::detail::*;
use super::{Result, bad};
use deve_model::{NodeId, OpId};

/// A command detail source. Both passes must generate the same canonical
/// rows, with their exact counts and in their S1 order.
pub trait DetailSource {
    /// Traverse this frozen detail and supply its fields.
    fn emit(&self, writer: &mut DetailWriter<'_>) -> Result<()>;
}

impl<F> DetailSource for F
where
    F: Fn(&mut DetailWriter<'_>) -> Result<()>,
{
    fn emit(&self, writer: &mut DetailWriter<'_>) -> Result<()> {
        self(writer)
    }
}

/// Detail inputs owned by the command or borrowed from the caller.
pub enum CommandDetail<'a> {
    /// A pre-existing typed detail.
    Value(Detail),
    /// Traversable detail inputs, independent of the store transaction.
    Stream(Box<dyn DetailSource + 'a>),
}

impl From<Detail> for CommandDetail<'_> {
    fn from(detail: Detail) -> Self {
        Self::Value(detail)
    }
}

impl CommandDetail<'_> {
    pub(in crate::store) fn emit(
        &self,
        emit: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<(u16, u64)> {
        let mut writer = DetailWriter {
            emit,
            tag: None,
            items: 0,
        };
        match self {
            Self::Value(detail) => writer.value(detail)?,
            Self::Stream(source) => source.emit(&mut writer)?,
        }
        Ok((
            writer.tag.ok_or_else(|| bad("missing detail"))?,
            writer.items,
        ))
    }
}

/// Emits one S1 detail per traversal, enforcing exact counts and canonical
/// order without buffering the emitted data.
pub struct DetailWriter<'a> {
    emit: &'a mut dyn FnMut(&[u8]) -> Result<()>,
    tag: Option<u16>,
    items: u64,
}

/// Fixed fields of one conflict hunk.
pub struct HunkFields {
    /// Failing range in B.
    pub range: Overlap,
    /// Whole splice bounds in B.
    pub splice: (u32, u32),
    /// Nearest surviving anchors.
    pub anchors: (Anchor, Anchor),
}

impl DetailWriter<'_> {
    fn start(&mut self, tag: u16) -> Result<()> {
        if self.tag.replace(tag).is_some() {
            return Err(bad("multiple detail values"));
        }
        Ok(())
    }

    fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        (self.emit)(bytes)
    }

    fn u8(&mut self, value: u8) -> Result<()> {
        self.bytes(&[value])
    }

    fn u32(&mut self, value: u32) -> Result<()> {
        self.bytes(&value.to_be_bytes())
    }

    fn u64(&mut self, value: u64) -> Result<()> {
        self.bytes(&value.to_be_bytes())
    }

    fn count(&mut self, count: u64) -> Result<()> {
        self.items = self
            .items
            .checked_add(count)
            .ok_or_else(|| bad("streamed detail count"))?;
        self.u64(count)
    }

    fn entries<I: ExactSizeIterator>(
        &mut self,
        entries: I,
        mut write: impl FnMut(&mut Self, I::Item) -> Result<()>,
    ) -> Result<()> {
        // `len()` asserts an exact `size_hint`; check it here to fail closed.
        let (lower, upper) = entries.size_hint();
        if upper != Some(lower) {
            return Err(bad("streamed detail count"));
        }
        let mut left = lower as u64;
        self.count(left)?;
        for entry in entries {
            take(&mut left)?;
            write(self, entry)?;
        }
        exhausted(left)
    }

    fn ids(&mut self, ids: impl ExactSizeIterator<Item = OpId>) -> Result<()> {
        let mut order = Order::default();
        self.entries(ids, |output, id| {
            order.push(id)?;
            output.bytes(&id.0)
        })
    }

    /// Write an existing typed value through its canonical encoder.
    pub fn value(&mut self, detail: &Detail) -> Result<()> {
        let mut error = None;
        let tag = super::detail::emit_detail(detail, |bytes| {
            if error.is_none() {
                error = (self.emit)(bytes).err();
            }
        })?;
        if let Some(error) = error {
            return Err(error);
        }
        self.start(tag)
    }

    /// Emit already sorted, disjoint overlap ranges of a successful merge.
    pub fn overlaps(&mut self, ranges: impl ExactSizeIterator<Item = Overlap>) -> Result<()> {
        self.start(4)?;
        if ranges.len() == 0 {
            return Err(bad("empty overlaps"));
        }
        let mut order = Order::default();
        self.entries(ranges, |output, range| {
            order.push(range)?;
            check_range(range)?;
            if range.reason == RangeReason::AmbiguousSlide {
                return Err(bad("overlap reason"));
            }
            output.u32(range.splice_index)?;
            output.u32(range.lo)?;
            output.u32(range.hi)?;
            output.u8(range.reason as u8)
        })
    }

    /// Emit tree placements in strictly increasing node order. Positions
    /// borrow names so one generator need not allocate a string per row.
    pub fn tree_positions<'a>(
        &mut self,
        nodes: impl ExactSizeIterator<
            Item = (NodeId, Option<(NodeId, &'a str)>, Option<(NodeId, &'a str)>),
        >,
    ) -> Result<()> {
        self.start(0x12)?;
        let mut order = Order::default();
        self.entries(nodes, |output, (node, base, current)| {
            order.push(node)?;
            output.bytes(&node.0)?;
            for position in [base, current] {
                output.u8(u8::from(position.is_some()))?;
                if let Some((parent, name)) = position {
                    output.bytes(&parent.0)?;
                    output.u32(u32::try_from(name.len()).map_err(|_| bad("position name"))?)?;
                    output.bytes(name.as_bytes())?;
                }
            }
            Ok(())
        })
    }

    /// Emit a signing refusal with candidates and revocations in ID order.
    pub fn signing_refused<I>(
        &mut self,
        reason: SigningReason,
        candidates: impl ExactSizeIterator<Item = (OpId, Option<u64>, I)>,
    ) -> Result<()>
    where
        I: ExactSizeIterator<Item = OpId>,
    {
        self.start(0x13)?;
        self.u8(reason as u8)?;
        let mut order = Order::default();
        self.entries(candidates, |output, (grant, expiry, revocations)| {
            order.push(grant)?;
            output.bytes(&grant.0)?;
            let expiry = expiry.filter(|t| *t != 0);
            output.u8(u8::from(expiry.is_some()))?;
            if let Some(expiry) = expiry {
                output.u64(expiry)?;
            }
            output.ids(revocations)
        })
    }

    /// Emit a range conflict from ordered Frontier, splice and hunk sources.
    /// The callbacks regenerate the declared number of entries on each pass.
    pub fn conflict_ranges<I>(
        &mut self,
        doc: NodeId,
        frontiers: [I; 4],
        splice_count: u64,
        splices: impl FnOnce(&mut SplicesWriter<'_, '_>) -> Result<()>,
        hunk_count: u64,
        hunks: impl FnOnce(&mut HunksWriter<'_, '_>) -> Result<()>,
    ) -> Result<()>
    where
        I: ExactSizeIterator<Item = OpId>,
    {
        self.start(0x10)?;
        self.bytes(&doc.0)?;
        for frontier in frontiers {
            self.ids(frontier)?;
        }
        self.u8(1)?;
        self.count(splice_count)?;
        let mut writer = SplicesWriter {
            output: self,
            left: splice_count,
            order: Order::default(),
        };
        splices(&mut writer)?;
        exhausted(writer.left)?;
        self.count(hunk_count)?;
        let mut writer = HunksWriter {
            output: self,
            left: hunk_count,
            order: Order::default(),
        };
        hunks(&mut writer)?;
        exhausted(writer.left)
    }

    fn segments(
        &mut self,
        count: u64,
        write: impl FnOnce(&mut SegmentsWriter<'_, '_>) -> Result<()>,
    ) -> Result<()> {
        self.count(count)?;
        let mut writer = SegmentsWriter {
            output: self,
            left: count,
            previous_hi: None,
        };
        write(&mut writer)?;
        exhausted(writer.left)
    }

    fn anchor(&mut self, anchor: Anchor) -> Result<()> {
        match anchor {
            Anchor::Start => self.u8(0),
            Anchor::Char(id) => {
                self.u8(1)?;
                self.bytes(&id.op.0)?;
                self.u32(id.offset)
            }
            Anchor::End => self.u8(2),
        }
    }

    fn run(&mut self, run: Run) -> Result<()> {
        run_end(run)?;
        self.bytes(&run.op.0)?;
        self.u32(run.offset)?;
        self.u32(run.len)
    }
}

/// Incremental writer for the failing-splice section of a range conflict.
pub struct SplicesWriter<'a, 'out> {
    output: &'a mut DetailWriter<'out>,
    left: u64,
    order: Order<u32>,
}

impl SplicesWriter<'_, '_> {
    /// Emit a splice index and its ordered surviving segments.
    pub fn splice(
        &mut self,
        index: u32,
        count: u64,
        surviving: impl FnOnce(&mut SegmentsWriter<'_, '_>) -> Result<()>,
    ) -> Result<()> {
        take(&mut self.left)?;
        self.order.push(index)?;
        self.output.u32(index)?;
        self.output.segments(count, surviving)
    }
}

/// Incremental writer for a conflict's hunks.
pub struct HunksWriter<'a, 'out> {
    output: &'a mut DetailWriter<'out>,
    left: u64,
    order: Order<Overlap>,
}

impl HunksWriter<'_, '_> {
    /// Emit one hunk with maximal missing runs and ascending candidate starts.
    pub fn hunk(
        &mut self,
        fields: HunkFields,
        intruding_count: u64,
        intruding: impl FnOnce(&mut SegmentsWriter<'_, '_>) -> Result<()>,
        missing: impl ExactSizeIterator<Item = Missing>,
        starts: impl ExactSizeIterator<Item = u32>,
    ) -> Result<()> {
        take(&mut self.left)?;
        let HunkFields {
            range,
            splice: (lo, hi),
            anchors: (left, right),
        } = fields;
        check_range(range)?;
        self.order.push(range)?;
        let width = hi.checked_sub(lo).ok_or_else(|| bad("splice range"))?;
        let output = &mut self.output;
        output.u32(range.splice_index)?;
        output.u8(range.reason as u8)?;
        for value in [lo, hi, range.lo, range.hi] {
            output.u32(value)?;
        }
        output.anchor(left)?;
        output.anchor(right)?;
        output.segments(intruding_count, intruding)?;
        let mut previous: Option<Missing> = None;
        output.entries(missing, |output, miss| {
            if let Some(last) = previous
                && last.left == miss.left
                && last.right == miss.right
                && adjacent(last.run, miss.run)?
            {
                return Err(bad("nonmaximal missing run"));
            }
            previous = Some(miss);
            output.run(miss.run)?;
            output.anchor(miss.left)?;
            output.anchor(miss.right)
        })?;
        let mut first = None;
        let mut order = Order::default();
        output.entries(starts, |output, start| {
            first.get_or_insert(start);
            order.push(start)?;
            output.u32(start)
        })?;
        if range.reason == RangeReason::AmbiguousSlide
            && (first != Some(lo)
                || first != Some(range.lo)
                || order.0.and_then(|last| last.checked_add(width)) != Some(range.hi))
        {
            return Err(bad("slide range"));
        }
        Ok(())
    }
}

/// Incremental writer for a splice's or hunk's segments.
pub struct SegmentsWriter<'a, 'out> {
    output: &'a mut DetailWriter<'out>,
    left: u64,
    previous_hi: Option<u32>,
}

impl SegmentsWriter<'_, '_> {
    /// Emit a segment with maximal consecutive runs in current text order.
    pub fn segment(
        &mut self,
        lo: u32,
        hi: u32,
        runs: impl ExactSizeIterator<Item = Run>,
    ) -> Result<()> {
        take(&mut self.left)?;
        if lo >= hi || self.previous_hi.is_some_and(|prev| prev >= lo) {
            return Err(bad("segment ranges"));
        }
        self.previous_hi = Some(hi);
        self.output.u32(lo)?;
        self.output.u32(hi)?;
        let mut width = u64::from(hi - lo);
        let mut previous = None;
        self.output.entries(runs, |output, run| {
            if let Some(last) = previous
                && adjacent(last, run)?
            {
                return Err(bad("nonmaximal segment run"));
            }
            previous = Some(run);
            width = width
                .checked_sub(u64::from(run.len))
                .ok_or_else(|| bad("segment run length"))?;
            output.run(run)
        })?;
        if width != 0 {
            return Err(bad("segment run length"));
        }
        Ok(())
    }
}

struct Order<T>(Option<T>);

impl<T> Default for Order<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Copy + Ord> Order<T> {
    fn push(&mut self, key: T) -> Result<()> {
        if self.0.replace(key).is_some_and(|prev| prev >= key) {
            return Err(bad("streamed detail order"));
        }
        Ok(())
    }
}

fn take(left: &mut u64) -> Result<()> {
    *left = left
        .checked_sub(1)
        .ok_or_else(|| bad("streamed detail count"))?;
    Ok(())
}

fn exhausted(left: u64) -> Result<()> {
    if left != 0 {
        return Err(bad("streamed detail count"));
    }
    Ok(())
}
