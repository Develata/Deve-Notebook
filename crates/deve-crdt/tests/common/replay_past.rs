//! Reference membership sources for the trusted replay entry
//! (`docs/work/2-p2c.md`, "Tests"): the replay past computed by test code
//! from the test's own event list, never by a kernel.

use deve_crdt::{LogCorrupt, ReplayPast};
use deve_model::{OpId, TextEvent, TreeEvent};
use std::collections::{BTreeMap, BTreeSet};

/// The replay past over the parents of the events it was told about: the
/// closure of an event's parents, by a plain graph walk.
#[derive(Clone, Default, Debug)]
pub struct RefPast {
    parents: BTreeMap<OpId, Vec<OpId>>,
    /// Questions answered, for tests that count them independently.
    pub asked: Vec<(OpId, OpId)>,
}

impl RefPast {
    /// Records `id`'s parents. Call before offering the event.
    pub fn add(&mut self, id: OpId, parents: impl IntoIterator<Item = OpId>) {
        self.parents.insert(id, parents.into_iter().collect());
    }

    /// Records a text event's `text_parents`.
    pub fn add_text(&mut self, e: &TextEvent) {
        self.add(e.id, e.text_parents.iter().copied());
    }

    /// Records a tree event's `parents`.
    pub fn add_tree(&mut self, e: &TreeEvent) {
        self.add(e.id, e.parents.iter().copied());
    }

    /// A source for a list of text events.
    pub fn of_text<'a>(events: impl IntoIterator<Item = &'a TextEvent>) -> Self {
        let mut p = Self::default();
        events.into_iter().for_each(|e| p.add_text(e));
        p
    }

    /// A source for a list of tree events.
    pub fn of_tree<'a>(events: impl IntoIterator<Item = &'a TreeEvent>) -> Self {
        let mut p = Self::default();
        events.into_iter().for_each(|e| p.add_tree(e));
        p
    }

    /// Whether `candidate` is in the closure of `event`'s parents.
    pub fn in_past(&self, event: OpId, candidate: OpId) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<OpId> = self.parents.get(&event).cloned().unwrap_or_default();
        while let Some(o) = stack.pop() {
            if o == candidate {
                return true;
            }
            if seen.insert(o) {
                stack.extend(self.parents.get(&o).into_iter().flatten().copied());
            }
        }
        false
    }
}

impl ReplayPast for RefPast {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        self.asked.push((event, candidate));
        Ok(self.in_past(event, candidate))
    }
}

/// [`RefPast`] with chosen answers replaced: an incorrect membership source.
#[derive(Clone, Default, Debug)]
pub struct WrongPast {
    /// The exact source underneath.
    pub exact: RefPast,
    /// `(event, candidate) ↦ answer`, overriding the exact one.
    pub overrides: BTreeMap<(OpId, OpId), bool>,
}

impl WrongPast {
    /// Answers `answer` for `candidate` in `event`'s past.
    pub fn set(&mut self, event: OpId, candidate: OpId, answer: bool) {
        self.overrides.insert((event, candidate), answer);
    }
}

impl ReplayPast for WrongPast {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        match self.overrides.get(&(event, candidate)) {
            Some(&answer) => Ok(answer),
            None => self.exact.contains(event, candidate),
        }
    }
}
