//! A session against a ledger, with other writers, in a random order of events.
//!
//! Letters repeat. Every inserted scalar has a number of its own, its ident,
//! which the session never sees. From the ledger, the world knows which idents
//! the screen must show, and compares.

mod commands;

use crate::ledger::{CharId, Kind, Ledger, OpId, Version};
#[cfg(feature = "layout")]
use crate::pane::Pane;
use crate::session::{
    BACKUP_AFTER, Life, SNAPSHOT_WITHIN, Session, Submission, paused, read_only, read_write,
};
use deve_editor::{
    Action, Answer, Builder, Changes, Code, Confirmed, Draft, EditId, Editor, Half, HostEvent,
    Kept, Name, NameRun, Names, Pos, Request, Revision, Role, RunId, Selection, StepId, Swap, Then,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One event and the numbers it draws from.
pub type Draw = (u8, u16, u16);

const USER: u8 = 1;
/// How long a press keeps back what others do.
#[cfg(feature = "layout")]
pub const HOLD: u64 = 10_000;
const LETTERS: [char; 4] = ['a', 'b', '数', '\u{301}'];
/// Line breaks that join and part.
pub const BREAKS: [char; 4] = ['a', '\n', '\r', '\u{301}'];

type Ident = u32;

/// How a session ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Everything arrives.
    Rest,
    /// The host closes the document.
    Closed,
    /// A snapshot contradicts what the editor knows.
    BadSnapshot,
    /// The editor asks for a snapshot, and none comes.
    NoSnapshot,
}

/// What the host has done with the submitted edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Sent,
    /// In the ledger since this commit.
    Committed(usize),
    /// Nothing to do, so there is no commit.
    Achieved,
    Refused(Then),
    Unknown,
}

#[derive(Debug)]
struct Transit {
    submission: Submission,
    /// What is on screen at the submission: the base with the edit.
    shown: String,
    fate: Fate,
    names: Vec<NameRun>,
}

/// An undo or a redo: its own number, the step with the text, and what it asks
/// for.
#[derive(Clone, Debug)]
struct Control {
    own: StepId,
    step: StepId,
    action: Action,
}

/// An edit as the user made it on screen.
#[derive(Clone, Debug, Default)]
struct Typed {
    control: Option<Control>,
    /// The scalars it inserts, in order.
    ids: Vec<Ident>,
    /// The scalars it deletes, as far as they are in the text before it.
    gone: BTreeSet<Ident>,
    /// The host has not said what became of it.
    sent: bool,
    /// An earlier edit had this text, and the host has not said what became of
    /// that.
    perhaps: bool,
    /// Its scalars, each with one that is before it. That one was in the first
    /// part of the draft and is in the document, and this edit went back without
    /// that part.
    after: Vec<(Ident, Ident)>,
    /// What was under the pending edits then.
    under: BTreeSet<Ident>,
}

impl Typed {
    fn is_empty(&self) -> bool {
        self.ids.is_empty() && self.gone.is_empty()
    }

    fn may_be_there(&self) -> bool {
        self.sent || self.perhaps
    }

    /// Nothing is behind a text that others or the user have deleted, also if it
    /// comes back. `text` is the one with this edit.
    fn forget(&mut self, told: &[Ident], below: &[Ident], text: &[Ident]) {
        self.after.retain(|(_, one)| {
            let is_shown = !below.contains(one) || text.contains(one);
            told.contains(one) && is_shown
        });
    }

    /// The text after the edit, as the session has it. It deletes exactly what
    /// it deleted when the user made it, as far as that is still there.
    fn on(&mut self, before: &[Ident], changes: &Changes) -> Vec<Ident> {
        let there: BTreeSet<_> = before.iter().copied().collect();
        let (after, gone) = apply(before, changes, &self.ids);
        self.gone.retain(|id| there.contains(id));
        assert_eq!(gone, self.gone, "the deletion hits its target");
        after
    }
}

/// An undo or a redo that the user asked for, with its own number and the step
/// that it is for. If it got lost and cannot have been done, it is not here.
#[derive(Clone, Debug)]
struct Asked {
    own: StepId,
    step: StepId,
    undoes: bool,
    /// Nobody can say whether it was done.
    lost: bool,
    waits: bool,
}

/// What the user can do with a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Can {
    Undo,
    /// Take back this undo.
    Redo(StepId),
    Nothing,
}

/// What becomes of the edit in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    Stays,
    InDocument,
    /// Refused, and it goes again.
    Again,
    /// Refused, and it leaves the text.
    Refused,
    Perhaps,
}

/// An entry of a backup: its edit, its mark and its scalars.
type Saved = (Option<EditId>, bool, Vec<Ident>);

pub struct World {
    ledger: Ledger,
    /// The version after each commit. A revision is an index here.
    commits: Vec<Version>,
    session: Session,
    transit: Option<Transit>,
    /// What everybody types.
    alphabet: [char; 4],
    /// The letter of each ident, and the ident of each character.
    letters: Vec<char>,
    idents: BTreeMap<CharId, Ident>,
    /// What the screen shows.
    view: Vec<Ident>,
    /// What is under the pending edits, if it is no text of the host: the user's
    /// edits were answered, and what others did waits.
    absorbed: Option<Vec<Ident>>,
    #[cfg(feature = "layout")]
    pane: Option<Pane>,
    /// The user holds the pointer down, and what others do waits until then.
    down: bool,
    /// When the first press ends that has held what waits now, or would hold it.
    until: Option<u64>,
    flight: Option<Typed>,
    queue: VecDeque<Typed>,
    /// The parts of the drafts: perhaps in the document, and not in it.
    drafts: Vec<[Vec<Typed>; 2]>,
    /// When the user typed what.
    typed: BTreeMap<Ident, u64>,
    /// What the user typed and deleted before it was submitted.
    given_up: BTreeSet<Ident>,
    /// The steps with text, and the undos and redos, in their order.
    steps: Vec<StepId>,
    asked: Vec<Asked>,
    last_step: StepId,
    /// The last number when the user wrote the last text.
    wrote: StepId,
    /// What the ledger has of each undo.
    undos: BTreeMap<StepId, OpId>,
    /// The steps with an edit in the document, or perhaps in it.
    may: BTreeSet<StepId>,
    /// Undos that are gone without a trace.
    lost_undos: usize,
    /// The next text can belong to the last step.
    same_step: bool,
    /// The last undo, if the user has done nothing since.
    follow: Option<StepId>,
    now: u64,
    submitted: BTreeSet<EditId>,
    /// The edits in the document.
    done: BTreeSet<EditId>,
    /// The last backup, also as edits and scalars.
    written: Vec<Kept>,
    disk: Vec<Saved>,
    /// The edit that the last call for a snapshot named.
    resync: Option<Option<EditId>>,
    /// How long the editor waits for a snapshot, without the pauses.
    gap: Option<u64>,
    /// What is held cannot be right, and nobody has seen it yet.
    poisoned: bool,
    /// The queue leaves the view.
    leaves: bool,
    /// The next answer places the caret.
    placed: bool,
    ops: u64,
    /// What happened, so that a test can show that its cases are not empty.
    pub seen: BTreeMap<&'static str, u32>,
}

impl World {
    pub fn new(len: u32) -> Self {
        Self::with(len, LETTERS)
    }

    pub fn with(len: u32, alphabet: [char; 4]) -> Self {
        let empty = Confirmed::new("".try_into().unwrap(), Names::default()).unwrap();
        let mut world = Self {
            ledger: Ledger::default(),
            commits: vec![Version::new()],
            session: Session::open(&empty, 0),
            transit: None,
            alphabet,
            letters: Vec::new(),
            idents: BTreeMap::new(),
            view: Vec::new(),
            absorbed: None,
            #[cfg(feature = "layout")]
            pane: None,
            down: false,
            until: None,
            flight: None,
            queue: VecDeque::new(),
            drafts: Vec::new(),
            typed: BTreeMap::new(),
            given_up: BTreeSet::new(),
            steps: Vec::new(),
            asked: Vec::new(),
            last_step: StepId(0),
            wrote: StepId(0),
            undos: BTreeMap::new(),
            may: BTreeSet::new(),
            lost_undos: 0,
            same_step: false,
            follow: None,
            now: 0,
            submitted: BTreeSet::new(),
            done: BTreeSet::new(),
            written: Vec::new(),
            disk: Vec::new(),
            resync: None,
            gap: None,
            poisoned: false,
            leaves: false,
            placed: false,
            ops: 0,
            seen: BTreeMap::new(),
        };
        if len > 0 {
            let ids = world.fresh(len, 0);
            let op = world.next_op();
            world.insert(op, 2, 0, &Version::new(), 0, &ids);
            world.commits.push([op].into());
            world.session = Session::open(&world.confirmed(1), 1);
            world.view = world.visible(1);
        }
        world
    }

    /// New scalars. A mark joins the cluster before it.
    fn fresh(&mut self, count: u32, draw: u16) -> Vec<Ident> {
        let first = self.letters.len() as u32;
        let letters = (0..count).map(|index| {
            let draw = (u32::from(draw) / 4 + index * 5) % 11;
            self.alphabet[[0, 1, 2, 0, 1, 0, 0, 2, 1, 0, 3][draw as usize]]
        });
        self.letters.extend(letters);
        (first..first + count).collect()
    }

    fn string<'a>(&self, ids: impl IntoIterator<Item = &'a Ident>) -> String {
        ids.into_iter()
            .map(|id| self.letters[*id as usize])
            .collect()
    }

    /// Ids in no order that a client could guess.
    fn next_op(&mut self) -> OpId {
        self.ops += 1;
        let mut id = self.ops.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        id = (id ^ (id >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        id ^ (id >> 27)
    }

    fn note(&mut self, what: &'static str) {
        *self.seen.entry(what).or_default() += 1;
    }

    fn head(&self) -> usize {
        self.commits.len() - 1
    }

    /// The idents of the host's text after a commit.
    fn visible(&self, commit: usize) -> Vec<Ident> {
        let visible = self.ledger.visible(&self.commits[commit]);
        visible.iter().map(|char| self.idents[char]).collect()
    }

    fn name(char: CharId) -> Name {
        let mut run = [0; 32];
        run[..8].copy_from_slice(&char.0.to_le_bytes());
        Name {
            run: RunId(run),
            offset: char.1,
        }
    }

    fn confirmed(&self, commit: usize) -> Confirmed {
        let visible = self.ledger.visible(&self.commits[commit]);
        let runs = visible
            .iter()
            .map(|char| NameRun::new(Self::name(*char), 1));
        let names = Names::new(runs.map(Result::unwrap)).unwrap();
        let text = self.ledger.text(&self.commits[commit]);
        Confirmed::new(text.as_str().try_into().unwrap(), names).unwrap()
    }

    pub fn run(&mut self, (kind, a, b): Draw) {
        let is_word = match kind % 22 {
            9 | 10 | 14 | 15 | 17 | 18 => true,
            16 => a % 6 < 2,
            _ => false,
        };
        if is_word && b.is_multiple_of(3) {
            // The next call brings the time and the word, both at once.
            self.advance(u64::from(b % 23));
            let due = self.session.editor.next_call();
            if self.session.life() == Life::Queued && due.is_some_and(|due| due <= self.now) {
                self.note("a word when something is due");
            }
        }
        let can_type = self.session.can_type();
        match kind % 22 {
            0 | 1 if can_type => self.type_text(1 + u32::from(b) % 2, a),
            // Without this a session would mostly wait.
            0 => self.access(a),
            2 => self.select(a, b),
            3 if can_type => self.delete(a),
            4 | 19 if can_type => self.control(a),
            5 | 6 => self.rest(),
            7 | 8 => self.host(a, b),
            9 | 10 => self.answer(usize::from(a % 3)),
            11..=13 => self.other_writer(a, b),
            14 | 15 => self.deliver(usize::from(a % 4)),
            16 => match a % 6 {
                0 => self.snapshot(),
                1 => self.lose(),
                4 if b.is_multiple_of(4) => self.discard(b),
                _ if can_type => self.put_back(b),
                _ => {}
            },
            17 => self.access(a),
            18 if a.is_multiple_of(3) => self.abandon(b),
            18 => self.nonsense(b),
            #[cfg(feature = "layout")]
            20 | 21 => self.pointer(a, b),
            _ => {}
        }
        self.pass(u64::from(b % 4));
    }

    // The user.

    fn select(&mut self, a: u16, b: u16) {
        let view = self.session.editor.view();
        let place = |share: u16| {
            let at = u32::from(share) * (view.len() + 1) / 65536;
            view.floor_grapheme(Pos(at))
        };
        let (anchor, head) = (place(a), place(b));
        let selection = match b % 2 {
            0 => Selection::caret(anchor),
            _ => Selection { anchor, head },
        };
        self.follow = None;
        self.session.select(selection);
        self.settle();
        assert_eq!(self.session.editor.selection(), selection);
    }

    /// The user presses, drags or releases, or holds on for long.
    #[cfg(feature = "layout")]
    fn pointer(&mut self, a: u16, b: u16) {
        use deve_editor::Pointer;
        match a % 8 {
            0 | 1 if self.down => return self.release(),
            2 if self.down => {
                let left = self.until.unwrap_or(self.now).saturating_sub(self.now);
                return self.pass(left.saturating_sub(u64::from(b % 2)));
            }
            _ => {}
        }
        let action = match a % 8 {
            0..=5 if self.down => Pointer::Drag,
            6 => Pointer::Word,
            7 => Pointer::Extend,
            _ => Pointer::Press,
        };
        let editor = &mut self.session.editor;
        let make = || Pane::new(editor, deve_render::Mode::Source);
        let pane = self.pane.get_or_insert_with(make);
        let stamp = pane.update(&mut self.session.editor);
        let (x, y) = (f32::from(b % 512) / 4.0, f32::from(b >> 9));
        let point = deve_render::Point::new(x, y).unwrap();
        let view = &pane.view;
        let press = |editor: &mut Editor, now| editor.pointer(now, view, &stamp, point, action);
        self.session.call(press).unwrap();
        let waits = self.taken_in() != self.seen_up_to();
        if action != Pointer::Drag {
            let until = self.until.filter(|_| waits);
            self.until = until.or(Some(self.now + HOLD));
        }
        (self.down, self.session.held_back) = (true, true);
        self.follow = None;
        self.note(match action {
            Pointer::Drag => "dragged",
            _ if waits => "pressed when something waits",
            _ => "pressed",
        });
        self.settle();
        assert!(self.down);
    }

    fn release(&mut self) {
        #[cfg(feature = "layout")]
        self.session.editor.release_pointer();
        self.down = false;
        self.settle();
    }

    /// Whether something is taken in that does not show.
    fn waits(&self) -> bool {
        self.taken_in() != self.seen_up_to() || self.poisoned
    }

    /// Whether the pointer keeps back what others do.
    fn holds(&self) -> bool {
        self.down && self.until.is_some_and(|until| self.now < until)
    }

    /// The user stops typing.
    fn rest(&mut self) {
        self.session.call(Editor::end_step);
        self.same_step = false;
        self.settle();
    }

    fn type_text(&mut self, count: u32, draw: u16) {
        let ids = self.fresh(count, draw);
        self.typed.extend(ids.iter().map(|id| (*id, self.now)));
        let text = self.string(&ids);
        self.write(draw, ids, |editor, now| editor.insert(now, &text).unwrap());
    }

    fn delete(&mut self, draw: u16) {
        let selection = self.session.editor.selection();
        let (mut from, to) = (selection.start(), selection.end());
        if from == to {
            from = self.session.editor.view().prev_grapheme(to);
        }
        if from < to {
            self.write(draw, Vec::new(), |editor, now| {
                editor.delete(now, from, to).unwrap()
            });
        }
    }

    /// The user changes the text, now and then as a new step.
    fn write(&mut self, draw: u16, ids: Vec<Ident>, act: impl FnOnce(&mut Editor, u64) -> Changes) {
        if draw.is_multiple_of(4) || !self.same_step {
            self.rest();
        }
        let last = |world: &Self| world.session.editor.pending().last().map(|edit| edit.edit);
        let before = last(self);
        let changes = self.session.call(act);
        let (view, mut gone) = apply(&self.view, &changes, &ids);
        self.view = view;
        if last(self) == before {
            // It went into the last edit.
            let last = self.queue.back_mut().unwrap();
            let own: BTreeSet<_> = last.ids.iter().chain(&ids).copied().collect();
            self.given_up.extend(own.intersection(&gone));
            gone.retain(|id| !own.contains(id));
            last.gone.extend(gone);
            let there = self.view.iter().filter(|id| own.contains(id));
            last.ids = there.copied().collect();
        } else {
            self.queue.push_back(Typed {
                ids,
                gone,
                ..Typed::default()
            });
        }
        self.begin_step();
        self.same_step = true;
        self.settle();
    }

    /// The last edit has the user's new text.
    fn begin_step(&mut self) {
        self.follow = None;
        self.wrote = self.last_step;
        // Others may have done all of it already. Then it is not there.
        let last = self.session.editor.pending().last().map(|edit| edit.step);
        if let Some(step) = last.filter(|step| *step > self.last_step) {
            self.last_step = step;
            self.steps.push(step);
        }
    }

    /// The steps of which something is in the document, or may be, or is on its
    /// way.
    fn steps(&self) -> impl DoubleEndedIterator<Item = (StepId, Can)> {
        let pending = self.session.editor.pending();
        let has_text = |changes: &Changes| !changes.is_identity();
        let pending = pending.filter(|edit| edit.changes.is_some_and(has_text));
        let mut there: BTreeSet<_> = pending.map(|edit| edit.step).collect();
        there.extend(&self.may);
        let steps = self.steps.iter().copied();
        let steps = steps.filter(move |step| there.contains(step));
        steps.map(|step| (step, self.can(step)))
    }

    /// The last undo or redo of a step counts that did not get lost. A new text
    /// ends the redos.
    fn can(&self, step: StepId) -> Can {
        let mut perhaps = false;
        for asked in self.asked.iter().rev().filter(|asked| asked.step == step) {
            match (asked.undoes, asked.lost) {
                (true, true) => {}
                (false, true) => perhaps = true,
                (false, false) => return Can::Undo,
                (true, false) if asked.own > self.wrote => return Can::Redo(asked.own),
                // Nobody can redo it, but a lost redo may have done it.
                (true, false) if perhaps => return Can::Undo,
                (true, false) => return Can::Nothing,
            }
        }
        Can::Undo
    }

    /// The step that an undo must take: the last one that is not undone.
    fn to_undo(&self) -> Option<StepId> {
        let step = self.steps().rev().find(|(_, can)| *can == Can::Undo);
        step.map(|(step, _)| step)
    }

    /// The step that a redo must take, the one that was undone last, and its
    /// undo.
    fn to_redo(&self) -> Option<(StepId, StepId)> {
        let undone = self.steps().filter_map(|(step, can)| match can {
            Can::Redo(undo) => Some((undo, step)),
            Can::Undo | Can::Nothing => None,
        });
        undone.max().map(|(undo, step)| (step, undo))
    }

    fn control(&mut self, a: u16) {
        let undo = self.to_undo().filter(|_| a.is_multiple_of(4));
        let redo = self.to_redo().filter(|_| undo.is_none());
        let (action, step) = match (redo, self.to_undo()) {
            (Some((step, undo)), _) => {
                let can_redo = |(_, can): &(_, Can)| matches!(can, Can::Redo(_));
                let first = self.steps().find(can_redo).map(|(first, _)| first);
                if first != Some(step) {
                    self.note("a redo of a later step first");
                }
                assert!(self.session.redo());
                (Action::Redo(undo), step)
            }
            (None, Some(step)) => {
                assert!(self.session.undo());
                (Action::Undo(step), step)
            }
            (None, None) => {
                assert!(!self.session.undo() && !self.session.redo());
                self.same_step = false;
                return self.settle();
            }
        };
        let own = self.session.editor.pending().last().unwrap().step;
        self.last_step = own;
        self.asked.push(Asked {
            own,
            step,
            undoes: redo.is_none(),
            lost: false,
            waits: true,
        });
        self.queue.push_back(Typed {
            control: Some(Control { own, step, action }),
            ..Typed::default()
        });
        (self.same_step, self.follow) = (false, Some(own));
        self.settle();
    }

    /// The user looks first whether text that may be in the document is there.
    fn put_back(&mut self, draw: u16) {
        let stored: BTreeSet<_> = self.idents.values().copied().collect();
        let mut parts = Vec::new();
        for (index, draft) in self.session.drafts().iter().enumerate() {
            let mut ids = self.drafts[index][0].iter().flat_map(|typed| &typed.ids);
            if draft.perhaps().is_some() && ids.all(|id| !stored.contains(id)) {
                parts.push((index, true));
            }
            if draft.rest().is_some() {
                parts.push((index, false));
            }
        }
        let Some(&(index, perhaps)) = pick(&parts, draw) else {
            return;
        };
        let on = self.session.drafts()[index].on();
        if !perhaps {
            self.part(index);
        }
        self.session.put_back(index, half(perhaps));
        for mut typed in self.take_part(index, perhaps, !perhaps) {
            typed.perhaps |= typed.sent;
            typed.sent = false;
            self.queue.push_back(typed);
        }
        self.begin_step();
        self.same_step = false;
        self.sync();
        self.view = self.chain().pop().unwrap();
        self.check();
        self.note(match (on, perhaps) {
            (Some(_), _) => "put back on its first part",
            (_, true) => "put back, perhaps there",
            (_, false) => "put back",
        });
    }

    fn discard(&mut self, draw: u16) {
        let drafts = self.session.drafts().iter().enumerate();
        let parts = drafts.flat_map(|(index, draft)| {
            let perhaps = draft.perhaps().map(|_| (index, true));
            perhaps
                .into_iter()
                .chain(draft.rest().map(|_| (index, false)))
        });
        let Some(&(index, perhaps)) = pick(&parts.collect::<Vec<_>>(), draw) else {
            return;
        };
        if perhaps {
            self.part(index);
        }
        self.session.discard(index, half(perhaps));
        for typed in self.take_part(index, perhaps, perhaps) {
            self.given_up.extend(typed.ids);
        }
        self.settle();
        self.note("discarded");
    }

    /// The parts of a draft are about to be apart. If the host has said that the
    /// first one is in the document, the second one stays behind it, also if that
    /// does not show yet.
    fn part(&mut self, draft: usize) {
        let on = self.session.drafts()[draft].on();
        let numbers: Vec<_> = self.session.editor.pending().map(|e| e.edit).collect();
        let on = on.and_then(|on| numbers.iter().position(|edit| *edit == on));
        let mut text = self.chain().swap_remove(on.map_or(0, |at| at + 1));
        let shown: BTreeSet<_> = self.below().into_iter().collect();
        let told: BTreeSet<_> = self.told().into_iter().collect();
        let parts = &self.session.drafts()[draft];
        let parts = [parts.perhaps(), parts.rest()].into_iter().flatten();
        let edits = parts.flat_map(|part| part.edits());
        let mut left = self.drafts[draft].clone();
        for ((_, changes), typed) in edits.zip(left.iter_mut().flatten()) {
            text = typed.on(&text, changes);
        }
        let [first, rest] = &mut self.drafts[draft];
        let first = first.iter().flat_map(|typed| &typed.ids);
        let first: BTreeSet<_> = first.filter(|id| told.contains(id)).copied().collect();
        let mut waits = false;
        for typed in rest {
            typed.under = shown.clone();
            for id in &typed.ids {
                let Some(at) = text.iter().position(|one| one == id) else {
                    continue;
                };
                // It can be there twice, and the draft has the later one.
                let is_before = |one: &&Ident| !text[at..].contains(one);
                let before = text[..at].iter().filter(is_before);
                let before = before.filter(|one| first.contains(one));
                for one in before {
                    waits |= !shown.contains(one);
                    typed.after.push((*id, *one));
                }
            }
        }
        if waits {
            self.note(
                match self.session.life() != Life::InFlight && self.holds() {
                    true => "parted when the first part waits for the pointer",
                    false => "parted when the first part does not show yet",
                },
            );
        }
    }

    /// The host's text as far as the host has told it. After a gap the snapshot
    /// tells all of it.
    fn told(&self) -> Vec<Ident> {
        self.visible(match self.gap {
            Some(_) => self.head(),
            None => self.seen_up_to(),
        })
    }

    /// What went back behind a text is behind it, as long as both are here. Two
    /// things can keep them apart. What the user had typed further behind, if all
    /// between has gone. And a letter that was there: then the ledger has the text
    /// at another place among the letters that it replaced.
    fn check_order(&mut self, chain: &[Vec<Ident>]) {
        let told = self.told();
        let first = usize::from(self.flight.is_some());
        let mut own: BTreeSet<_> = self.flight.iter().flat_map(|typed| &typed.ids).collect();
        for (typed, text) in self.queue.iter_mut().zip(&chain[first + 1..]) {
            typed.forget(&told, &chain[0], text);
            typed.after.retain(|(id, one)| {
                let place = |id| text.iter().position(|other| other == id);
                let (Some(at), Some(before)) = (place(id), place(one)) else {
                    return true;
                };
                let mut between = text[at.min(before)..before].iter();
                let is_kept_off = between.any(|id| own.contains(id) || typed.under.contains(id));
                assert!(before < at || is_kept_off, "{id} was typed behind {one}");
                before < at
            });
            own.extend(&typed.ids);
        }
    }

    /// Takes one part out of a draft. If the parts are `apart` now, what the
    /// second one deleted in the first is not there for it any more.
    fn take_part(&mut self, draft: usize, perhaps: bool, apart: bool) -> Vec<Typed> {
        let [first, rest] = &mut self.drafts[draft];
        if apart {
            let ids: BTreeSet<_> = first.iter().flat_map(|typed| &typed.ids).collect();
            for typed in &mut *rest {
                typed.gone.retain(|id| !ids.contains(id));
            }
        }
        let part = std::mem::take(if perhaps { first } else { rest });
        if first.is_empty() && rest.is_empty() {
            self.drafts.remove(draft);
        }
        part
    }

    fn abandon(&mut self, draw: u16) {
        let goes = match (&self.transit, self.session.life()) {
            (_, Life::Idle) => return,
            (Some(transit), _) => {
                // The host may have it done before it hears of it.
                if transit.fate == Fate::Sent && draw.is_multiple_of(2) {
                    self.commit(draw);
                }
                self.transit = None;
                self.note("abandoned, and submitted");
                Goes::Perhaps
            }
            (None, _) => Goes::Stays,
        };
        (self.same_step, self.follow) = (false, None);
        self.leaves = self.flight.is_none();
        self.play(goes, Session::give_up);
        self.leaves = false;
    }

    // The way to the host and back.

    /// An edit has gone out.
    fn sent(&mut self, submission: Submission) {
        assert!(self.transit.is_none(), "one edit in flight");
        assert!(self.submitted.insert(submission.edit), "a new number");
        let (revision, head) = self.session.editor.revisions();
        assert_eq!((submission.base, revision), (head, head));
        assert!(!self.session.is_paused() && self.gap.is_none());
        let mut typed = self.queue.pop_front().unwrap();
        typed.sent = true;
        let mut shown = self.session.editor.confirmed().text().clone();
        match &typed.control {
            Some(control) => {
                assert_eq!(submission.action, control.action);
                // What it takes back has ended, and may be there.
                let is_there = match control.action {
                    Action::Redo(undo) => {
                        let mut asked = self.asked.iter();
                        asked.any(|asked| asked.own == undo && !asked.lost && !asked.waits)
                    }
                    _ => self.may.contains(&control.step),
                };
                assert!(is_there, "{control:?} takes back what is not there");
            }
            None => {
                let first = self.session.editor.pending().next().unwrap();
                let changes = first.changes.unwrap();
                assert!(first.in_flight && !changes.is_identity());
                assert_eq!(submission.action, Action::Splices(changes.splices()));
                shown.apply(changes).unwrap();
            }
        }
        self.flight = Some(typed);
        self.transit = Some(Transit {
            submission,
            shown: shown.to_string(),
            fate: Fate::Sent,
            names: Vec::new(),
        });
    }

    fn host(&mut self, a: u16, b: u16) {
        let Some(transit) = &mut self.transit else {
            return;
        };
        if transit.fate != Fate::Sent {
            return;
        }
        transit.fate = match a % 16 {
            0 | 1 => Fate::Refused(Then::Again),
            2 => Fate::Refused(Then::Draft),
            3 => Fate::Unknown,
            _ => return self.commit(b),
        };
    }

    /// Builds the ops as S2 §2.2 says and commits them.
    fn commit(&mut self, draw: u16) {
        let transit = self.transit.take().unwrap();
        let Transit {
            submission, shown, ..
        } = transit;
        let base = self.commits[submission.base.0 as usize].clone();
        let mut past = base.clone();
        let step = submission.step.0;
        let mut names = Vec::new();
        match &submission.action {
            Action::Splices(splices) => {
                let ids = self.flight.as_ref().unwrap().ids.clone();
                let mut chars = vec![(0, 0); ids.len()];
                let mut end = ids.len();
                for splice in splices.iter().rev() {
                    let mut heads = past.clone();
                    let (at, len) = (splice.at.0, splice.len);
                    if len > 0 {
                        let op = self.next_op();
                        let kind = Kind::Delete { at, len };
                        self.ledger.add(op, USER, step, &heads, kind);
                        past.insert(op);
                    }
                    // Between the first two targets, else in the left gap.
                    let mut at = if len >= 2 { at + 1 } else { at };
                    let mut from = end - splice.text.chars().count();
                    let text = from..end;
                    end = from;
                    for chunk in ids[text].chunks(2) {
                        let op = self.next_op();
                        self.insert(op, USER, step, &heads, at, chunk);
                        for index in 0..chunk.len() {
                            chars[from + index] = (op, index as u32);
                        }
                        heads.insert(op);
                        past.insert(op);
                        at += chunk.len() as u32;
                        from += chunk.len();
                    }
                }
                let runs = chars.iter().map(|char| NameRun::new(Self::name(*char), 1));
                names = runs.collect::<Result<_, _>>().unwrap();
                // Assumption A3: the base with the edit is what is on screen.
                assert_eq!(self.ledger.text(&past), shown);
            }
            Action::Undo(target) => {
                let there = |op| base.contains(&op);
                if self.ledger.ops_of(USER, target.0).any(there) {
                    let op = self.next_op();
                    let (author, step) = (USER, target.0);
                    let kind = Kind::Undo { author, step };
                    self.ledger.add(op, USER, submission.step.0, &base, kind);
                    self.undos.insert(submission.step, op);
                    past.insert(op);
                    self.note("undo");
                }
            }
            Action::Redo(undo) => {
                // An undo has no op if the text of its step had no answer and is
                // not there. The host has said that it did nothing.
                if let Some(undo) = self.undos.get(undo).copied() {
                    assert!(base.contains(&undo), "the undo is below");
                    let op = self.next_op();
                    self.ledger.add(op, USER, step, &base, Kind::Redo { undo });
                    past.insert(op);
                    self.note("redo");
                }
            }
        }
        let mut fate = Fate::Achieved;
        if past != base {
            let mut version = self.commits.last().unwrap().clone();
            version.extend(&past);
            if draw.is_multiple_of(4)
                && let Some(op) = self.make_foreign(draw, draw.rotate_left(5))
            {
                // An op that waited for something in this commit.
                version.insert(op);
                self.note("commit wakes another op");
            }
            self.commits.push(version);
            fate = Fate::Committed(self.head());
        }
        self.done.insert(submission.edit);
        self.transit = Some(Transit {
            submission,
            shown,
            fate,
            names,
        });
    }

    /// Up to where the editor may see commits without the answer.
    fn limit(&self) -> usize {
        match &self.transit {
            Some(Transit {
                fate: Fate::Committed(commit),
                ..
            }) => commit - 1,
            _ => self.head(),
        }
    }

    fn deliver(&mut self, more: usize) {
        let from = self.seen_up_to();
        let to = (from + 1 + more).min(self.limit());
        if from < to {
            let held = self.session.life() == Life::InFlight || self.gap.is_some();
            let before = self.session.view();
            self.take_in(from, to, None);
            if held {
                assert_eq!(self.session.view(), before, "nothing shows yet");
                self.note("change while in flight");
            }
            if !held && self.waits() {
                assert!(self.holds());
                self.note("a change waits for the pointer");
            }
        }
    }

    /// The next change gets lost, and the editor sees the one behind it.
    fn lose(&mut self) {
        let from = self.seen_up_to() + 1;
        if from > self.head() || self.gap.is_some() {
            return;
        }
        let (changes, _) = self.report(from, self.head(), None);
        let answer = self.answered().map(|commit| {
            let names = self.transit.as_ref().unwrap().names.clone();
            let edit = self.session.in_flight().unwrap();
            assert!(commit <= self.head());
            Answer {
                edit,
                names,
                place: None,
            }
        });
        let edit = self.session.in_flight();
        self.note(match answer {
            Some(_) => "gap with the answer",
            None => "gap",
        });
        let event = HostEvent::Changed {
            from: Revision(from as u64),
            to: Revision(self.head() as u64),
            changes,
            answer,
        };
        self.play(Goes::Stays, |session| session.take(event));
        self.asked(edit);
    }

    /// The editor has asked for a snapshot.
    #[track_caller]
    fn asked(&mut self, edit: Option<EditId>) {
        assert!(self.session.editor.waits_for_snapshot());
        assert_eq!(self.resync.take(), Some(edit));
    }

    /// A report that cannot be right. The editor forgets it, and asks.
    fn nonsense(&mut self, draw: u16) {
        let base = self.seen_up_to();
        if self.gap.is_some() || self.poisoned {
            return;
        }
        let holds = self.holds();
        let edit = self.session.in_flight();
        let visible = self.ledger.visible(&self.commits[base]);
        let mut report = Builder::new(visible.len() as u32);
        let mut answer = None;
        let first = visible.first().map(|char| {
            let letter = self.ledger.value(*char).to_string();
            (letter, Self::name(*char))
        });
        let answered = self.transit.as_ref().filter(|_| edit.is_some());
        let what = match (draw % 5, first, answered) {
            // The first character twice.
            (0 | 1, Some((letter, name)), _) => {
                report.delete(Pos(0), 1).unwrap();
                report.insert(Pos(0), &letter, name).unwrap();
                let at = Pos((visible.len() as u32).min(1 + u32::from(draw / 5) % 3));
                report.insert(at, &letter, name).unwrap();
                "a name twice"
            }
            // An answer that names too much.
            (2, _, Some(transit)) => {
                let edit = transit.submission.edit;
                let len = match &transit.submission.action {
                    Action::Splices(splices) => {
                        splices.iter().map(|splice| splice.text.len()).sum()
                    }
                    Action::Undo(_) | Action::Redo(_) => 0,
                };
                let name = Self::name((u64::MAX, 0));
                let names = vec![NameRun::new(name, len as u32 + 1).unwrap()];
                let place = None;
                answer = Some(Answer { edit, names, place });
                "an answer with wrong names"
            }
            // An answer that puts the caret behind the end.
            (3, _, Some(transit)) => {
                answer = Some(Answer {
                    edit: transit.submission.edit,
                    names: transit.names.clone(),
                    place: Some(Pos(visible.len() as u32 + 1)),
                });
                "an answer with a wrong place"
            }
            _ => {
                report = Builder::new(visible.len() as u32 + 1);
                "a wrong length"
            }
        };
        let event = HostEvent::Changed {
            from: Revision(base as u64),
            to: Revision(base as u64),
            changes: report.finish().unwrap(),
            answer,
        };
        self.note(what);
        self.play(Goes::Stays, |session| session.take(event));
        if what == "a name twice" && self.gap.is_none() {
            // It is held, and nobody has looked at it.
            assert!(edit.is_some() || holds);
            self.poisoned = true;
        } else {
            self.asked(edit);
        }
    }

    /// The commit whose text has the edit in flight, if it has.
    fn answered(&self) -> Option<usize> {
        match self.transit.as_ref()?.fate {
            Fate::Committed(commit) => Some(commit),
            Fate::Achieved => Some(self.seen_up_to()),
            Fate::Sent | Fate::Refused(_) | Fate::Unknown => None,
        }
    }

    fn answer(&mut self, more: usize) {
        let Some(transit) = &self.transit else {
            return;
        };
        let (fate, edit) = (transit.fate, transit.submission.edit);
        assert_eq!(self.session.in_flight(), Some(edit));
        match fate {
            Fate::Sent => {}
            // The host gives up now and then, though the edit is in.
            Fate::Committed(_) if self.ops.is_multiple_of(11) => {
                self.transit = None;
                self.note("unknown, but committed");
                self.play(Goes::Perhaps, |session| session.take(unknown(edit)));
            }
            Fate::Committed(_) | Fate::Achieved => {
                let from = self.seen_up_to();
                let first = self.answered().unwrap();
                let to = (first + more).min(self.head());
                if fate == Fate::Achieved {
                    self.note("answer without a commit");
                } else if to > first {
                    self.note("answer with later commits");
                }
                self.take_in(from, to, Some(first));
            }
            Fate::Refused(then) => {
                self.transit = None;
                self.note(match then {
                    Then::Again => "refused, goes again",
                    Then::Draft => "refused",
                });
                let leaves = then == Then::Draft || !self.session.can_write();
                let goes = match leaves {
                    true => Goes::Refused,
                    false => Goes::Again,
                };
                let code = Code::from("refused");
                self.play(goes, |session| {
                    session.take(HostEvent::Refused { edit, code, then })
                });
            }
            Fate::Unknown => {
                self.transit = None;
                self.note("unknown, not committed");
                self.play(Goes::Perhaps, |session| session.take(unknown(edit)));
            }
        }
    }

    /// The editor gets the commits after `from`, up to `to`. The one that is
    /// named has the edit in flight.
    fn take_in(&mut self, from: usize, to: usize, first: Option<usize>) {
        let (changes, place) = self.report(from, to, first);
        let answer = first.map(|_| {
            let transit = self.transit.as_ref().unwrap();
            let undo = !matches!(transit.submission.action, Action::Splices(_));
            Answer {
                edit: transit.submission.edit,
                names: transit.names.clone(),
                place: place.filter(|_| undo),
            }
        });
        let step = self.transit.as_ref().map(|transit| transit.submission.step);
        let place = answer.as_ref().and_then(|answer| answer.place);
        let counts = self.gap.is_none() && !self.poisoned;
        let place = place.filter(|_| self.follow == step && counts);
        self.placed = place.is_some();
        let goes = match answer {
            Some(_) if counts => Goes::InDocument,
            _ => Goes::Stays,
        };
        if goes == Goes::InDocument {
            self.transit = None;
        }
        let event = HostEvent::Changed {
            from: Revision(from as u64),
            to: Revision(to as u64),
            changes,
            answer,
        };
        self.play(goes, |session| session.take(event));
        if let Some(place) = place {
            let place = self.session.editor.view().ceil_grapheme(place);
            assert_eq!(self.session.editor.selection(), Selection::caret(place));
            (self.follow, self.placed) = (None, false);
            self.note("caret goes to the undone text");
        }
    }

    /// Some commits as a list of edits, as the wire has them. Also the end of
    /// the last change of one of them, in the text after all.
    fn report(&self, from: usize, to: usize, own: Option<usize>) -> (Changes, Option<Pos>) {
        let len = self.ledger.visible(&self.commits[from]).len() as u32;
        let mut all = Changes::identity(len);
        let mut place = None;
        for commit in from + 1..=to {
            let old = self.ledger.visible(&self.commits[commit - 1]);
            let new = self.ledger.visible(&self.commits[commit]);
            let mut report = Builder::new(old.len() as u32);
            let mut at = 0;
            for char in self.ledger.order() {
                match (old.contains(char), new.contains(char)) {
                    (true, true) => at += 1,
                    (true, false) => report.delete(Pos(at), 1).unwrap(),
                    (false, true) => {
                        let value = self.ledger.value(*char).to_string();
                        report.insert(Pos(at), &value, Self::name(*char)).unwrap();
                        at += 1;
                    }
                    (false, false) => {}
                }
            }
            let report = report.finish().unwrap();
            place = place.map(|place| report.map(place, Role::Caret));
            if own == Some(commit) {
                let last = report.hunks().next_back();
                place = last.map(|hunk| {
                    let end = Pos(hunk.at.0 + hunk.deleted);
                    let behind = report.len_before() - end.0;
                    Pos(report.len_after() - behind)
                });
            }
            all = all.then(&report).unwrap();
        }
        (all, place)
    }

    fn snapshot(&mut self) {
        let to = self.head();
        let answer = self.answered().map(|_| {
            let transit = self.transit.take().unwrap();
            Answer {
                edit: transit.submission.edit,
                names: transit.names,
                place: None,
            }
        });
        let goes = match answer {
            Some(_) => Goes::InDocument,
            None => Goes::Stays,
        };
        let event = snapshot(to as u64, &self.confirmed(to), answer);
        self.note("snapshot");
        (self.poisoned, self.gap) = (false, None);
        self.play(goes, |session| session.take(event));
        assert!(!self.session.editor.waits_for_snapshot() && !self.session.is_closed());
        if self.session.life() != Life::InFlight && self.waits() {
            assert!(self.holds());
            self.note("a snapshot waits for the pointer");
        }
    }

    fn access(&mut self, draw: u16) {
        let access = match (self.session.can_write(), self.session.is_paused(), draw % 4) {
            (true, false, 0) => read_only(),
            (true, false, _) => paused(),
            _ => read_write(),
        };
        self.same_step = false;
        self.play(Goes::Stays, |session| session.take(access));
    }

    // Other writers.

    fn other_writer(&mut self, a: u16, b: u16) {
        if let Some(op) = self.make_foreign(a, b) {
            let mut version = self.commits.last().unwrap().clone();
            version.insert(op);
            self.commits.push(version);
        }
    }

    /// An op of someone who may not have seen the latest commits.
    fn make_foreign(&mut self, a: u16, b: u16) -> Option<OpId> {
        let behind = usize::from(a >> 8) % 4;
        let past = self.commits[self.head().saturating_sub(behind)].clone();
        let len = self.ledger.visible(&past).len() as u32;
        let at = u32::from(b) * (len + 1) / 65536;
        let op = self.next_op();
        let kind = match a % 8 {
            0..=2 => {
                let ids = self.fresh(1 + u32::from(a >> 4) % 3, b);
                let step = past.len() as u64 / 2;
                self.insert(op, 2, step, &past, at, &ids);
                return Some(op);
            }
            3 | 4 => {
                let len = (len - at).min(1 + u32::from(a >> 4) % 4);
                (len > 0).then_some(Kind::Delete { at, len })?
            }
            5 => {
                // The user, on another device.
                let step = pick(&self.steps, b)?.0;
                let mut ops = self.ledger.ops_of(USER, step);
                ops.find(|op| past.contains(op))
                    .map(|_| Kind::Undo { author: USER, step })?
            }
            _ => Kind::Undo {
                author: 2,
                step: past.len() as u64 / 2,
            },
        };
        let author = if a % 8 == 5 { USER } else { 2 };
        let step = 1000 * u64::from(author == USER) + past.len() as u64 / 2;
        self.ledger.add(op, author, step, &past, kind);
        Some(op)
    }

    fn insert(&mut self, op: OpId, by: u8, step: u64, past: &Version, at: u32, ids: &[Ident]) {
        let text = self.string(ids);
        self.ledger
            .add(op, by, step, past, Kind::Insert { at, text });
        for (offset, id) in (0..).zip(ids) {
            self.idents.insert((op, offset), *id);
        }
    }

    // What must hold.

    /// The idents of the host's text at the editor's revision, and then with
    /// each pending edit.
    fn chain(&mut self) -> Vec<Vec<Ident>> {
        let mut chain = vec![self.below()];
        let mut typed = self.flight.iter_mut().chain(&mut self.queue);
        for edit in self.session.editor.pending() {
            let typed = typed.next().expect("the world knows the edit");
            assert_eq!(typed.control.is_some(), edit.changes.is_none());
            let before = chain.last().unwrap();
            let after = match edit.changes {
                Some(changes) => typed.on(before, changes),
                None => before.clone(),
            };
            chain.push(after);
        }
        assert!(typed.next().is_none(), "the session has the edit");
        chain
    }

    /// The same for the drafts, each on the text that it is on. What a draft
    /// deletes and is still in the view, it finds there.
    fn check_drafts(&mut self, chain: &[Vec<Ident>]) {
        assert_eq!(self.session.drafts().len(), self.drafts.len());
        let shown: BTreeSet<_> = chain.last().unwrap().iter().collect();
        let told = self.told();
        for (draft, left) in self.session.drafts().iter().zip(&mut self.drafts) {
            let on = draft.on().map_or(0, |on| {
                let mut view = self.session.editor.pending();
                1 + view.position(|edit| edit.edit == on).expect("it is there")
            });
            let mut text = chain[on].clone();
            for (part, left) in [draft.perhaps(), draft.rest()].into_iter().zip(left) {
                let edits = part.iter().flat_map(|part| part.edits());
                let mut left = left.iter_mut();
                for (_, changes) in edits {
                    let typed = left.next().expect("the world knows the edit");
                    let mut lost = typed.gone.iter().filter(|id| !text.contains(id));
                    assert!(lost.all(|id| !shown.contains(id)), "it is on its edit");
                    text = typed.on(&text, changes);
                    typed.forget(&told, &chain[0], &text);
                }
                assert!(left.next().is_none(), "the draft has the edit");
            }
        }
    }

    /// What is under the pending edits.
    fn below(&self) -> Vec<Ident> {
        let absorbed = self.absorbed.clone();
        absorbed.unwrap_or_else(|| self.visible(self.taken_in()))
    }

    /// The revision that the view is made of, and the last one that the editor
    /// has taken in. Both are commits.
    fn taken_in(&self) -> usize {
        self.session.editor.revisions().0.0 as usize
    }

    fn seen_up_to(&self) -> usize {
        self.session.editor.revisions().1.0 as usize
    }

    /// An undo or a redo in the queue does not go out if what it takes back is
    /// not there: the step, or for a redo its undo.
    fn drop_orphans(&mut self) {
        let there: BTreeSet<_> = self.steps().map(|(step, _)| step).collect();
        for typed in std::mem::take(&mut self.queue) {
            let orphan = typed.control.as_ref().filter(|control| {
                let undo = match control.action {
                    Action::Redo(undo) => undo,
                    _ => return !there.contains(&control.step),
                };
                let mut asked = self.asked.iter();
                let undo = asked.any(|asked| asked.own == undo && !asked.lost);
                !undo || !there.contains(&control.step)
            });
            let Some(own) = orphan.map(|control| control.own) else {
                self.queue.push_back(typed);
                continue;
            };
            self.asked.retain(|asked| asked.own != own);
            self.lost_undos += 1;
            self.note("nothing left to undo or redo");
        }
    }

    /// What the last call asked for, in its order.
    fn sync(&mut self) {
        // What others or the edit in flight have done already does not go.
        let mut there: BTreeSet<_> = self.below().into_iter().collect();
        if let Some(flight) = &self.flight {
            there.retain(|id| !flight.gone.contains(id));
        }
        self.drop_orphans();
        let pending = self.session.editor.pending().count();
        while usize::from(self.flight.is_some()) + self.queue.len() > pending {
            let typed = self.queue.pop_front().unwrap();
            assert!(typed.control.is_none() && typed.ids.is_empty(), "it goes");
            assert!(typed.gone.is_disjoint(&there), "something is left of it");
            self.note("nothing left to submit");
        }
        for request in std::mem::take(&mut self.session.requests) {
            match request {
                Request::Backup(kept) => self.written = kept,
                Request::Resync { edit } => {
                    (self.resync, self.gap) = (Some(edit), Some(0));
                }
                Request::Submit {
                    edit,
                    base,
                    step,
                    action,
                } => self.sent(Submission {
                    edit,
                    base,
                    step,
                    action,
                }),
                Request::Abandon { .. } => {}
            }
        }
        if self.written == self.session.editor.backup() {
            // Also if the user typed a deleted letter again.
            self.disk = self.unsure();
            let kept = self.written.iter();
            let kept = kept.map(|kept| (kept.edit, kept.perhaps, flat(&kept.words)[1].clone()));
            let disk = self.disk.iter();
            let disk = disk.map(|(edit, perhaps, ids)| (*edit, *perhaps, self.string(ids)));
            assert!(kept.eq(disk));
        }
    }

    /// After a call that moves nothing on screen but what the world has moved.
    fn settle(&mut self) {
        self.sync();
        self.check();
    }

    /// One call of the editor that is not the user's own change of the text.
    fn play(&mut self, goes: Goes, act: impl FnOnce(&mut Session) -> Changes) {
        let old = self.view.clone();
        let chain = self.chain();
        let caret = self.session.editor.selection();
        let numbers: Vec<_> = self
            .session
            .editor
            .pending()
            .map(|edit| edit.edit)
            .collect();
        let on: Vec<_> = self.session.drafts().iter().map(Draft::on).collect();
        let first = self.session.editor.pending().next();
        let flight_step = first.filter(|edit| edit.in_flight).map(|edit| edit.step);
        let held = self.holds();
        if !held && self.taken_in() == self.seen_up_to() {
            // The presses before this have nothing to do with what comes now.
            self.until = None;
        }
        let step = act(&mut self.session);
        let waits = self.session.editor.waits_for_snapshot();
        self.see_pointer();
        self.session.held_back = self.holds();
        let next = self.session.editor.next_call();
        assert!(next.is_none_or(|next| next > self.now), "it did all of it");
        if goes == Goes::InDocument && self.waits() {
            self.absorbed = Some(chain[1].clone());
            self.note("an answer while something waits");
        } else if !(self.waits() || waits || self.session.is_closed()) {
            self.absorbed = None;
        }
        if self.poisoned && self.session.in_flight().is_none() && (waits || !self.holds()) {
            // The edit has ended, and what was held did not fit.
            self.poisoned = false;
            assert!(self.session.is_closed() || waits);
            self.note("found when it shows");
        }
        self.poisoned &= !waits;

        // What left the view: the edit in flight, and the queue.
        let mut left = Vec::new();
        let flight = match goes {
            Goes::Stays => None,
            _ => self.flight.take(),
        };
        let mut leaves = self.leaves || !self.session.can_write();
        if let Some(mut flight) = flight {
            let steps = flight_step;
            match (goes, flight.control.clone()) {
                (Goes::Again, _) => {
                    flight.sent = false;
                    self.queue.push_front(flight);
                }
                (Goes::Refused, Some(control)) => {
                    self.steps.retain(|mine| *mine != control.step);
                    self.lost_undos += 1;
                }
                (Goes::Perhaps, Some(_)) => {
                    let mut asked = self.asked.iter_mut();
                    let asked = asked.find(|asked| Some(asked.own) == steps).unwrap();
                    (asked.lost, asked.waits) = (true, false);
                    self.lost_undos += 1;
                }
                (Goes::Refused, None) => {
                    flight.sent = false;
                    left.push(flight);
                    leaves = true;
                }
                (Goes::Perhaps, None) => {
                    self.may.extend(steps);
                    left.push(flight);
                    leaves = true;
                }
                (Goes::InDocument | Goes::Stays, _) => {
                    // To the drafts on the host's text, what it deleted is gone,
                    // also if somebody has brought it back since. But a draft
                    // can delete its own text, and that can be there twice.
                    let drafts = self.drafts.iter_mut().zip(&on);
                    for (draft, _) in drafts.filter(|(_, on)| on.is_none()) {
                        let mut own = BTreeSet::new();
                        for typed in draft.iter_mut().flatten() {
                            let is_there = |id: &_| own.contains(id) || !flight.gone.contains(id);
                            typed.gone.retain(is_there);
                            own.extend(typed.ids.iter().copied());
                        }
                    }
                    let mut asked = self.asked.iter_mut();
                    if let Some(asked) = asked.find(|asked| Some(asked.own) == steps) {
                        asked.waits = false;
                    }
                    self.may.extend(steps);
                }
            }
        }
        if leaves {
            left.extend(self.queue.drain(..));
        }
        if leaves {
            // What was not sent was not done.
            let flight = flight_step.filter(|_| self.flight.is_some());
            self.asked
                .retain(|asked| !asked.waits || Some(asked.own) == flight);
            self.lost_undos += left.iter().filter(|typed| typed.control.is_some()).count();
        }
        if !step.is_identity() && !leaves {
            let is_less = self.session.editor.pending().count()
                < numbers.len() - usize::from(goes == Goes::InDocument);
            let mut requests = self.session.requests.iter();
            let leaves = requests.any(|request| matches!(request, Request::Submit { .. }));
            if held && self.down {
                // Only for an edit that leaves then.
                assert!(leaves || is_less, "what others did waits");
                self.note("shown for an edit that leaves");
            } else if self.down {
                self.note("shown in spite of the pointer");
            }
        }
        self.left(&chain, &numbers, &on, left);

        self.sync();
        if !self.session.is_closed() {
            self.view = self.chain().pop().unwrap();
        }
        let sure = match goes {
            // An edit without an answer leaves the text. If it is in the
            // document, it comes back as anyone's.
            Goes::Perhaps => false,
            _ => true,
        };
        self.check_step(&old, caret, &step, sure);
        self.check();
    }

    /// A command of the user ends the drag.
    fn see_pointer(&mut self) {
        #[cfg(feature = "layout")]
        {
            let down = self.session.editor.frame().unwrap().pointer_down;
            assert!(self.down || !down);
            self.down = down;
        }
    }

    /// The last edits of the view left it. They must be one draft now, and the
    /// drafts that were on them with it. `numbers` and `on` are from before,
    /// and so is the chain of texts.
    fn left(
        &mut self,
        chain: &[Vec<Ident>],
        numbers: &[EditId],
        on: &[Option<EditId>],
        mut left: Vec<Typed>,
    ) {
        let start = numbers.len() - left.len();
        let marked =
            |typed: &Typed| typed.control.is_none() && !typed.is_empty() && typed.may_be_there();
        let split = left.iter().rposition(marked).map_or(0, |last| last + 1);
        let texts = [start, start + split, numbers.len()].map(|at| &chain[at]);
        // What a draft deletes that joins can be gone behind its place.
        let mut there: BTreeSet<_> = chain.last().unwrap().iter().copied().collect();
        let mut joins = 0;
        for (index, on) in on.iter().enumerate() {
            if on.is_some_and(|on| numbers[start..].contains(&on)) {
                let draft = self.drafts.remove(index - joins);
                for mut typed in draft.into_iter().flatten() {
                    typed.gone.retain(|id| there.remove(id));
                    there.extend(&typed.ids);
                    left.push(typed);
                }
                joins += 1;
            }
        }
        left.retain(|typed| typed.control.is_none() && !typed.is_empty());
        let split = left.iter().rposition(marked).map_or(0, |last| last + 1);
        let rest = left.split_off(split);

        let mut words = Vec::new();
        let parts = [left, rest].map(|part| {
            let net = net(&part);
            let is_there = net.iter().any(|ids| !ids.is_empty());
            words.push(is_there.then(|| net.map(|ids| self.string(&ids))));
            if is_there {
                return part;
            }
            // Typed, and deleted again.
            self.given_up
                .extend(part.into_iter().flat_map(|typed| typed.ids));
            Vec::new()
        });
        if words.iter().any(Option::is_some) {
            let draft = self.session.drafts().last().expect("a draft");
            let found = [draft.perhaps(), draft.rest()].map(|part| Some(flat(part?.words())));
            if joins == 0 {
                // In the order of the text.
                for (index, words) in words.iter_mut().enumerate() {
                    let not_in = |one: &[Ident], other: &[Ident]| {
                        self.string(one.iter().filter(|id| !other.contains(id)))
                    };
                    let (before, after) = (texts[index], texts[index + 1]);
                    *words = words
                        .take()
                        .map(|_| [not_in(before, after), not_in(after, before)]);
                }
                assert_eq!(found.to_vec(), words);
            } else {
                let sorted =
                    |words: &Option<[String; 2]>| words.clone().map(|words| words.map(sort));
                assert!(found.iter().map(sorted).eq(words.iter().map(sorted)));
                self.note("a draft joins another");
            }
            self.drafts.push(parts);
        }
        assert_eq!(self.session.drafts().len(), self.drafts.len(), "a draft");
    }

    /// Claims 1 and 3 for one step.
    fn check_step(&mut self, old: &[Ident], caret: Selection, step: &Changes, sure: bool) {
        let kept = kept(step);
        let new = &self.view;
        let both = |one: &[Ident], other: &[Ident]| -> Vec<Ident> {
            let there: BTreeSet<_> = other.iter().collect();
            one.iter()
                .filter(|id| there.contains(id))
                .copied()
                .collect()
        };
        let stays = both(old, new);
        if sure {
            assert_eq!(stays, both(new, old), "nothing that stays moves");
        }
        if sure {
            let kept: Vec<_> = kept
                .iter()
                .map(|(from, to)| (old[*from], new[*to]))
                .collect();
            let stays: Vec<_> = stays.iter().map(|id| (*id, *id)).collect();
            assert_eq!(kept, stays, "what stays is kept, and nothing else");
        }
        if caret.is_empty() {
            let selection = self.session.editor.selection();
            let head = selection.head;
            assert!(selection.is_empty());
            if self.placed {
                return;
            }
            let left = self.session.editor.view().prev_grapheme(head);
            for (from, to) in kept {
                if (from as u32) < caret.head.0 {
                    assert!((to as u32) < head.0, "it was before the caret");
                } else {
                    assert!(
                        to as u32 >= left.0,
                        "it was behind the caret: {:?} {caret:?} {step:?} {:?} {:?}",
                        self.string(old),
                        self.session.view(),
                        selection
                    );
                }
            }
        }
    }

    /// After every event.
    fn check(&mut self) {
        self.see_pointer();
        self.session.check();
        let chain = self.chain();
        if !self.session.is_closed() {
            assert_eq!(chain.last(), Some(&self.view));
        }
        assert_eq!(self.session.view(), self.string(&self.view));
        #[cfg(feature = "layout")]
        {
            let text = self.string(&self.view);
            let editor = &mut self.session.editor;
            let version = editor.version();
            let selected = editor.selection();
            let bytes = |at| editor.view().byte_of(at).unwrap().0;
            let expected = (bytes(selected.anchor), bytes(selected.head));
            let frame = editor.frame().unwrap();
            assert_eq!(frame.document.text(), text);
            assert_eq!(frame.document.revision().0, version);
            assert_eq!(
                (frame.selection.anchor.offset, frame.selection.head.offset),
                expected
            );
        }
        self.check_drafts(&chain);
        self.check_order(&chain);
        // A step can be undone as long as something of it is in the document.
        let editor = &self.session.editor;
        assert_eq!(editor.may_change().is_ok(), self.session.can_type());
        let can = |step: bool| self.session.can_type() && step;
        assert_eq!(editor.can_undo(), can(self.to_undo().is_some()));
        assert_eq!(editor.can_redo(), can(self.to_redo().is_some()));
        let lost = self.session.editor.lost_undos().len();
        assert_eq!(
            lost,
            std::mem::take(&mut self.lost_undos),
            "the user is told"
        );
        self.after_a_crash();
    }

    /// What the user typed and nobody has said to be in the document, with the
    /// edits that have it.
    fn unsure(&self) -> Vec<Saved> {
        let typed = self.flight.iter().chain(&self.queue);
        let view = self.session.editor.pending().zip(typed);
        let view = view.filter(|(edit, _)| edit.changes.is_some_and(|c| !c.is_identity()));
        let view = view.map(|(edit, typed)| (Some(edit.edit), typed));
        let parts = self.session.drafts().iter();
        let parts = parts.flat_map(|draft| draft.perhaps().into_iter().chain(draft.rest()));
        let edits = parts.flat_map(|part| part.edits());
        let drafts = edits.zip(self.drafts.iter().flatten().flatten());
        let drafts = drafts.map(|((edit, _), typed)| {
            // Nobody waits for the answer any more.
            let edit = typed.sent.then_some(edit);
            (edit, typed.may_be_there(), typed.ids.clone())
        });
        let view = view.map(|(edit, typed)| (edit, typed.perhaps, typed.ids.clone()));
        view.chain(drafts).collect()
    }

    /// If the client dies now, there are the document and the last backup. The
    /// host leaves out the edits that are in the document. Then nothing is
    /// there twice, and only what was typed just now is not there.
    fn after_a_crash(&self) {
        let mut there: BTreeSet<_> = self.idents.values().copied().collect();
        for (edit, _, ids) in &self.disk {
            if edit.is_none_or(|edit| !self.done.contains(&edit)) {
                for id in ids {
                    assert!(there.insert(*id), "{id} comes back twice");
                }
            }
        }
        for (id, typed) in &self.typed {
            let safe = there.contains(id) || self.given_up.contains(id);
            assert!(
                safe || self.now - typed < BACKUP_AFTER,
                "{id} is lost in a crash"
            );
        }
    }

    /// Time passes.
    fn pass(&mut self, time: u64) {
        self.advance(time);
        let now = self.now;
        self.play(Goes::Stays, |session| session.tick(now));
        assert!(!self.session.is_closed());
    }

    /// Time passes, and the editor does not know it before its next call.
    fn advance(&mut self, time: u64) {
        if !self.session.is_paused() {
            if self
                .gap
                .is_some_and(|taken| taken + time >= SNAPSHOT_WITHIN)
            {
                self.snapshot();
            }
            self.gap = self.gap.map(|taken| taken + time);
        }
        self.now += time;
        self.session.now = self.now;
    }

    /// Lets everything arrive, or closes the document, and counts.
    pub fn finish(&mut self, end: End) {
        if end == End::Rest {
            self.drain();
            let end = self.visible(self.head());
            assert_eq!(self.view, end);
        } else {
            let goes = match self.flight {
                Some(_) => Goes::Perhaps,
                None => Goes::Stays,
            };
            self.close(end, goes);
            assert!(self.session.is_closed() && self.queue.is_empty());
        }
        // Every scalar that the user typed is in the document, or was, or is in
        // a draft, or was deleted before it was submitted.
        let stored: Vec<_> = self.idents.values().copied().collect();
        let unique: BTreeSet<_> = stored.iter().copied().collect();
        assert_eq!(unique.len(), stored.len(), "nothing is doubled");
        let drafts = self.drafts.iter().flatten().flatten();
        let drafts: BTreeSet<_> = drafts.flat_map(|typed| &typed.ids).collect();
        for id in self.typed.keys() {
            let safe = unique.contains(id) || drafts.contains(id);
            assert!(safe || self.given_up.contains(id), "{id} is lost");
        }
    }

    fn close(&mut self, end: End, goes: Goes) {
        let below = self.below();
        match end {
            End::BadSnapshot if below.len() >= 2 => {
                // The host's text, back to front.
                let all = self.ledger.order().iter().copied();
                let mut chars: Vec<_> = all.collect();
                chars.retain(|char| below.contains(&self.idents[char]));
                chars.reverse();
                let runs = chars.iter().map(|char| NameRun::new(Self::name(*char), 1));
                let names = Names::new(runs.map(Result::unwrap)).unwrap();
                let text: String = chars.iter().map(|char| self.ledger.value(*char)).collect();
                let text = Confirmed::new(text.as_str().try_into().unwrap(), names).unwrap();
                let event = snapshot(self.taken_in() as u64, &text, None);
                self.note("closed by a bad snapshot");
                self.play(goes, |session| session.take(event));
            }
            End::NoSnapshot => {
                if self.gap.is_none() {
                    let event = HostEvent::Changed {
                        from: Revision(u64::MAX),
                        to: Revision(0),
                        changes: Changes::identity(0),
                        answer: None,
                    };
                    self.play(Goes::Stays, |session| session.take(event));
                }
                self.play(Goes::Stays, |session| session.take(paused()));
                self.now += 10 * SNAPSHOT_WITHIN;
                let now = self.now;
                self.play(Goes::Stays, |session| session.tick(now));
                assert!(!self.session.is_closed(), "a pause does not count");
                self.play(Goes::Stays, |session| session.take(read_write()));
                self.now += SNAPSHOT_WITHIN - 1 - self.gap.unwrap();
                let now = self.now;
                self.play(Goes::Stays, |session| session.tick(now));
                assert!(!self.session.is_closed(), "there is time left");
                self.note("closed without a snapshot");
                self.now += 1;
                let now = self.now;
                self.play(goes, |session| session.tick(now));
            }
            _ => {
                self.note("closed");
                let code = Code::from("closed");
                self.play(goes, |session| session.take(HostEvent::Closed { code }));
            }
        }
    }

    fn drain(&mut self) {
        self.release();
        self.pass(0);
        for _ in 0..1000 {
            let arrived = self.seen_up_to() == self.head();
            if self.session.life() == Life::Idle && arrived && self.gap.is_none() {
                return;
            }
            self.play(Goes::Stays, |session| session.take(read_write()));
            if self.gap.is_some() || self.poisoned {
                self.snapshot();
            }
            self.rest();
            self.deliver(9);
            self.host(6, 1);
            self.answer(1);
        }
        panic!("the session does not come to rest");
    }
}

/// What some edits delete together, and what they leave.
fn net(edits: &[Typed]) -> [BTreeSet<Ident>; 2] {
    let mut net = <[BTreeSet<Ident>; 2]>::default();
    for typed in edits {
        let own = |id: &&Ident| !net[1].remove(*id);
        let gone: Vec<_> = typed.gone.iter().filter(own).collect();
        net[0].extend(gone);
        net[1].extend(&typed.ids);
    }
    net
}

fn sort(text: String) -> String {
    let mut letters: Vec<_> = text.chars().collect();
    letters.sort_unstable();
    letters.into_iter().collect()
}

/// The list after the changes, and what they delete. `ids` are for the
/// inserted text.
fn apply(before: &[Ident], changes: &Changes, ids: &[Ident]) -> (Vec<Ident>, BTreeSet<Ident>) {
    assert_eq!(before.len(), changes.len_before() as usize);
    let (mut after, mut gone) = (Vec::new(), BTreeSet::new());
    let mut ids = ids.iter().copied();
    let mut at = 0;
    for hunk in changes.hunks() {
        let (from, to) = (hunk.at.0 as usize, (hunk.at.0 + hunk.deleted) as usize);
        after.extend(&before[at..from]);
        after.extend(ids.by_ref().take(hunk.inserted_len as usize));
        gone.extend(&before[from..to]);
        at = to;
    }
    after.extend(&before[at..]);
    assert!(ids.next().is_none(), "all of the text is there");
    assert_eq!(after.len(), changes.len_after() as usize);
    (after, gone)
}

/// Where each scalar was and is that the step leaves in the text.
fn kept(step: &Changes) -> Vec<(usize, usize)> {
    let mut kept = Vec::new();
    let (mut from, mut to) = (0, 0);
    for hunk in step.hunks() {
        while from < hunk.at.0 {
            kept.push((from as usize, to as usize));
            (from, to) = (from + 1, to + 1);
        }
        from += hunk.deleted;
        to += hunk.inserted_len;
    }
    while from < step.len_before() {
        kept.push((from as usize, to as usize));
        (from, to) = (from + 1, to + 1);
    }
    kept
}

/// Everything deleted, and everything inserted.
fn flat(words: &[Swap]) -> [String; 2] {
    let words = words.iter().cloned().map(|swap| (swap.gone, swap.come));
    let (gone, come) = words.unzip();
    [gone, come]
}

fn half(perhaps: bool) -> Half {
    match perhaps {
        true => Half::Perhaps,
        false => Half::Rest,
    }
}

fn unknown(edit: EditId) -> HostEvent {
    let code = Code::from("unknown");
    HostEvent::Unknown { edit, code }
}

fn snapshot(revision: u64, text: &Confirmed, answer: Option<Answer>) -> HostEvent {
    HostEvent::Snapshot {
        revision: Revision(revision),
        text: text.text().clone(),
        names: text.names().clone(),
        answer,
    }
}

fn pick<T>(all: &[T], draw: u16) -> Option<&T> {
    all.get(usize::from(draw).checked_rem(all.len())?)
}
