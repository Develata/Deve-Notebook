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

    /// Up to where a deletion from `at` goes. A word or a line does not go over
    /// the edge of the line. At the edge, only the line break goes.
    pub fn reach(&self, at: Pos, unit: Unit, direction: Direction) -> Pos {
        if matches!(unit, Unit::Cluster | Unit::Document) {
            return self.step(at, unit, direction);
        }
        let edge = self.step(at, Unit::Line, direction);
        if edge == at {
            return self.step(at, Unit::Cluster, direction);
        }
        let to = self.step(at, unit, direction);
        match direction {
            Direction::Back => to.max(edge),
            Direction::Forward => to.min(edge),
        }
    }
}
