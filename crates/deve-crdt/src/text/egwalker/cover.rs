//! What an `Undo` covers, and how the store keeps it (D114).
//!
//! An `Undo` covers every insert and delete of its intent key in its replay
//! past (`docs/work/1b-undo.md` §1). `m` undos of one intent of `n` ops
//! would keep `n · m` indices if each kept its list, though the graph has
//! only `n + m` events. So of a cover of more than [`listed::TEXT`] ops the
//! store keeps its two ends, the oldest op and the newest, and its length.
//!
//! That is enough. Let `C` be the cover, `x` its newest op in order of
//! arrival, and `B` the ops of the intent up to `x`, `x` included. `C` is a
//! subset of `B`, so `C = B` if both have the same length, which is so iff
//! the intent chain ends after `|C|` ops down from `x`. No op ever enters
//! `B` later. If `B` is longer, one pass over the `Undo`'s past, down to the
//! oldest op, finds `C`.
//!
//! A cover of one or two ops is the same in both forms.
//!
//! All of this needs right answers from [`ReplayPast`](crate::ReplayPast).
//! A different length on replay is an error. An equal length does not
//! establish membership. For example, a wrong "no" at an end can move the
//! stored end and escape every length check. A wrong "yes" about an absent
//! insert fails at once when the walker tries to hide it. An extra delete
//! can escape the initial check if another delete hides its targets. Even
//! if the length agrees, merging its branch later can fail a structural
//! check in the walker. One wrong "yes" about an earlier `Undo` may also
//! import its whole cover. D121 accepts that a wrong answer can go
//! undetected pending the store checksums of D119.

use super::Past;
use super::store::{Kind, Store, Stored};
use super::walker;
use crate::listed;
use crate::replay::{ApplyError, ReplayMetrics, Step};
use deve_model::IntentKey;

/// The two ends of a cover, given in ascending order, if it is too long for
/// a list.
pub(super) fn ends(cover: &[u32]) -> Option<[u32; 2]> {
    match cover {
        [oldest, .., newest] if cover.len() > listed::listed(listed::TEXT) => {
            Some([*oldest, *newest])
        }
        _ => None,
    }
}

impl Store {
    /// The `len` ops of an intent that end at `newest`, ascending, if the
    /// intent has no older ones (module docs). `O(len)`.
    fn complete(&self, newest: u32, len: usize) -> Option<Vec<u32>> {
        let mut chain = self.chain(newest);
        let mut cover = Vec::with_capacity(len);
        cover.extend(chain.by_ref().take(len));
        cover.reverse();
        (cover.len() == len && chain.next().is_none()).then_some(cover)
    }

    /// The cover of `len` ops of the stored `undo`, ascending, from its two
    /// ends. In a store that broke an invariant it can have another length.
    ///
    /// Cost for an incomplete cover in a replica of `n` events is
    /// `O((P + E + b) log(2 + n))`. Here `b` counts the intent's ops
    /// between the ends inclusive, `P` the `Undo`'s parents and `E` all
    /// parent links scanned from ancestors at or above the oldest end.
    /// The walk inserts into a B-tree set, and each candidate probes it.
    /// A layer of `k` events naming `k` each has `k²` links. The newest op is
    /// stored and the chain leads down from it, so no later op of the intent
    /// is read. `visit` is called for each link that ends at the oldest op or
    /// above it.
    pub(super) fn covered(
        &self,
        undo: u32,
        [oldest, newest]: [u32; 2],
        len: usize,
        visit: impl FnMut(),
    ) -> Vec<u32> {
        self.complete(newest, len).unwrap_or_else(|| {
            let parents = self.parents_vec(undo);
            let past = walker::walk_closure(self, &parents, oldest, visit);
            let between = self.chain(newest).take_while(|&o| o >= oldest);
            let mut cover: Vec<u32> = between.filter(|o| past.contains(o)).collect();
            cover.reverse();
            cover
        })
    }

    /// The cover of the stored `undo`, ascending, or nothing if only a pass
    /// can find it.
    fn cover_at_hand(&self, undo: u32) -> Step<Vec<u32>> {
        let r = self.try_rec(undo)?;
        if r.kind != Kind::Undo {
            return Err("text cover: not an undo");
        }
        Ok(match self.stored_ctl(undo)? {
            Stored::List(range) => self.pool(range).collect(),
            Stored::Ends([_, newest]) => self.complete(newest, r.len as usize).unwrap_or_default(),
        })
    }

    /// The inserts and deletes of `target` in `past`, ascending.
    ///
    /// Where the caller supplied the past, the newest `Undo` of the intent
    /// comes first. If it is in the past, so is everything it covers, and
    /// its cover is taken over if it can be read without a pass. Every other
    /// op of the intent is looked up on its own.
    ///
    /// For `c` primary ops of the intent, `a` authors and `p` parents,
    /// finding the chain takes a B-tree lookup in `O(log(2 + a))` and a
    /// hash lookup (expected constant time). Walking it and copying a
    /// known cover take `O(c)`. With a supplied past there is at most one
    /// binary search of the parents in `O(log(2 + p))`.
    ///
    /// Add at most `c + 1` calls of [`Past::contains`]. Below the critical
    /// prefix each costs constant time. Otherwise each asks the supplied
    /// source, or probes a B-tree set in `O(log(2 + n))` for `n` events.
    /// The latter path also builds the set once, on demand, in
    /// `O((p + E) log(2 + n))` for `E` parent links scanned above the prefix.
    pub(super) fn cover(
        &self,
        target: &IntentKey,
        past: &mut Past<'_, '_>,
        metrics: &mut ReplayMetrics,
    ) -> Result<Vec<u32>, ApplyError> {
        let Some((op, undo)) = self.newest(target) else {
            return Ok(Vec::new());
        };
        let mut known = Vec::new();
        if let Some(undo) = undo
            && past.supplied.is_some()
            // A parent is in the past.
            && (past.parents.binary_search(&undo).is_ok() || past.contains(undo, metrics)?)
        {
            known = self.cover_at_hand(undo)?;
        }
        let mut cover = Vec::new();
        for o in self.chain(op) {
            if known.last() == Some(&o) {
                known.pop();
            } else if !past.contains(o, metrics)? {
                continue;
            }
            cover.push(o);
        }
        cover.reverse();
        Ok(cover)
    }
}

#[cfg(test)]
mod tests;
