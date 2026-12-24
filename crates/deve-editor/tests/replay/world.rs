//! A session against a ledger, with other writers, in a random order of events.
//!
//! Every inserted scalar is used once, so its value is its identity, and what
//! moved, came back or was lost shows in plain text.

use crate::ledger::{CharId, Kind, Ledger, OpId, Version};
use crate::session::{Action, End, Session, Submission};
use deve_editor::{Builder, Changes, OwnRun, Pos, Selection, replaced_middle};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One event and the numbers it draws from.
pub type Event = (u8, u16, u16);

const USER: u8 = 1;

/// Where a submitted edit is.
#[derive(Debug)]
enum Fate {
    Sent,
    /// In the ledger since this commit, with the op of each inserted scalar.
    Committed(usize),
    Refused(End),
}

#[derive(Debug)]
struct Transit {
    submission: Submission,
    fate: Fate,
}

#[derive(Debug)]
pub struct World {
    ledger: Ledger,
    /// The version after each commit. A revision is an index here.
    commits: Vec<Version>,
    session: Session,
    transit: Option<Transit>,
    /// For the edit in the ledger that has no answer: its characters, and
    /// their places in its text.
    own: BTreeMap<CharId, u32>,
    /// What the user deleted on screen, for each queued edit and for the one
    /// in flight.
    queued: VecDeque<BTreeSet<char>>,
    flight: BTreeSet<char>,
    /// What a snapshot replaced by equal text while an edit was in flight. The
    /// editor takes it for new text.
    renewed: BTreeSet<char>,
    /// The commit of the last snapshot. The editor saw none that it skipped.
    jumped: usize,
    typed: BTreeSet<char>,
    /// What the user typed and then deleted.
    given_up: BTreeSet<char>,
    /// The steps the user made, and the undos with their ops.
    steps: Vec<u64>,
    undos: BTreeMap<u64, OpId>,
    ops: u64,
    scalars: u32,
    /// What happened, so that a test can show that its cases are not empty.
    pub seen: BTreeMap<&'static str, u32>,
}

impl World {
    pub fn new(len: u32) -> Self {
        let mut world = Self {
            ledger: Ledger::default(),
            commits: vec![Version::new()],
            session: Session::open("", 0),
            transit: None,
            own: BTreeMap::new(),
            queued: VecDeque::new(),
            flight: BTreeSet::new(),
            renewed: BTreeSet::new(),
            jumped: 0,
            typed: BTreeSet::new(),
            given_up: BTreeSet::new(),
            steps: Vec::new(),
            undos: BTreeMap::new(),
            ops: 0,
            scalars: 0,
            seen: BTreeMap::new(),
        };
        if len > 0 {
            let text = world.fresh(len, 0);
            world.foreign(0, Kind::Insert { at: 0, text }, &Version::new());
            world.session = Session::open(&world.ledger.text(&world.commits[1]), 1);
        }
        world
    }

    /// Scalars never used before: mostly ideographs, now and then a mark that
    /// joins the cluster before it.
    fn fresh(&mut self, count: u32, draw: u16) -> String {
        (0..count)
            .map(|index| {
                self.scalars += 1;
                let mark = (u32::from(draw) + index) % 7 == 1 && self.scalars < 0x70;
                let from = if mark { 0x300 } else { 0x4e00 };
                char::from_u32(from + self.scalars).unwrap()
            })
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

    fn head(&self) -> &Version {
        self.commits.last().unwrap()
    }

    pub fn run(&mut self, event: Event) {
        let (kind, a, b) = event;
        match kind % 16 {
            0 | 1 => self.type_text(1 + u32::from(b) % 2, a),
            3 => self.select(a, b),
            4 => self.delete(a),
            2 | 5 => self.control(a, b),
            6 => self.submit(),
            7 => self.host(a, b),
            8 | 9 => self.answer(usize::from(a % 3)),
            10..=12 => self.other_writer(a, b),
            13 | 14 => self.deliver(usize::from(a % 4)),
            _ => match a % 3 {
                0 => self.snapshot(),
                _ => self.put_back(),
            },
        }
    }

    // The user.

    fn select(&mut self, a: u16, b: u16) {
        let view = &self.session.view;
        let place =
            |share: u16| view.floor_grapheme(Pos(u32::from(share) * (view.len() + 1) / 65536));
        self.session.selection = match b % 2 {
            0 => Selection::caret(place(a)),
            _ => Selection {
                anchor: place(a),
                head: place(b),
            },
        };
    }

    fn type_text(&mut self, count: u32, draw: u16) {
        let text = self.fresh(count, draw);
        self.typed.extend(text.chars());
        self.replace(&text, !draw.is_multiple_of(4));
    }

    fn delete(&mut self, draw: u16) {
        if self.session.selection.is_empty() {
            let head = self.session.selection.head;
            self.session.selection.anchor = self.session.view.prev_grapheme(head);
        }
        if !self.session.selection.is_empty() {
            self.replace("", !draw.is_multiple_of(4));
        }
    }

    fn replace(&mut self, text: &str, same_step: bool) {
        // An undo ends a step.
        let same_step = same_step && self.steps.last().is_some_and(|step| *step > 0);
        let selection = self.session.selection;
        let gone: String = self
            .session
            .view
            .chunks(selection.start()..selection.end())
            .unwrap()
            .collect();
        let (_, step) = self.session.replace(text, same_step);
        self.after_enqueue(gone.chars().collect());
        if self.steps.last() != Some(&step) {
            self.steps.push(step);
        }
        self.check();
    }

    fn after_enqueue(&mut self, gone: BTreeSet<char>) {
        self.given_up.extend(gone.intersection(&self.typed));
        if self.queued.len() < self.session.queued() {
            self.queued.push_back(gone);
        } else {
            self.queued.back_mut().unwrap().extend(gone);
        }
    }

    fn control(&mut self, a: u16, b: u16) {
        if a.is_multiple_of(2) && !self.undos.is_empty() {
            let undo = self.undos.keys().nth(usize::from(b) % self.undos.len());
            self.session.redo(*undo.unwrap());
        } else if let Some(step) = pick(&self.steps, b).filter(|step| **step > 0) {
            self.session.undo(*step);
        } else {
            return;
        }
        self.steps.push(0);
        self.after_enqueue(BTreeSet::new());
        self.check();
    }

    fn put_back(&mut self) {
        // Text that may be in the document already would come twice.
        let ready = self.session.drafts.iter().position(|draft| !draft.perhaps);
        if let Some(index) = ready {
            let gone = self.session.put_back(index);
            self.steps.push(0);
            self.after_enqueue(gone.chars().collect());
            self.note("draft put back");
            self.check();
        }
    }

    // The way to the host and back.

    fn submit(&mut self) {
        if let Some(submission) = self.session.submit() {
            assert!(self.transit.is_none(), "one edit in flight");
            self.flight = self.queued.pop_front().unwrap();
            self.transit = Some(Transit {
                submission,
                fate: Fate::Sent,
            });
        }
    }

    fn host(&mut self, a: u16, b: u16) {
        let Some(Transit {
            submission,
            fate: Fate::Sent,
        }) = &self.transit
        else {
            return;
        };
        let submission = submission.clone();
        let fate = match a % 12 {
            0 => Fate::Refused(End::Rebase),
            1 => Fate::Refused(End::Refused),
            2 => Fate::Refused(End::Unknown),
            _ if self.commit(&submission, b) => Fate::Committed(self.commits.len() - 1),
            _ => Fate::Refused(End::Refused),
        };
        self.transit = Some(Transit { submission, fate });
    }

    /// Builds the ops as S2 §2.2 says and commits them. False if there is
    /// nothing to undo.
    fn commit(&mut self, submission: &Submission, draw: u16) -> bool {
        let base = self.commits[submission.base as usize].clone();
        let mut past = base.clone();
        let step = submission.step;
        self.own.clear();
        match &submission.action {
            Action::Edit(changes) => {
                let shown = self.session.base().changed(changes).unwrap();
                let splices = changes.splices();
                let mut end: u32 = splices.iter().map(|s| s.text.chars().count() as u32).sum();
                for splice in splices.iter().rev() {
                    let heads = past.clone();
                    let (at, len) = (splice.at.0, splice.len);
                    if len > 0 {
                        let op = self.next_op();
                        self.ledger
                            .add(op, USER, step, &heads, Kind::Delete { at, len });
                        past.insert(op);
                    }
                    // Between the first two targets, else in the left gap.
                    let mut at = if len >= 2 { at + 1 } else { at };
                    let text: Vec<char> = splice.text.chars().collect();
                    let mut offset = end - text.len() as u32;
                    end = offset;
                    let mut heads = heads;
                    for chunk in text.chunks(2) {
                        let op = self.next_op();
                        let text = chunk.iter().collect();
                        self.ledger
                            .add(op, USER, step, &heads, Kind::Insert { at, text });
                        for index in 0..chunk.len() as u32 {
                            self.own.insert((op, index), offset + index);
                        }
                        heads.insert(op);
                        past.insert(op);
                        at += chunk.len() as u32;
                        offset += chunk.len() as u32;
                    }
                }
                // Assumption A3: the base with the edit is what is on screen.
                assert_eq!(self.ledger.text(&past), shown.to_string());
            }
            Action::Undo { step: target } => {
                let targets: Vec<_> = self.ledger.ops_of(USER, *target).collect();
                let all = targets.iter().all(|op| base.contains(op));
                assert!(all, "the base of an undo has the whole step");
                if targets.is_empty() {
                    return false;
                }
                let op = self.next_op();
                let (author, target) = (USER, *target);
                let kind = Kind::Undo {
                    author,
                    step: target,
                };
                self.ledger.add(op, USER, step, &base, kind);
                self.undos.insert(submission.edit, op);
                past.insert(op);
                self.note("undo");
            }
            Action::Redo { undo } => {
                let op = self.next_op();
                let undo = self.undos[undo];
                self.ledger.add(op, USER, step, &base, Kind::Redo { undo });
                past.insert(op);
                self.note("redo");
            }
        }
        let mut version = self.head().clone();
        version.extend(&past);
        if draw.is_multiple_of(4)
            && let Some(op) = self.make_foreign(draw, draw.rotate_left(5))
        {
            // An op that waited for something in this commit.
            version.insert(op);
            self.note("commit wakes another op");
        }
        self.commits.push(version);
        true
    }

    /// The commit that the editor may only see together with its answer.
    fn limit(&self) -> usize {
        match &self.transit {
            Some(Transit {
                fate: Fate::Committed(commit),
                ..
            }) => commit - 1,
            _ => self.commits.len() - 1,
        }
    }

    fn deliver(&mut self, more: usize) {
        let from = self.session.head as usize;
        let to = (from + 1 + more).min(self.limit());
        if from < to {
            let held = self.session.in_flight().is_some();
            let before = self.session.view.clone();
            self.take_in(from, to, None);
            if held {
                assert_eq!(self.session.view, before, "nothing shows yet");
                self.note("change while in flight");
            }
        }
    }

    fn answer(&mut self, more: usize) {
        let Some(Transit { submission, fate }) = &self.transit else {
            return;
        };
        let (from, edit) = (self.session.head as usize, submission.edit);
        match *fate {
            Fate::Sent => {}
            Fate::Committed(commit) => {
                let to = (commit + more).min(self.commits.len() - 1);
                if to > commit {
                    self.note("answer with later commits");
                }
                // Now and then the answer gets lost, and the host gives up.
                if self.ops.is_multiple_of(11) {
                    self.undos.remove(&edit);
                    self.transit = None;
                    self.own.clear();
                    self.end(End::Unknown);
                    self.note("unknown, but committed");
                    return;
                }
                assert_eq!(self.session.in_flight(), Some(edit));
                self.transit = None;
                self.take_in(from, to, Some(commit));
            }
            Fate::Refused(end) => {
                self.transit = None;
                self.end(end);
                self.note(match end {
                    End::Rebase => "refused, to be rebased",
                    End::Refused => "refused",
                    _ => "unknown, not committed",
                });
            }
        }
    }

    /// The editor gets the commits after `from`, up to `to`.
    fn take_in(&mut self, from: usize, to: usize, answers: Option<usize>) {
        let mut report = Builder::new(self.ledger.visible(&self.commits[from]).len() as u32);
        for commit in from..to {
            self.report(commit, &mut report);
        }
        let report = report.finish().unwrap();
        let before = self.session.revision as usize;
        let old = self.session.view.to_string();
        let (caret, was) = (self.session.selection, answers.is_some());
        let step = self.session.changed(from as u64, to as u64, &report, was);
        if was {
            self.flight.clear();
        }
        self.settled(before);
        self.check_step(&old, caret, &step, before);
        if self.session.in_flight().is_none() {
            self.renewed.clear();
        }
        if was {
            self.own.clear();
        }
        self.check();
    }

    fn end(&mut self, end: End) {
        let before = self.session.revision as usize;
        let old = self.session.view.to_string();
        let caret = self.session.selection;
        let pending = self.session.pending_steps();
        let step = self.session.end(end);
        let flight = std::mem::take(&mut self.flight);
        match end {
            End::Rebase => self.queued.push_front(flight),
            _ => {
                // A step that became a draft cannot be undone.
                self.queued.clear();
                self.steps.retain(|step| !pending.contains(step));
            }
        }
        self.settled(before);
        self.check_step(&old, caret, &step, before);
        if self.session.in_flight().is_none() {
            self.renewed.clear();
        }
        self.check();
    }

    /// The editor now stands at a later revision. A character that was gone in
    /// between came back as new text, which no queued deletion covers.
    fn settled(&mut self, before: usize) {
        let mut queued = std::mem::take(&mut self.queued);
        for commit in self.taken_in(before) {
            let visible = self.values(commit);
            for gone in &mut queued {
                gone.retain(|char| !self.is_in(commit, *char) || visible.contains(char));
            }
        }
        if self.session.in_flight().is_none() {
            for gone in &mut queued {
                gone.retain(|char| !self.renewed.contains(char));
            }
        }
        self.queued = queued;
    }

    /// The commits that the editor's text passed through since `before`.
    fn taken_in(&self, before: usize) -> std::ops::RangeInclusive<usize> {
        self.jumped.max(before + 1)..=self.session.revision as usize
    }

    fn is_in(&self, commit: usize, char: char) -> bool {
        let id = self.ledger.find(char);
        id.is_some_and(|id| self.commits[commit].contains(&id.0))
    }

    fn values(&self, commit: usize) -> BTreeSet<char> {
        self.ledger.text(&self.commits[commit]).chars().collect()
    }

    /// One commit as a list of edits, as the wire has it.
    fn report(&self, commit: usize, report: &mut Builder) {
        let old = self.ledger.visible(&self.commits[commit]);
        let new = self.ledger.visible(&self.commits[commit + 1]);
        let mut at = 0;
        for char in self.ledger.order() {
            match (old.contains(char), new.contains(char)) {
                (true, true) => at += 1,
                (true, false) => report.delete(Pos(at), 1).unwrap(),
                (false, true) => {
                    let value = self.ledger.value(*char).to_string();
                    let own = self.own.get(char).copied();
                    report.insert(Pos(at), &value, own).unwrap();
                    at += 1;
                }
                (false, false) => {}
            }
        }
    }

    fn snapshot(&mut self) {
        let to = self.commits.len() - 1;
        let answered = matches!(
            self.transit,
            Some(Transit {
                fate: Fate::Committed(_),
                ..
            })
        );
        let visible = self.ledger.visible(&self.commits[to]);
        let own = (0..).zip(&visible).filter_map(|(at, char)| {
            let own = *self.own.get(char)?;
            Some(OwnRun {
                at: Pos(at),
                own,
                len: 1,
            })
        });
        let own: Vec<_> = own.collect();
        let text = self.ledger.text(&self.commits[to]);
        let new = text.as_str().try_into().unwrap();
        let report = replaced_middle(self.session.base(), &new, &own).unwrap();
        // Text of the replaced middle is new text to the editor.
        let new: BTreeSet<_> = report.hunks().flat_map(|h| h.inserted.chars()).collect();
        let mine: BTreeSet<_> = own.iter().map(|run| char_at(&text, run.at)).collect();
        self.renewed = new.difference(&mine).copied().collect();
        self.jumped = to;
        let before = self.session.revision as usize;
        let old = self.session.view.to_string();
        let step = self.session.snapshot(to as u64, report, answered);
        if answered {
            self.transit = None;
            self.flight.clear();
            self.own.clear();
        }
        self.settled(before);
        if self.session.in_flight().is_none() {
            let kept = kept(&old, &step);
            let shown = self.session.view.to_string();
            for char in mine.iter().filter(|char| old.contains(**char)) {
                assert!(
                    kept.contains(char) || !shown.contains(*char),
                    "own text stays"
                );
            }
            self.renewed.clear();
        }
        self.note("snapshot");
        self.check();
    }

    // Other writers.

    fn other_writer(&mut self, a: u16, b: u16) {
        if let Some(op) = self.make_foreign(a, b) {
            let mut version = self.head().clone();
            version.insert(op);
            self.commits.push(version);
        }
    }

    /// An op of someone who may not have seen the latest commits.
    fn make_foreign(&mut self, a: u16, b: u16) -> Option<OpId> {
        let behind = usize::from(a >> 8) % 4;
        let past = self.commits[self.commits.len().saturating_sub(1 + behind)].clone();
        let len = self.ledger.visible(&past).len() as u32;
        let at = u32::from(b) * (len + 1) / 65536;
        let kind = match a % 8 {
            0..=3 => Kind::Insert {
                at,
                text: self.fresh(1 + u32::from(a >> 4) % 3, b),
            },
            4 | 5 => {
                let len = (len - at).min(1 + u32::from(a >> 4) % 4);
                (len > 0).then_some(Kind::Delete { at, len })?
            }
            6 => {
                // The user, on another device.
                let step = *pick(&self.steps, b).filter(|step| **step > 0)?;
                let mut ops = self.ledger.ops_of(USER, step);
                ops.next()
                    .filter(|op| past.contains(op))
                    .map(|_| Kind::Undo { author: USER, step })?
            }
            _ => Kind::Undo {
                author: 2,
                step: past.len() as u64 / 2,
            },
        };
        let op = self.next_op();
        let author = if a % 8 == 6 { USER } else { 2 };
        let step = 1000 * u64::from(author == USER) + past.len() as u64 / 2;
        self.ledger.add(op, author, step, &past, kind);
        Some(op)
    }

    fn foreign(&mut self, author: u8, kind: Kind, past: &Version) {
        let op = self.next_op();
        self.ledger.add(op, author, 0, past, kind);
        let mut version = self.head().clone();
        version.insert(op);
        self.commits.push(version);
    }

    // What must hold.

    /// After every event.
    fn check(&self) {
        self.session.check();
        assert_eq!(self.queued.len(), self.session.queued());
        let view = self.session.view.to_string();
        let base = self
            .ledger
            .text(&self.commits[self.session.revision as usize]);
        assert_eq!(
            self.session.base().to_string(),
            base,
            "the base is the host's"
        );
        let gone: BTreeSet<char> = self
            .queued
            .iter()
            .flatten()
            .chain(&self.flight)
            .copied()
            .collect();
        let host: String = base.chars().filter(|char| !gone.contains(char)).collect();
        let shown: String = view.chars().filter(|char| base.contains(*char)).collect();
        assert_eq!(shown, host, "the host's text without what the user deleted");
        let mut pending = view.chars().filter(|char| !base.contains(*char));
        assert!(pending.all(|char| self.typed.contains(&char)));
    }

    /// Claims 1 and 3 for one step.
    fn check_step(&self, old: &str, selection: Selection, step: &Changes, before: usize) {
        let kept = kept(old, step);
        let new = self.session.view.to_string();
        for char in new.chars().filter(|char| old.contains(*char)) {
            let mut versions = self.taken_in(before);
            let blinked = versions
                .any(|commit| self.is_in(commit, char) && !self.values(commit).contains(&char));
            assert!(
                kept.contains(&char) || blinked || self.renewed.contains(&char),
                "{char} was moved"
            );
        }
        if selection.is_empty() {
            let caret = self.session.selection.head;
            assert!(self.session.selection.is_empty());
            let left = self.session.view.prev_grapheme(caret);
            for char in &kept {
                let was = index(old, *char) < selection.head.0;
                let is = index(&new, *char);
                if was {
                    assert!(is < caret.0, "{char} was before the caret");
                } else {
                    assert!(is >= left.0, "{char} was behind the caret");
                }
            }
        }
    }

    /// Lets everything arrive, and compares the ends.
    pub fn finish(&mut self) {
        while !self.session.is_idle() || (self.session.head as usize) < self.commits.len() - 1 {
            self.submit();
            self.deliver(9);
            self.host(3, 1);
            self.answer(1);
        }
        assert_eq!(self.session.view.to_string(), self.ledger.text(self.head()));

        // Every scalar the user typed is in the ledger once, or in a draft, or
        // was deleted before it was sent.
        let stored = self.ledger.order().iter().map(|id| self.ledger.value(*id));
        let mut count = BTreeMap::<char, u32>::new();
        stored.for_each(|char| *count.entry(char).or_default() += 1);
        assert!(
            count.values().all(|count| *count == 1),
            "nothing is doubled"
        );
        let drafts: String = self
            .session
            .drafts
            .iter()
            .flat_map(|draft| draft.changes.splices())
            .map(|splice| splice.text)
            .collect();
        for char in &self.typed {
            let safe = count.contains_key(char) || drafts.contains(*char);
            assert!(safe || self.given_up.contains(char), "{char} is lost");
        }
    }
}

fn pick(all: &[u64], draw: u16) -> Option<&u64> {
    all.get(usize::from(draw).checked_rem(all.len())?)
}

fn index(text: &str, char: char) -> u32 {
    text.chars().position(|other| other == char).unwrap() as u32
}

fn char_at(text: &str, at: Pos) -> char {
    text.chars().nth(at.0 as usize).unwrap()
}

/// The characters of the old text that the step leaves where they are.
fn kept(old: &str, step: &Changes) -> BTreeSet<char> {
    let mut kept: BTreeSet<char> = BTreeSet::new();
    let mut chars = old.chars();
    let mut at = 0;
    for hunk in step.hunks() {
        kept.extend(chars.by_ref().take((hunk.at.0 - at) as usize));
        chars.by_ref().take(hunk.deleted as usize).for_each(drop);
        at = hunk.at.0 + hunk.deleted;
    }
    kept.extend(chars);
    kept
}
