use super::{Edit, EgWalkerText, Kind};
use crate::text::ChangeSink;
use crate::{LogCorrupt, ReplayPast};
use deve_model::{ActorId, OpId, TextEvent};

impl EgWalkerText {
    /// Replays an admitted event and reports its visible changes in runs.
    ///
    /// The preconditions of [`Self::apply_admitted`] apply. Insertion runs
    /// name one source op each. An insert from [`Self::apply_reporting`]
    /// can comprise several such runs at consecutive positions. Runs are
    /// not guaranteed maximal: one callback can continue the previous one
    /// (same op, consecutive offsets, adjacent positions).
    ///
    /// On error the sink receives no callbacks. Discard the replica.
    /// Reporting uses time and storage proportional to the edit log.
    pub fn apply_admitted_reporting(
        &mut self,
        event: &TextEvent,
        past: &mut impl ReplayPast,
        sink: &mut (impl ChangeSink + ?Sized),
    ) -> Result<(), LogCorrupt> {
        if self.doc.logging() {
            return Err(LogCorrupt {
                event: event.id,
                reason: "text reporting: edit log already on",
            });
        }
        let applied = self.store.len();
        self.doc.start_log(Vec::new());
        let result = self.apply_admitted(event, past);
        let log = self.doc.take_log().unwrap_or_default();
        result?;
        self.report_admitted_edits(log, applied, event.id, sink)
    }

    fn report_admitted_edits(
        &self,
        mut log: Vec<Edit>,
        applied: usize,
        event: OpId,
        sink: &mut (impl ChangeSink + ?Sized),
    ) -> Result<(), LogCorrupt> {
        let applied = self
            .check_edits(&log, applied)
            .map_err(|reason| LogCorrupt { event, reason })?;
        coalesce_deletes(&mut log);
        for edit in log {
            match edit {
                Edit::Insert {
                    pos,
                    event,
                    start,
                    len,
                } => {
                    let op = event.unwrap_or(applied);
                    let offset = start - self.store.rec(op).chars_start;
                    sink.insert(pos, self.store.id(op), offset, len);
                }
                Edit::Delete { pos, len } => sink.delete(pos, len),
            }
        }
        Ok(())
    }

    /// The author and borrowed character values of a slice of an insert,
    /// even if some or all of the characters are hidden. Returns `None`
    /// for an unknown op, a non-insert, or an out-of-bounds slice.
    pub fn text_of(
        &self,
        op: OpId,
        offset: u32,
        len: u32,
    ) -> Option<(ActorId, impl Iterator<Item = char> + '_)> {
        let event = self.store.find(&op)?;
        let r = self.store.rec(event);
        let end = offset.checked_add(len)?;
        if r.kind != Kind::Insert || end > r.len {
            return None;
        }
        let chars = self
            .store
            .char_slices(r.chars_start + offset, r.chars_start + end)
            .flatten()
            .copied();
        Some((self.store.author(event), chars))
    }

    /// Streams the visible document as `(op, offset, len)` runs.
    /// Splits a document span at source insert boundaries.
    pub fn visible_runs(&self) -> impl Iterator<Item = (OpId, u32, u32)> + '_ {
        self.runs_of(self.doc.spans().copied())
    }

    /// Plain text for the benchmark, in document order. Each span is a
    /// range in the character store, even across source inserts. Reading
    /// values needs neither an event lookup nor the identity of a run.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn visible_values(&self) -> impl Iterator<Item = char> + '_ {
        self.doc
            .spans()
            .flat_map(|s| self.store.char_slices(s.start, s.start + s.len))
            .flatten()
            .copied()
    }

    /// Number of visible characters, in constant time.
    pub fn visible_len(&self) -> u32 {
        // Fewer than `u32::MAX` characters are ever inserted: the replica
        // refuses an event past that (`ReplayError::CapacityExceeded`).
        self.doc.len() as u32
    }

    /// The visible runs `(op, offset, len)` of the positions in `range`, as
    /// [`Self::visible_runs`] splits them. A range past the end is cut at
    /// [`Self::visible_len`]; an empty or reversed one gives nothing.
    pub fn visible_runs_in(
        &self,
        range: std::ops::Range<u32>,
    ) -> impl Iterator<Item = (OpId, u32, u32)> + '_ {
        let hi = range.end.min(self.visible_len()) as usize;
        let lo = (range.start as usize).min(hi);
        let spans = self
            .doc
            .spans_in(lo, hi)
            .expect("a clamped range is inside the document");
        self.runs_of(spans)
    }

    /// Splits spans of character numbers at their inserts' boundaries.
    fn runs_of<'a>(
        &'a self,
        spans: impl Iterator<Item = super::doc::Span> + 'a,
    ) -> impl Iterator<Item = (OpId, u32, u32)> + 'a {
        spans.flat_map(move |span| {
            let mut start = span.start;
            let end = span.start + span.len;
            std::iter::from_fn(move || {
                if start == end {
                    return None;
                }
                let event = self
                    .store
                    .event_of_char(start)
                    .expect("visible span is backed by an insert");
                let r = self.store.rec(event);
                let stop = end.min(r.chars_start + r.len);
                let run = (self.store.id(event), start - r.chars_start, stop - start);
                start = stop;
                Some(run)
            })
        })
    }
}

/// Apply the same cascading delete merges as `report`, using the checked
/// edit buffer itself as the stack. Inserts separate groups of deletes.
fn coalesce_deletes(log: &mut Vec<Edit>) {
    let mut written = 0;
    for read in 0..log.len() {
        let mut edit = log[read];
        if let Edit::Delete { mut pos, mut len } = edit {
            while let [.., Edit::Delete { pos: p, len: l }] = log[..written] {
                if p != pos && pos + len != p {
                    break;
                }
                pos = p.min(pos);
                len += l;
                written -= 1;
            }
            edit = Edit::Delete { pos, len };
        }
        log[written] = edit;
        written += 1;
    }
    log.truncate(written);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextReplica;
    use deve_model::{Frontier, IntentId, TextOp};

    #[derive(Default)]
    struct Count(usize);

    impl ChangeSink for Count {
        fn insert(&mut self, _: u32, _: OpId, _: u32, _: u32) {
            self.0 += 1;
        }

        fn delete(&mut self, _: u32, _: u32) {
            self.0 += 1;
        }
    }

    #[test]
    fn admitted_reporting_checks_entire_edit_log_before_callbacks() {
        let mut r = EgWalkerText::new();
        let event = OpId::from_u64(1);
        r.apply(&TextEvent {
            id: event,
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(1),
            text_parents: Frontier::root(),
            auth_deps: Frontier::root(),
            op: TextOp::Insert {
                pos: 0,
                text: "ab".into(),
            },
        })
        .unwrap();
        let insert = |pos, start, len| Edit::Insert {
            pos,
            event: None,
            start,
            len,
        };
        let mut sink = Count::default();
        let error = r
            .report_admitted_edits(vec![insert(0, 0, 1), insert(1, 1, 2)], 0, event, &mut sink)
            .unwrap_err();
        assert_eq!(error.event, event);
        assert_eq!(error.reason, "text reporting: inserted characters");
        assert_eq!(sink.0, 0, "a damaged log exposed a callback");
    }
}
