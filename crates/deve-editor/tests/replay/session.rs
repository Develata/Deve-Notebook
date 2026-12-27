//! The editor with a clock and a list of what it asked for, and what must hold
//! after every call. Everything here goes through the crate's interface.

use deve_editor::{
    Access, Action, ChangeError, Changes, Code, Confirmed, Draft, EditId, Editor, Half, HostEvent,
    Kept, Request, Revision, Selection, Start, StepId,
};
use std::collections::VecDeque;

/// The times of the tests. Everything takes a few ticks.
pub const PAUSE: u64 = 5;
pub const AGE: u64 = 10;
pub const BACKUP_AFTER: u64 = 10;
pub const SNAPSHOT_WITHIN: u64 = 50;

/// The life of the user's first edit that is not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    /// There is none.
    Idle,
    Queued,
    InFlight,
}

/// [`Request::Submit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    pub edit: EditId,
    pub base: Revision,
    pub step: StepId,
    pub action: Action,
}

#[derive(Debug)]
pub struct Session {
    pub editor: Editor,
    pub now: u64,
    /// What the editor asked for and nobody has taken from here.
    pub requests: Vec<Request>,
    /// The submissions among them, for those who want only these.
    pub sent: VecDeque<Submission>,
    /// The user holds the pointer down, or did at the last tick. So what others
    /// changed can wait.
    pub held_back: bool,
}

fn submission(request: &Request) -> Option<Submission> {
    match request.clone() {
        Request::Submit {
            edit,
            base,
            step,
            action,
        } => Some(Submission {
            edit,
            base,
            step,
            action,
        }),
        _ => None,
    }
}

pub fn read_write() -> HostEvent {
    HostEvent::Access(Access::ReadWrite)
}

pub fn paused() -> HostEvent {
    HostEvent::Access(Access::Paused(Code::from("offline")))
}

pub fn read_only() -> HostEvent {
    HostEvent::Access(Access::ReadOnly(Code::from("revoked")))
}

pub fn start(confirmed: &Confirmed, revision: u64) -> Start {
    let (text, names) = (confirmed.text().clone(), confirmed.names().clone());
    let mut start = Start::new(Revision(revision), text, names);
    start.snapshot_within = SNAPSHOT_WITHIN;
    start.timing.pause = PAUSE;
    start.timing.age = AGE;
    start.timing.backup = BACKUP_AFTER;
    start
}

impl Session {
    pub fn open(confirmed: &Confirmed, revision: u64) -> Self {
        Self::resume(confirmed, revision, Vec::new(), 0)
    }

    pub fn resume(confirmed: &Confirmed, revision: u64, earlier: Vec<Kept>, now: u64) -> Self {
        let mut start = start(confirmed, revision);
        start.earlier = earlier;
        Self::try_open(start, now).unwrap()
    }

    pub fn try_open(start: Start, now: u64) -> Result<Self, ChangeError> {
        Ok(Self {
            editor: Editor::open(start, now)?,
            now,
            requests: Vec::new(),
            sent: VecDeque::new(),
            held_back: false,
        })
    }

    /// One call, at the time of the session. What it asks for is kept.
    pub fn call<T>(&mut self, act: impl FnOnce(&mut Editor, u64) -> T) -> T {
        let result = act(&mut self.editor, self.now);
        let requests = self.editor.requests();
        self.sent.extend(requests.iter().filter_map(submission));
        self.requests.extend(requests);
        result
    }

    pub fn tick(&mut self, now: u64) -> Changes {
        self.now = now;
        self.call(Editor::tick)
    }

    pub fn take(&mut self, event: HostEvent) -> Changes {
        self.call(|editor, now| editor.take(now, event))
    }

    pub fn select(&mut self, selection: Selection) {
        self.call(|editor, now| editor.select(now, selection));
    }

    /// Types over the selection, as a new step or after the last text.
    pub fn replace(&mut self, text: &str, same_step: bool) -> (Changes, StepId) {
        if !same_step {
            self.call(Editor::end_step);
        }
        let changes = self.call(|editor, now| editor.insert(now, text)).unwrap();
        let step = self.editor.pending().last().map(|edit| edit.step);
        (changes, step.unwrap())
    }

    /// The user stops typing. Returns the next edit that went out and that was
    /// not returned before.
    pub fn submit(&mut self) -> Option<Submission> {
        self.call(Editor::end_step);
        self.sent.pop_front()
    }

    pub fn undo(&mut self) -> bool {
        self.call(Editor::undo).unwrap()
    }

    pub fn redo(&mut self) -> bool {
        self.call(Editor::redo).unwrap()
    }

    pub fn give_up(&mut self) -> Changes {
        self.call(Editor::give_up)
    }

    pub fn put_back(&mut self, draft: usize, half: Half) -> Changes {
        let id = self.drafts()[draft].id();
        let result = self.call(|editor, now| editor.put_back(now, id, half));
        result.unwrap()
    }

    pub fn discard(&mut self, draft: usize, half: Half) {
        let id = self.drafts()[draft].id();
        let result = self.call(|editor, now| editor.discard(now, id, half));
        result.unwrap();
    }

    pub fn put_in(&mut self, earlier: usize) {
        let result = self.call(|editor, now| editor.put_in(now, earlier));
        result.unwrap();
    }

    pub fn drafts(&self) -> &[Draft] {
        self.editor.drafts()
    }

    /// The text on screen.
    pub fn view(&self) -> String {
        self.editor.view().to_string()
    }

    pub fn is_closed(&self) -> bool {
        self.editor.closed().is_some()
    }

    /// Whether the user can change the text now.
    pub fn can_type(&self) -> bool {
        !self.is_closed() && *self.editor.access() == Access::ReadWrite
    }

    /// Whether the host can write, now or later. What waits stays in the view.
    pub fn can_write(&self) -> bool {
        !self.is_closed() && !matches!(self.editor.access(), Access::ReadOnly(_))
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.editor.access(), Access::Paused(_))
    }

    pub fn in_flight(&self) -> Option<EditId> {
        let first = self.editor.pending().next();
        first.filter(|edit| edit.in_flight).map(|edit| edit.edit)
    }

    pub fn life(&self) -> Life {
        match self.editor.pending().next() {
            Some(edit) if edit.in_flight => Life::InFlight,
            Some(_) => Life::Queued,
            None => Life::Idle,
        }
    }

    /// The view is the host's text with everything pending, and nothing waits
    /// that could go on.
    pub fn check(&self) {
        let editor = &self.editor;
        let selection = editor.selection();
        for end in [selection.anchor, selection.head] {
            assert!(editor.view().is_grapheme_boundary(end));
        }
        if let Some(next) = editor.next_call() {
            assert!(next > self.now || self.held_back, "it is late already");
        }
        if self.is_closed() {
            assert_eq!(self.life(), Life::Idle);
            assert_eq!(editor.next_call(), None);
            return;
        }
        let mut text = editor.confirmed().text().clone();
        let mut own = 0;
        for edit in editor.pending() {
            if let Some(changes) = edit.changes {
                text.apply(changes).unwrap();
                own += changes.inserted_len();
            }
        }
        assert_eq!(text, *editor.view());
        let marked = editor.pending_text();
        let marked = marked.iter().map(|range| range.end.0 - range.start.0);
        assert!(marked.sum::<u32>() <= own, "only the user's text is marked");
        let flights = editor.pending().filter(|edit| edit.in_flight);
        assert!(flights.count() <= 1);
        let (revision, head) = editor.revisions();
        let waits = self.life() == Life::InFlight || self.held_back;
        assert!(waits || revision == head);
    }
}
