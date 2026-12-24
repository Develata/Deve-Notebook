//! A session against a ledger, with other writers, in a random order of events.
//!
//! Letters repeat. Every inserted scalar has a number of its own, its ident,
//! which the session never sees. From the ledger, the world knows which idents
//! the screen must show, and compares.

use crate::ledger::{CharId, Kind, Ledger, OpId, Version};
use crate::session::{
    Access, Action, Answer, BACKUP_AFTER, Event, Kept, Life, Request, SNAPSHOT_WITHIN, Session,
    Submission, Then, Words,
};
use deve_editor::{Builder, Changes, Confirmed, Name, NameRun, Names, Pos, Role, RunId, Selection};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One event and the numbers it draws from.
pub type Draw = (u8, u16, u16);

const USER: u8 = 1;
const LETTERS: [char; 4] = ['a', 'b', '数', '\u{301}'];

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

/// An edit as the user made it on screen.
#[derive(Clone, Debug, Default)]
struct Typed {
    undo: bool,
    /// The scalars it inserts, in order.
    ids: Vec<Ident>,
    /// The scalars it deletes, as far as they are in the text before it.
    gone: BTreeSet<Ident>,
    /// The host has not said what became of it.
    sent: bool,
    /// An earlier edit had this text, and the host has not said what became of
    /// that.
    perhaps: bool,
}

impl Typed {
    fn is_empty(&self) -> bool {
        self.ids.is_empty() && self.gone.is_empty()
    }

    fn may_be_there(&self) -> bool {
        self.sent || self.perhaps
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

/// What becomes of the edit in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    Stays,
    InDocument,
    Queued,
    Perhaps,
    /// An undo without a trace on screen.
    Dropped,
}

/// An entry of a backup: its edit, its mark and its scalars.
type Saved = (Option<u64>, bool, Vec<Ident>);

#[derive(Debug)]
pub struct World {
    ledger: Ledger,
    /// The version after each commit. A revision is an index here.
    commits: Vec<Version>,
    session: Session,
    transit: Option<Transit>,
    /// The letter of each ident, and the ident of each character.
    letters: Vec<char>,
    idents: BTreeMap<CharId, Ident>,
    /// What the screen shows.
    view: Vec<Ident>,
    flight: Option<Typed>,
    queue: VecDeque<Typed>,
    /// The parts of the drafts: perhaps in the document, and not in it.
    drafts: Vec<[Vec<Typed>; 2]>,
    /// When the user typed what.
    typed: BTreeMap<Ident, u64>,
    /// What the user typed and deleted before it was submitted.
    given_up: BTreeSet<Ident>,
    /// The steps with text, and the undos.
    steps: Vec<u64>,
    undos: BTreeMap<u64, OpId>,
    /// The next text can belong to the last step.
    same_step: bool,
    /// The last undo, if the user has done nothing since.
    follow: Option<u64>,
    now: u64,
    submitted: BTreeSet<u64>,
    /// The edits in the document.
    done: BTreeSet<u64>,
    /// The last backup, also as edits and scalars.
    written: Vec<Kept>,
    disk: Vec<Saved>,
    /// The last call for a snapshot.
    resync: Option<Request>,
    /// What is held cannot be right, and nobody has seen it yet.
    poisoned: bool,
    /// The queue leaves the view, wherever it was.
    leaves: bool,
    /// The next answer places the caret.
    placed: bool,
    ops: u64,
    /// What happened, so that a test can show that its cases are not empty.
    pub seen: BTreeMap<&'static str, u32>,
}

impl World {
    pub fn new(len: u32) -> Self {
        let empty = Confirmed::new("".try_into().unwrap(), Names::default()).unwrap();
        let mut world = Self {
            ledger: Ledger::default(),
            commits: vec![Version::new()],
            session: Session::open(empty, 0),
            transit: None,
            letters: Vec::new(),
            idents: BTreeMap::new(),
            view: Vec::new(),
            flight: None,
            queue: VecDeque::new(),
            drafts: Vec::new(),
            typed: BTreeMap::new(),
            given_up: BTreeSet::new(),
            steps: Vec::new(),
            undos: BTreeMap::new(),
            same_step: false,
            follow: None,
            now: 0,
            submitted: BTreeSet::new(),
            done: BTreeSet::new(),
            written: Vec::new(),
            disk: Vec::new(),
            resync: None,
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
            world.session = Session::open(world.confirmed(1), 1);
            world.view = world.visible(1);
        }
        world
    }

    /// New scalars. A mark joins the cluster before it.
    fn fresh(&mut self, count: u32, draw: u16) -> Vec<Ident> {
        let first = self.letters.len() as u32;
        let letters = (0..count).map(|index| {
            let draw = (u32::from(draw) / 4 + index * 5) % 11;
            LETTERS[[0, 1, 2, 0, 1, 0, 0, 2, 1, 0, 3][draw as usize]]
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
        let can_type = self.session.access != Access::ReadOnly;
        match kind % 20 {
            0 | 1 if can_type => self.type_text(1 + u32::from(b) % 2, a),
            2 => self.select(a, b),
            3 if can_type => self.delete(a),
            4 | 19 if can_type => self.control(a, b),
            5 | 6 => self.submit(),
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
            _ => {}
        }
        self.pass(u64::from(b % 4));
    }

    // The user.

    fn select(&mut self, a: u16, b: u16) {
        let view = &self.session.view;
        let place =
            |share: u16| view.floor_grapheme(Pos(u32::from(share) * (view.len() + 1) / 65536));
        let (anchor, head) = (place(a), place(b));
        self.session.select(match b % 2 {
            0 => Selection::caret(anchor),
            _ => Selection { anchor, head },
        });
        self.follow = None;
    }

    fn type_text(&mut self, count: u32, draw: u16) {
        let ids = self.fresh(count, draw);
        self.typed.extend(ids.iter().map(|id| (*id, self.now)));
        self.replace(ids, !draw.is_multiple_of(4));
    }

    fn delete(&mut self, draw: u16) {
        let mut selection = self.session.selection;
        if selection.is_empty() {
            selection.anchor = self.session.view.prev_grapheme(selection.head);
            self.session.select(selection);
            self.follow = None;
        }
        if !selection.is_empty() {
            self.replace(Vec::new(), !draw.is_multiple_of(4));
        }
    }

    fn replace(&mut self, ids: Vec<Ident>, same_step: bool) {
        let text = self.string(&ids);
        let same_step = same_step && self.same_step;
        let (changes, step) = self.session.replace(&text, same_step);
        self.made(&changes, ids, step);
    }

    /// The user has made a change on screen.
    fn made(&mut self, changes: &Changes, ids: Vec<Ident>, step: u64) {
        let (view, mut gone) = apply(&self.view, changes, &ids);
        self.view = view;
        let queued = self.session.pending().count() - usize::from(self.flight.is_some());
        if queued == self.queue.len() {
            // It went into the last edit.
            let last = self.queue.back_mut().unwrap();
            let own: BTreeSet<_> = last.ids.iter().chain(&ids).copied().collect();
            self.given_up.extend(own.intersection(&gone));
            gone.retain(|id| !own.contains(id));
            last.gone.extend(gone);
            last.ids = self
                .view
                .iter()
                .filter(|id| own.contains(id))
                .copied()
                .collect();
        } else {
            self.queue.push_back(Typed {
                ids,
                gone,
                ..Typed::default()
            });
        }
        if self.steps.last() != Some(&step) {
            self.steps.push(step);
        }
        self.same_step = true;
        self.follow = None;
        self.check();
    }

    fn control(&mut self, a: u16, b: u16) {
        let base = &self.commits[self.session.revision as usize];
        let undos = self.undos.iter().filter(|undo| base.contains(undo.1));
        let undos: Vec<_> = undos.map(|undo| *undo.0).collect();
        let steps = self.steps.iter().copied();
        let steps: Vec<_> = steps.filter(|step| self.session.can_undo(*step)).collect();
        self.follow = Some(if !a.is_multiple_of(4) && !undos.is_empty() {
            self.session.redo(*pick(&undos, b).unwrap())
        } else if let Some(step) = pick(&steps, b) {
            self.session.undo(*step)
        } else {
            return;
        });
        self.queue.push_back(Typed {
            undo: true,
            ..Typed::default()
        });
        self.same_step = false;
        self.check();
    }

    /// The user looks first whether text that may be in the document is there.
    fn put_back(&mut self, draw: u16) {
        let stored: BTreeSet<_> = self.idents.values().copied().collect();
        let mut parts = Vec::new();
        for (index, draft) in self.session.drafts.iter().enumerate() {
            let mut ids = self.drafts[index][0].iter().flat_map(|typed| &typed.ids);
            if draft.perhaps.is_some() && ids.all(|id| !stored.contains(id)) {
                parts.push((index, true));
            }
            if draft.rest.is_some() {
                parts.push((index, false));
            }
        }
        let Some(&(index, perhaps)) = pick(&parts, draw) else {
            return;
        };
        let on = self.session.drafts[index].on;
        let (_, step) = self.session.put_back(index, perhaps);
        for mut typed in self.take_part(index, perhaps, !perhaps) {
            typed.perhaps |= typed.sent;
            typed.sent = false;
            self.queue.push_back(typed);
        }
        self.steps.push(step);
        (self.same_step, self.follow) = (false, None);
        self.view = self.chain().pop().unwrap();
        self.check();
        self.note(match (on, perhaps) {
            (Some(_), _) => "put back on its first part",
            (_, true) => "put back, perhaps there",
            (_, false) => "put back",
        });
    }

    fn discard(&mut self, draw: u16) {
        let drafts = self.session.drafts.iter().enumerate();
        let parts = drafts.flat_map(|(index, draft)| {
            let perhaps = draft.perhaps.iter().map(move |_| (index, true));
            perhaps.chain(draft.rest.iter().map(move |_| (index, false)))
        });
        let Some(&(index, perhaps)) = pick(&parts.collect::<Vec<_>>(), draw) else {
            return;
        };
        self.session.discard(index, perhaps);
        for typed in self.take_part(index, perhaps, perhaps) {
            self.given_up.extend(typed.ids);
        }
        self.check();
        self.note("discarded");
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
        self.follow = None;
        self.leaves = true;
        self.play(goes, Session::abandon);
        self.leaves = false;
    }

    // The way to the host and back.

    fn submit(&mut self) {
        // What others have done already does not go.
        let sent = usize::from(self.flight.is_some());
        let queued = self.session.pending().skip(sent);
        let done = queued.take_while(|item| item.1.is_some_and(Changes::is_identity));
        for typed in self.queue.drain(..done.count()) {
            assert!(typed.ids.is_empty(), "typed text goes");
            *self.seen.entry("nothing left to submit").or_default() += 1;
        }
        let Some(submission) = self.session.submit() else {
            return self.check();
        };
        assert!(self.transit.is_none(), "one edit in flight");
        assert!(self.submitted.insert(submission.edit), "a new number");
        assert_eq!(submission.base, self.session.revision);
        self.flight = self.queue.pop_front();
        self.flight.as_mut().unwrap().sent = true;
        let shown = match &submission.action {
            Action::Edit(changes) => {
                assert!(!changes.is_identity());
                self.session.base().changed(changes).unwrap().to_string()
            }
            _ => self.session.base().to_string(),
        };
        self.transit = Some(Transit {
            submission,
            shown,
            fate: Fate::Sent,
            names: Vec::new(),
        });
        self.check();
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
        let base = self.commits[submission.base as usize].clone();
        let mut past = base.clone();
        let step = submission.step;
        let mut names = Vec::new();
        match &submission.action {
            Action::Edit(changes) => {
                let ids = self.flight.as_ref().unwrap().ids.clone();
                let mut chars = vec![(0, 0); ids.len()];
                let splices = changes.splices();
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
            Action::Undo { step: target } => {
                let there = |op| base.contains(&op);
                if self.ledger.ops_of(USER, *target).any(there) {
                    let op = self.next_op();
                    let (author, target) = (USER, *target);
                    let kind = Kind::Undo {
                        author,
                        step: target,
                    };
                    self.ledger.add(op, USER, step, &base, kind);
                    self.undos.insert(step, op);
                    past.insert(op);
                    self.note("undo");
                }
            }
            Action::Redo { undo } => {
                let op = self.next_op();
                let undo = self.undos[undo];
                self.ledger.add(op, USER, step, &base, Kind::Redo { undo });
                past.insert(op);
                self.note("redo");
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
        let from = self.session.head as usize;
        let to = (from + 1 + more).min(self.limit());
        if from < to {
            let held = self.session.life() == Life::InFlight || self.session.gap.is_some();
            let before = self.session.view.clone();
            self.take_in(from, to, None);
            if held {
                assert_eq!(self.session.view, before, "nothing shows yet");
                self.note("change while in flight");
            }
        }
    }

    /// The next change gets lost, and the editor sees the one behind it.
    fn lose(&mut self) {
        let from = self.session.head as usize + 1;
        if from > self.head() || self.session.gap.is_some() {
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
        let event = Event::Changed {
            from: from as u64,
            to: self.head() as u64,
            changes,
            answer,
        };
        self.play(Goes::Stays, |session| session.take(event));
        self.asked(edit);
    }

    /// The editor has asked for a snapshot.
    #[track_caller]
    fn asked(&mut self, edit: Option<u64>) {
        assert!(self.session.gap.is_some());
        assert_eq!(self.resync.take(), Some(Request::Resync { edit }));
    }

    /// A report that cannot be right. The editor forgets it, and asks.
    fn nonsense(&mut self, draw: u16) {
        let base = self.session.head as usize;
        if self.session.gap.is_some() || self.poisoned {
            return;
        }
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
                    Action::Edit(changes) => changes.hunks().map(|hunk| hunk.inserted.len()).sum(),
                    Action::Undo { .. } | Action::Redo { .. } => 0,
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
        let event = Event::Changed {
            from: base as u64,
            to: base as u64,
            changes: report.finish().unwrap(),
            answer,
        };
        self.note(what);
        self.play(Goes::Stays, |session| session.take(event));
        if what == "a name twice" && edit.is_some() {
            // It is held, and nobody has looked at it.
            assert!(self.session.gap.is_none());
            self.poisoned = true;
        } else {
            self.asked(edit);
        }
    }

    /// The commit whose text has the edit in flight, if it has.
    fn answered(&self) -> Option<usize> {
        match self.transit.as_ref()?.fate {
            Fate::Committed(commit) => Some(commit),
            Fate::Achieved => Some(self.session.head as usize),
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
                self.play(Goes::Perhaps, |s| s.take(Event::Unknown { edit }));
            }
            Fate::Committed(_) | Fate::Achieved => {
                let from = self.session.head as usize;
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
                let undo = self.flight.as_ref().unwrap().undo;
                let leaves = then == Then::Draft || self.session.access == Access::ReadOnly;
                let goes = match undo && leaves {
                    true => Goes::Dropped,
                    false => Goes::Queued,
                };
                self.play(goes, |s| s.take(Event::Refused { edit, then }));
            }
            Fate::Unknown => {
                self.transit = None;
                self.note("unknown, not committed");
                self.play(Goes::Perhaps, |s| s.take(Event::Unknown { edit }));
            }
        }
    }

    /// The editor gets the commits after `from`, up to `to`. The one that is
    /// named has the edit in flight.
    fn take_in(&mut self, from: usize, to: usize, first: Option<usize>) {
        let (changes, place) = self.report(from, to, first);
        let answer = first.map(|_| {
            let transit = self.transit.as_ref().unwrap();
            let undo = !matches!(transit.submission.action, Action::Edit(_));
            Answer {
                edit: transit.submission.edit,
                names: transit.names.clone(),
                place: place.filter(|_| undo),
            }
        });
        let step = self.transit.as_ref().map(|transit| transit.submission.step);
        let place = answer.as_ref().and_then(|answer| answer.place);
        let counts = self.session.gap.is_none() && !self.poisoned;
        let place = place.filter(|_| self.follow == step && counts);
        self.placed = place.is_some();
        let goes = match answer {
            Some(_) if counts => Goes::InDocument,
            _ => Goes::Stays,
        };
        if goes == Goes::InDocument {
            self.transit = None;
        }
        let event = Event::Changed {
            from: from as u64,
            to: to as u64,
            changes,
            answer,
        };
        self.play(goes, |session| session.take(event));
        if let Some(place) = place {
            let place = self.session.view.ceil_grapheme(place);
            assert_eq!(self.session.selection, Selection::caret(place));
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
        let event = Event::Snapshot {
            revision: to as u64,
            text: self.confirmed(to),
            answer,
        };
        self.note("snapshot");
        self.poisoned = false;
        self.play(goes, |session| session.take(event));
        assert!(self.session.gap.is_none() && !self.session.closed);
    }

    fn access(&mut self, draw: u16) {
        let access = match (self.session.access, draw % 4) {
            (Access::ReadWrite, 0) => Access::ReadOnly,
            (Access::ReadWrite, _) => Access::Paused,
            _ => Access::ReadWrite,
        };
        self.play(Goes::Stays, |session| session.take(Event::Access(access)));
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
                let step = *pick(&self.steps, b)?;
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
        let mut chain = vec![self.visible(self.session.revision as usize)];
        let mut typed = self.flight.iter_mut().chain(&mut self.queue);
        for (_, changes) in self.session.pending() {
            let typed = typed.next().expect("the world knows the edit");
            assert_eq!(typed.undo, changes.is_none());
            let before = chain.last().unwrap();
            let after = match changes {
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
        assert_eq!(self.session.drafts.len(), self.drafts.len());
        let shown: BTreeSet<_> = chain.last().unwrap().iter().collect();
        for (draft, left) in self.session.drafts.iter().zip(&mut self.drafts) {
            let on = draft.on.map_or(0, |on| {
                let mut view = self.session.pending();
                1 + view.position(|item| item.0 == on).expect("it is there")
            });
            let mut text = chain[on].clone();
            for (part, left) in [&draft.perhaps, &draft.rest].into_iter().zip(left) {
                let items = part.iter().flat_map(|part| part.items());
                let mut left = left.iter_mut();
                for (_, changes) in items {
                    let typed = left.next().expect("the world knows the edit");
                    let mut lost = typed.gone.iter().filter(|id| !text.contains(id));
                    assert!(lost.all(|id| !shown.contains(id)), "it is on its edit");
                    text = typed.on(&text, changes.unwrap());
                }
                assert!(left.next().is_none(), "the draft has the edit");
            }
        }
    }

    /// One call of the session that is not the user's own change of the text.
    fn play(&mut self, goes: Goes, act: impl FnOnce(&mut Session) -> Changes) {
        let old = self.view.clone();
        let chain = self.chain();
        let caret = self.session.selection;
        let numbers: Vec<_> = self.session.pending().map(|item| item.0).collect();
        let on: Vec<_> = self.session.drafts.iter().map(|draft| draft.on).collect();
        let step = act(&mut self.session);
        if self.poisoned && self.session.in_flight().is_none() {
            // The edit has ended, and what was held did not fit.
            self.poisoned = false;
            assert!(self.session.closed || self.session.gap.is_some());
            self.note("found when it shows");
        }
        self.poisoned &= self.session.gap.is_none();

        // What left the view: the edit in flight, and the queue.
        let mut left = Vec::new();
        let flight = match goes {
            Goes::Stays => None,
            _ => self.flight.take(),
        };
        if let Some(mut flight) = flight {
            match goes {
                Goes::Queued => {
                    flight.sent = false;
                    self.queue.push_front(flight);
                }
                Goes::Perhaps if !flight.undo => left.push(flight),
                _ => {}
            }
        }
        let queued = self.session.pending().count() - usize::from(self.flight.is_some());
        if queued < self.queue.len() {
            assert_eq!(queued, 0, "all of it or nothing");
            left.extend(self.queue.drain(..));
            let asked = matches!(goes, Goes::Queued | Goes::Perhaps) || self.leaves;
            assert!(
                asked || self.session.access == Access::ReadOnly,
                "every place is known"
            );
        }
        self.left(&chain, &numbers, &on, left);

        if !self.session.closed {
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

    /// The last edits of the view left it. They must be one draft now, and the
    /// drafts that were on them with it. `numbers` and `on` are from before,
    /// and so is the chain of texts.
    fn left(
        &mut self,
        chain: &[Vec<Ident>],
        numbers: &[u64],
        on: &[Option<u64>],
        mut left: Vec<Typed>,
    ) {
        let start = numbers.len() - left.len();
        let marked = |typed: &Typed| !typed.undo && !typed.is_empty() && typed.may_be_there();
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
        left.retain(|typed| !typed.undo && !typed.is_empty());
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
            let draft = self.session.drafts.last().expect("a draft");
            let found = [&draft.perhaps, &draft.rest].map(|part| Some(flat(&part.as_ref()?.words)));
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
        assert_eq!(self.session.drafts.len(), self.drafts.len(), "a draft");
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
            let head = self.session.selection.head;
            assert!(self.session.selection.is_empty());
            if self.placed {
                return;
            }
            let left = self.session.view.prev_grapheme(head);
            for (from, to) in kept {
                if (from as u32) < caret.head.0 {
                    assert!((to as u32) < head.0, "it was before the caret");
                } else {
                    assert!(
                        to as u32 >= left.0,
                        "it was behind the caret: {:?} {caret:?} {step:?} {:?} {:?}",
                        self.string(old),
                        self.session.view.to_string(),
                        self.session.selection
                    );
                }
            }
        }
    }

    /// After every event.
    fn check(&mut self) {
        self.session.check();
        let chain = self.chain();
        if !self.session.closed {
            assert_eq!(chain.last(), Some(&self.view));
        }
        assert_eq!(self.session.view.to_string(), self.string(&self.view));
        self.check_drafts(&chain);
        // A step can be undone as long as something of it is in the document.
        for step in &self.steps {
            let stored = self.ledger.ops_of(USER, *step).next().is_some();
            assert!(!stored || self.session.can_undo(*step), "a step is lost");
        }
        for request in std::mem::take(&mut self.session.requests) {
            match request {
                Request::Backup(kept) => self.written = kept,
                Request::Resync { .. } => self.resync = Some(request),
                Request::Submit(_) | Request::Abandon { .. } => {}
            }
        }
        if self.written == self.session.backup() {
            // Also if the user typed a deleted letter again.
            self.disk = self.unsure();
            let kept = self.written.iter();
            let kept = kept.map(|kept| (kept.edit, kept.perhaps, flat(&kept.words)[1].clone()));
            let disk = self.disk.iter();
            let disk = disk.map(|(edit, perhaps, ids)| (*edit, *perhaps, self.string(ids)));
            assert!(kept.eq(disk));
        }
        self.after_a_crash();
    }

    /// What the user typed and nobody has said to be in the document, with the
    /// edits that have it.
    fn unsure(&self) -> Vec<Saved> {
        let typed = self.flight.iter().chain(&self.queue);
        let view = self.session.pending().zip(typed);
        let view = view.filter(|(item, _)| item.1.is_some_and(|c| !c.is_identity()));
        let view = view.map(|(item, typed)| (Some(item.0), typed));
        let parts = self.session.drafts.iter();
        let parts = parts.flat_map(|draft| draft.perhaps.iter().chain(&draft.rest));
        let items = parts.flat_map(|part| part.items());
        let drafts = items.zip(self.drafts.iter().flatten().flatten());
        let drafts = drafts.map(|(item, typed)| (typed.sent.then_some(item.0), typed));
        let all = view.chain(drafts);
        all.map(|(edit, typed)| (edit, typed.perhaps, typed.ids.clone()))
            .collect()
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
        let late = |taken| taken + time >= SNAPSHOT_WITHIN;
        if self.session.gap.is_some_and(late) && self.session.access != Access::Paused {
            self.snapshot();
        }
        self.now += time;
        self.session.tick(self.now);
        assert!(!self.session.closed);
        self.check();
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
            self.leaves = true;
            self.close(end, goes);
            assert!(self.session.closed && self.queue.is_empty());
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
        let base = self.visible(self.session.revision as usize).len();
        match end {
            End::BadSnapshot if base >= 2 => {
                // The host's text, back to front.
                let base = &self.commits[self.session.revision as usize];
                let mut chars = self.ledger.visible(base);
                chars.reverse();
                let runs = chars.iter().map(|char| NameRun::new(Self::name(*char), 1));
                let names = Names::new(runs.map(Result::unwrap)).unwrap();
                let text: String = chars.iter().map(|char| self.ledger.value(*char)).collect();
                let event = Event::Snapshot {
                    revision: self.session.revision,
                    text: Confirmed::new(text.as_str().try_into().unwrap(), names).unwrap(),
                    answer: None,
                };
                self.note("closed by a bad snapshot");
                self.play(goes, |session| session.take(event));
            }
            End::NoSnapshot => {
                if self.session.gap.is_none() {
                    let event = Event::Changed {
                        from: u64::MAX,
                        to: 0,
                        changes: Changes::identity(0),
                        answer: None,
                    };
                    self.play(Goes::Stays, |session| session.take(event));
                }
                let paused = Event::Access(Access::Paused);
                self.play(Goes::Stays, |session| session.take(paused));
                let taken = self.session.gap.unwrap();
                self.now += 10 * SNAPSHOT_WITHIN;
                self.session.tick(self.now);
                assert!(!self.session.closed, "a pause does not count");
                let back = Event::Access(Access::ReadWrite);
                self.play(Goes::Stays, |session| session.take(back));
                self.now += SNAPSHOT_WITHIN - 1 - taken;
                self.session.tick(self.now);
                assert!(!self.session.closed, "there is time left");
                self.now += 1;
                self.note("closed without a snapshot");
                let now = self.now;
                self.play(goes, |session| {
                    session.tick(now);
                    Changes::identity(session.view.len())
                });
            }
            _ => {
                self.note("closed");
                self.play(goes, |session| session.take(Event::Closed));
            }
        }
    }

    fn drain(&mut self) {
        for _ in 0..1000 {
            let arrived = self.session.head as usize == self.head();
            if self.session.is_idle() && arrived && self.session.gap.is_none() {
                return;
            }
            self.play(Goes::Stays, |session| {
                session.take(Event::Access(Access::ReadWrite))
            });
            if self.session.gap.is_some() || self.poisoned {
                self.snapshot();
            }
            self.submit();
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
fn flat(words: &Words) -> [String; 2] {
    let (gone, come) = words.iter().cloned().unzip();
    [gone, come]
}

fn pick<T>(all: &[T], draw: u16) -> Option<&T> {
    all.get(usize::from(draw).checked_rem(all.len())?)
}
