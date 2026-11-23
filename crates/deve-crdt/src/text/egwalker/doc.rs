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

/// The visible document.
#[derive(Clone, Debug)]
pub(super) struct Doc {
    seq: Seq<Span>,
}

impl Default for Doc {
    fn default() -> Self {
        Self::with_capacity(CAP)
    }
}

impl Doc {
    /// An empty document whose tree nodes hold at most `cap` entries (tests
    /// use small values to exercise splits).
    pub(super) fn with_capacity(cap: usize) -> Self {
        Self { seq: Seq::new(cap) }
    }

    /// Number of visible characters.
    pub(super) fn len(&self) -> usize {
        self.seq.total()
    }

    /// The spans, in document order.
    pub(super) fn spans(&self) -> impl Iterator<Item = &Span> + '_ {
        self.seq.iter()
    }

    /// Splits so that a span starts at visible position `pos`, and returns
    /// that span's cursor (or the end).
    fn boundary(&mut self, pos: usize) -> Cursor {
        let Some((c, off)) = self.seq.find(pos, id) else {
            return self.seq.end();
        };
        if off == 0 {
            return c;
        }
        let s = *self.seq.get(c);
        let off32 = u32::try_from(off).expect("offset inside a u32 span");
        self.seq.update(c, |h| h.len = off32);
        let after = self.seq.next_position(c);
        self.seq
            .insert(
                after,
                Span {
                    start: s.start + off32,
                    len: s.len - off32,
                },
            )
            .0
    }

    /// Inserts the characters `start .. start + len` at visible position
    /// `pos ≤ len()`. Precondition: they are new (D3) and numbered above
    /// every character already present, so that only the span before them
    /// can continue into them (D2).
    pub(super) fn insert(&mut self, pos: usize, start: u32, len: u32) {
        debug_assert!(pos <= self.len() && len > 0);
        let c = self.boundary(pos);
        if let Some(p) = self.seq.prev(c) {
            let prev = *self.seq.get(p);
            if prev.start + prev.len == start {
                self.seq.update(p, |s| s.len += len);
                return;
            }
        }
        self.seq.insert(c, Span { start, len });
    }

    /// Inserts the characters `start .. start + len`, which are not
    /// present (D3), at visible position `pos ≤ len()`, merging with the
    /// spans before and after them where they continue each other (D2).
    pub(super) fn reinsert(&mut self, pos: usize, start: u32, len: u32) {
        debug_assert!(pos <= self.len() && len > 0);
        let c = self.boundary(pos);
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
    }

    /// Deletes `len` visible characters from position `pos`, and returns
    /// the smallest character number among them. Precondition: `0 < len`
    /// and `pos + len ≤ len()`.
    pub(super) fn delete(&mut self, pos: usize, len: usize) -> u32 {
        debug_assert!(len > 0 && pos + len <= self.len());
        let mut left = len;
        let mut min = u32::MAX;
        while left > 0 {
            let c = self.boundary(pos);
            let s = *self.seq.get(c);
            // The removed piece starts at `s.start`, its smallest number.
            min = min.min(s.start);
            if s.len as usize <= left {
                self.seq.remove(c);
                left -= s.len as usize;
            } else {
                let cut = u32::try_from(left).expect("less than a u32 span");
                self.seq.update(c, |s| {
                    s.start += cut;
                    s.len -= cut;
                });
                left = 0;
            }
        }
        // The spans on both sides of the gap may now continue each other.
        if let Some((c, 0)) = self.seq.find(pos, id)
            && let Some(p) = self.seq.prev(c)
        {
            let (a, b) = (*self.seq.get(p), *self.seq.get(c));
            if a.start + a.len == b.start {
                self.seq.remove(c);
                self.seq.update(p, |s| s.len += b.len);
            }
        }
        min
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
                            doc.insert(pos, next, l);
                            model.splice(pos..pos, next..next + l);
                            next += l;
                            last_end = Some(pos + l as usize);
                        } else if !model.is_empty() {
                            let pos = p % model.len();
                            let len = (l as usize).min(model.len() - pos);
                            doc.delete(pos, len);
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

    /// Typing forward is one span; deleting its middle and then the rest
    /// of the gap's neighbourhood re-merges what continues.
    #[test]
    fn spans_split_and_merge_at_character_boundaries() {
        let mut doc = Doc::with_capacity(3);
        for n in 0..10 {
            doc.insert(n as usize, n, 1);
        }
        assert_eq!(doc.span_count(), 1);
        doc.insert(4, 10, 2); // 0123 [10 11] 456789
        assert_eq!(doc.span_count(), 3);
        doc.delete(4, 2); // the inserted pair: 0..10 continues again
        assert_eq!(doc.span_count(), 1);
        assert_eq!(flatten(&doc), (0..10).collect::<Vec<_>>());
        doc.delete(0, 10);
        assert_eq!((doc.len(), doc.span_count()), (0, 0));
        doc.check().unwrap();
    }
}
