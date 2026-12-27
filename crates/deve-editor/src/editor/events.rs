//! What the host says, and the step that each word of it makes.

use super::{Draft, Editor, Reason};
use crate::edit::{Edit, FITS, Work, carry, joined};
use crate::host::{Access, Answer, Code, HostEvent, Request, Revision, Then};
use crate::{ChangeError, Changes, Confirmed, First, Pos};

impl Editor {
    /// The host says something. Returns the step of the view.
    pub fn take(&mut self, now: u64, event: HostEvent) -> Changes {
        self.clock(now);
        let mut place = None;
        let step = match self.closed {
            Some(_) => self.nothing(),
            None => self.hear(event, &mut place),
        };
        self.finish(step, place)
    }

    /// Returns what the event itself does to the view. `place` is for the caret,
    /// in the text that shows then.
    fn hear(&mut self, event: HostEvent, place: &mut Option<Pos>) -> Changes {
        match event {
            // The snapshot will say what this one says.
            HostEvent::Changed { .. } if self.gap.is_some() => self.nothing(),
            HostEvent::Changed {
                from,
                to,
                changes,
                answer,
            } => {
                let wanted = self.place(answer.as_ref());
                let follows = from == self.head;
                let report = self.held.then(&changes).ok().filter(|_| follows);
                match report.map(|report| self.news(report, to, answer)) {
                    Some(Ok(())) => *place = wanted,
                    _ => self.lose_track(),
                }
                self.nothing()
            }
            HostEvent::Snapshot {
                revision,
                text,
                names,
                answer,
            } => {
                let wanted = self.place(answer.as_ref());
                let text = Confirmed::new(text, names);
                match text.and_then(|text| self.snapshot(revision, &text, answer)) {
                    Ok(()) => *place = wanted,
                    Err(error) => self.close(Reason::BadSnapshot(error)),
                }
                self.nothing()
            }
            HostEvent::Refused { edit, code, then } if self.in_flight() == Some(edit) => {
                self.refused(code, then)
            }
            HostEvent::Unknown { edit, code } if self.in_flight() == Some(edit) => {
                self.lose_answer(Reason::Unknown(code))
            }
            // It ended before.
            HostEvent::Refused { .. } | HostEvent::Unknown { .. } => self.nothing(),
            HostEvent::Access(access) => {
                self.access = access;
                match self.access.clone() {
                    Access::ReadWrite => self.nothing(),
                    Access::Paused(_) => {
                        self.end_typing();
                        self.nothing()
                    }
                    Access::ReadOnly(code) => self.leave(false, &Reason::ReadOnly(code)),
                }
            }
            HostEvent::Closed { code } => {
                self.close(Reason::Closed(code));
                self.nothing()
            }
        }
    }

    /// Where the answer puts the caret, if the user waits for it.
    fn place(&self, answer: Option<&Answer>) -> Option<Pos> {
        let flight = self.flight.as_ref()?;
        let answer = answer.filter(|answer| answer.edit == flight.id)?;
        answer.place.filter(|_| self.follow == Some(flight.step))
    }

    fn snapshot(
        &mut self,
        revision: Revision,
        text: &Confirmed,
        answer: Option<Answer>,
    ) -> Result<(), ChangeError> {
        let report = Changes::replace_all(self.base().len(), text)?;
        // It can be held for a while, and must be right then.
        let report = self.confirmed.correct(&report)?;
        self.news(report, revision, answer)?;
        self.gap = None;
        Ok(())
    }

    /// The host's text at `to` is known, perhaps with the edit in flight. It is
    /// held at first, and nothing changes on screen. An error changes nothing.
    fn news(
        &mut self,
        report: Changes,
        to: Revision,
        answer: Option<Answer>,
    ) -> Result<(), ChangeError> {
        // An answer to an edit that was given up is anyone's change.
        let answer = answer.filter(|answer| self.in_flight() == Some(answer.edit));
        // Now and not only when it shows: a snapshot without room would be asked
        // for again and again.
        let is_free = self.flight.is_none() || answer.is_some();
        if is_free && !self.has_room(report.len_after(), 0) {
            return Err(ChangeError::TooLong);
        }
        #[cfg(feature = "layout")]
        if self.head == self.revision {
            self.forget_press();
        }
        self.held = match answer {
            Some(answer) => self.absorb(&answer, &report)?,
            None => report,
        };
        self.head = to;
        Ok(())
    }

    /// The host's text has the edit in flight. From now on it is in the text
    /// below the queue. Returns the way from there to the host's text: what
    /// others did, or an undo. An error changes nothing.
    fn absorb(&mut self, answer: &Answer, report: &Changes) -> Result<Changes, ChangeError> {
        let end = Pos(report.len_after());
        if answer.place.is_some_and(|place| place > end) {
            return Err(ChangeError::OutOfRange);
        }
        let shown = joined(self.base().len(), &self.flight);
        let others = self.confirmed.absorb(&shown, &answer.names, report)?;
        let edit = self.flight.take().expect("the answer is for it");
        Self::ride(&mut self.drafts, None, &shown);
        self.move_drafts(edit.id, None);
        self.backups.differs(self.now);
        self.steps.is_there(edit.step);
        if edit.changes().is_none() {
            self.steps.done(edit.step, &edit.work);
            self.review_steps(&Reason::NothingLeft);
        }
        Ok(others)
    }

    /// What the host said does not fit. The snapshot will say everything again.
    fn lose_track(&mut self) {
        self.gap = Some(0);
        self.held = Changes::identity(self.base().len());
        self.head = self.revision;
        let edit = self.in_flight();
        self.requests.push(Request::Resync { edit });
    }

    fn refused(&mut self, code: Code, then: Then) -> Changes {
        let mut edit = self.flight.take().expect("the edit is in flight");
        let leaves = then == Then::Draft || matches!(self.access, Access::ReadOnly(_));
        if let (Work::Undo(step) | Work::Redo { step, .. }, true) = (&edit.work, leaves) {
            // Nothing on screen depends on an undo that did not come.
            self.steps.forget(*step);
            let reason = Reason::Refused(code);
            self.lost_undos.push(reason.clone());
            self.review_steps(&reason);
            return self.nothing();
        }
        // Only text has a number in the file.
        if edit.changes().is_some() {
            self.backups.hurry();
        }
        let old = edit.id;
        (edit.id, edit.sent) = (self.new_edit(), false);
        self.move_drafts(old, Some(edit.id));
        self.queue.push_front(edit);
        match leaves {
            true => self.leave(false, &Reason::Refused(code)),
            false => self.nothing(),
        }
    }

    /// The edit in flight has no answer, and will have none.
    pub(super) fn lose_answer(&mut self, reason: Reason) -> Changes {
        let edit = self.flight.as_ref().expect("an edit is in flight");
        match edit.work {
            Work::Text(_) => self.leave(true, &reason),
            // Nothing on screen depends on it. It can be tried again.
            Work::Undo(_) | Work::Redo { .. } => {
                self.steps.lost(edit.step, &edit.work);
                self.lost_undos.push(reason.clone());
                self.flight = None;
                self.review_steps(&reason);
                self.nothing()
            }
        }
    }

    /// The last screen stays. What is not known to be in the document is in
    /// drafts.
    pub(super) fn close(&mut self, reason: Reason) {
        let screen = (self.view.clone(), self.selection);
        self.leave(true, &reason);
        (self.view, self.selection) = screen;
        (self.closed, self.gap) = (Some(reason), None);
    }

    /// What is held shows, if nothing hinders it. The host's text becomes the last
    /// one that it reported, and everything pending is carried over the step.
    pub(super) fn show_held(&mut self) -> Changes {
        if self.flight.is_none() && self.held.is_identity() {
            self.revision = self.head;
        }
        if self.shows_at().is_none_or(|at| at > self.now) {
            return self.nothing();
        }
        let nothing = Changes::identity(self.base().len());
        let has_room = self.has_room(self.held.len_after(), 0);
        let step = match has_room {
            true => self.confirmed.take(&nothing, &[], &self.held),
            false => Err(ChangeError::TooLong),
        };
        let Ok(mut over) = step else {
            self.lose_track();
            return self.nothing();
        };
        self.held = Changes::identity(self.base().len());
        self.revision = self.head;
        Self::ride(&mut self.drafts, None, &over);
        let before = self.deletions();
        let mut view = self.base().clone();
        for edit in &mut self.queue {
            over = carry([&mut *edit], over, First::Queued);
            if let Some(changes) = edit.changes() {
                view.apply(changes).expect(FITS);
            }
            Self::ride(&mut self.drafts, Some(edit.id), &over);
        }
        let drafts = self.drafts.iter_mut().flat_map(Draft::edits_mut);
        for edit in self.queue.iter_mut().chain(drafts) {
            edit.behind = false;
        }
        self.view = view;
        if self.deletions() != before {
            self.backups.differs(self.now);
            self.review_steps(&Reason::NothingLeft);
        }
        over
    }

    /// How much the queue deletes. Others can only make it less.
    fn deletions(&self) -> u32 {
        let changes = self.queue.iter().filter_map(Edit::changes);
        changes.map(Changes::deleted_len).sum()
    }
}
