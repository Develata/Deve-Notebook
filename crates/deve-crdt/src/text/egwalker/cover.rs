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
//! All of this needs right answers from [`ReplayPast`](crate::ReplayPast). A
//! pass that finds another length than the stored one is an error, but a
//! right length does not prove the ops right. An op that a wrong "no" left
//! out at either end stays out, and nothing notices. An insert that a wrong
//! "yes" brought in is an error at once, since its characters are not in the
//! prepare version; so is a delete, unless something else in the `Undo`'s
//! past deletes the same characters. Then it is found at a later event, or
//! never. And one wrong "yes" about an earlier `Undo` takes over all that it
//! covers. That is a limit of this form, until the checksums below the store
//! (D119) make a wrong answer an error (D121).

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
    /// Cost if the cover is not complete, with `b` the ops of the intent
    /// between its ends: `O((P + E + b) log n)`, where `P` is the number of
    /// the `Undo`'s parents and `E` that of the parent links of the events
    /// in its past from the oldest covered op on. Links, not events: `k`
    /// events that each name `k` below them have `k²`. The newest op is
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
    /// Cost, with `c` ops of the intent in the whole replica: `O(c)` steps
    /// and at most `c + 1` lookups ([`Past::contains`]).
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
