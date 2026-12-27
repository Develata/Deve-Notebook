//! One open document: the text on screen, what of it the host has, and what the
//! host is asked to do.
//!
//! The view is always `S∘P∘Q`: the host's text `S`, the one edit in flight `P`,
//! and the queue `Q` behind it. What the host reported and the view does not show
//! yet is held. The rules are in `docs/work/6a-editor.md`.

mod backup;
mod commands;
mod drafts;
mod events;
mod input;
mod steps;
#[cfg(feature = "layout")]
mod visual;

pub use commands::CaretTo;
pub use drafts::{Draft, DraftId, Half, Part};
pub use input::{InputError, Locked};
#[cfg(feature = "layout")]
pub use visual::{Frame, Motion, Pointer, VisualError};

use crate::edit::{Edit, FITS, joined};
use crate::host::{Access, Code, EditId, Kept, Request, Revision, StepId};
use crate::{ChangeError, Changes, Confirmed, Names, Pos, Selection, Text};
use backup::Backups;
use input::Typing;
use std::collections::VecDeque;
use std::ops::Range;
use steps::Steps;

/// What a host gives at the start.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Start {
    /// The revision of the text.
    pub revision: Revision,
    /// The text.
    pub text: Text,
    /// The names of all its characters.
    pub names: Names,
    /// Whether the host can write. It can, if nothing else is said.
    pub access: Access,
    /// Whether the host keeps backups. It does, if nothing else is said. If
    /// not, a crash loses every text that is not in the document.
    pub backups: bool,
    /// What an earlier session left, from the last backup. Numbers of edits in
    /// it are ignored.
    pub earlier: Vec<Kept>,
    /// How many milliseconds the host can take for a snapshot in all. Only the
    /// time while it is [`Access::Paused`] does not count. 30,000 if nothing
    /// else is said.
    pub snapshot_within: u64,
    /// The most bytes that one edit may insert. 1 MiB if nothing else is said.
    pub max_edit: usize,
    /// The most bytes of inserted text that may be pending or in drafts. 16 MiB
    /// if nothing else is said.
    pub max_pending: usize,
    /// When things happen by themselves.
    pub timing: Timing,
}

impl Start {
    /// A text that can be edited, with the defaults for everything else.
    pub fn new(revision: Revision, text: Text, names: Names) -> Self {
        Self {
            revision,
            text,
            names,
            access: Access::ReadWrite,
            backups: true,
            earlier: Vec::new(),
            snapshot_within: 30_000,
            max_edit: 1 << 20,
            max_pending: 16 << 20,
            timing: Timing::default(),
        }
    }
}

/// When things happen by themselves, in milliseconds. These numbers are a
/// start, and no contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Timing {
    /// A batch closes when the user types nothing for so long.
    pub pause: u64,
    /// A batch closes at this age, if it can leave then.
    pub age: u64,
    /// A backup is asked for so long after it would first be another one.
    pub backup: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            pause: 500,
            age: 1000,
            backup: 1000,
        }
    }
}

/// Why a text left the view, or why the session is over.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reason {
    /// The host refused the edit.
    Refused(Code),
    /// The host cannot say what became of the edit.
    Unknown(Code),
    /// The host cannot write any more.
    ReadOnly(Code),
    /// The user did not wait for the host.
    GivenUp,
    /// The host ended the session.
    Closed(Code),
    /// No snapshot came in time.
    NoSnapshot,
    /// The host's snapshot contradicts itself or what it said before.
    BadSnapshot(ChangeError),
    /// Of an undo or a redo only: others had done all of its step before it was
    /// sent.
    NothingLeft,
}

/// An edit that is in the view and not in the host's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Pending<'a> {
    /// Its number.
    pub edit: EditId,
    /// The user's action that it belongs to.
    pub step: StepId,
    /// What it does to the text before it. None for an undo or a redo, which
    /// show nothing before the host has done them.
    pub changes: Option<&'a Changes>,
    /// The host has it.
    pub in_flight: bool,
}

/// One open document in one window.
///
/// The host gives it events and carries out its [`requests`](Self::requests),
/// in their order. The shell gives it the user's input. Every call takes the
/// time, in milliseconds from any start, and [`next_call`](Self::next_call)
/// says when the editor has to be called if nothing else happens. Calls that can
/// change the view return the step from the last one to the new one.
///
/// The same calls at the same times give the same requests. Nothing that a host
/// says makes it panic.
#[derive(Debug)]
pub struct Editor {
    /// The host's text at `revision`, and the user's edits that it has answered
    /// since. Without what is held.
    confirmed: Confirmed,
    revision: Revision,
    /// The edit that the host has.
    flight: Option<Edit>,
    queue: VecDeque<Edit>,
    /// The way from there to the host's text at `head`. It is not shown behind
    /// an edit in flight, or while the user holds the pointer down.
    held: Changes,
    head: Revision,
    /// A report did not fit, and only a snapshot helps. How long the host has
    /// taken for it, without the pauses.
    gap: Option<u64>,
    access: Access,
    closed: Option<Reason>,

    view: Text,
    version: u64,
    #[cfg(feature = "layout")]
    visual: Option<Box<visual::State>>,
    selection: Selection,
    /// The step of an undo or a redo, if the user has done nothing since. Its
    /// answer places the caret.
    follow: Option<StepId>,

    drafts: Vec<Draft>,
    earlier: Vec<Kept>,
    /// What the user types without a stop.
    typing: Option<Typing>,
    steps: Steps,
    backups: Backups,
    requests: Vec<Request>,
    /// Undos and redos that are gone.
    lost_undos: Vec<Reason>,

    now: u64,
    timing: Timing,
    snapshot_within: u64,
    max_edit: usize,
    max_pending: usize,
    next_edit: u64,
    next_step: u64,
    next_draft: u64,
}

impl Editor {
    /// Opens a document. An error says that the text and its names do not fit
    /// each other.
    pub fn open(start: Start, now: u64) -> Result<Self, ChangeError> {
        let confirmed = Confirmed::new(start.text, start.names)?;
        let view = confirmed.text().clone();
        let mut earlier = start.earlier;
        for kept in &mut earlier {
            kept.edit = None;
        }
        Ok(Self {
            held: Changes::identity(view.len()),
            confirmed,
            revision: start.revision,
            flight: None,
            queue: VecDeque::new(),
            head: start.revision,
            gap: None,
            access: start.access,
            closed: None,
            view,
            version: 0,
            #[cfg(feature = "layout")]
            visual: None,
            selection: Selection::default(),
            follow: None,
            drafts: Vec::new(),
            earlier,
            typing: None,
            steps: Steps::default(),
            backups: Backups::new(start.backups, start.timing.backup),
            requests: Vec::new(),
            lost_undos: Vec::new(),
            now,
            timing: start.timing,
            snapshot_within: start.snapshot_within,
            max_edit: start.max_edit,
            max_pending: start.max_pending,
            next_edit: 1,
            next_step: 1,
            next_draft: 1,
        })
    }

    // What there is.

    /// The text on screen.
    pub fn view(&self) -> &Text {
        &self.view
    }

    /// Grows with every step of the view.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The selection in the view. No end is inside a grapheme cluster.
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Whether the host can write.
    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Why the session is over, if it is. The view stays as it was.
    pub fn closed(&self) -> Option<&Reason> {
        self.closed.as_ref()
    }

    /// Whether the editor waits for a snapshot.
    pub fn waits_for_snapshot(&self) -> bool {
        self.gap.is_some()
    }

    /// The host's text that the view is made of. While the user holds the
    /// pointer down, it also has their edits that were answered meanwhile.
    pub fn confirmed(&self) -> &Confirmed {
        &self.confirmed
    }

    /// The revision of that text, and the one of the last report that was taken
    /// in. They differ while an edit is in flight, and while others' changes wait
    /// for the pointer.
    pub fn revisions(&self) -> (Revision, Revision) {
        (self.revision, self.head)
    }

    /// The edits in the view that are not in the host's text, each on the text
    /// of the one before it.
    pub fn pending(&self) -> impl Iterator<Item = Pending<'_>> {
        let edits = self.flight.iter().map(|edit| (edit, true));
        let edits = edits.chain(self.queue.iter().map(|edit| (edit, false)));
        edits.map(|(edit, in_flight)| Pending {
            edit: edit.id,
            step: edit.step,
            changes: edit.changes(),
            in_flight,
        })
    }

    /// Where the view has text that is not in the host's text.
    pub fn pending_text(&self) -> Vec<Range<Pos>> {
        let all = joined(self.base().len(), self.edits());
        let mut ranges = Vec::new();
        // From a place in the host's text to the same one in the view.
        let (mut come, mut gone) = (0, 0);
        for hunk in all.hunks() {
            let start = hunk.at.0 - gone + come;
            come += hunk.inserted_len;
            gone += hunk.deleted;
            if hunk.inserted_len > 0 {
                ranges.push(Pos(start)..Pos(start + hunk.inserted_len));
            }
        }
        ranges
    }

    /// What the host has to do, in this order. The host must take it after every
    /// call.
    #[must_use = "the host has to carry them out"]
    pub fn requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// When the editor has to be called again if nothing happens before. That can
    /// be now: what waited for the pointer shows in the next [`tick`](Self::tick)
    /// after the release.
    pub fn next_call(&self) -> Option<u64> {
        if self.closed.is_some() {
            return None;
        }
        let paused = matches!(self.access, Access::Paused(_));
        let gap = self.gap.filter(|_| !paused);
        let left = |taken| self.snapshot_within.saturating_sub(taken);
        let gap = gap.map(|taken| self.now.saturating_add(left(taken)));
        let calls = [gap, self.batch_ends(), self.backups.due(), self.shows_at()];
        calls.into_iter().flatten().min()
    }

    /// Time passes and nothing else happens. Returns the step of the view: what
    /// waited for the pointer can show.
    pub fn tick(&mut self, now: u64) -> Changes {
        self.clock(now);
        self.finish(self.nothing(), None)
    }

    // For all parts.

    fn base(&self) -> &Text {
        self.confirmed.text()
    }

    fn edits(&self) -> impl Iterator<Item = &Edit> {
        self.flight.iter().chain(&self.queue)
    }

    fn in_flight(&self) -> Option<EditId> {
        self.flight.as_ref().map(|edit| edit.id)
    }

    fn nothing(&self) -> Changes {
        Changes::identity(self.view.len())
    }

    fn new_edit(&mut self) -> EditId {
        self.next_edit += 1;
        EditId(self.next_edit - 1)
    }

    fn new_step(&mut self) -> StepId {
        self.next_step += 1;
        StepId(self.next_step - 1)
    }

    /// The beginning of a call for the user. What is due by then happens first,
    /// so a batch that is over takes nothing more. But nothing that is held shows:
    /// the call has places in the view as it was.
    fn pass(&mut self, now: u64) {
        #[cfg(feature = "layout")]
        self.end_gesture();
        self.clock(now);
        self.settle_down();
    }

    /// The time of a call. It never goes back. The host's word and a user who
    /// gives up count before what is due: an edit that has not left yet does
    /// not leave then.
    fn clock(&mut self, now: u64) {
        let passed = now.saturating_sub(self.now);
        self.now += passed;
        if let Some(taken) = &mut self.gap
            && !matches!(self.access, Access::Paused(_))
        {
            *taken += passed;
            if *taken >= self.snapshot_within {
                self.close(Reason::NoSnapshot);
            }
        }
    }

    /// The end of a call that is not the user's change: `step` is what it did to
    /// the view, and what is held follows if it can.
    fn finish(&mut self, step: Changes, place: Option<Pos>) -> Changes {
        // An edit that can leave does not wait for the pointer.
        self.end_batch_in_time();
        let step = step.then(&self.show_held()).expect(FITS);
        let step = self.shown(step, place);
        self.settle_down();
        step
    }

    /// Whether the host has said something that does not show yet. In a gap its
    /// words are not known, but the snapshot will have them.
    fn waits_to_show(&self) -> bool {
        self.gap.is_some() || !self.held.is_identity()
    }

    /// When what is held shows, if nothing else happens. None if nothing is held,
    /// or if it waits for the end of the edit in flight.
    fn shows_at(&self) -> Option<u64> {
        if self.closed.is_some() || self.flight.is_some() || self.held.is_identity() {
            return None;
        }
        // The next edit leaves from the host's last text. So that shows first.
        let leaves = self.host_takes() && self.queue.front().is_some_and(|edit| edit.closed);
        let waits = self.pointer_until().filter(|_| !leaves);
        Some(waits.unwrap_or(self.now))
    }

    /// Without a layout there is no pointer.
    #[cfg(not(feature = "layout"))]
    fn pointer_until(&self) -> Option<u64> {
        None
    }

    /// The end of every call: a batch can be over, a backup can be due, and the
    /// next edit can leave. The backup goes first.
    fn settle_down(&mut self) {
        self.drop_done();
        self.end_batch_in_time();
        self.save();
        self.submit();
    }

    /// The first edits, if others have done all of them. The text below each is
    /// the same as the one above it.
    fn drop_done(&mut self) {
        while self.queue.front().is_some_and(Edit::is_done) {
            let done = self.queue.pop_front().expect("there is one");
            let below = self.flight.as_ref().filter(|edit| edit.changes().is_some());
            let below = below.map(|edit| edit.id);
            self.move_drafts(done.id, below);
            // The host will never know this number. In the last backup it would
            // be the first unknown one after a crash and take the mark from the
            // edit that leaves next. So that waits for a new backup.
            self.backups.hurry();
        }
    }

    /// Whether the host would take an edit now.
    fn host_takes(&self) -> bool {
        self.closed.is_none()
            && self.access == Access::ReadWrite
            && self.gap.is_none()
            && self.flight.is_none()
    }

    fn submit(&mut self) {
        // It is made on the host's last text, and that shows in the next tick.
        let is_last = self.held.is_identity();
        if !(self.host_takes() && is_last && self.queue.front().is_some_and(|edit| edit.closed)) {
            return;
        }
        let mut edit = self.queue.pop_front().expect("there is one");
        edit.sent = true;
        self.requests.push(Request::Submit {
            edit: edit.id,
            base: self.revision,
            step: edit.step,
            action: edit.action(),
        });
        self.flight = Some(edit);
    }

    /// The view has taken a step that is not the user's own change.
    fn shown(&mut self, step: Changes, place: Option<Pos>) -> Changes {
        if !step.is_identity() {
            self.view_changed(&step);
        }
        self.selection = self.selection.carried(&step, &self.view);
        if let Some(place) = place {
            self.selection = Selection::caret(self.view.ceil_grapheme(place));
            #[cfg(feature = "layout")]
            self.forget_affinity();
            self.follow = None;
        }
        step
    }

    /// The one publication point for local changes and what the host shows.
    fn view_changed(&mut self, _step: &Changes) {
        self.version += 1;
        #[cfg(feature = "layout")]
        if let Some(state) = &mut self.visual
            && state.advance(_step, &self.view, self.version).is_err()
        {
            self.detach_layout();
        }
    }

    /// Whether every text stays short enough for its positions, whatever of the
    /// user's text is in it, if the host's text has `len` scalars and the user
    /// adds `more`.
    fn has_room(&self, len: u32, more: u32) -> bool {
        let drafts = self.drafts.iter().flat_map(Draft::edits);
        let edits = self.edits().chain(drafts).filter_map(Edit::changes);
        let own: u64 = edits.map(|changes| u64::from(changes.inserted_len())).sum();
        own + u64::from(len) + u64::from(more) <= u64::from(u32::MAX)
    }

    /// The text that has the edit in flight, and nothing of the queue.
    fn below_the_queue(&self) -> Text {
        let sent = joined(self.base().len(), &self.flight);
        self.base().changed(&sent).expect(FITS)
    }
}
