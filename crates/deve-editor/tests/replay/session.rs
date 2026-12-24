//! A model of one editing session: the rule and the tables of
//! `docs/work/6a-editor.md`, on the crate's algebra.
//!
//! It is test code on purpose. The interface between an editor and its host is
//! not signed yet, and the crate must not offer one before that (`E1`).

use deve_editor::{Changes, Confirmed, First, NameRun, Pos, Selection, Splice, Text, rebase};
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
    /// The names of the text that the edit inserted, in its order. Empty if the
    /// host cannot tell.
    pub names: Vec<NameRun>,
    /// Where an undo or a redo leaves the caret, in the text after the event.
    pub place: Option<Pos>,
}

/// What becomes of a refused edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// It goes again at once, on the new text.
    Again,
    /// It stays on screen, and is not sent until the user or the host says so.
    Wait,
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
    /// The host has the edit, and cannot tell now when it settles.
    Waiting {
        edit: u64,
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
    /// The user gave the edit up. The host need not try any more.
    Abandon {
        edit: u64,
    },
    /// All text that is neither in the document nor submitted, as a whole.
    Backup(Backup),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backup {
    /// The edits that wait to be submitted, with their numbers. The host leaves
    /// out those that it has got since.
    pub edits: Vec<(u64, Words)>,
    /// Each with the part that may be in the document, and the rest.
    pub drafts: Vec<(Words, Words)>,
}

/// What a change took away and what it put there, change by change.
pub type Words = Vec<(String, String)>;

/// A change that left the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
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

/// The edit that the host has.
#[derive(Clone, Debug)]
struct Flight {
    item: Item,
    /// The host said so. Then others' changes show, and the edit is carried
    /// over them like a queued one, as long as its place is certain.
    waiting: bool,
}

/// The life of the user's first edit that is not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    /// There is none.
    Idle,
    Queued,
    InFlight,
    Waiting,
    /// Refused for now, and on screen.
    Unsent,
}

/// How long text can wait for its backup, in the clock of [`Session::tick`].
pub const BACKUP_AFTER: u64 = 10;

#[derive(Debug)]
pub struct Session {
    /// The host's text at `revision`, without what is held.
    confirmed: Confirmed,
    pub revision: u64,
    flight: Option<Flight>,
    queue: VecDeque<Item>,
    /// The first of the queue does not go by itself.
    halted: bool,
    /// What the host reported since `revision`, and up to where.
    held: Changes,
    pub head: u64,
    /// A change did not follow the last one. Only a snapshot helps.
    pub gap: bool,
    pub access: Access,
    pub closed: bool,
    pub view: Text,
    pub selection: Selection,
    /// The step of an undo or a redo, if the user has done nothing since.
    follow: Option<u64>,
    pub drafts: Vec<Draft>,
    pub requests: Vec<Request>,
    /// The steps with an edit in the document, or perhaps in it.
    steps: BTreeSet<u64>,
    now: u64,
    /// Since when something is in no backup.
    pub unsaved: Option<u64>,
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
            halted: false,
            gap: false,
            access: Access::ReadWrite,
            closed: false,
            selection: Selection::default(),
            follow: None,
            drafts: Vec::new(),
            requests: Vec::new(),
            steps: BTreeSet::new(),
            now: 0,
            unsaved: None,
            urgent: false,
            next_edit: 1,
            next_step: 1,
        }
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
        let sent = self.flight.iter().map(|flight| &flight.item);
        let mut pending = sent.chain(self.queue.iter().filter(|item| !item.is_empty()));
        self.steps.contains(&step) || pending.any(|item| item.step == step)
    }

    fn enqueue(&mut self, action: Action, same_step: bool) -> u64 {
        assert!(!self.closed && self.access != Access::ReadOnly);
        self.unsaved.get_or_insert(self.now);
        if !same_step {
            self.next_step += 1;
        } else if let Some(last) = self.queue.back_mut()
            && last.step == self.next_step
            && let (Action::Edit(before), Action::Edit(new)) = (&mut last.action, &action)
        {
            *before = before.then(new).unwrap();
            return last.step;
        }
        let (step, edit) = (self.next_step, self.number());
        self.queue.push_back(Item { edit, step, action });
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
        let step = self.enqueue(Action::Edit(changes.clone()), false);
        (changes, step)
    }

    /// The user wants the unsent edit to go now.
    pub fn retry(&mut self) {
        self.halted = false;
    }

    /// The user gives up the first edit that is not done, with everything
    /// behind it. Returns the step of the view.
    pub fn abandon(&mut self) -> Changes {
        self.follow = None;
        let step = match self.flight.take() {
            Some(flight) => {
                let edit = flight.item.edit;
                self.requests.push(Request::Abandon { edit });
                self.give_up(flight)
            }
            None => self.draft_queue(),
        };
        self.shown(step, None)
    }

    // Time.

    /// The clock. What waits for [`BACKUP_AFTER`] goes to the host.
    pub fn tick(&mut self, now: u64) {
        self.now = now;
        let waits = |since| now - since >= BACKUP_AFTER;
        if self.unsaved.is_some_and(waits) {
            self.back_up();
        }
    }

    fn back_up(&mut self) {
        (self.unsaved, self.urgent) = (None, false);
        let backup = Request::Backup(self.backup());
        self.requests.push(backup);
    }

    /// Everything that is neither in the document nor submitted.
    pub fn backup(&self) -> Backup {
        let mut before = self.base().changed(&self.sent()).unwrap();
        let mut edits = Vec::new();
        for item in &self.queue {
            if let Some(changes) = item.changes() {
                edits.push((item.edit, words(changes, &before)));
                before.apply(changes).unwrap();
            }
        }
        let part = |part: &Option<Part>| part.iter().flat_map(|part| part.words.clone()).collect();
        let drafts = self.drafts.iter();
        let drafts = drafts.map(|draft| (part(&draft.perhaps), part(&draft.rest)));
        Backup {
            edits,
            drafts: drafts.collect(),
        }
    }

    // The way to the host.

    /// The first edit goes to the host, if it can.
    pub fn submit(&mut self) -> Option<Submission> {
        while self.queue.front().is_some_and(Item::is_empty) {
            // Others have done it already.
            self.queue.pop_front();
            self.halted = false;
        }
        let ready = self.access == Access::ReadWrite && !self.gap && !self.halted;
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
        let waiting = false;
        self.flight = Some(Flight { item, waiting });
        self.requests.push(Request::Submit(submission.clone()));
        Some(submission)
    }

    // What the host says.

    /// Returns the step of the view.
    pub fn take(&mut self, event: Event) -> Changes {
        if self.closed {
            return Changes::identity(self.view.len());
        }
        let mut place = None;
        let step = match event {
            Event::Changed { from, .. } if self.gap || from != self.head => {
                // The snapshot will say what this one says.
                if !self.gap {
                    self.gap = true;
                    let edit = self.in_flight();
                    self.requests.push(Request::Resync { edit });
                }
                None
            }
            Event::Changed {
                to,
                changes,
                answer,
                ..
            } => {
                self.held = self.held.then(&changes).unwrap();
                self.head = to;
                place = self.place(answer.as_ref());
                self.news(answer)
            }
            Event::Snapshot {
                revision,
                text,
                answer,
            } => {
                self.held = Changes::replace_all(self.base().len(), &text).unwrap();
                self.head = revision;
                self.gap = false;
                place = self.place(answer.as_ref());
                self.news(answer)
            }
            Event::Refused { edit, then } => {
                let flight = self.landed(edit);
                flight.map(|flight| self.refused(flight, then))
            }
            Event::Waiting { edit } => {
                let flight = self.landed(edit);
                flight.map(|flight| {
                    let waiting = true;
                    self.flight = Some(Flight { waiting, ..flight });
                    self.settle(None)
                })
            }
            Event::Unknown { edit } => {
                let flight = self.landed(edit);
                flight.map(|flight| self.give_up(flight))
            }
            Event::Access(access) => {
                self.access = access;
                self.halted &= access != Access::ReadWrite;
                (access == Access::ReadOnly).then(|| self.draft_queue())
            }
            Event::Closed => {
                // The last screen stays. What the user typed is in drafts.
                let screen = (self.view.clone(), self.selection);
                let flight = self.flight.take();
                match flight.filter(|flight| flight.item.changes().is_some()) {
                    Some(flight) => self.give_up(flight),
                    None => self.draft_queue(),
                };
                (self.view, self.selection) = screen;
                self.closed = true;
                None
            }
        };
        let step = step.unwrap_or_else(|| Changes::identity(self.view.len()));
        self.shown(step, place)
    }

    /// Where the answer puts the caret, if the user waits for it.
    fn place(&self, answer: Option<&Answer>) -> Option<Pos> {
        let flight = self.flight.as_ref()?;
        let answer = answer.filter(|answer| answer.edit == flight.item.edit)?;
        answer
            .place
            .filter(|_| self.follow == Some(flight.item.step))
    }

    /// The view has taken a step.
    fn shown(&mut self, step: Changes, place: Option<Pos>) -> Changes {
        self.selection = self.selection.carried(&step, &self.view);
        if let Some(place) = place {
            self.selection = Selection::caret(self.view.ceil_grapheme(place));
            self.follow = None;
        }
        if self.urgent {
            self.back_up();
        }
        step
    }

    /// The edit in flight, if it is this one. It is no longer.
    fn landed(&mut self, edit: u64) -> Option<Flight> {
        self.flight.take_if(|flight| flight.item.edit == edit)
    }

    /// Something of the host's text is held now, perhaps with the edit.
    fn news(&mut self, answer: Option<Answer>) -> Option<Changes> {
        // An answer to an edit that was given up is anyone's change.
        let flight = answer.as_ref().and_then(|answer| self.landed(answer.edit));
        if let (Some(flight), Some(answer)) = (flight, answer) {
            self.steps.insert(flight.item.step);
            return Some(self.settle(Some((flight.item, answer.names))));
        }
        // While an edit is in flight, nothing else shows.
        let shows = self.flight.as_ref().is_none_or(|flight| flight.waiting);
        shows.then(|| self.settle(None))
    }

    fn refused(&mut self, flight: Flight, then: Then) -> Changes {
        self.urgent = true;
        let leaves = then == Then::Draft || self.access == Access::ReadOnly;
        if leaves && flight.item.changes().is_none() {
            // Nothing on screen depends on an undo that did not come.
            return self.settle(None);
        }
        // The host is done with the old number.
        let edit = self.number();
        self.queue.push_front(Item {
            edit,
            ..flight.item
        });
        if leaves {
            return self.draft_queue();
        }
        self.halted = then == Then::Wait;
        self.settle(None)
    }

    // The rule.

    /// The change of the edit that the host has.
    fn sent(&self) -> Changes {
        let sent = self.flight.iter().map(|flight| &flight.item);
        joined(self.base().len(), sent)
    }

    /// The queue leaves the view for a draft. Gives the draft, on the host's
    /// text, and the step of the view.
    fn pull(&mut self) -> (Option<Part>, Changes) {
        let sent = self.sent();
        let before = self.base().changed(&sent).unwrap();
        let queue = std::mem::take(&mut self.queue);
        self.halted = false;
        let all = joined(before.len(), &queue);
        let back = all.inverse(&before).unwrap();
        let part = (!all.is_identity()).then(|| {
            let away = sent.inverse(self.base()).unwrap();
            Part {
                words: words(&all, &before),
                changes: rebase(&all, &away, First::Queued).unwrap().queued,
            }
        });
        self.view = before;
        (part, back)
    }

    fn keep(&mut self, perhaps: Option<Part>, rest: Option<Part>) {
        if perhaps.is_some() || rest.is_some() {
            self.drafts.push(Draft { perhaps, rest });
            self.urgent = true;
        }
    }

    fn draft_queue(&mut self) -> Changes {
        let (rest, back) = self.pull();
        self.keep(None, rest);
        if self.flight.is_some() {
            return back;
        }
        back.then(&self.settle(None)).unwrap()
    }

    /// The edit in flight has no answer, and will have none.
    fn give_up(&mut self, flight: Flight) -> Changes {
        self.steps.insert(flight.item.step);
        if flight.item.changes().is_none() {
            return self.settle(None);
        }
        self.flight = Some(flight);
        let (rest, back) = self.pull();
        let sent = self.sent();
        let perhaps = (!sent.is_identity()).then(|| Part {
            words: words(&sent, self.base()),
            changes: sent.clone(),
        });
        self.keep(perhaps, rest);
        let item = self.flight.take().map(|flight| (flight.item, Vec::new()));
        back.then(&self.settle(item)).unwrap()
    }

    /// Takes in what was held. `shown` is the edit that leaves the pending
    /// ones, because it is in what was held, or because the view forgets it.
    fn settle(&mut self, shown: Option<(Item, Vec<NameRun>)>) -> Changes {
        let shown = shown.as_ref();
        let edit = joined(self.base().len(), shown.map(|shown| &shown.0));
        let names = shown.map_or(&[][..], |shown| &shown.1);
        let before = self.base().changed(&edit).unwrap();
        let actual = std::mem::replace(&mut self.held, Changes::identity(0));

        let sent = joined(before.len(), self.flight.iter().map(|flight| &flight.item));
        if self.flight.is_some() {
            let found = self.confirmed.clone().take(&edit, names, &actual).unwrap();
            if sent.touches(&found.unsure) {
                // Nothing shows until the answer.
                self.held = actual;
                return Changes::identity(self.view.len());
            }
        }
        let found = self.confirmed.take(&edit, names, &actual).unwrap();
        self.held = Changes::identity(self.base().len());
        self.revision = self.head;
        let carry = |changes: &mut Changes, over: &Changes, first| {
            let rebased = rebase(changes, over, first).unwrap();
            *changes = rebased.queued;
            rebased.step
        };
        for draft in &mut self.drafts {
            for part in [&mut draft.perhaps, &mut draft.rest].into_iter().flatten() {
                carry(&mut part.changes, &actual, First::Step);
            }
        }

        // What was typed on text that the host does not name stays as a draft.
        let on = before.changed(&sent).unwrap();
        let mut queue = joined(on.len(), &self.queue);
        let away = sent.inverse(&before).unwrap();
        let words = words(&queue, &on);
        let mut step = queue.inverse(&on).unwrap();
        carry(&mut queue, &away, First::Queued);
        let lost = queue.touches(&found.unsure);
        if lost {
            carry(&mut queue, &found.step, First::Step);
            let changes = queue;
            self.queue.clear();
            self.halted = false;
            self.keep(None, Some(Part { changes, words }));
        } else {
            step = Changes::identity(self.view.len());
        }

        let mut over = found.step;
        let mut view = self.base().clone();
        let flight = self.flight.iter_mut().map(|flight| &mut flight.item);
        for item in flight.chain(&mut self.queue) {
            if let Action::Edit(changes) = &mut item.action {
                over = carry(changes, &over, First::Queued);
                view.apply(changes).unwrap();
            }
        }
        self.view = view;
        step.then(&over).unwrap()
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        let flight = self.flight.iter().map(|flight| &flight.item);
        flight.chain(&self.queue)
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
        self.flight.as_ref().map(|flight| flight.item.edit)
    }

    pub fn life(&self) -> Life {
        match &self.flight {
            Some(flight) if flight.waiting => Life::Waiting,
            Some(_) => Life::InFlight,
            None if self.queue.is_empty() => Life::Idle,
            None if self.halted => Life::Unsent,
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
        assert!(!self.halted || !self.queue.is_empty());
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
