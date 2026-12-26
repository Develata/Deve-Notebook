//! What stays as it was while the pointer is down.
//!
//! The pointer was pressed on what the last update showed, and nothing of that
//! moves until it is released, but by scrolling. So an update does not take the
//! new inputs: what the selections touch, the states of images and diagrams, and
//! the numbers. What depends on them then stays by itself.

use std::{collections::HashMap, ops::Range};

use super::View;
use crate::{
    block::Basis,
    changes::{Affinity, Pos},
    document::Document,
    externals::{ExternalId, Externals, Look},
};

#[derive(Debug)]
pub(super) struct Press {
    /// The looks that were shown since the press, which go before those of now.
    looks: HashMap<ExternalId, Look>,
    /// Whether the numbers stay. They do not if there were none, and after new
    /// macros every formula is another one.
    pub numbers: bool,
}

impl Press {
    /// Keeps what a layout shows, if it is the first one with that.
    pub fn note(&mut self, basis: &Basis) {
        for seen in basis.externals.iter() {
            self.looks.entry(seen.id).or_insert(seen.look);
        }
    }

    /// Forgets the looks of entries that are gone, since no block gets their IDs
    /// again. After it there are at most as many looks as entries. O(1) if that
    /// was so before, else O(looks · log entries).
    pub fn trim(&mut self, externals: &Externals) {
        if self.looks.len() > externals.len() {
            self.looks.retain(|id, _| externals.get(*id).is_some());
        }
    }
}

/// What the selections were: the main one, and all that is shown as source.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Touches {
    pub main: Option<Range<usize>>,
    /// Also the main one.
    pub all: Vec<Range<usize>>,
}

impl View {
    /// Begins to hold what the last update showed, if there was one and nothing is
    /// held yet. O(blocks).
    pub(super) fn begin(&mut self) {
        if self.press.is_some() || self.stamp.is_none() {
            return;
        }
        let mut press = Press {
            looks: HashMap::new(),
            numbers: !self.is_source(),
        };
        let laid = self.laid.values().map(|laid| &laid.basis);
        let own = self.both().map(|one| &one.last().basis);
        for basis in self.bases.iter().chain(laid).chain(own) {
            press.note(basis);
        }
        self.press = Some(press);
        if let Some(sheets) = &mut self.sheets {
            sheets.pin();
        }
    }

    /// The touches of the last update in the text of `doc`, if something is held.
    /// `None` also if the way there is too long.
    pub(super) fn kept(&self, doc: &Document) -> Option<Touches> {
        self.press.as_ref()?;
        let map = |offset, affinity| {
            let now = doc.map(self.revision, Pos { offset, affinity })?;
            Some(now.offset)
        };
        // Text that was put in at an end is not inside.
        let bring = |range: &Range<usize>| {
            let start = map(range.start, Affinity::After)?;
            Some(start..map(range.end, Affinity::Before)?.max(start))
        };
        let main = match &self.touches.main {
            Some(main) => Some(bring(main)?),
            None => None,
        };
        let all = self.touches.all.iter().map(bring);
        Some(Touches {
            main,
            all: all.collect::<Option<_>>()?,
        })
    }

    /// The looks that go before those of now.
    pub(super) fn looks(&self) -> Option<&HashMap<ExternalId, Look>> {
        self.press.as_ref().map(|press| &press.looks)
    }

    /// Whether all images and diagrams of a layout have the looks that they are
    /// shown with now.
    pub(super) fn is_now(&self, basis: &Basis, externals: &Externals) -> bool {
        let looks = self.looks();
        basis.externals.iter().all(|seen| {
            let held = looks.and_then(|looks| looks.get(&seen.id));
            held.map_or_else(|| externals.is_now(seen), |look| *look == seen.look)
        })
    }

    /// The images and diagrams that the blocks and previews show.
    #[cfg(test)]
    pub(crate) fn externals(&self) -> Vec<ExternalId> {
        let own = self.both().map(|one| &one.last().basis);
        let all = self.bases.iter().chain(own);
        all.flat_map(|basis| basis.externals.iter().map(|seen| seen.id))
            .collect()
    }

    /// Whether what a layout shows is what is held.
    #[cfg(test)]
    pub(super) fn is_as_held(&self, basis: &Basis) -> bool {
        self.looks().is_none_or(|looks| {
            let mut all = basis.externals.iter();
            all.all(|seen| looks.get(&seen.id) == Some(&seen.look))
        })
    }

    /// Whether the look of this one is held.
    #[cfg(test)]
    pub(crate) fn is_held(&self, id: ExternalId) -> bool {
        self.looks().is_some_and(|looks| looks.contains_key(&id))
    }

    /// How many looks are held.
    #[cfg(test)]
    pub(crate) fn held_looks(&self) -> usize {
        self.looks().map_or(0, HashMap::len)
    }

    pub(super) fn holds_numbers(&self) -> bool {
        self.press.as_ref().is_some_and(|press| press.numbers)
    }
}
