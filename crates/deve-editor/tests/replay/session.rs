//! A model of one editing session: the rule and the tables of
//! `docs/work/6a-editor.md`, on the crate's algebra.
//!
//! It is test code on purpose. The interface between an editor and its host is
//! not signed yet, and the crate must not offer one before that (`E1`).

use deve_editor::{
    ChangeError, Changes, Confirmed, First, NameRun, Pos, Selection, Splice, Text, rebase,
};
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Edit(Changes),
    Undo { step: u64 },
    Redo { undo: u64 },
}

/// One request to change the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    pub edit: u64,
    pub base: u64,
    pub step: u64,
    pub action: Action,
}

/// The text after the event has the edit.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub edit: u64,
    /// The names of all the text that the edit inserted, in its order.
    pub names: Vec<NameRun>,
    /// Where an undo or a redo leaves the caret, in the text after the event.
    pub place: Option<Pos>,
}

/// What becomes of a refused edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// It goes again at once, on the new text, as a new edit.
    Again,
    /// It leaves the text.
    Draft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    Paused,
    ReadOnly,
}

/// What the host says.
#[derive(Clone, Debug)]
pub enum Event {
    Changed {
        from: u64,
        to: u64,
        changes: Changes,
        answer: Option<Answer>,
    },
    Snapshot {
        revision: u64,
        text: Confirmed,
        answer: Option<Answer>,
    },
    /// The edit is not in the document and never will be.
    Refused {
        edit: u64,
        then: Then,
    },
    /// The host will never say more about the edit.
    Unknown {
        edit: u64,
    },
    Access(Access),
    Closed,
}

/// What the editor asks of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Submit(Submission),
    /// A snapshot, which says whether it has the edit that waits.
    Resync {
        edit: Option<u64>,
    },
    /// The editor does not wait for the edit any more. Nothing is withdrawn.
    Abandon {
        edit: u64,
    },
    /// All text that is not known to be in the document. It is on the disk
    /// before a later request goes out.
    Backup(Vec<Kept>),
}

/// Text of the user in a backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The edit that it is or was submitted with. If that is in the document
    /// after a crash, this text is too. None for text that no edit has.
    pub edit: Option<u64>,
    pub words: Words,
}

/// What a change took away and what it put there, change by change.
pub type Words = Vec<(String, String)>;

/// A change that left the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The edit it was submitted with.
    pub edit: Option<u64>,
    /// On the host's text. Its places are the best the editor knows.
    pub changes: Changes,
    /// As the user made it.
    pub words: Words,
}

/// Text that left the document.
#[derive(Clone, Debug)]
pub struct Draft {
    /// Submitted, and without an answer. It may be in the document.
    pub perhaps: Option<Part>,
    /// Not in the document.
    pub rest: Option<Part>,
}

#[derive(Clone, Debug)]
struct Item {
    edit: u64,
    step: u64,
    action: Action,
}

impl Item {
    fn changes(&self) -> Option<&Changes> {
        match &self.action {
            Action::Edit(changes) => Some(changes),
            Action::Undo { .. } | Action::Redo { .. } => None,
        }
    }

    fn is_empty(&self) -> bool {
        self.changes().is_some_and(Changes::is_identity)
    }
}

/// The life of the user's first edit that is not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    /// There is none.
    Idle,
    Queued,
    InFlight,
}

/// How long text can wait for its backup, in the clock of [`Session::tick`].
pub const BACKUP_AFTER: u64 = 10;

/// How long the host can take for a snapshot, unless it is paused.
pub const SNAPSHOT_WITHIN: u64 = 50;

#[derive(Debug)]
pub struct Session {
    /// The host's text at `revision`, without what is held.
    confirmed: Confirmed,
    pub revision: u64,
    /// The edit that the host has.
    flight: Option<Item>,
    queue: VecDeque<Item>,
    /// What the host reported since `revision`, and up to where.
    held: Changes,
    pub head: u64,
    /// Since when a report did not fit. Only a snapshot helps.
    pub gap: Option<u64>,
    pub access: Access,
    pub closed: bool,
    pub view: Text,
    pub selection: Selection,
    /// The step of an undo or a redo, if the user has done nothing since.
    follow: Option<u64>,
    pub drafts: Vec<Draft>,
    /// What an earlier session left. It has no place in this text.
    pub earlier: Vec<Kept>,
    pub requests: Vec<Request>,
    /// The steps with an edit in the document, or perhaps in it.
    steps: BTreeSet<u64>,
    now: u64,
    saved: Vec<Kept>,
    /// Since when a backup would be another one than the last.
    unsaved: Option<u64>,
    /// The next backup does not wait.
    urgent: bool,
    next_edit: u64,
    next_step: u64,
}

impl Session {
    pub fn open(confirmed: Confirmed, revision: u64) -> Self {
        let view = confirmed.text().clone();
        Self {
            held: Changes::identity(view.len()),
            view,
            confirmed,
            revision,
            head: revision,
            flight: None,
            queue: VecDeque::new(),
            gap: None,
            access: Access::ReadWrite,
            closed: false,
            selection: Selection::default(),
            follow: None,
            drafts: Vec::new(),
            earlier: Vec::new(),
            requests: Vec::new(),
            steps: BTreeSet::new(),
            now: 0,
            saved: Vec::new(),
            unsaved: None,
            urgent: false,
            next_edit: 1,
            next_step: 1,
        }
    }

    /// After a crash, with all that the host gives back. Its last backup is
    /// this and no more.
    pub fn resume(confirmed: Confirmed, revision: u64, earlier: Vec<Kept>) -> Self {
        let numbers = earlier.iter().filter_map(|kept| kept.edit);
        let mut session = Self::open(confirmed, revision);
        // No new edit has the number of an old one.
        session.next_edit += numbers.max().unwrap_or(0);
        session.saved.clone_from(&earlier);
        session.earlier = earlier;
        session
    }

    // What the user does.

    pub fn select(&mut self, selection: Selection) {
        self.selection = selection;
        self.follow = None;
    }

    /// Replaces the selection, as a new user action or as part of the last one.
    /// Returns the change and its step.
    pub fn replace(&mut self, text: &str, same_step: bool) -> (Changes, u64) {
        let (start, end) = (self.selection.start(), self.selection.end());
        let splice = Splice {
            at: start,
            len: end.0 - start.0,
            text: text.into(),
        };
        let changes = Changes::from_splices(self.view.len(), &[splice]).unwrap();
        self.view.apply(&changes).unwrap();
        let caret = Pos(start.0 + text.chars().count() as u32);
        self.select(Selection::caret(self.view.ceil_grapheme(caret)));
        let step = self.enqueue(Action::Edit(changes.clone()), same_step);
        (changes, step)
    }

    /// Undoes a step. Returns the step that this is.
    pub fn undo(&mut self, step: u64) -> u64 {
        let undo = self.enqueue(Action::Undo { step }, false);
        self.follow = Some(undo);
        undo
    }

    /// Redoes what the step `undo` undid.
    pub fn redo(&mut self, undo: u64) -> u64 {
        let redo = self.enqueue(Action::Redo { undo }, false);
        self.follow = Some(redo);
        redo
    }

    /// Whether something of the step is in the document, may be in it, or is on
    /// its way.
    pub fn can_undo(&self, step: u64) -> bool {
        let mut pending = self.items().filter(|item| !item.is_empty());
        self.steps.contains(&step) || pending.any(|item| item.step == step)
    }

    fn enqueue(&mut self, action: Action, same_step: bool) -> u64 {
        assert!(!self.closed && self.access != Access::ReadOnly);
        if !same_step {
            self.next_step += 1;
        } else if let Some(last) = self.queue.back_mut()
            && last.step == self.next_step
            && let (Action::Edit(before), Action::Edit(new)) = (&mut last.action, &action)
        {
            *before = before.then(new).unwrap();
            let step = last.step;
            self.save();
            return step;
        }
        let (step, edit) = (self.next_step, self.number());
        self.queue.push_back(Item { edit, step, action });
        self.save();
        step
    }

    fn number(&mut self) -> u64 {
        self.next_edit += 1;
        self.next_edit - 1
    }

    /// Puts one part of a draft back into the view, as a new user action.
    /// Returns the change and its step.
    pub fn put_back(&mut self, draft: usize, perhaps: bool) -> (Changes, u64) {
        let from = &mut self.drafts[draft];
        let part = match perhaps {
            true => from.perhaps.take(),
            false => from.rest.take(),
        };
        if from.perhaps.is_none() && from.rest.is_none() {
            self.drafts.remove(draft);
        }
        let part = part.expect("the draft has this part").changes;
        let pending = joined(self.base().len(), self.items());
        let changes = rebase(&part, &pending, First::Step).unwrap().queued;
        self.view.apply(&changes).unwrap();
        self.selection = self.selection.carried(&changes, &self.view);
        self.follow = None;
        // From here on the new edit has the text, also on the disk.
        self.urgent = true;
        let step = self.enqueue(Action::Edit(changes.clone()), false);
        (changes, step)
    }

    /// Types a text of an earlier session at the caret.
    pub fn put_in(&mut self, earlier: usize) {
        let kept = self.earlier.remove(earlier);
        self.urgent = true;
        let come = kept.words.into_iter().map(|(_, come)| come);
        self.replace(&come.collect::<String>(), false);
    }

    /// The user does not wait for the first edit that is not done. It leaves
    /// the text, with everything behind it. Returns the step of the view.
    pub fn abandon(&mut self) -> Changes {
        self.follow = None;
        let step = match self.in_flight() {
            Some(edit) => {
                self.requests.push(Request::Abandon { edit });
                self.give_up()
            }
            None => self.draft(false),
        };
        self.shown(step, None)
    }

    // Time.

    /// The clock. It never goes back.
    pub fn tick(&mut self, now: u64) {
        self.now = self.now.max(now);
        let now = self.now;
        let late = |since| now - since >= SNAPSHOT_WITHIN;
        if self.gap.is_some_and(late) && self.access != Access::Paused {
            self.close();
        }
        self.save();
    }

    /// Asks for a backup if the last one is another one than this would be, for
    /// long enough.
    fn save(&mut self) {
        let urgent = std::mem::take(&mut self.urgent);
        let kept = self.backup();
        if kept == self.saved {
            self.unsaved = None;
            return;
        }
        let since = *self.unsaved.get_or_insert(self.now);
        if urgent || self.now - since >= BACKUP_AFTER {
            self.unsaved = None;
            self.saved.clone_from(&kept);
            self.requests.push(Request::Backup(kept));
        }
    }

    /// Everything that is not known to be in the document.
    pub fn backup(&self) -> Vec<Kept> {
        let mut before = self.base().clone();
        let mut kept = Vec::new();
        for item in self.items().filter(|item| !item.is_empty()) {
            if let Some(changes) = item.changes() {
                let (edit, words) = (Some(item.edit), words(changes, &before));
                kept.push(Kept { edit, words });
                before.apply(changes).unwrap();
            }
        }
        let drafts = self.drafts.iter();
        let parts = drafts.flat_map(|draft| draft.perhaps.iter().chain(&draft.rest));
        kept.extend(parts.map(|part| Kept {
            edit: part.edit,
            words: part.words.clone(),
        }));
        kept.extend(self.earlier.iter().cloned());
        kept
    }

    // The way to the host.

    /// The first edit goes to the host, if it can.
    pub fn submit(&mut self) -> Option<Submission> {
        while self.queue.front().is_some_and(Item::is_empty) {
            // Others have done it already.
            self.queue.pop_front();
        }
        let ready = self.access == Access::ReadWrite && self.gap.is_none();
        if !ready || self.flight.is_some() {
            return None;
        }
        let item = self.queue.pop_front()?;
        let submission = Submission {
            edit: item.edit,
            base: self.revision,
            step: item.step,
            action: item.action.clone(),
        };
        self.flight = Some(item);
        self.requests.push(Request::Submit(submission.clone()));
        Some(submission)
    }

    // What the host says.

    /// Returns the step of the view.
    pub fn take(&mut self, event: Event) -> Changes {
        if self.closed {
            return self.nothing();
        }
        let mut place = None;
        let step = match event {
            // The snapshot will say what this one says.
            Event::Changed { .. } if self.gap.is_some() => self.nothing(),
            Event::Changed {
                from,
                to,
                changes,
                answer,
            } => {
                let follows = from == self.head;
                let report = self.held.then(&changes).ok().filter(|_| follows);
                place = self.place(answer.as_ref());
                match report.map(|report| self.news(report, to, answer)) {
                    Some(Ok(step)) => step,
                    _ => {
                        place = None;
                        self.lose_track();
                        self.nothing()
                    }
                }
            }
            Event::Snapshot {
                revision,
                text,
                answer,
            } => {
                place = self.place(answer.as_ref());
                match self.snapshot(revision, &text, answer) {
                    Ok(step) => step,
                    Err(_) => {
                        place = None;
                        self.close();
                        self.nothing()
                    }
                }
            }
            Event::Refused { edit, then } if self.in_flight() == Some(edit) => self.refused(then),
            Event::Unknown { edit } if self.in_flight() == Some(edit) => self.give_up(),
            // It ended before.
            Event::Refused { .. } | Event::Unknown { .. } => self.nothing(),
            Event::Access(access) => {
                if self.access == Access::Paused {
                    self.gap = self.gap.map(|_| self.now);
                }
                self.access = access;
                match access {
                    Access::ReadOnly => self.draft(false),
                    _ => self.nothing(),
                }
            }
            Event::Closed => {
                self.close();
                self.nothing()
            }
        };
        self.shown(step, place)
    }

    fn nothing(&self) -> Changes {
        Changes::identity(self.view.len())
    }

    /// Where the answer puts the caret, if the user waits for it.
    fn place(&self, answer: Option<&Answer>) -> Option<Pos> {
        let flight = self.flight.as_ref()?;
        let answer = answer.filter(|answer| answer.edit == flight.edit)?;
        answer.place.filter(|_| self.follow == Some(flight.step))
    }

    /// The view has taken a step.
    fn shown(&mut self, step: Changes, place: Option<Pos>) -> Changes {
        self.selection = self.selection.carried(&step, &self.view);
        if let Some(place) = place {
            self.selection = Selection::caret(self.view.ceil_grapheme(place));
            self.follow = None;
        }
        self.save();
        step
    }

    fn snapshot(
        &mut self,
        revision: u64,
        text: &Confirmed,
        answer: Option<Answer>,
    ) -> Result<Changes, ChangeError> {
        let report = Changes::replace_all(self.base().len(), text)?;
        // It can be held for a while, and must be right then.
        self.confirmed.correct(&report)?;
        self.gap = None;
        self.news(report, revision, answer)
    }

    /// The host's text at `to` is known, perhaps with the edit in flight. An
    /// error changes nothing.
    fn news(
        &mut self,
        report: Changes,
        to: u64,
        answer: Option<Answer>,
    ) -> Result<Changes, ChangeError> {
        // An answer to an edit that was given up is anyone's change.
        let answer = answer.filter(|answer| self.in_flight() == Some(answer.edit));
        let step = match (&self.flight, answer) {
            (Some(item), Some(answer)) => {
                let end = Pos(report.len_after());
                if answer.place.is_some_and(|place| place > end) {
                    return Err(ChangeError::OutOfRange);
                }
                let (edit, step) = (joined(self.base().len(), [item]), item.step);
                let shown = self.settle(&edit, &answer.names, &report)?;
                self.steps.insert(step);
                self.flight = None;
                shown
            }
            (Some(_), None) => {
                // Nothing else shows while an edit is in flight.
                (self.held, self.head) = (report, to);
                return Ok(self.nothing());
            }
            (None, _) => self.settle(&Changes::identity(self.base().len()), &[], &report)?,
        };
        (self.revision, self.head) = (to, to);
        Ok(step)
    }

    /// What the host said does not fit. The snapshot will say everything again.
    fn lose_track(&mut self) {
        self.gap = Some(self.now);
        self.held = Changes::identity(self.base().len());
        self.head = self.revision;
        let edit = self.in_flight();
        self.requests.push(Request::Resync { edit });
    }

    fn refused(&mut self, then: Then) -> Changes {
        let item = self.flight.take().expect("the edit is in flight");
        let leaves = then == Then::Draft || self.access == Access::ReadOnly;
        if leaves && item.changes().is_none() {
            // Nothing on screen depends on an undo that did not come.
            return self.show_held();
        }
        // The host is done with the old number.
        self.urgent = true;
        let edit = self.number();
        self.queue.push_front(Item { edit, ..item });
        let back = match leaves {
            true => self.draft(false),
            false => self.nothing(),
        };
        back.then(&self.show_held()).unwrap()
    }

    /// The edit in flight has no answer, and will have none.
    fn give_up(&mut self) -> Changes {
        let item = self.flight.as_ref().expect("an edit is in flight");
        let back = match item.changes() {
            Some(_) => self.draft(true),
            // Nothing on screen depends on it.
            None => {
                self.steps.insert(item.step);
                self.flight = None;
                self.nothing()
            }
        };
        back.then(&self.show_held()).unwrap()
    }

    /// The last screen stays. What is not known to be in the document is in
    /// drafts.
    fn close(&mut self) {
        let screen = (self.view.clone(), self.selection);
        self.draft(true);
        (self.view, self.selection) = screen;
        (self.closed, self.gap) = (true, None);
    }

    // The rule.

    /// The queue leaves the view for a draft, and with `all` the edit in flight
    /// too, as a part of its own. Returns the step of the view.
    fn draft(&mut self, all: bool) -> Changes {
        let sent = joined(self.base().len(), &self.flight);
        let before = self.base().changed(&sent).unwrap();
        let queued = joined(before.len(), &self.queue);
        self.queue.clear();
        let part = |edit, changes: Changes, words: Words| {
            (!words.is_empty()).then_some(Part {
                edit,
                changes,
                words,
            })
        };
        let away = sent.inverse(self.base()).unwrap();
        let on_host = rebase(&queued, &away, First::Queued).unwrap().queued;
        let rest = part(None, on_host, words(&queued, &before));
        let mut back = queued.inverse(&before).unwrap();
        let mut perhaps = None;
        self.view = before;
        if all && let Some(item) = self.flight.take() {
            self.steps.insert(item.step);
            let words = words(&sent, self.base());
            perhaps = part(Some(item.edit), sent, words);
            back = back.then(&away).unwrap();
            self.view = self.base().clone();
        }
        if perhaps.is_some() || rest.is_some() {
            self.drafts.push(Draft { perhaps, rest });
            self.urgent = true;
        }
        back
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
        // A draft is a change of the host's text, not of the view.
        let below = match self.drafts.is_empty() {
            true => None,
            false => Some(self.confirmed.correct(report)?),
        };
        let mut over = self.confirmed.take(shown, names, report)?;
        self.held = Changes::identity(self.base().len());
        let carry = |changes: &mut Changes, over: &Changes, first| {
            let rebased = rebase(changes, over, first).unwrap();
            *changes = rebased.queued;
            rebased.step
        };
        for draft in &mut self.drafts {
            for part in [&mut draft.perhaps, &mut draft.rest].into_iter().flatten() {
                let below = below.as_ref().expect("there are drafts");
                carry(&mut part.changes, below, First::Step);
            }
        }
        let mut view = self.base().clone();
        for item in &mut self.queue {
            if let Action::Edit(changes) = &mut item.action {
                over = carry(changes, &over, First::Queued);
                view.apply(changes).unwrap();
            }
        }
        self.view = view;
        Ok(over)
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        self.flight.iter().chain(&self.queue)
    }

    // For the tests.

    /// The edits that are not in the host's text, with their numbers. An undo
    /// has no change.
    pub fn pending(&self) -> impl Iterator<Item = (u64, Option<&Changes>)> {
        self.items().map(|item| (item.edit, item.changes()))
    }

    pub fn is_idle(&self) -> bool {
        self.flight.is_none() && self.queue.is_empty()
    }

    pub fn in_flight(&self) -> Option<u64> {
        self.flight.as_ref().map(|item| item.edit)
    }

    pub fn life(&self) -> Life {
        match &self.flight {
            Some(_) => Life::InFlight,
            None if self.queue.is_empty() => Life::Idle,
            None => Life::Queued,
        }
    }

    pub fn base(&self) -> &Text {
        self.confirmed.text()
    }

    /// Checks that the view is the host's text with everything pending.
    pub fn check(&self) {
        for end in [self.selection.anchor, self.selection.head] {
            assert!(self.view.is_grapheme_boundary(end));
        }
        if self.closed {
            return assert!(self.is_idle());
        }
        let pending = joined(self.base().len(), self.items());
        assert_eq!(self.base().changed(&pending).unwrap(), self.view);
        assert!(self.flight.is_some() || self.held.is_identity());
        assert!(!self.urgent, "the backup is made");
    }
}

fn joined<'a>(len: u32, items: impl IntoIterator<Item = &'a Item>) -> Changes {
    let mut all = Changes::identity(len);
    for changes in items.into_iter().filter_map(Item::changes) {
        all = all.then(changes).unwrap();
    }
    all
}

/// What a change does, in the words of the text it was made on.
fn words(changes: &Changes, before: &Text) -> Words {
    let hunks = changes.hunks().map(|hunk| {
        let gone = hunk.at..Pos(hunk.at.0 + hunk.deleted);
        let gone = before.chunks(gone).unwrap().collect();
        (gone, hunk.inserted.to_owned())
    });
    hunks.collect()
}
