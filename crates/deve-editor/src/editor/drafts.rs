//! Text that left the view.

use super::input::How;
use super::{Editor, InputError, Reason};
use crate::edit::{Edit, FITS, Work, carry, joined, words};
use crate::host::{EditId, Kept, Request, Words};
use crate::{Changes, First, Pos, Role, Text};

/// The name of a draft. When a draft joins another one, both are a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DraftId(pub u64);

/// One of the two parts of a draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Half {
    /// [`Draft::perhaps`].
    Perhaps,
    /// [`Draft::rest`].
    Rest,
}

/// Edits that left the view, kept for the user.
///
/// They are the same chain as in the view, each on the text of the one before
/// it, only not shown. The first one is on the host's text or on an edit that
/// is still in the view. So what they delete there stays their target, whatever
/// happens to that text.
#[derive(Clone, Debug)]
pub struct Draft {
    id: DraftId,
    reason: Reason,
    on: Option<EditId>,
    perhaps: Option<Part>,
    rest: Option<Part>,
}

/// Some edits of a draft, one after another.
#[derive(Clone, Debug)]
pub struct Part {
    edits: Vec<Edit>,
    words: Words,
}

impl Draft {
    /// Its name.
    pub fn id(&self) -> DraftId {
        self.id
    }

    /// Why it left the view. If another draft joined it, the later reason.
    pub fn reason(&self) -> &Reason {
        &self.reason
    }

    /// The edit in the view that the first one was made on. None for the host's
    /// text.
    pub fn on(&self) -> Option<EditId> {
        self.on
    }

    /// Everything up to the last edit that may be in the document. The user
    /// should look before putting it back.
    pub fn perhaps(&self) -> Option<&Part> {
        self.perhaps.as_ref()
    }

    /// What is not in the document.
    pub fn rest(&self) -> Option<&Part> {
        self.rest.as_ref()
    }

    pub(super) fn edits(&self) -> impl Iterator<Item = &Edit> {
        let parts = self.perhaps.iter().chain(&self.rest);
        parts.flat_map(|part| &part.edits)
    }

    pub(super) fn edits_mut(&mut self) -> impl Iterator<Item = &mut Edit> {
        let parts = self.perhaps.iter_mut().chain(&mut self.rest);
        parts.flat_map(|part| &mut part.edits)
    }

    fn is_empty(&self) -> bool {
        self.perhaps.is_none() && self.rest.is_none()
    }

    /// The draft follows a step of the text that it is on. The user's own text
    /// can come in with it, and nobody says so. What was typed behind it stays
    /// behind it, so text that may be in the document goes behind the step's.
    fn ride(&mut self, step: Changes) {
        carry(self.edits_mut(), step, First::Step);
    }
}

impl Part {
    /// All of it as one change, in the letters that the user saw.
    pub fn words(&self) -> &Words {
        &self.words
    }

    /// Each edit, and what it does to the text of the one before it. The first
    /// one tells where the draft would go back.
    pub fn edits(&self) -> impl Iterator<Item = (EditId, &Changes)> {
        let edits = self.edits.iter();
        edits.filter_map(|edit| Some((edit.id, edit.changes()?)))
    }

    /// The step that takes it away from the text it is on.
    fn away(&self, under: &Text) -> Changes {
        let all = joined(under.len(), &self.edits);
        all.inverse(under).expect(FITS)
    }

    /// The `rest` loses this part of a text of `len` scalars from below it. What
    /// was typed behind the beginning of this part's text stays behind that text
    /// if it is still to come.
    fn leaves(&self, len: u32, rest: &mut [Edit]) {
        let all = joined(len, &self.edits);
        let mut texts = all.hunks().filter(|hunk| hunk.inserted_len > 0);
        let Some(first) = texts.next() else {
            return;
        };
        let last = texts.next_back().unwrap_or(first);
        let mut start = all.map(first.at, Role::End);
        let mut end = Pos(all.map(last.at, Role::End).0 + last.inserted_len);
        for edit in rest {
            if start >= end {
                // The user has deleted it since. Nothing more is behind it.
                return;
            }
            let Work::Text(changes) = &edit.work else {
                continue;
            };
            // What replaces text before it and some of it stays before it.
            let mut hunks = changes.hunks().filter(|hunk| hunk.at >= start);
            // It can still wait for another text.
            edit.behind |= hunks.any(|hunk| hunk.at.0 + hunk.deleted > start.0);
            // Text directly before it stays before it. What replaces it goes
            // behind, and what was typed behind that needs no mark.
            start = changes.map(start, Role::Start);
            end = changes.map(end, Role::End);
        }
    }
}

impl Editor {
    /// What left the view and was not put back or discarded.
    pub fn drafts(&self) -> &[Draft] {
        &self.drafts
    }

    /// What an earlier session left. It has no place in this text.
    pub fn earlier(&self) -> &[Kept] {
        &self.earlier
    }

    /// The user does not wait for the first edit that is not done. It leaves the
    /// view with everything behind it.
    pub fn give_up(&mut self, now: u64) -> Changes {
        #[cfg(feature = "layout")]
        self.end_gesture();
        self.clock(now);
        let step = match (&self.closed, self.in_flight()) {
            (Some(_), _) => self.nothing(),
            (None, Some(edit)) => {
                self.requests.push(Request::Abandon { edit });
                self.lose_answer(Reason::GivenUp)
            }
            (None, None) => self.leave(false, &Reason::GivenUp),
        };
        self.follow = None;
        self.finish(step, None)
    }

    /// Puts one part of a draft back into the view, as one step. The other part
    /// stays a draft.
    pub fn put_back(&mut self, now: u64, id: DraftId, half: Half) -> Result<Changes, InputError> {
        self.pass(now);
        self.may_change()?;
        let (index, mut part) = self.take_part(id, half)?;
        let from = &self.drafts[index];
        let (under, mut way) = self.above(from.on);
        if let Some(first) = &from.perhaps {
            // It was made on the first part, which is not there.
            way = first.away(&under).then(&way).expect(FITS);
            if self.waits_to_show() {
                first.leaves(under.len(), &mut part.edits);
            }
        }
        self.end_typing();
        let step = self.new_step();
        self.steps.begin(step);
        // The user's own text keeps its place before what the user typed since.
        let mut edits = part.edits;
        let behind = carry(&mut edits, way, First::Queued);
        let shown = joined(self.view.len(), &edits);
        self.view.apply(&shown).expect(FITS);
        for edit in edits {
            let id = self.new_edit();
            self.queue.push_back(Edit {
                id,
                step,
                closed: true,
                sent: false,
                perhaps: edit.may_be_there(),
                ..edit
            });
        }
        let from = &mut self.drafts[index];
        if let Some(rest) = &mut from.rest {
            // It is still on the part that it was made on.
            carry(&mut rest.edits, behind, First::Queued);
            from.on = self.queue.back().map(|edit| edit.id);
        }
        self.drafts.retain(|draft| !draft.is_empty());
        // Others may have done all of it already.
        self.review_steps(&Reason::NothingLeft);
        self.follow = None;
        // From here on the new edits have the text, also on the disk.
        self.backups.hurry();
        let shown = self.shown(shown, None);
        self.settle_down();
        Ok(shown)
    }

    /// The user does not want one part of a draft any more.
    pub fn discard(&mut self, now: u64, id: DraftId, half: Half) -> Result<(), InputError> {
        self.pass(now);
        let (index, part) = self.take_part(id, half)?;
        if half == Half::Perhaps {
            let under = self.above(self.drafts[index].on).0;
            let waits = self.waits_to_show();
            let from = &mut self.drafts[index];
            if let Some(rest) = from.rest.as_mut().filter(|_| waits) {
                part.leaves(under.len(), &mut rest.edits);
            }
            from.ride(part.away(&under));
        }
        self.drafts.retain(|draft| !draft.is_empty());
        self.backups.hurry();
        self.settle_down();
        Ok(())
    }

    /// Types a text of an earlier session over the selection. One that only
    /// deleted something has nothing to type, and stays until it is discarded.
    pub fn put_in(&mut self, now: u64, earlier: usize) -> Result<Changes, InputError> {
        self.pass(now);
        self.may_change()?;
        let kept = self.take_earlier(earlier)?;
        let come: String = kept.words.iter().map(|swap| swap.come.as_str()).collect();
        if come.is_empty() {
            self.earlier.insert(earlier, kept);
            return Err(InputError::OnlyDeleted);
        }
        let how = How::Earlier {
            perhaps: kept.perhaps,
        };
        let result = self.write_over_selection(how, &come);
        if result.is_err() {
            self.earlier.insert(earlier, kept);
        }
        result
    }

    /// The user does not want a text of an earlier session any more.
    pub fn discard_earlier(&mut self, now: u64, earlier: usize) -> Result<(), InputError> {
        self.pass(now);
        self.take_earlier(earlier)?;
        self.backups.hurry();
        self.settle_down();
        Ok(())
    }

    fn take_earlier(&mut self, index: usize) -> Result<Kept, InputError> {
        match index < self.earlier.len() {
            true => Ok(self.earlier.remove(index)),
            false => Err(InputError::NoDraft),
        }
    }

    fn take_part(&mut self, id: DraftId, half: Half) -> Result<(usize, Part), InputError> {
        let index = self.drafts.iter().position(|draft| draft.id == id);
        let index = index.ok_or(InputError::NoDraft)?;
        let draft = &mut self.drafts[index];
        let part = match half {
            Half::Perhaps => draft.perhaps.take(),
            Half::Rest => draft.rest.take(),
        };
        Ok((index, part.ok_or(InputError::NoDraft)?))
    }

    /// The text that a draft is on, and the way from there to the view.
    fn above(&self, on: Option<EditId>) -> (Text, Changes) {
        let mut under = self.base().clone();
        let mut edits = self.edits();
        if let Some(on) = on {
            loop {
                let edit = edits.next().expect("a draft is on an edit of the view");
                if let Some(changes) = edit.changes() {
                    under.apply(changes).expect(FITS);
                }
                if edit.id == on {
                    break;
                }
            }
        }
        let way = joined(under.len(), edits);
        (under, way)
    }

    /// The queue leaves the view for a draft, and with `all` the edit in flight
    /// too. Drafts that are on one of these edits go along, so that a draft is
    /// always on the host's text or on an edit in the view. Returns the step of
    /// the view.
    pub(super) fn leave(&mut self, all: bool, reason: &Reason) -> Changes {
        self.end_typing();
        let mut edits = Vec::new();
        let mut on = None;
        if all && let Some(edit) = self.flight.take() {
            self.steps.is_there(edit.step);
            edits.push(edit);
        } else if let Some(edit) = &self.flight {
            on = edit.changes().map(|_| edit.id);
        }
        edits.extend(self.queue.drain(..));
        // Nothing on screen depends on an undo.
        let undos = edits.extract_if(.., |edit| edit.changes().is_none());
        self.lost_undos.extend(undos.map(|_| reason.clone()));
        // They may cancel, leaving no draft but still changing the file.
        if !edits.is_empty() {
            self.backups.differs(self.now);
        }
        let under = self.below_the_queue();
        let back = joined(under.len(), &edits).inverse(&under).expect(FITS);
        self.view = under.clone();

        let is_on = |draft: &Draft| edits.iter().position(|edit| Some(edit.id) == draft.on);
        let (along, stay) = self
            .drafts
            .drain(..)
            .partition::<Vec<_>, _>(|draft| is_on(draft).is_some());
        self.drafts = stay;
        for mut draft in along {
            let behind = edits.iter().position(|edit| Some(edit.id) == draft.on);
            let behind = behind.map_or(0, |index| index + 1);
            let len = joined(under.len(), &edits[..behind]).len_after();
            draft.ride(joined(len, &edits[behind..]));
            let parts = draft.perhaps.into_iter().chain(draft.rest);
            edits.extend(parts.flat_map(|part| part.edits));
        }

        edits.retain(|edit| !edit.is_done());
        let last = edits.iter().rposition(Edit::may_be_there);
        let rest = edits.split_off(last.map_or(0, |last| last + 1));
        let mut text = under;
        let mut part = |mut edits: Vec<Edit>| {
            let all = words(&joined(text.len(), &edits), &text);
            for edit in &mut edits {
                let Work::Text(changes) = &edit.work else {
                    continue;
                };
                edit.words = words(changes, &text);
                text.apply(changes).expect(FITS);
            }
            (!all.is_empty()).then_some(Part { edits, words: all })
        };
        let draft = Draft {
            id: DraftId(self.next_draft),
            reason: reason.clone(),
            on,
            perhaps: part(edits),
            rest: part(rest),
        };
        if !draft.is_empty() {
            self.next_draft += 1;
            self.drafts.push(draft);
            self.backups.hurry();
        }
        self.review_steps(reason);
        back
    }

    /// Something pending has gone or got less, and with it perhaps a step. An
    /// undo or a redo that has nothing to take back any more does not go out.
    /// `reason` is for the user.
    pub(super) fn review_steps(&mut self, reason: &Reason) {
        let edits = self.flight.iter().chain(&self.queue);
        let (texts, asked) = edits.partition::<Vec<_>, _>(|edit| edit.changes().is_some());
        let waits = texts.into_iter().filter(|edit| !edit.is_done());
        let waits = waits.map(|edit| edit.step).collect();
        let asked = asked.into_iter().map(|edit| (edit.step, &edit.work));
        let orphans = self.steps.review(&waits, asked);
        self.queue.retain(|edit| !orphans.contains(&edit.step));
        self.lost_undos
            .extend(orphans.iter().map(|_| reason.clone()));
        if let Some(typing) = &self.typing
            && !self.steps.has(typing.step)
        {
            // What the user types next cannot belong to it.
            self.end_typing();
        }
    }

    /// Drafts that were on one edit are now on another one, or on the host's
    /// text. The text there is the same.
    pub(super) fn move_drafts(&mut self, from: EditId, to: Option<EditId>) {
        for draft in &mut self.drafts {
            if draft.on == Some(from) {
                draft.on = to;
            }
        }
    }

    /// The text that drafts are on takes a step.
    pub(super) fn ride(drafts: &mut [Draft], on: Option<EditId>, step: &Changes) {
        for draft in drafts.iter_mut().filter(|draft| draft.on == on) {
            draft.ride(step.clone());
        }
    }
}
