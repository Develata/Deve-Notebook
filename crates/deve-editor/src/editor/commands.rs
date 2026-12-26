//! Commands: what a key or a menu does, as far as it needs no layout and no
//! parser (`docs/work/6a-editor.md`, "Commands").

use super::Editor;
use super::input::{How, InputError, Kind};
use crate::{Byte, ChangeError, Changes, Direction, Pos, Role, Selection, Unit};
use std::iter::once;
use std::ops::Range;

/// Where the caret goes when a command has changed the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretTo {
    /// The selection stays where it is in the text. What comes in at its edge
    /// is outside of it.
    Carried,
    /// The caret stays where it is, but behind what comes in there. Nothing is
    /// selected any more.
    Behind,
}

impl Editor {
    /// Moves the caret. A step by a cluster out of a selection goes to its
    /// edge, every other one starts at the head.
    pub fn go(&mut self, now: u64, unit: Unit, direction: Direction) {
        let from = self.selection;
        let to = match (unit, direction) {
            (Unit::Cluster, Direction::Back) if !from.is_empty() => from.start(),
            (Unit::Cluster, Direction::Forward) if !from.is_empty() => from.end(),
            _ => self.view.step(from.head, unit, direction),
        };
        self.select(now, Selection::caret(to));
    }

    /// Moves the head of the selection, and leaves its anchor.
    pub fn extend(&mut self, now: u64, unit: Unit, direction: Direction) {
        let Selection { anchor, head } = self.selection;
        let head = self.view.step(head, unit, direction);
        self.select(now, Selection { anchor, head });
    }

    /// Selects the whole text.
    pub fn select_all(&mut self, now: u64) {
        let (anchor, head) = (Pos(0), self.view.end());
        self.select(now, Selection { anchor, head });
    }

    /// Makes the selection as large as the lines that it touches, with their
    /// line breaks.
    pub fn select_lines(&mut self, now: u64) {
        let lines = self.view.whole_lines(self.selected());
        let (anchor, head) = (lines.start, lines.end);
        self.select(now, Selection { anchor, head });
    }

    /// Deletes what is selected, or from the caret as far as the unit goes, but
    /// no word or line beyond the edge of the line.
    pub fn erase(
        &mut self,
        now: u64,
        unit: Unit,
        direction: Direction,
    ) -> Result<Changes, InputError> {
        let gone = match self.selection.is_empty() {
            true => {
                let at = self.selection.head;
                let to = self.view.reach(at, unit, direction);
                at.min(to)..at.max(to)
            }
            false => self.selected(),
        };
        self.delete(now, gone.start, gone.end)
    }

    /// Puts one line break in place of the selection (ADR 0022 §2). It begins a
    /// new step, and what is typed behind it goes on with that.
    pub fn break_line(&mut self, now: u64) -> Result<Changes, InputError> {
        self.pass(now);
        let gap = self.selected();
        let new = self.view.line_break(gap.clone())?;
        let splice = (gap.start, gap.end.0 - gap.start.0, new.text);
        let how = How::Begins(Kind::Insert);
        self.write(how, once(splice), |_, _| Selection::caret(new.behind))
    }

    /// Puts a text over the selection, with the bytes it has, as one step.
    pub fn paste(&mut self, now: u64, text: &str) -> Result<Changes, InputError> {
        self.pass(now);
        self.write_over_selection(How::Command, text)
    }

    /// Deletes the lines that the selection touches. The caret goes to the
    /// start of the line behind them, or to the end of the text.
    pub fn delete_lines(&mut self, now: u64) -> Result<Changes, InputError> {
        self.pass(now);
        let (gone, behind) = self.view.without_lines(self.selected());
        let splice = (gone.start, gone.end.0 - gone.start.0, "");
        self.write(How::Command, once(splice), |_, _| Selection::caret(behind))
    }

    /// A command that somebody else has computed, for a version of the view
    /// (ADR 0022 §6): what comes in place of which bytes, in order. It is one
    /// step. If there is nothing to replace, nothing happens.
    pub fn apply(
        &mut self,
        now: u64,
        version: u64,
        edits: &[(Range<Byte>, &str)],
        caret: CaretTo,
    ) -> Result<Changes, InputError> {
        if version != self.version {
            return Err(InputError::Stale);
        }
        self.apply_edits(now, edits.iter().map(|(r, text)| (r.clone(), *text)), caret)
    }

    /// Both command surfaces borrow their strings until the editor has
    /// checked the entire change. Only the scalar splices need storage here.
    pub(super) fn apply_edits<'a>(
        &mut self,
        now: u64,
        edits: impl ExactSizeIterator<Item = (Range<Byte>, &'a str)>,
        caret: CaretTo,
    ) -> Result<Changes, InputError> {
        self.pass(now);
        let mut splices = Vec::with_capacity(edits.len());
        let mut previous = Pos(0);
        for (range, text) in edits {
            let (start, end) = (self.view.pos_of(range.start)?, self.view.pos_of(range.end)?);
            if start < previous || start > end {
                return Err(ChangeError::OutOfOrder.into());
            }
            previous = end;
            splices.push((start, end.0 - start.0, text));
        }
        let selection = self.selection;
        self.write(
            How::Command,
            splices.iter().copied(),
            |changes, after| match caret {
                CaretTo::Carried => selection.carried(changes, after),
                CaretTo::Behind => Selection::caret(changes.map(selection.end(), Role::Start)),
            },
        )
    }

    fn selected(&self) -> Range<Pos> {
        self.selection.start()..self.selection.end()
    }
}
