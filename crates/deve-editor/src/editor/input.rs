//! What the user does, and how it becomes edits.

use super::{Draft, Editor, Reason};
use crate::edit::{Edit, FITS, Work};
use crate::host::{Access, Code, StepId};
use crate::{ChangeError, Changes, Pos, Selection, Splice, Text, TextError};
use std::iter::once;

/// Why the user cannot change the text now ([`Editor::may_change`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Locked<'a> {
    /// The session is over.
    Closed(&'a Reason),
    /// The host cannot write any more.
    ReadOnly(&'a Code),
    /// The host cannot write now. What was typed before waits for it.
    Paused(&'a Code),
}

impl From<Locked<'_>> for InputError {
    fn from(locked: Locked<'_>) -> Self {
        match locked {
            Locked::Closed(_) => Self::Closed,
            Locked::ReadOnly(_) => Self::ReadOnly,
            Locked::Paused(_) => Self::Paused,
        }
    }
}

/// Why the editor does not take an input. Nothing has changed then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InputError {
    /// The host cannot write any more.
    #[error("the document cannot be written")]
    ReadOnly,
    /// The host cannot write now.
    #[error("the document cannot be written now")]
    Paused,
    /// The session is over.
    #[error("the session is over")]
    Closed,
    /// The text is longer than the host takes in one edit.
    #[error("the text is too long for one edit")]
    TooLarge,
    /// Too much text waits for the host already.
    #[error("too much text waits for the host")]
    Full,
    /// The draft or its part is not there any more.
    #[error("the draft is not there any more")]
    NoDraft,
    /// The text of the earlier session only deleted something, so there is
    /// nothing to type.
    #[error("the text only deleted something")]
    OnlyDeleted,
    /// The command was computed for another version of the view.
    #[error("the text has changed since the command was computed")]
    Stale,
    /// The places are not in the text, or not in order.
    #[error(transparent)]
    Change(#[from] ChangeError),
    /// A place in bytes is not one in the text.
    #[error(transparent)]
    Place(#[from] TextError),
}

/// Two kinds of typing that are never one edit, so that the history has every
/// character that was typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Insert,
    Delete,
}

/// Where the user's text comes from.
#[derive(Clone, Copy, Debug)]
pub(super) enum How {
    Typed(Kind),
    /// Typed, but the last step is over: it is at another place, say.
    Begins(Kind),
    /// One command, and one step.
    Command,
    /// A text of an earlier session, with its mark.
    Earlier {
        perhaps: bool,
    },
}

/// The user types without a stop. The last edit of the queue is the open batch,
/// if it is not closed.
#[derive(Debug)]
pub(super) struct Typing {
    kind: Kind,
    pub(super) step: StepId,
    /// When the open batch began.
    began: u64,
    last: u64,
}

impl Editor {
    /// Whether the user may change the text now, and if not, why. Typing,
    /// commands, undo, redo and putting back a kept text ask here too, so they
    /// refuse for the same reason. To select, to end a step, to give an edit up
    /// and to discard a kept text is always possible.
    pub fn may_change(&self) -> Result<(), Locked<'_>> {
        if let Some(reason) = &self.closed {
            return Err(Locked::Closed(reason));
        }
        match &self.access {
            Access::ReadWrite => Ok(()),
            Access::ReadOnly(code) => Err(Locked::ReadOnly(code)),
            Access::Paused(code) => Err(Locked::Paused(code)),
        }
    }

    /// Sets the selection. Ends that are not allowed move: a caret inside a
    /// grapheme cluster goes behind it, but one between a CR and its LF before
    /// both (ADR 0022 §2). A selection grows to whole clusters, and what is
    /// behind the text goes to its end.
    pub fn select(&mut self, now: u64, selection: Selection) {
        self.pass(now);
        #[cfg(feature = "layout")]
        self.forget_affinity();
        self.place_selection(selection, false);
    }

    /// A caret can also move across a wrap or a bidi run while keeping the
    /// same scalar offset. Just like a change of offset, that ends typing.
    pub(super) fn place_selection(&mut self, selection: Selection, changed_side: bool) {
        let selection = match selection.is_empty() {
            true => Selection::caret(self.view.caret_at(selection.head)),
            false => self.allowed(selection),
        };
        if changed_side || selection != self.selection {
            self.end_typing();
            self.selection = selection;
        }
        self.follow = None;
        self.settle_down();
    }

    /// The user types a text over the selection.
    pub fn insert(&mut self, now: u64, text: &str) -> Result<Changes, InputError> {
        self.pass(now);
        let kind = match text.is_empty() {
            true => Kind::Delete,
            false => Kind::Insert,
        };
        self.write_over_selection(How::Typed(kind), text)
    }

    /// The user deletes the text between two places, mostly a cluster beside
    /// the caret or the selection.
    pub fn delete(&mut self, now: u64, from: Pos, to: Pos) -> Result<Changes, InputError> {
        self.pass(now);
        let len = to.0.checked_sub(from.0).ok_or(ChangeError::OutOfOrder)?;
        let how = match (from..=to).contains(&self.selection.head) {
            true => How::Typed(Kind::Delete),
            false => How::Begins(Kind::Delete),
        };
        self.write(how, once((from, len, "")), |_, _| Selection::caret(from))
    }

    /// A command changes the text, as one step and one edit. The selection is
    /// for the text after it.
    pub fn edit(
        &mut self,
        now: u64,
        splices: &[Splice],
        selection: Selection,
    ) -> Result<Changes, InputError> {
        self.pass(now);
        self.write(
            How::Command,
            splices.iter().map(Splice::borrowed),
            |_, _| selection,
        )
    }

    /// The user stops: the window has lost the focus, or a command begins that
    /// changes no text. The next text is a new step.
    pub fn end_step(&mut self, now: u64) {
        self.pass(now);
        self.end_typing();
        self.settle_down();
    }

    /// Whether [`undo`](Self::undo) would do something now.
    pub fn can_undo(&self) -> bool {
        self.may_change().is_ok() && self.steps.to_undo().is_some()
    }

    /// Whether [`redo`](Self::redo) would do something now.
    pub fn can_redo(&self) -> bool {
        self.may_change().is_ok() && self.steps.to_redo().is_some()
    }

    /// Undoes the last step that is not undone. Nothing shows before the host
    /// has done it. Returns false if there is no such step.
    pub fn undo(&mut self, now: u64) -> Result<bool, InputError> {
        self.pass(now);
        self.may_change()?;
        let Some(step) = self.steps.to_undo() else {
            return Ok(false);
        };
        self.command(Work::Undo(step));
        Ok(true)
    }

    /// Takes back the last undo, if no text was written since. Returns false if
    /// there is none.
    pub fn redo(&mut self, now: u64) -> Result<bool, InputError> {
        self.pass(now);
        self.may_change()?;
        let Some((step, undo)) = self.steps.to_redo() else {
            return Ok(false);
        };
        self.command(Work::Redo { step, undo });
        Ok(true)
    }

    /// Why undos and redos are gone since the last call: the host refused them,
    /// nobody can say whether it did them, or what they would take back is not
    /// there. They left no trace on screen, so the shell has to tell the user.
    pub fn lost_undos(&mut self) -> Vec<Reason> {
        std::mem::take(&mut self.lost_undos)
    }

    fn command(&mut self, work: Work) {
        self.end_typing();
        let step = self.new_step();
        self.steps.ask(step, &work);
        self.queue(step, work, true);
        self.follow = Some(step);
        self.settle_down();
    }

    pub(super) fn write_over_selection(
        &mut self,
        how: How,
        text: &str,
    ) -> Result<Changes, InputError> {
        let (at, end) = (self.selection.start(), self.selection.end());
        self.write(how, once((at, end.0 - at.0, text)), |changes, _| {
            Selection::caret(Pos(at.0 + changes.inserted_len()))
        })
    }

    /// The user changes the text. `then` gives the selection after it.
    pub(super) fn write<'a>(
        &mut self,
        how: How,
        splices: impl Iterator<Item = (Pos, u32, &'a str)> + Clone,
        then: impl FnOnce(&Changes, &Text) -> Selection,
    ) -> Result<Changes, InputError> {
        self.may_change()?;
        // Clone just the iterator. A plan can borrow the same text many times.
        let bytes = splices
            .clone()
            .try_fold(0usize, |n, (_, _, text)| n.checked_add(text.len()))
            .ok_or(InputError::TooLarge)?;
        if bytes > self.max_edit {
            return Err(InputError::TooLarge);
        }
        if bytes > 0 && bytes > self.max_pending.saturating_sub(self.own_bytes()) {
            return Err(InputError::Full);
        }
        let changes = Changes::from_borrowed(self.view.len(), splices)?;
        if !self.has_room(self.base().len(), changes.inserted_len()) {
            return Err(ChangeError::TooLong.into());
        }
        if changes.is_identity() {
            return Ok(changes);
        }
        self.view.apply(&changes).expect(FITS);
        self.view_changed(&changes);
        self.selection = self.allowed(then(&changes, &self.view));
        self.follow = None;
        self.join_or_queue(how, &changes);
        self.backups.differs(self.now);
        self.settle_down();
        Ok(changes)
    }

    /// The change goes on with the open batch, or it is a new edit. If the user
    /// did not type it, it is a step of its own.
    fn join_or_queue(&mut self, how: How, changes: &Changes) {
        if let How::Begins(_) = how {
            self.end_typing();
        }
        let kind = match how {
            How::Typed(kind) | How::Begins(kind) => Some(kind),
            How::Command | How::Earlier { .. } => None,
        };
        let typing = self.typing.as_mut();
        let typing = typing.filter(|typing| Some(typing.kind) == kind);
        let step = typing.as_ref().map(|typing| typing.step);
        if let Some(typing) = typing
            && let Some(last) = self.queue.back_mut()
            && let (Work::Text(batch), false) = (&mut last.work, last.closed)
            && batch.inserted_bytes() + changes.inserted_bytes() <= self.max_edit
            && batch.grow(changes)
        {
            typing.last = self.now;
            return;
        }
        self.close_batch();
        let step = step.unwrap_or_else(|| {
            let step = self.new_step();
            self.steps.begin(step);
            step
        });
        self.queue(step, Work::Text(changes.clone()), kind.is_none());
        if let (How::Earlier { perhaps }, Some(edit)) = (how, self.queue.back_mut()) {
            edit.perhaps = perhaps;
            // The new edit has the text now, also on the disk.
            self.backups.hurry();
        }
        self.typing = kind.map(|kind| Typing {
            kind,
            step,
            began: self.now,
            last: self.now,
        });
    }

    fn queue(&mut self, step: StepId, work: Work, closed: bool) {
        let id = self.new_edit();
        self.queue.push_back(Edit {
            id,
            step,
            work,
            closed,
            sent: false,
            perhaps: false,
            behind: false,
            words: Vec::new(),
        });
    }

    /// The bytes of the user's text that is not known to be in the document.
    fn own_bytes(&self) -> usize {
        let drafts = self.drafts.iter().flat_map(Draft::edits);
        let edits = self.edits().chain(drafts).filter_map(Edit::changes);
        let earlier = self.earlier.iter().flat_map(|kept| &kept.words);
        let earlier: usize = earlier.map(|swap| swap.come.len()).sum();
        edits.map(Changes::inserted_bytes).sum::<usize>() + earlier
    }

    /// The selection with both ends in the text and at boundaries of clusters.
    fn allowed(&self, selection: Selection) -> Selection {
        let end = self.view.end();
        let selection = Selection {
            anchor: selection.anchor.min(end),
            head: selection.head.min(end),
        };
        if selection.is_empty() {
            return Selection::caret(self.view.ceil_grapheme(selection.head));
        }
        let start = self.view.floor_grapheme(selection.start());
        let end = self.view.ceil_grapheme(selection.end());
        match selection.anchor < selection.head {
            true => Selection {
                anchor: start,
                head: end,
            },
            false => Selection {
                anchor: end,
                head: start,
            },
        }
    }

    // Batches.

    fn close_batch(&mut self) {
        if let Some(last) = self.queue.back_mut() {
            last.closed = true;
        }
    }

    /// The batch and the step are over.
    pub(super) fn end_typing(&mut self) {
        self.close_batch();
        self.typing = None;
    }

    /// When the open batch closes if the user types nothing more.
    pub(super) fn batch_ends(&self) -> Option<u64> {
        let typing = self.typing.as_ref()?;
        self.queue.back().filter(|last| !last.closed)?;
        let pause = typing.last.saturating_add(self.timing.pause);
        // Behind another edit it can only wait, so it goes on growing.
        Some(match self.host_takes() && self.queue.len() == 1 {
            true => pause.min(typing.began.saturating_add(self.timing.age)),
            false => pause,
        })
    }

    /// Closes what is over by now. The step goes on over the age of a batch.
    pub(super) fn end_batch_in_time(&mut self) {
        let Some(typing) = &self.typing else {
            return;
        };
        if self.now >= typing.last.saturating_add(self.timing.pause) {
            self.end_typing();
        } else if self.batch_ends().is_some_and(|end| self.now >= end) {
            self.close_batch();
        }
    }
}
