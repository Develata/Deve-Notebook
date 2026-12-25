//! What the host says, and the step that each word of it makes.

use super::{Editor, Reason};
use crate::edit::{Edit, FITS, Work, carry, joined};
use crate::host::{Access, Answer, Code, HostEvent, Request, Revision, Then};
use crate::{ChangeError, Changes, Confirmed, First, NameRun, Pos};

impl Editor {
    /// The host says something. Returns the step of the view.
    pub fn take(&mut self, now: u64, event: HostEvent) -> Changes {
        self.clock(now);
        let step = match self.closed {
            Some(_) => self.nothing(),
            None => self.hear(event),
        };
        self.settle_down();
        step
    }

    fn hear(&mut self, event: HostEvent) -> Changes {
        let mut place = None;
        let step = match event {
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
                match report.map(|report| self.news(&report, to, answer)) {
                    Some(Ok(step)) => {
                        place = wanted;
                        step
                    }
                    _ => {
                        self.lose_track();
                        self.nothing()
                    }
                }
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
                    Ok(step) => {
                        place = wanted;
                        step
                    }
                    Err(error) => {
                        self.close(Reason::BadSnapshot(error));
                        self.nothing()
                    }
                }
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
        };
        self.shown(step, place)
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
    ) -> Result<Changes, ChangeError> {
        let report = Changes::replace_all(self.base().len(), text)?;
        // It can be held for a while, and must be right then.
        self.confirmed.correct(&report)?;
        let step = self.news(&report, revision, answer)?;
        self.gap = None;
        Ok(step)
    }

    /// The host's text at `to` is known, perhaps with the edit in flight. An
    /// error changes nothing.
    fn news(
        &mut self,
        report: &Changes,
        to: Revision,
        answer: Option<Answer>,
    ) -> Result<Changes, ChangeError> {
        // An answer to an edit that was given up is anyone's change.
        let answer = answer.filter(|answer| self.in_flight() == Some(answer.edit));
        let step = match (&self.flight, answer) {
            (Some(edit), Some(answer)) => {
                let end = Pos(report.len_after());
                if answer.place.is_some_and(|place| place > end) {
                    return Err(ChangeError::OutOfRange);
                }
                let (shown, step) = (joined(self.base().len(), [edit]), edit.step);
                let shown = self.settle(&shown, &answer.names, report)?;
                self.steps.is_there(step);
                if let Some(edit) = self.flight.take()
                    && edit.changes().is_none()
                {
                    self.steps.done(edit.step, &edit.work);
                    self.review_steps(&Reason::NothingLeft);
                }
                shown
            }
            (Some(_), None) => {
                // Nothing else shows while an edit is in flight.
                (self.held, self.head) = (report.clone(), to);
                return Ok(self.nothing());
            }
            (None, _) => self.settle(&Changes::identity(self.base().len()), &[], report)?,
        };
        (self.revision, self.head) = (to, to);
        Ok(step)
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
            return self.show_held();
        }
        // Only text has a number in the file.
        if edit.changes().is_some() {
            self.backups.hurry();
        }
        let old = edit.id;
        (edit.id, edit.sent) = (self.new_edit(), false);
        self.move_drafts(old, Some(edit.id));
        self.queue.push_front(edit);
        let back = match leaves {
            true => self.leave(false, &Reason::Refused(code)),
            false => self.nothing(),
        };
        back.then(&self.show_held()).expect(FITS)
    }

    /// The edit in flight has no answer, and will have none.
    pub(super) fn lose_answer(&mut self, reason: Reason) -> Changes {
        let edit = self.flight.as_ref().expect("an edit is in flight");
        let back = match edit.work {
            Work::Text(_) => self.leave(true, &reason),
            // Nothing on screen depends on it. It can be tried again.
            Work::Undo(_) | Work::Redo { .. } => {
                self.steps.lost(edit.step, &edit.work);
                self.lost_undos.push(reason.clone());
                self.flight = None;
                self.review_steps(&reason);
                self.nothing()
            }
        };
        back.then(&self.show_held()).expect(FITS)
    }

    /// The last screen stays. What is not known to be in the document is in
    /// drafts.
    pub(super) fn close(&mut self, reason: Reason) {
        let screen = (self.view.clone(), self.selection);
        self.leave(true, &reason);
        (self.view, self.selection) = screen;
        (self.closed, self.gap) = (Some(reason), None);
    }

    /// Nothing is in flight any more, so what was held shows.
    fn show_held(&mut self) -> Changes {
        let nothing = Changes::identity(self.base().len());
        let report = std::mem::replace(&mut self.held, nothing.clone());
        match self.settle(&nothing, &[], &report) {
            Ok(step) => {
                self.revision = self.head;
                step
            }
            Err(_) => {
                self.lose_track();
                self.nothing()
            }
        }
    }

    /// The host's text becomes what `report` says, which has the edit `shown`.
    /// Everything pending is carried over the step. An error changes nothing.
    fn settle(
        &mut self,
        shown: &Changes,
        names: &[NameRun],
        report: &Changes,
    ) -> Result<Changes, ChangeError> {
        if !self.has_room(report.len_after(), 0) {
            return Err(ChangeError::TooLong);
        }
        let plain = self.drafts.iter().any(|draft| draft.on().is_none());
        let below = match plain {
            true => Some(self.confirmed.correct(report)?),
            false => None,
        };
        let mut over = self.confirmed.take(shown, names, report)?;
        self.held = Changes::identity(self.base().len());
        if let Some(below) = below {
            Self::ride(&mut self.drafts, None, &below);
        }
        if let Some(edit) = self.in_flight() {
            // It is in the host's text now, and what was typed on it is on
            // that.
            Self::ride(&mut self.drafts, Some(edit), &over);
            self.move_drafts(edit, None);
            self.backups.differs(self.now);
        }
        let before = self.deletions();
        let mut view = self.base().clone();
        for edit in &mut self.queue {
            over = carry([&mut *edit], over, First::Queued);
            if let Some(changes) = edit.changes() {
                view.apply(changes).expect(FITS);
            }
            Self::ride(&mut self.drafts, Some(edit.id), &over);
        }
        self.view = view;
        if self.deletions() != before {
            self.backups.differs(self.now);
            self.review_steps(&Reason::NothingLeft);
        }
        Ok(over)
    }

    /// How much the queue deletes. Others can only make it less.
    fn deletions(&self) -> u32 {
        let changes = self.queue.iter().filter_map(Edit::changes);
        changes.map(Changes::deleted_len).sum()
    }
}
