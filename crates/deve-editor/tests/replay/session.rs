//! A model of one editing session: the rule of `docs/work/6a-editor.md`, "The
//! rule for concurrent changes", on the crate's algebra.
//!
//! It is test code on purpose. The interface between an editor and its host is
//! not signed yet, and the crate must not offer one before that (`E1`).

use deve_editor::{Changes, Correction, Pos, Selection, Splice, Text, correct, rebase};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Edit(Changes),
    Undo { step: u64 },
    Redo { undo: u64 },
}

/// What the host gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    pub edit: u64,
    pub base: u64,
    pub step: u64,
    pub action: Action,
}

#[derive(Clone, Debug)]
struct Item {
    step: u64,
    action: Action,
}

/// Text that left the document unanswered.
#[derive(Clone, Debug)]
pub struct Draft {
    /// Whether the text may be in the document after all.
    pub perhaps: bool,
    pub changes: Changes,
}

/// What the host says about the edit in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Accepted,
    /// Refused, to be tried again on the new text.
    Rebase,
    /// Refused for good.
    Refused,
    Unknown,
}

#[derive(Debug)]
pub struct Session {
    /// The host's text at `revision`, without what is held.
    base: Text,
    pub revision: u64,
    flight: Option<(u64, Item)>,
    queue: VecDeque<Item>,
    /// What the host reported since `base`, and up to where.
    held: Changes,
    pub head: u64,
    pub view: Text,
    pub selection: Selection,
    pub drafts: Vec<Draft>,
    next_edit: u64,
    next_step: u64,
}

impl Session {
    pub fn open(text: &str, revision: u64) -> Self {
        let base = Text::try_from(text).unwrap();
        Self {
            view: base.clone(),
            held: Changes::identity(base.len()),
            base,
            revision,
            head: revision,
            flight: None,
            queue: VecDeque::new(),
            selection: Selection::default(),
            drafts: Vec::new(),
            next_edit: 1,
            next_step: 1,
        }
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
        self.selection = Selection::caret(self.view.ceil_grapheme(caret));
        let step = self.enqueue(Action::Edit(changes.clone()), same_step);
        (changes, step)
    }

    pub fn undo(&mut self, step: u64) -> u64 {
        self.enqueue(Action::Undo { step }, false)
    }

    pub fn redo(&mut self, undo: u64) -> u64 {
        self.enqueue(Action::Redo { undo }, false)
    }

    fn enqueue(&mut self, action: Action, same_step: bool) -> u64 {
        if !same_step {
            self.next_step += 1;
        } else if let Some(last) = self.queue.back_mut()
            && last.step == self.next_step
            && let (Action::Edit(before), Action::Edit(new)) = (&mut last.action, &action)
        {
            *before = before.then(new).unwrap();
            return last.step;
        }
        let step = self.next_step;
        self.queue.push_back(Item { step, action });
        step
    }

    /// Puts the text of a draft back into the view, as a new user action.
    /// Returns what that deletes.
    pub fn put_back(&mut self, draft: usize) -> String {
        let draft = self.drafts.remove(draft).changes;
        let changes = rebase(&draft, &self.pending()).unwrap().queued;
        let gone = changes
            .hunks()
            .map(|hunk| hunk.at..Pos(hunk.at.0 + hunk.deleted));
        let gone = gone.flat_map(|range| self.view.chunks(range).unwrap());
        let gone = gone.collect();
        self.view.apply(&changes).unwrap();
        self.selection = self.selection.carried(&changes, &self.view);
        self.enqueue(Action::Edit(changes), false);
        gone
    }

    /// Everything the view has on the base, as one change.
    fn pending(&self) -> Changes {
        let items = self.flight.iter().map(|flight| &flight.1);
        let mut all = Changes::identity(self.base.len());
        for item in items.chain(&self.queue) {
            if let Action::Edit(changes) = &item.action {
                all = all.then(changes).unwrap();
            }
        }
        all
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// The user actions that wait, with the one in flight.
    pub fn pending_steps(&self) -> Vec<u64> {
        let items = self.flight.iter().map(|flight| &flight.1);
        items.chain(&self.queue).map(|item| item.step).collect()
    }

    pub fn is_idle(&self) -> bool {
        self.flight.is_none() && self.queue.is_empty()
    }

    pub fn in_flight(&self) -> Option<u64> {
        self.flight.as_ref().map(|flight| flight.0)
    }

    /// The next edit for the host, if none is on its way.
    pub fn submit(&mut self) -> Option<Submission> {
        if self.flight.is_some() {
            return None;
        }
        let item = self.queue.pop_front()?;
        let edit = self.next_edit;
        self.next_edit += 1;
        let submission = Submission {
            edit,
            base: self.revision,
            step: item.step,
            action: item.action.clone(),
        };
        self.flight = Some((edit, item));
        Some(submission)
    }

    /// The host's text changed. `answers` says that it now has the edit in
    /// flight. Returns the step the view took.
    pub fn changed(&mut self, from: u64, to: u64, changes: &Changes, answers: bool) -> Changes {
        assert_eq!(from, self.head, "a gap");
        self.held = self.held.then(changes).unwrap();
        self.head = to;
        if answers {
            self.end(End::Accepted)
        } else if self.flight.is_none() {
            self.settle(None)
        } else {
            Changes::identity(self.view.len())
        }
    }

    /// The host sent its whole text.
    pub fn snapshot(&mut self, to: u64, report: Changes, answers: bool) -> Changes {
        self.held = Changes::identity(self.base.len());
        self.head = self.revision;
        self.changed(self.revision, to, &report, answers)
    }

    pub fn base(&self) -> &Text {
        &self.base
    }

    /// The edit in flight has its answer. What was held shows.
    pub fn end(&mut self, end: End) -> Changes {
        let (edit, item) = self.flight.take().expect("an edit is in flight");
        match end {
            End::Accepted => self.settle(Some(item.action)),
            End::Rebase => {
                self.queue.push_front(item);
                self.settle(None)
            }
            End::Refused | End::Unknown => {
                // Everything behind it was typed on top of it.
                self.flight = Some((edit, item));
                let all = self.pending();
                self.flight = None;
                self.queue.clear();
                self.drafts.push(Draft {
                    perhaps: end == End::Unknown,
                    changes: all.clone(),
                });
                self.settle(Some(Action::Edit(all)))
            }
        }
    }

    /// Takes in what was held. `shown` is what the view has on the base that
    /// is no longer pending.
    fn settle(&mut self, shown: Option<Action>) -> Changes {
        let actual = std::mem::replace(&mut self.held, Changes::identity(0));
        let mut step = match shown {
            Some(Action::Edit(shown)) => {
                let Correction { step, sound } = correct(&self.base, &shown, &actual).unwrap();
                assert!(sound, "the host's labels make sense");
                step
            }
            _ => actual.clone(),
        };
        self.base.apply(&actual).unwrap();
        self.held = Changes::identity(self.base.len());
        self.revision = self.head;
        let mut view = self.base.clone();
        let carry = |changes: &mut Changes, step: &mut Changes| {
            let over = rebase(changes, step).unwrap();
            *changes = over.queued;
            *step = over.step;
        };
        for item in &mut self.queue {
            if let Action::Edit(changes) = &mut item.action {
                carry(changes, &mut step);
                view.apply(changes).unwrap();
            }
        }
        for draft in &mut self.drafts {
            carry(&mut draft.changes, &mut actual.clone());
        }
        assert_eq!(self.view.changed(&step).unwrap(), view);
        self.view = view;
        self.selection = self.selection.carried(&step, &self.view);
        step
    }

    /// Checks that the view is the host's text with everything pending.
    pub fn check(&self) {
        let text = self.base.changed(&self.pending()).unwrap();
        assert_eq!(text, self.view);
        for end in [self.selection.anchor, self.selection.head] {
            assert!(self.view.is_grapheme_boundary(end));
        }
    }
}
