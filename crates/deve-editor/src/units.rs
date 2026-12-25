//! How far a key moves the caret or deletes.

use crate::{Pos, Text};

/// The size of a movement or a deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// A grapheme cluster.
    Cluster,
    /// A word of UAX #29.
    Word,
    /// A line of the source, up to its line break.
    Line,
    /// The whole text.
    Document,
}

/// To the start of the text or to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// To the start.
    Back,
    /// To the end.
    Forward,
}

impl Text {
    /// Where a movement from `at` leads. The place is never inside a cluster.
    pub fn step(&self, at: Pos, unit: Unit, direction: Direction) -> Pos {
        match (unit, direction) {
            (Unit::Cluster, Direction::Back) => self.prev_grapheme(at),
            (Unit::Cluster, Direction::Forward) => self.next_grapheme(at),
            (Unit::Word, Direction::Back) => self.floor_grapheme(self.prev_word_start(at)),
            (Unit::Word, Direction::Forward) => self.ceil_grapheme(self.next_word_end(at)),
            (Unit::Line, Direction::Back) => self.line_start(at),
            (Unit::Line, Direction::Forward) => self.line_end(at),
            (Unit::Document, Direction::Back) => Pos(0),
            (Unit::Document, Direction::Forward) => self.end(),
        }
    }

    /// Up to where a deletion goes from the caret set at `at`. A word or a line
    /// does not go over the edge of the line. At the edge, only the break goes.
    pub fn reach(&self, at: Pos, unit: Unit, direction: Direction) -> Pos {
        let at = self.caret_at(at);
        if unit == Unit::Word {
            let to = self.word_edge(at, direction, true);
            return match direction {
                Direction::Back => self.floor_grapheme(to),
                Direction::Forward => self.ceil_grapheme(to),
            };
        }
        let to = self.step(at, unit, direction);
        if unit == Unit::Line && to == at {
            return self.step(at, Unit::Cluster, direction);
        }
        to
    }

    /// A caret set by the user goes before a CRLF or behind any other cluster.
    pub(crate) fn caret_at(&self, at: Pos) -> Pos {
        if self.is_inside_break(at) {
            Pos(at.0 - 1)
        } else {
            self.ceil_grapheme(at)
        }
    }
}
