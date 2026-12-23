//! The visible document as runs of character numbers (store module docs,
//! "Numbering") in an order-statistic B-tree.
//!
//! A [`Span`] `{start, len}` stands for the visible characters numbered
//! `start .. start + len`, in that order. Consecutive keystrokes get
//! consecutive numbers, so typing forms one span across many events; the
//! identity, value and author of each character are looked up in the event
//! store only when [`Doc`] is materialized. 8 bytes per span instead of
//! 72 bytes per character (a `VisibleChar`), and `O(log S)` edits instead of
//! an `O(N)` vector splice.
//!
//! # Invariants (checked by [`Doc::check`])
//!
//! - **(D1)** the B-tree invariants of `seq`, with the metric "visible
//!   characters";
//! - **(D2) maximal spans:** no span is empty, and no two adjacent spans
//!   continue each other (`a.start + a.len ≠ b.start`), so the
//!   representation of a document is unique;
//! - **(D3) distinct characters:** no number appears twice.
//!
//! **Undo (Phase 1b, B3).** A character hidden by an undo, or by a delete,
//! can come back. [`Doc::reinsert`] puts its number back at its effect
//! position, merging with the span on either side (D2); the caller inserts
//! only on a net hidden-to-visible change of the whole event, so a number
//! is never inserted twice (D3).
//!
//! **Edit log (Phase 1b, B6.7, D41).** [`Doc::start_log`] turns on a log of
//! [`Edit`]s, which `EgWalkerText::apply_reporting` converts into the
//! visible document's changes. **Invariant (L):** every change to the
//! character sequence goes through [`Doc::insert`], [`Doc::reinsert`] or
//! [`Doc::delete`], and each records exactly the edit it makes, at the
//! position it makes it, once at its entry. `boundary` and the merge at the
//! end of `delete` change the tree, never the sequence, and record nothing.
//! So, with the log on, replaying the logged edits in order on the sequence
//! as it was when the log started gives the sequence now. With the log off
//! (always, outside `apply_reporting`) recording is one branch.

use super::heap;
use super::seq::{Cursor, Item, Seq};

/// Leaf and fan-out capacity. Spans are 8 bytes, so a leaf is 512 bytes.
pub(super) const CAP: usize = 64;

/// Visible characters numbered `start .. start + len`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Span {
    pub(super) start: u32,
    pub(super) len: u32,
}

impl Item for Span {
    type Sum = usize;
    fn summary(&self) -> usize {
        self.len as usize
    }
}

fn id(s: &usize) -> usize {
    *s
}

/// One change to the character sequence, as [`Doc`] made it: positions are
/// in the sequence as it stood just before the edit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Edit {
    /// The characters numbered `start .. start + len` now occupy positions
    /// `pos .. pos + len`. They belong to the insert event `event`, or to
    /// the event being applied if `None` ([`Doc::insert`]), so the reporter
    /// decodes them without a character-number lookup.
    Insert {
        pos: u32,
        event: Option<u32>,
        start: u32,
        len: u32,
    },
    /// The `len` characters at positions `pos .. pos + len` are gone.
    Delete { pos: u32, len: u32 },
}

/// The visible document.
#[derive(Clone, Debug)]
pub(super) struct Doc {
    seq: Seq<Span>,
    /// The edit log (module docs, "Edit log"); `None` when off.
    log: Option<Vec<Edit>>,
}

impl Default for Doc {
    fn default() -> Self {
        Self::with_capacity(CAP)
    }
}

use crate::replay::Step;

impl Doc {
    /// `Seq::has_free_nodes`. Test support.
    #[cfg(test)]
    pub(super) fn has_free_nodes(&self) -> bool {
        self.seq.has_free_nodes()
    }

    /// The bytes of its containers (`heap` module docs).
    pub(super) fn heap(&self) -> usize {
        let Self { seq, log } = self;
        seq.heap() + log.as_ref().map_or(0, heap::vec)
    }

    /// An empty document whose tree nodes hold at most `cap` entries (tests
    /// use small values to exercise splits).
    pub(super) fn with_capacity(cap: usize) -> Self {
        Self {
            seq: Seq::new(cap),
            log: None,
        }
    }

    /// Turns the edit log on, appending to `buf` (normally empty, so its
    /// capacity is reused). Precondition: the log is off.
    pub(super) fn start_log(&mut self, buf: Vec<Edit>) {
        debug_assert!(self.log.is_none(), "the edit log is already on");
        self.log = Some(buf);
    }

    /// Whether the edit log is on: between calls only if a reporting call
    /// stopped without turning it off (a panic).
    pub(super) fn logging(&self) -> bool {
        self.log.is_some()
    }

    /// Turns the edit log off and returns it (`None` if it was off).
    pub(super) fn take_log(&mut self) -> Option<Vec<Edit>> {
        self.log.take()
    }

    /// Records `edit` if the log is on (invariant (L)).
    #[inline]
    fn record(&mut self, edit: impl FnOnce() -> Edit) {
        if let Some(log) = &mut self.log {
            log.push(edit());
        }
    }

    /// Number of visible characters.
    pub(super) fn len(&self) -> usize {
        self.seq.total()
    }

    /// The spans, in document order.
    pub(super) fn spans(&self) -> impl Iterator<Item = &Span> + '_ {
        self.seq.iter()
    }

    /// The parts of the spans that cover visible positions `lo..hi`, in
    /// document order, without changing the document. Precondition:
    /// `lo ≤ hi ≤ len()`.
    pub(super) fn spans_in(&self, lo: usize, hi: usize) -> Step<impl Iterator<Item = Span> + '_> {
        if lo > hi || hi > self.len() {
            return Err("document spans: range");
        }
        let mut left = u32::try_from(hi - lo).map_err(|_| "document spans: length")?;
        let mut at = match self.seq.locate(lo, id)? {
            Some((c, off)) if left > 0 => {
                let off = u32::try_from(off).map_err(|_| "document spans: offset")?;
                Some((c, off))
            }
            _ => None,
        };
        Ok(std::iter::from_fn(move || {
            let (c, off) = at?;
            let s = *self.seq.get(c);
            let len = (s.len - off).min(left);
            left -= len;
            at = (left > 0)
                .then(|| self.seq.next(c))
                .flatten()
                .map(|c| (c, 0));
            Some(Span {
                start: s.start + off,
                len,
            })
        }))
    }

    /// Splits so that a span starts at visible position `pos`, and returns
    /// that span's cursor (or the end).
    fn boundary(&mut self, pos: usize) -> Step<Option<Cursor>> {
        let Some((c, off)) = self.seq.locate(pos, id)? else {
            return Ok(None);
        };
        if off == 0 {
            return Ok(Some(c));
        }
        let s = *self.seq.get(c);
        let off32 = u32::try_from(off).map_err(|_| "document boundary: span offset")?;
        self.seq.update(c, |h| h.len = off32);
        let after = self.seq.next_position(c);
        Ok(Some(
            self.seq
                .insert(
                    after,
                    Span {
                        start: s.start + off32,
                        len: s.len - off32,
                    },
                )
                .0,
        ))
    }

    /// Inserts the characters `start .. start + len` at visible position
    /// `pos ≤ len()`. Precondition: they are new (D3) and numbered above
    /// every character already present, so that only the span before them
    /// can continue into them (D2). So they are characters of the event
    /// being applied, which the log records as `event: None`.
    pub(super) fn insert(&mut self, pos: usize, start: u32, len: u32) -> Step<()> {
        let c = self.boundary(pos)?.unwrap_or_else(|| self.seq.end());
        if len == 0 {
            return Err("document insert: empty span");
        }
        self.record(|| Edit::Insert {
            pos: to_u32(pos),
            event: None,
            start,
            len,
        });
        if let Some(p) = self.seq.prev(c) {
            let prev = *self.seq.get(p);
            if prev.start + prev.len == start {
                self.seq.update(p, |s| s.len += len);
                return Ok(());
            }
        }
        self.seq.insert(c, Span { start, len });
        Ok(())
    }

    /// Inserts the characters `start .. start + len`, which are not
    /// present (D3), at visible position `pos ≤ len()`, merging with the
    /// spans before and after them where they continue each other (D2).
    /// Precondition: they are characters of the insert event `event` (for
    /// the log only).
    pub(super) fn reinsert(&mut self, pos: usize, event: u32, start: u32, len: u32) -> Step<()> {
        let c = self.boundary(pos)?.unwrap_or_else(|| self.seq.end());
        if len == 0 {
            return Err("document reinsert: empty span");
        }
        self.record(|| Edit::Insert {
            pos: to_u32(pos),
            event: Some(event),
            start,
            len,
        });
        let prev = self.seq.prev(c).filter(|&p| {
            let s = self.seq.get(p);
            s.start + s.len == start
        });
        let next = self
            .seq
            .normalize(c)
            .filter(|&n| start + len == self.seq.get(n).start);
        match (prev, next) {
            (Some(p), Some(n)) => {
                // Removing `n` leaves `p` where it is: `p` is earlier in the
                // same leaf or in another leaf.
                let b = self.seq.remove(n);
                self.seq.update(p, |s| s.len += len + b.len);
            }
            (Some(p), None) => self.seq.update(p, |s| s.len += len),
            (None, Some(n)) => self.seq.update(n, |s| {
                s.start = start;
                s.len += len;
            }),
            (None, None) => {
                self.seq.insert(c, Span { start, len });
            }
        }
        Ok(())
    }

    /// Deletes `len` visible characters from position `pos`, and returns
    /// the smallest character number among them. Precondition: `0 < len`
    /// and `pos + len ≤ len()`.
    pub(super) fn delete(&mut self, pos: usize, len: usize) -> Step<u32> {
        if len == 0 {
            return Err("document delete: empty span");
        }
        self.record(|| Edit::Delete {
            pos: to_u32(pos),
            len: to_u32(len),
        });
        let mut left = len;
        let mut min = u32::MAX;
        while left > 0 {
            let c = self
                .boundary(pos)?
                .ok_or("document delete: end with characters left")?;
            let s = *self.seq.get(c);
            // The removed piece starts at `s.start`, its smallest number.
            min = min.min(s.start);
            if s.len as usize <= left {
                self.seq.remove(c);
                left -= s.len as usize;
            } else {
                let cut = u32::try_from(left).map_err(|_| "document delete: span offset")?;
                self.seq.update(c, |s| {
                    s.start += cut;
                    s.len -= cut;
                });
                left = 0;
            }
        }
        // The spans on both sides of the gap may now continue each other.
        if let Some((c, 0)) = self.seq.locate(pos, id)?
            && let Some(p) = self.seq.prev(c)
        {
            let (a, b) = (*self.seq.get(p), *self.seq.get(c));
            if a.start + a.len == b.start {
                self.seq.remove(c);
                self.seq.update(p, |s| s.len += b.len);
            }
        }
        Ok(min)
    }

    /// Number of spans.
    pub(super) fn span_count(&self) -> usize {
        self.seq.len()
    }

    /// Checks (D1)–(D3). Test support.
    pub(super) fn check(&self) -> Result<(), String> {
        self.seq.check()?;
        let spans: Vec<Span> = self.spans().copied().collect();
        if spans.iter().any(|s| s.len == 0) {
            return Err("empty span".into());
        }
        if spans
            .windows(2)
            .any(|w| w[0].start + w[0].len == w[1].start)
        {
            return Err("adjacent spans continue each other".into());
        }
        let mut sorted = spans;
        sorted.sort_by_key(|s| s.start);
        if sorted
            .windows(2)
            .any(|w| w[0].start + w[0].len > w[1].start)
        {
            return Err("a character appears twice".into());
        }
        Ok(())
    }
}

/// A position or length in the document. The document holds distinct
/// character numbers below `u32::MAX` (store module docs, "Numbering"), so
/// both fit.
fn to_u32(n: usize) -> u32 {
    u32::try_from(n).expect("document positions fit in u32")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed, TestRunner};

    fn flatten(doc: &Doc) -> Vec<u32> {
        doc.spans().flat_map(|s| s.start..s.start + s.len).collect()
    }

    /// Random inserts of fresh numbers and random deletes against a
    /// `Vec<u32>` model, at small capacities. Inserts at the end of the
    /// previous insert continue its span, so spans merge and split at
    /// character boundaries.
    #[test]
    fn matches_a_vec_model() {
        let op = prop_oneof![
            (any::<bool>(), 0..1000usize, 1..5u32).prop_map(|(c, p, l)| (true, c, p, l)),
            (Just(false), 0..1000usize, 1..5u32).prop_map(|(c, p, l)| (false, c, p, l)),
        ];
        let mut runner = TestRunner::new(Config {
            cases: 64,
            rng_seed: RngSeed::Fixed(0xd0c_0001),
            failure_persistence: None,
            ..Config::default()
        });
        runner
            .run(
                &(3..6usize, proptest::collection::vec(op, 0..300)),
                |(cap, ops)| {
                    let mut doc = Doc::with_capacity(cap);
                    let mut model: Vec<u32> = Vec::new();
                    let mut next = 0u32;
                    let mut last_end = None;
                    for (insert, continue_typing, p, l) in ops {
                        if insert {
                            let pos = match (continue_typing, last_end) {
                                (true, Some(e)) if e <= model.len() => e,
                                _ => p % (model.len() + 1),
                            };
                            doc.insert(pos, next, l).unwrap();
                            model.splice(pos..pos, next..next + l);
                            next += l;
                            last_end = Some(pos + l as usize);
                        } else if !model.is_empty() {
                            let pos = p % model.len();
                            let len = (l as usize).min(model.len() - pos);
                            doc.delete(pos, len).unwrap();
                            model.drain(pos..pos + len);
                            last_end = None;
                        }
                        doc.check().map_err(TestCaseError::fail)?;
                        prop_assert_eq!(flatten(&doc), model.clone());
                        prop_assert_eq!(doc.len(), model.len());
                    }
                    Ok(())
                },
            )
            .unwrap();
    }

    /// Invariant (L): with the log on, replaying the logged edits on the
    /// sequence as it was when the log started gives the sequence now, for
    /// random inserts, reinserts of deleted numbers and deletes; with the
    /// log off nothing is recorded.
    #[test]
    fn the_edit_log_replays_to_the_document() {
        let mut runner = TestRunner::new(Config {
            cases: 64,
            rng_seed: RngSeed::Fixed(0xd0c_0002),
            failure_persistence: None,
            ..Config::default()
        });
        let op = (0..3u8, 0..1000usize, 1..5u32, 0..1000usize);
        runner
            .run(
                &(
                    3..6usize,
                    proptest::collection::vec(op, 0..200),
                    0..200usize,
                ),
                |(cap, ops, log_from)| {
                    let mut doc = Doc::with_capacity(cap);
                    let mut gone: Vec<u32> = Vec::new();
                    let mut next = 0u32;
                    let mut snapshot = None;
                    for (step, (kind, p, l, pick)) in ops.into_iter().enumerate() {
                        if step == log_from {
                            snapshot = Some(flatten(&doc));
                            doc.start_log(Vec::new());
                        }
                        let len = doc.len();
                        match kind {
                            0 => {
                                doc.insert(p % (len + 1), next, l).unwrap();
                                next += l;
                            }
                            1 if !gone.is_empty() => {
                                let n = gone.swap_remove(pick % gone.len());
                                doc.reinsert(p % (len + 1), 0, n, 1).unwrap();
                            }
                            _ if len > 0 => {
                                let pos = p % len;
                                let l = (l as usize).min(len - pos);
                                let before = flatten(&doc);
                                doc.delete(pos, l).unwrap();
                                gone.extend_from_slice(&before[pos..pos + l]);
                            }
                            _ => {}
                        }
                    }
                    let log = doc.take_log();
                    prop_assert_eq!(log.is_some(), snapshot.is_some());
                    if let (Some(mut text), Some(log)) = (snapshot, log) {
                        for edit in log {
                            match edit {
                                Edit::Insert {
                                    pos, start, len, ..
                                } => {
                                    let pos = pos as usize;
                                    text.splice(pos..pos, start..start + len);
                                }
                                Edit::Delete { pos, len } => {
                                    text.drain(pos as usize..(pos + len) as usize);
                                }
                            }
                        }
                        prop_assert_eq!(text, flatten(&doc));
                    }
                    prop_assert!(doc.take_log().is_none());
                    Ok(())
                },
            )
            .unwrap();
    }

    /// Typing forward is one span; deleting its middle and then the rest
    /// of the gap's neighbourhood re-merges what continues.
    #[test]
    fn spans_split_and_merge_at_character_boundaries() {
        let mut doc = Doc::with_capacity(3);
        for n in 0..10 {
            doc.insert(n as usize, n, 1).unwrap();
        }
        assert_eq!(doc.span_count(), 1);
        doc.insert(4, 10, 2).unwrap(); // 0123 [10 11] 456789
        assert_eq!(doc.span_count(), 3);
        doc.delete(4, 2).unwrap(); // the inserted pair: 0..10 continues again
        assert_eq!(doc.span_count(), 1);
        assert_eq!(flatten(&doc), (0..10).collect::<Vec<_>>());
        doc.delete(0, 10).unwrap();
        assert_eq!((doc.len(), doc.span_count()), (0, 0));
        doc.check().unwrap();
    }

    /// A position past the end is an error at the point of use, in
    /// `insert`, `reinsert` and `delete`, and the document is unchanged
    /// after each; the end itself is a legal insert and reinsert position.
    #[test]
    fn trusted_doc_positions_past_the_end() {
        crate::within(20, || {
            let mut doc = Doc::with_capacity(3);
            doc.insert(0, 0, 4).unwrap();
            doc.delete(1, 2).unwrap(); // 0 3 visible; 1 2 deleted
            let before = flatten(&doc);
            assert_eq!(before, vec![0, 3]);
            assert_eq!(doc.insert(3, 10, 1), Err("sequence locate: out of range"));
            assert_eq!(flatten(&doc), before);
            assert_eq!(
                doc.reinsert(3, 0, 1, 1),
                Err("sequence locate: out of range")
            );
            assert_eq!(flatten(&doc), before);
            assert_eq!(doc.delete(3, 1), Err("sequence locate: out of range"));
            assert_eq!(flatten(&doc), before);
            assert_eq!(
                doc.delete(2, 1),
                Err("document delete: end with characters left")
            );
            assert_eq!(flatten(&doc), before);
            doc.check().unwrap();
            doc.reinsert(2, 0, 1, 2).unwrap(); // at the end: 0 3 1 2
            doc.insert(4, 10, 1).unwrap(); // at the end
            assert_eq!(flatten(&doc), vec![0, 3, 1, 2, 10]);
            doc.check().unwrap();
        });
    }

    /// A delete that meets the end with characters left fails there; the
    /// characters it already removed stay removed (the caller discards the
    /// replica on `Err`).
    #[test]
    fn trusted_doc_delete_across_the_end() {
        crate::within(20, || {
            let mut doc = Doc::with_capacity(3);
            doc.insert(0, 0, 2).unwrap();
            assert_eq!(
                doc.delete(1, 2),
                Err("document delete: end with characters left")
            );
            assert_eq!(flatten(&doc), vec![0]);
        });
    }
}
