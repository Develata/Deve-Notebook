//! The messages between the editor and its host.
//!
//! The host owns the document's text and its versions. What it must do is in
//! `docs/work/6a-editor.md`, "What a host must do".

use crate::{Changes, NameRun, Names, Pos, Splice, Text};
use std::sync::Arc;

/// The host's name for one text of the document. The editor only asks whether
/// two of them are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Revision(pub u64);

/// One request to change the document. An edit that goes again after a refusal
/// gets a new number. Numbers belong to one editor and begin again with the
/// next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EditId(pub u64);

/// One action of the user, the unit of undo. It can span several edits. The
/// numbers belong to one editor, like those of [`EditId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StepId(pub u64);

/// The host's word for a reason. The editor does not read it. It hands it on to
/// whoever shows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Code(Arc<str>);

impl Code {
    /// The host's word.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Code {
    fn from(code: &str) -> Self {
        Self(code.into())
    }
}

/// What the host says.
///
/// Not `#[non_exhaustive]` on purpose: a program that passes events on must
/// learn of a new one from the compiler.
#[derive(Clone, Debug)]
pub enum HostEvent {
    /// The whole text at one revision, after [`Request::Resync`] or unasked.
    Snapshot {
        /// The revision.
        revision: Revision,
        /// The text.
        text: Text,
        /// The names of all its characters.
        names: Names,
        /// Whether the text has the edit in flight.
        answer: Option<Answer>,
    },
    /// Everything that changed from one revision to a later one.
    Changed {
        /// The revision that the last event led to.
        from: Revision,
        /// The revision after the changes.
        to: Revision,
        /// What changed, with the names of what came.
        changes: Changes,
        /// Whether the text at `to` has the edit in flight.
        answer: Option<Answer>,
    },
    /// The edit is settled: it is not in the document and never will be.
    Refused {
        /// The edit.
        edit: EditId,
        /// Why.
        code: Code,
        /// What becomes of its text.
        then: Then,
    },
    /// The editor will not hear more about the edit. It may be in the document.
    Unknown {
        /// The edit.
        edit: EditId,
        /// Why.
        code: Code,
    },
    /// Whether the host can write.
    Access(Access),
    /// The session is over: the document is gone, or the host stopped.
    Closed {
        /// Why.
        code: Code,
    },
}

/// The text after the event has all of the edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The edit.
    pub edit: EditId,
    /// The names of all the text it inserted, in its order, also of what was
    /// deleted since.
    pub names: Vec<NameRun>,
    /// For an undo or a redo: the end of its last change, in the text after the
    /// event.
    pub place: Option<Pos>,
}

/// What becomes of the text of a refused edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// It goes again at once, on the new text, as a new edit. For hosts that
    /// take an edit only against their latest text.
    Again,
    /// It leaves the text, as a [`Draft`](crate::Draft).
    Draft,
}

/// Whether the host can write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// It can.
    ReadWrite,
    /// Not now, but it goes on trying, or waits for the user: no connection, no
    /// clock, a request that it refuses without a record.
    Paused(Code),
    /// Writing is not possible: no grant, in the trash, an old version.
    ReadOnly(Code),
}

/// What the editor asks of the host, to be carried out in this order.
///
/// Not `#[non_exhaustive]` on purpose: a host that does not know a request must
/// find that out from the compiler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// One edit. There is no other one in flight.
    Submit {
        /// Its number. It is submitted once.
        edit: EditId,
        /// The text it was made on.
        base: Revision,
        /// The user's action that it belongs to.
        step: StepId,
        /// What it does.
        action: Action,
    },
    /// The editor's text cannot be continued. The host sends a snapshot, and
    /// says whether it has this edit.
    Resync {
        /// The edit in flight.
        edit: Option<EditId>,
    },
    /// The user does not wait for the edit any more. Nothing is withdrawn: the
    /// host settles its request as always.
    Abandon {
        /// The edit.
        edit: EditId,
    },
    /// Every text that is not known to be in the document. It replaces the last
    /// backup, and is on the disk before a later `Submit` goes out.
    Backup(Vec<Kept>),
}

/// What an edit does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Replacements in the text at the base, in order. Between two of them at
    /// least one character stays.
    Splices(Vec<Splice>),
    /// Takes back everything that this user did in one earlier step.
    Undo(StepId),
    /// Takes back one earlier undo, named by its own step.
    Redo(StepId),
}

/// The text of one edit in a backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The edit that the text is or was submitted with, or will be. If that is
    /// in the document, the text is. None for text that no edit has, and for
    /// everything that an earlier session left.
    pub edit: Option<EditId>,
    /// The text may be in the document, whatever becomes of `edit`.
    pub perhaps: bool,
    /// The text.
    pub words: Words,
}

/// What a change took away and what it put there, gap by gap, in the letters
/// that the user saw. It has no place.
pub type Words = Vec<Swap>;

/// One gap of a change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swap {
    /// The text that went.
    pub gone: String,
    /// The text that came.
    pub come: String,
}
