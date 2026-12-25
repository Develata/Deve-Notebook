//! What an `Undo` covers, and how a replica keeps it (D114).
//!
//! An `Undo` covers every move of its intent key in its replay past
//! (`docs/work/1b-undo.md` §1). `m` undos of one intent of `n` moves would
//! keep `n · m` IDs if each kept its list, though the graph has only
//! `n + m` ops. So a cover of more than [`LISTED`] moves keeps two things:
//! its newest move and its length.
//!
//! That is enough. Let `C` be the cover, `x` its newest move in timestamp
//! order, and `B` the moves of the intent up to `x`, `x` included. `C` is a
//! subset of `B`, so `C = B` if both have the same length, which is so iff
//! `x` stands at index `|C| − 1` of `by_intent`. A late concurrent move that
//! sorts before `x` can make `B` longer; it never gets shorter again. Then
//! one pass over the `Undo`'s past finds `C`
//! ([`WalkSource::StoredCover`]).
//!
//! All of this needs right answers from [`ReplayPast`]. A pass that finds
//! another length than the stored one is an error, but a right length does
//! not prove the moves right: a move that a wrong "no" left out stays out.
//! So a wrong answer is found at a later event, or never. And one wrong
//! "yes" about an earlier `Undo` takes over all that it covers. That is a
//! limit of this form, until the checksums below the store (D119) make a
//! wrong answer an error (D121).

use super::{ControlOp, MoveTree, Timestamp};
use crate::replay::{ApplyError, Entry, ReplayMetrics, Step, WalkSource};
use crate::{LogCorrupt, ReplayError, ReplayPast};
use deve_model::{IntentKey, OpId, TreeEvent};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// The longest cover that is kept as a list.
const LISTED: usize = 8;

#[cfg(not(feature = "testkit"))]
const fn listed() -> usize {
    LISTED
}

// The tests run with `testkit`, so they cannot see what a product build uses.
#[cfg(not(feature = "testkit"))]
const _: () = assert!(listed() == 8);

#[cfg(feature = "testkit")]
pub(crate) use limit::{listed, with_listed};

#[cfg(feature = "testkit")]
mod limit {
    use std::cell::Cell;

    thread_local! {
        static LIMIT: Cell<usize> = const { Cell::new(super::LISTED) };
    }

    pub(crate) fn listed() -> usize {
        LIMIT.get()
    }

    /// Runs `f` with another [`super::LISTED`] on this thread.
    pub(crate) fn with_listed<T>(limit: usize, f: impl FnOnce() -> T) -> T {
        struct Restore(usize);
        impl Drop for Restore {
            fn drop(&mut self) {
                LIMIT.set(self.0);
            }
        }
        let _restore = Restore(LIMIT.replace(limit));
        f()
    }
}

/// The cover of an applied `Undo`. A function of the graph, whatever the
/// order of arrival.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Cover {
    /// At most [`LISTED`] moves, in ascending timestamp order.
    Listed(Vec<OpId>),
    /// More. Boxed, so that every other control op stays small.
    Counted(Box<Counted>),
}

/// A long cover, known by its newest move and its length.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Counted {
    target: IntentKey,
    newest: OpId,
    len: usize,
    /// The Lamport number of its oldest move, where a pass ends.
    low: u64,
}

/// The cover of an `Undo` that is being applied: the first `taken` moves of
/// its intent, then `asked`. Ascending in timestamp order. Good until the
/// next move is recorded.
pub(super) struct Fresh {
    target: IntentKey,
    taken: usize,
    asked: Vec<OpId>,
}

impl Fresh {
    fn len(&self) -> usize {
        self.taken + self.asked.len()
    }

    /// The covered moves, given the moves of every intent. It borrows those
    /// alone, so the caller can count at the same time.
    pub(super) fn moves<'a>(
        &'a self,
        by_intent: &'a BTreeMap<IntentKey, Vec<OpId>>,
    ) -> impl Iterator<Item = OpId> + 'a {
        let moves = by_intent.get(&self.target).map_or(&[][..], Vec::as_slice);
        moves[..self.taken].iter().chain(&self.asked).copied()
    }
}

impl MoveTree {
    /// The applied moves of an intent key, in ascending timestamp order.
    fn moves(&self, target: &IntentKey) -> &[OpId] {
        self.by_intent.get(target).map_or(&[], Vec::as_slice)
    }

    /// V1 for an `Undo`: the moves it covers, or `EmptyUndo` if none.
    ///
    /// A move `o` is covered iff `key(o) = target` and `o` is in the
    /// `Undo`'s replay past (§1; no horizon in rules v1). Control ops are
    /// never in `by_intent`, so they are never covered.
    ///
    /// Cost, with `c` moves of the intent in the whole replica: `apply`
    /// walks once from the smallest Lamport number among them
    /// ([`MoveTree::past_from`]), O((P + E + c) log n). The other entries
    /// ask at most `c + 1` questions ([`MoveTree::ask_cover`]).
    pub(super) fn cover(
        &self,
        event: &TreeEvent,
        target: &IntentKey,
        lamport: u64,
        entry: Entry<'_>,
        metrics: &mut ReplayMetrics,
    ) -> Result<Fresh, ApplyError> {
        let admission = entry.judges();
        let cover = match entry {
            // The checked entry places the cover as the trusted entry does.
            Entry::Checked(past) | Entry::Admitted(past) => {
                self.ask_cover(event, target, lamport, past, metrics)?
            }
            Entry::Walking => {
                let moves = self.moves(target);
                let mut asked = Vec::new();
                if let Some(oldest) = moves.first() {
                    let floor = self.events[oldest].lamport;
                    let found = self.past_from(&event.parents, floor, WalkSource::Cover, metrics);
                    asked.extend(moves.iter().copied().filter(|o| found.contains(o)));
                }
                Fresh {
                    target: *target,
                    taken: 0,
                    asked,
                }
            }
        };
        if admission {
            metrics.judgment();
        }
        if cover.len() == 0 {
            return Err(if admission {
                ReplayError::EmptyUndo(event.id).into()
            } else {
                "tree cover: empty cover".into()
            });
        }
        Ok(cover)
    }

    /// The cover by questions to `past`.
    ///
    /// The newest `Undo` of the intent comes first. If it is in the past, so
    /// is everything it covers, and its cover is taken over if it can be
    /// read without a pass. Every other move of the intent is asked about.
    /// Each answer "yes" has its Lamport guard: what is in the past has a
    /// smaller Lamport number, so it fails only on a wrong answer.
    fn ask_cover(
        &self,
        event: &TreeEvent,
        target: &IntentKey,
        lamport: u64,
        past: &mut dyn ReplayPast,
        metrics: &mut ReplayMetrics,
    ) -> Result<Fresh, ApplyError> {
        let moves = self.moves(target);
        let (mut taken, mut listed) = (0, &[][..]);
        if let Some(undo) = self.newest_undo.get(target)
            // A parent is in the past.
            && (event.parents.contains(undo) || metrics.question(past, event.id, *undo)?)
        {
            let known = self.events.get(undo).zip(self.controls.get(undo));
            let (applied, control) = known.ok_or("tree cover: undo missing")?;
            if applied.lamport >= lamport {
                return Err("tree cover: undo Lamport order".into());
            }
            match &control.op {
                ControlOp::Undo {
                    cover: Cover::Listed(moves),
                } => listed = moves,
                ControlOp::Undo {
                    cover: Cover::Counted(cover),
                } => taken = self.complete(cover).unwrap_or(0),
                ControlOp::Revert { .. } => return Err("tree cover: undo is a revert".into()),
            }
        }
        let mut asked = Vec::new();
        for &candidate in &moves[taken..] {
            if listed.first() == Some(&candidate) {
                listed = &listed[1..];
            } else if metrics.question(past, event.id, candidate)? {
                let covered = self.events.get(&candidate);
                if covered.ok_or("tree cover: move missing")?.lamport >= lamport {
                    return Err("tree cover: move Lamport order".into());
                }
            } else {
                continue;
            }
            asked.push(candidate);
        }
        Ok(Fresh {
            target: *target,
            taken,
            asked,
        })
    }

    /// What is kept of a non-empty cover.
    pub(super) fn keep(&self, fresh: &Fresh) -> Cover {
        let mut ordered = fresh.moves(&self.by_intent);
        if fresh.len() <= listed() {
            // Room for exactly these moves.
            let mut list = Vec::with_capacity(fresh.len());
            list.extend(ordered);
            return Cover::Listed(list);
        }
        let oldest = ordered.next().expect("a cover is not empty");
        let newest = fresh.asked.last();
        let newest = newest.unwrap_or_else(|| &self.moves(&fresh.target)[fresh.taken - 1]);
        Cover::Counted(Box::new(Counted {
            target: fresh.target,
            newest: *newest,
            len: fresh.len(),
            low: self.events[&oldest].lamport,
        }))
    }

    /// The length of `cover` if it is all moves of its intent up to its
    /// newest one (module docs).
    fn complete(&self, cover: &Counted) -> Option<usize> {
        let last = self.moves(&cover.target).get(cover.len.checked_sub(1)?);
        (last == Some(&cover.newest)).then_some(cover.len)
    }

    /// The moves among which a stored cover lies: those of its intent up to
    /// its newest one. It reads O(log n) of the intent's moves to find the
    /// end, newer ones among them.
    fn up_to_newest(&self, cover: &Counted) -> &[OpId] {
        let moves = self.moves(&cover.target);
        let newest = self.ts(cover.newest);
        &moves[..moves.partition_point(|&o| self.ts(o) <= newest)]
    }

    /// The moves that the applied `undo` covers, in ascending timestamp
    /// order. A replica that broke an invariant gets what the graph says.
    ///
    /// Cost of a long cover that is not complete, with `b` the moves of the
    /// intent up to its newest one: O((P + E + b + log n) log n), where `P`
    /// is the number of the `Undo`'s parents and `E` that of the parent edges
    /// of the ops in its past above the oldest covered move. Edges, not ops:
    /// `k` ops that each name `k` below them are `k²`
    /// ([`MoveTree::past_from`]). The last term finds the newest one
    /// ([`MoveTree::up_to_newest`]): how many moves are newer counts by its
    /// logarithm alone.
    pub(super) fn covered(
        &self,
        undo: OpId,
        cover: &Cover,
        metrics: &mut ReplayMetrics,
    ) -> Vec<OpId> {
        let cover = match cover {
            Cover::Listed(moves) => return moves.clone(),
            Cover::Counted(cover) => cover,
        };
        if let Some(len) = self.complete(cover) {
            return self.moves(&cover.target)[..len].to_vec();
        }
        let parents = &self.events[&undo].parents;
        let found = self.past_from(parents, cover.low, WalkSource::StoredCover, metrics);
        let moves = self.up_to_newest(cover).iter().copied();
        moves.filter(|o| found.contains(o)).collect()
    }

    /// [`MoveTree::covered`], for a caller that changes the state by it: a
    /// length other than the stored one is an error.
    pub(super) fn covered_exactly(
        &self,
        undo: OpId,
        cover: &Cover,
        metrics: &mut ReplayMetrics,
    ) -> Step<Vec<OpId>> {
        let covered = self.covered(undo, cover, metrics);
        match cover {
            Cover::Counted(cover) if cover.len != covered.len() => {
                Err("tree cover: length of a stored cover")
            }
            _ => Ok(covered),
        }
    }

    /// Sets `effective` of every control op and `undone_by` of every move
    /// (invariants 2 and 3), when all events are recorded and neither has
    /// been set.
    ///
    /// The control ops go backwards, so each comes after its listers. The
    /// complete covers of one intent are prefixes of its moves, so they are
    /// counted by where they end, and one sweep adds them up: `n` moves and
    /// `m` such undos take `n + m` steps, not `n · m`. Every other long cover
    /// takes a pass ([`MoveTree::covered`]). An error names the `Undo` whose
    /// cover does not hold.
    pub(super) fn settle(&mut self, metrics: &mut ReplayMetrics) -> Result<(), LogCorrupt> {
        let mut order: Vec<Timestamp> = self.controls.keys().map(|&c| self.ts(c)).collect();
        order.sort_unstable_by_key(|&ts| Reverse(ts));
        // `ends[k][i]`: how many of the covers are the first `i + 1` moves.
        let mut ends: BTreeMap<IntentKey, Vec<usize>> = BTreeMap::new();
        for (_, id) in order {
            let corrupt = |reason| LogCorrupt { event: id, reason };
            let control = &self.controls[&id];
            let effective = !control.listed_by.iter().any(|r| self.controls[r].effective);
            if effective && let ControlOp::Undo { cover } = &control.op {
                if let Cover::Counted(cover) = cover
                    && let Some(len) = self.complete(cover)
                {
                    let moves = self.moves(&cover.target).len();
                    let ends = ends.entry(cover.target).or_insert_with(|| vec![0; moves]);
                    add(&mut ends[len - 1], 1).map_err(corrupt)?;
                } else {
                    for o in self.covered_exactly(id, cover, metrics).map_err(corrupt)? {
                        self.undone_by(o, 1).map_err(corrupt)?;
                    }
                }
            }
            if let Some(control) = self.controls.get_mut(&id) {
                control.effective = effective;
            }
        }
        for (target, ends) in ends {
            self.sweep(&target, ends)?;
        }
        Ok(())
    }

    /// Counts the covers of `target` that are prefixes of its moves: `ends[i]`
    /// of them are the first `i + 1` moves.
    fn sweep(&mut self, target: &IntentKey, ends: Vec<usize>) -> Result<(), LogCorrupt> {
        let mut count = 0;
        for (at, end) in ends.into_iter().enumerate().rev() {
            let o = self.moves(target)[at];
            let corrupt = |reason| LogCorrupt { event: o, reason };
            add(&mut count, end).map_err(corrupt)?;
            self.undone_by(o, count).map_err(corrupt)?;
        }
        Ok(())
    }

    /// Adds `count` to the effective `Undo`s of the move `o`.
    fn undone_by(&mut self, o: OpId, count: usize) -> Step<()> {
        let applied = self.events.get_mut(&o);
        add(
            &mut applied.ok_or("tree cover: move missing")?.undone_by,
            count,
        )
    }
}

/// The sum is at most the number of control ops. Each of them is an event in
/// memory, so it fits.
pub(super) fn add(count: &mut usize, more: usize) -> Step<()> {
    *count = count.checked_add(more).ok_or("tree undo: count overflow")?;
    Ok(())
}

#[cfg(test)]
mod tests;
