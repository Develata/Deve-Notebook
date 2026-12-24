//! Positions, and the selection.

use crate::{Changes, Text};

/// A position in a text, counted in Unicode scalars from its start.
///
/// This is the unit of the ledger, and so of everything that is exchanged with
/// a host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos(pub u32);

/// A position in a text, counted in UTF-8 bytes from its start.
///
/// This is the unit of layout and parsing. It converts to and from [`Pos`]
/// only through a [`Text`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Byte(pub usize);

/// What a position stands for. It decides on which side of text that someone
/// else inserts at that place the position ends up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A caret, or a plain insertion of the user that waits there. It stays
    /// before inserted text, but after text that replaced what was directly
    /// before it.
    Caret,
    /// The start of a selection. It stays after, so the inserted text is not
    /// selected.
    Start,
    /// The end of a selection. It stays before, for the same reason.
    End,
}

/// The selected range. A caret is an empty selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The end that stays when the selection is extended.
    pub anchor: Pos,
    /// The end that moves, where the caret is drawn.
    pub head: Pos,
}

impl Selection {
    /// An empty selection.
    pub fn caret(at: Pos) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    /// Whether nothing is selected.
    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }

    /// The end that comes first in the text.
    pub fn start(self) -> Pos {
        self.anchor.min(self.head)
    }

    /// The end that comes last in the text.
    pub fn end(self) -> Pos {
        self.anchor.max(self.head)
    }

    /// The selection after a change that someone else made, where `after` is
    /// the text it led to.
    ///
    /// Text inserted at an edge stays outside the selection. No end stays
    /// inside a grapheme cluster: a caret moves forward, so that it stays
    /// behind what the user typed, and a selection grows to whole clusters. So
    /// text that joins a selected cluster, such as an accent on its last
    /// letter, is selected with it.
    pub fn carried(self, changes: &Changes, after: &Text) -> Self {
        if !self.is_empty() {
            let start = changes.map(self.start(), Role::Start);
            let end = changes.map(self.end(), Role::End);
            // Before the ends move to clusters: that must not select anything
            // when all that was selected is gone.
            if start < end {
                let start = after.floor_grapheme(start);
                let end = after.ceil_grapheme(end);
                return if self.anchor < self.head {
                    Self {
                        anchor: start,
                        head: end,
                    }
                } else {
                    Self {
                        anchor: end,
                        head: start,
                    }
                };
            }
        }
        Self::caret(after.ceil_grapheme(changes.map(self.head, Role::Caret)))
    }
}
