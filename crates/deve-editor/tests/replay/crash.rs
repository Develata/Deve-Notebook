//! What a crash loses. The client dies at every moment, and a new session
//! starts from its disk. A write to the disk takes time.

use crate::session::{BACKUP_AFTER, Event, Kept, Request, Session, Submission};
use crate::two_hosts::Memory;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A number that no other request ever has.
type RequestId = u64;

/// How the world around the editor behaves.
#[derive(Clone, Copy, Debug)]
struct Setting {
    /// How long one write to the disk takes.
    write: u64,
    /// How long an edit takes to the host.
    there: u64,
    /// How long its answer takes. None if it never comes.
    back: Option<u64>,
    /// The edit that the host refuses.
    refuses: Option<u32>,
    /// Whether an edit still arrives after the client died.
    arrives: bool,
}

/// A backup, as the adapter writes it.
type File = Vec<(Kept, Option<RequestId>)>;

/// The client's adapter with its disk, and the host with its document.
struct World {
    setting: Setting,
    session: Session,
    now: u64,
    /// The request of each edit, in the client's memory.
    ids: BTreeMap<u64, RequestId>,
    last_id: RequestId,
    /// What the editor asks for, in its order.
    line: VecDeque<Request>,
    /// The write that goes on, and when it is done.
    writing: Option<(u64, File)>,
    disk: File,
    wire: VecDeque<(u64, RequestId, Submission)>,
    answers: VecDeque<(u64, Event)>,
    host: Memory,
    /// The requests in the document.
    done: BTreeSet<RequestId>,
    /// When the user typed what. No letter comes twice.
    typed: BTreeMap<char, u64>,
}

impl World {
    fn new(setting: Setting) -> Self {
        let host = Memory::new("", setting.refuses);
        Self {
            setting,
            session: Session::open(host.file.clone(), 0),
            now: 0,
            ids: BTreeMap::new(),
            last_id: 0,
            line: VecDeque::new(),
            writing: None,
            disk: File::new(),
            wire: VecDeque::new(),
            answers: VecDeque::new(),
            host,
            done: BTreeSet::new(),
            typed: BTreeMap::new(),
        }
    }

    /// One tick: the user types nearly always, and closes a batch in five.
    fn step(&mut self) {
        self.now += 1;
        self.arrive(self.now);
        while self.answers.front().is_some_and(|next| next.0 <= self.now) {
            let (_, event) = self.answers.pop_front().unwrap();
            self.session.take(event);
        }
        if self.now.is_multiple_of(5) {
            self.session.submit();
        } else {
            let letter = char::from_u32(0x4e00 + self.now as u32).unwrap();
            self.typed.insert(letter, self.now);
            self.session.replace(&letter.to_string(), self.now % 5 != 1);
        }
        if self.now.is_multiple_of(13) {
            self.use_drafts();
        }
        if self.setting.back.is_none() && self.now.is_multiple_of(37) {
            self.session.abandon();
        }
        self.session.tick(self.now);
        self.session.check();
        self.line.extend(self.session.requests.drain(..));
        self.work();
    }

    /// The user puts back what surely is not in the document.
    fn use_drafts(&mut self) {
        if let Some(draft) = self.session.drafts.iter().position(|d| d.rest.is_some()) {
            self.session.put_back(draft, false);
        }
        let sure = |kept: &Kept| kept.edit.is_none() || !self.setting.arrives;
        if let Some(earlier) = self.session.earlier.iter().position(sure) {
            self.session.put_in(earlier);
        }
    }

    fn id(&mut self, edit: u64) -> RequestId {
        *self.ids.entry(edit).or_insert_with(|| {
            self.last_id += 1;
            self.last_id
        })
    }

    /// The adapter does one thing after the other. Of the backups that wait it
    /// writes only the newest, at the place of the first.
    fn work(&mut self) {
        loop {
            match self.writing.take() {
                Some((done, file)) if done <= self.now => self.disk = file,
                Some(more) => return self.writing = Some(more),
                None => {}
            }
            match self.line.pop_front() {
                Some(Request::Backup(mut kept)) => {
                    self.line.retain_mut(|request| match request {
                        Request::Backup(newer) => {
                            kept = std::mem::take(newer);
                            false
                        }
                        _ => true,
                    });
                    let ids = kept.into_iter();
                    let file = ids.map(|kept| {
                        let id = kept.edit.map(|edit| self.id(edit));
                        (kept, id)
                    });
                    let file = file.collect();
                    self.writing = Some((self.now + self.setting.write, file));
                }
                Some(Request::Submit(submission)) => {
                    let id = self.id(submission.edit);
                    let at = self.now + self.setting.there;
                    self.wire.push_back((at, id, submission));
                }
                Some(_) => {}
                None => return,
            }
        }
    }

    /// The host gets everything sent until `then`.
    fn arrive(&mut self, then: u64) {
        while self.wire.front().is_some_and(|next| next.0 <= then) {
            let (at, id, submission) = self.wire.pop_front().unwrap();
            let event = self.host.write(&submission);
            if matches!(event, Event::Changed { .. }) {
                self.done.insert(id);
            }
            if let Some(back) = self.setting.back {
                self.answers.push_back((at + back, event));
            }
        }
    }

    /// The client dies, and starts again. Returns how many edits came only
    /// after that.
    fn crash(&mut self) -> usize {
        let known = self.done.clone();
        match self.setting.arrives {
            true => self.arrive(u64::MAX),
            false => self.wire.clear(),
        }
        let left = self.check();
        self.typed.retain(|letter, _| left.contains(letter));
        self.disk
            .retain(|(_, id)| id.is_none_or(|id| !known.contains(&id)));
        let edits = self.disk.iter();
        self.ids = edits.filter_map(|(kept, id)| kept.edit.zip(*id)).collect();
        let earlier = self.disk.iter().map(|(kept, _)| kept.clone()).collect();
        self.session = Session::resume(self.host.file.clone(), self.host.revision, earlier);
        self.session.tick(self.now);
        self.line.clear();
        self.answers.clear();
        self.writing = None;
        self.done.len() - known.len()
    }

    /// Nothing is there twice, nothing is lost but the last moment, and the
    /// disk knows what is in the document. Returns what is left.
    fn check(&self) -> BTreeSet<char> {
        let setting = self.setting;
        let text = self.host.text();
        let mut there: BTreeSet<_> = text.chars().collect();
        assert_eq!(there.len(), text.chars().count(), "{setting:?}: {text}");
        let mut saved = BTreeSet::new();
        for (kept, id) in &self.disk {
            let is_in = id.is_some_and(|id| self.done.contains(&id));
            for letter in kept.words.iter().flat_map(|(_, come)| come.chars()) {
                let what = format!("{setting:?} at {}: {letter} in {kept:?}", self.now);
                assert_eq!(there.contains(&letter), is_in, "{what}");
                assert!(saved.insert(letter), "twice: {what}");
            }
        }
        there.extend(saved);
        // A write can wait for the one before it.
        let late = BACKUP_AFTER + 2 * setting.write;
        for (letter, typed) in &self.typed {
            let lost = !there.contains(letter) && self.now >= typed + late;
            assert!(!lost, "{setting:?} at {}: {letter} is lost", self.now);
        }
        there
    }
}

#[test]
fn a_crash_loses_only_the_last_moment() {
    let mut late = 0;
    let answers = [(0, Some(1)), (1, Some(30)), (30, Some(1)), (1, None)];
    for (there, back) in answers {
        for write in [0, 8] {
            for refuses in [None, Some(2)] {
                for arrives in [true, false] {
                    let setting = Setting {
                        write,
                        there,
                        back,
                        refuses,
                        arrives,
                    };
                    for first in (0..70).step_by(3) {
                        let mut world = World::new(setting);
                        (0..first).for_each(|_| world.step());
                        late += world.crash();
                        // The second session dies at every moment as well.
                        for _ in 0..70 {
                            world.step();
                            if !arrives {
                                world.check();
                            }
                        }
                        late += world.crash();
                    }
                }
            }
        }
    }
    assert!(late > 100, "edits that came after the crash: {late}");
}
