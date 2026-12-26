//! What a crash loses, and what it leaves uncertain. The client dies at every
//! moment, and a new session starts from its disk. A write to the disk takes
//! time, and a request can still be on its way when the client dies.

use crate::session::{BACKUP_AFTER, Session, Submission};
use crate::two_hosts::Memory;
use deve_editor::{Code, Draft, EditId, Editor, Half, HostEvent, Kept, Pos, Request, Swap, Then};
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
type File = Vec<Entry>;

#[derive(Clone, Debug)]
struct Entry {
    kept: Kept,
    id: Option<RequestId>,
    /// The digest of the request. There is none before it was sent.
    digest: bool,
}

/// The host with its document and its records.
#[derive(Clone)]
struct Host {
    memory: Memory,
    /// What it has of a request: whether it did it.
    records: BTreeMap<RequestId, bool>,
    wire: VecDeque<(u64, RequestId, Submission)>,
}

impl Host {
    /// Everything sent until `then` arrives. Returns the answers.
    fn arrive(&mut self, then: u64) -> Vec<(u64, HostEvent)> {
        let mut answers = Vec::new();
        while self.wire.front().is_some_and(|next| next.0 <= then) {
            let (at, id, submission) = self.wire.pop_front().unwrap();
            let event = self.memory.write(&submission);
            let done = matches!(event, HostEvent::Changed { .. });
            self.records.insert(id, done);
            answers.push((at, event));
        }
        answers
    }
}

/// The client's adapter with its disk, and the host.
struct World {
    setting: Setting,
    session: Session,
    now: u64,
    /// The request of each edit, in the client's memory.
    ids: BTreeMap<EditId, RequestId>,
    last_id: RequestId,
    /// When a request was sent.
    sent: BTreeMap<RequestId, u64>,
    /// Every letter that was ever sent.
    out: BTreeSet<char>,
    /// What the editor asks for, in its order.
    line: VecDeque<Request>,
    /// The write that goes on, and when it is done.
    writing: Option<(u64, File)>,
    disk: File,
    answers: VecDeque<(u64, HostEvent)>,
    host: Host,
    /// When the user typed what. No letter comes twice.
    typed: BTreeMap<char, u64>,
    /// How many texts have the mark since the last crash, and were never sent.
    vague: usize,
}

impl World {
    fn new(setting: Setting) -> Self {
        let memory = Memory::new("", setting.refuses);
        Self {
            setting,
            session: Session::open(&memory.file, 0),
            now: 0,
            ids: BTreeMap::new(),
            last_id: 0,
            sent: BTreeMap::new(),
            out: BTreeSet::new(),
            line: VecDeque::new(),
            writing: None,
            disk: File::new(),
            answers: VecDeque::new(),
            host: Host {
                memory,
                records: BTreeMap::new(),
                wire: VecDeque::new(),
            },
            typed: BTreeMap::new(),
            vague: 0,
        }
    }

    /// One tick: the user types nearly always, and closes a batch in five.
    fn step(&mut self) {
        self.now += 1;
        self.session.tick(self.now);
        let answers = self.host.arrive(self.now).into_iter();
        if let Some(back) = self.setting.back {
            self.answers
                .extend(answers.map(|(at, event)| (at + back, event)));
        }
        while self.answers.front().is_some_and(|next| next.0 <= self.now) {
            let (_, event) = self.answers.pop_front().unwrap();
            self.session.take(event);
        }
        if self.now.is_multiple_of(5) {
            self.session.call(Editor::end_step);
        } else {
            self.write(self.now % 5 != 1);
        }
        if self.now.is_multiple_of(13) {
            self.use_drafts();
        }
        if self.setting.back.is_none() && self.now.is_multiple_of(37) {
            self.session.give_up();
        }
        self.session.check();
        self.work();
    }

    fn write(&mut self, same_step: bool) {
        let letter = char::from_u32(0x4e00 + self.typed.len() as u32).unwrap();
        self.write_letter(letter, same_step);
    }

    fn write_letter(&mut self, letter: char, same_step: bool) {
        self.typed.insert(letter, self.now);
        self.session.replace(&letter.to_string(), same_step);
    }

    /// The user puts back what surely is not in the document. For the other
    /// text they look first, and nothing of it is on its way.
    fn use_drafts(&mut self) {
        let is_out = |words: &[Swap]| {
            let wire = self.host.wire.iter().map(|sent| format!("{:?}", sent.2));
            let there = self.host.memory.text() + &wire.collect::<String>();
            let mut letters = words.iter().flat_map(|swap| swap.come.chars());
            letters.any(|letter| there.contains(letter))
        };
        let drafts = self.session.drafts().iter().enumerate();
        let part = drafts.fold(None, |found, (index, draft): (_, &Draft)| {
            let perhaps = draft.perhaps();
            let perhaps = perhaps.filter(|part| !is_out(part.words()));
            let rest = draft.rest().map(|_| (index, Half::Rest));
            found.or(perhaps.map(|_| (index, Half::Perhaps))).or(rest)
        });
        let sure = |kept: &Kept| !kept.perhaps || !is_out(&kept.words);
        let earlier = self.session.editor.earlier().iter().position(sure);
        if let Some((draft, half)) = part {
            self.session.put_back(draft, half);
        }
        if let Some(earlier) = earlier {
            self.session.put_in(earlier);
        }
    }

    fn id(&mut self, edit: EditId) -> RequestId {
        *self.ids.entry(edit).or_insert_with(|| {
            self.last_id += 1;
            self.last_id
        })
    }

    /// The adapter. A submission waits for the backups before it. A backup
    /// waits only for the write that goes on, never for a submission. Of the
    /// backups that wait it writes only the newest, at the place of the first.
    fn work(&mut self) {
        self.line.extend(self.session.requests.drain(..));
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
                    let entries = kept.into_iter();
                    let file = entries.map(|kept| {
                        let id = kept.edit.map(|edit| self.id(edit));
                        let digest = id.is_some_and(|id| self.sent.contains_key(&id));
                        Entry { kept, id, digest }
                    });
                    let file = file.collect();
                    self.writing = Some((self.now + self.setting.write, file));
                }
                Some(Request::Submit { .. }) => {
                    let submission = self.session.sent.pop_front().unwrap();
                    let id = self.id(submission.edit);
                    self.sent.insert(id, self.now);
                    let letters = format!("{:?}", submission.action);
                    self.out.extend(letters.chars());
                    let at = self.now + self.setting.there;
                    self.host.wire.push_back((at, id, submission));
                }
                Some(_) => {}
                None if self.lacks_digest() => {
                    let mut file = self.disk.clone();
                    for entry in &mut file {
                        let id = entry.id.as_ref();
                        entry.digest = id.is_some_and(|id| self.sent.contains_key(id));
                    }
                    self.writing = Some((self.now + self.setting.write, file));
                }
                None => return,
            }
        }
    }

    /// The editor asks for no backup, and the last one does not say that a
    /// request of it was sent.
    fn lacks_digest(&self) -> bool {
        let mut entries = self.disk.iter().filter(|entry| !entry.digest);
        entries.any(|entry| {
            let sent = entry.id.and_then(|id| self.sent.get(&id));
            sent.is_some_and(|sent| self.now - sent >= BACKUP_AFTER)
        })
    }

    /// The client starts again and asks the host about each entry. Without its
    /// digest it asks with any other: then the host says only whether it has a
    /// record.
    fn ask(&self, host: &Host) -> Vec<Kept> {
        let mut unknown = false;
        let entries = self.disk.iter().filter_map(|entry| {
            let mut kept = entry.kept.clone();
            kept.edit = None;
            let Some(id) = entry.id else {
                return Some(kept);
            };
            match (host.records.get(&id), entry.digest) {
                (Some(true), true) => return None,
                (Some(false), true) => {}
                (Some(_), false) => kept.perhaps = true,
                (None, digest) => {
                    // It can still be on its way. One edit goes out at a time,
                    // so no edit behind it was sent.
                    kept.perhaps |= digest || !unknown;
                    unknown = true;
                }
            }
            Some(kept)
        });
        entries.collect()
    }

    /// The client is killed now. What the user gets back, and the host after
    /// everything arrived that still does.
    fn kill(&self) -> (Vec<Kept>, Host) {
        let kept = self.ask(&self.host);
        let mut host = self.host.clone();
        if self.setting.arrives {
            host.arrive(u64::MAX);
            // Nor may it do harm if the host answers only then.
            self.check(&self.ask(&host), &host);
        }
        host.wire.clear();
        (kept, host)
    }

    /// The client dies, and starts again. Returns how many edits came only
    /// after that.
    fn crash(&mut self) -> usize {
        let (earlier, host) = self.kill();
        let left = self.check(&earlier, &host);
        self.typed.retain(|letter, _| left.contains(letter));
        let late = host.records.len() - self.host.records.len();
        let unsent = |kept: &&Kept| {
            let mut letters = kept.words.iter().flat_map(|swap| swap.come.chars());
            kept.perhaps && !letters.any(|letter| self.out.contains(&letter))
        };
        self.vague = earlier.iter().filter(unsent).count();
        self.host = host;
        // The new file is there before the new session begins.
        let entries = earlier.iter().cloned();
        let entries = entries.map(|kept| Entry {
            kept,
            id: None,
            digest: false,
        });
        self.disk = entries.collect();
        let file = self.host.memory.file.clone();
        let revision = self.host.memory.revision;
        self.session = Session::resume(&file, revision, earlier, self.now);
        self.ids.clear();
        self.line.clear();
        self.answers.clear();
        self.writing = None;
        late
    }

    /// Nothing is lost but the last moment, nothing is offered twice, and what
    /// is offered without a mark is not in the document. Returns what is left.
    fn check(&self, kept: &[Kept], host: &Host) -> BTreeSet<char> {
        let what = format!("{:?} at {}: {kept:?}", self.setting, self.now);
        let text = host.memory.text();
        let mut there: BTreeSet<_> = text.chars().collect();
        assert_eq!(there.len(), text.chars().count(), "twice in {text}: {what}");
        let mut saved = BTreeSet::new();
        let mut unsent = 0;
        for kept in kept {
            let letters = kept.words.iter().flat_map(|swap| swap.come.chars());
            let letters: Vec<_> = letters.collect();
            for letter in &letters {
                let is_in = there.contains(letter);
                assert!(kept.perhaps || !is_in, "{letter} is in {text}: {what}");
                assert!(saved.insert(*letter), "{letter} twice: {what}");
            }
            let was_out = letters.iter().any(|letter| self.out.contains(letter));
            unsent += usize::from(kept.perhaps && !was_out);
        }
        // The host cannot tell the first one that it does not know from one
        // that is still on its way.
        let vague = unsent <= self.vague + 1;
        assert!(vague, "marked and never sent: {unsent} in {what}");
        there.extend(saved);
        // A write can wait for the one before it.
        let late = BACKUP_AFTER + 2 * self.setting.write;
        for (letter, typed) in &self.typed {
            let lost = !there.contains(letter) && self.now >= typed + late;
            assert!(!lost, "{letter} is lost: {what}");
        }
        there
    }

    /// The host has done these requests for a while, and the disk does not say
    /// that they were sent.
    fn check_digests(&self) {
        let late = BACKUP_AFTER + 2 * self.setting.write;
        for entry in self.disk.iter().filter(|entry| !entry.digest) {
            let sent = entry.id.and_then(|id| self.sent.get(&id));
            let old = sent.is_some_and(|sent| self.now >= sent + late);
            assert!(!old, "{:?} at {}: {entry:?}", self.setting, self.now);
        }
    }
}

#[test]
fn a_crash_loses_only_the_last_moment() {
    let (mut late, mut vague, mut crashes) = (0, 0, 0);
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
                    for first in 0..70 {
                        let mut world = World::new(setting);
                        (0..first).for_each(|_| world.step());
                        late += world.crash();
                        vague += world.vague;
                        crashes += 1;
                        // The second session can die at every moment as well.
                        for _ in 0..70 {
                            world.step();
                            let (kept, host) = world.kill();
                            world.check(&kept, &host);
                            world.check_digests();
                        }
                    }
                }
            }
        }
    }
    assert!(late > 100, "edits that came after the crash: {late}");
    println!("{vague} of {crashes} crashes left an unsent text marked");
}

/// A text without an answer is put back, and its new edit is refused. The first
/// one is still on its way, so the text may still be there after a crash
/// (third review, B9).
#[test]
fn a_mark_survives_a_refusal_and_a_crash() {
    for (put_back_again, write) in [(false, 0), (true, 0), (true, 8)] {
        let mut world = World::new(Setting {
            write,
            there: 1000,
            back: Some(1),
            refuses: None,
            arrives: true,
        });
        world.write(false);
        world.session.call(Editor::end_step);
        world.session.give_up();
        world.session.put_back(0, Half::Perhaps);
        let edit = world.session.in_flight().unwrap();
        let (code, then) = (Code::from("no"), Then::Draft);
        let refused = HostEvent::Refused { edit, code, then };
        world.session.take(refused);
        if put_back_again {
            world.session.put_back(0, Half::Perhaps);
        }
        world.work();
        world.now += 2 * write;
        world.work();
        // The second one was refused, so it does not arrive.
        world.host.wire.truncate(1);
        let (kept, host) = world.kill();
        assert_eq!(host.memory.text().chars().count(), 1);
        assert_eq!(kept.len(), 1);
        world.check(&kept, &host);
    }
}

/// Three texts of an earlier session. While one write goes on, the first is
/// given up and the second put in. So one file has both before either was sent,
/// and the newer one stands first. Then both go out, and arrive after the crash
/// (code review of `E1`, B1).
#[test]
fn a_text_that_was_given_up_keeps_its_mark_behind_a_newer_one() {
    let mut world = World::new(Setting {
        write: 8,
        there: 1000,
        back: None,
        refuses: None,
        arrives: true,
    });
    let earlier = ["一", "二", "三"].map(|text| Kept {
        edit: None,
        perhaps: false,
        words: vec![Swap {
            gone: String::new(),
            come: text.into(),
        }],
    });
    let file = world.host.memory.file.clone();
    world.session = Session::resume(&file, 0, earlier.into(), 0);
    let discard = |editor: &mut Editor, now| editor.discard_earlier(now, 2);
    world.session.call(discard).unwrap();
    world.work();
    world.session.put_in(0);
    world.session.give_up();
    world.session.put_in(0);
    world.work();
    // The client can die at every moment, and what it sent arrives then.
    for _ in 0..3 * 8 {
        let (kept, host) = world.kill();
        world.check(&kept, &host);
        world.now += 1;
        world.session.tick(world.now);
        world.work();
    }
    assert_eq!(world.host.wire.len(), 2, "both are on their way");
    assert!(world.disk.iter().all(|entry| !entry.digest));
    let (kept, host) = world.kill();
    // This host takes no edit on an old text, so only the older one is there.
    assert_eq!(host.memory.text(), "一");
    assert_eq!(kept.len(), 2);
    world.check(&kept, &host);
}

/// Three edits are in the file: one in flight, a deletion, and a text. With the
/// answer comes that somebody else has done the deletion, so the text leaves
/// next. The host never hears of the deletion: if the file still had it, it
/// would be the first one that is unknown, and take the mark from the text.
#[test]
fn a_deletion_that_others_did_takes_no_mark_from_the_text_behind_it() {
    // The answer comes with all three in the file, or before the first write.
    // The text arrives after the crash, or it never does.
    for (wait, entries) in [(BACKUP_AFTER + 8, 3), (0, 0)] {
        for arrives in [true, false] {
            answer_that_brings_a_deletion(wait, entries, arrives, |_| ());
            #[cfg(feature = "layout")]
            answer_that_brings_a_deletion(wait, entries, arrives, press);
        }
    }
}

/// The user presses, and does not let go.
#[cfg(feature = "layout")]
fn press(session: &mut Session) {
    use crate::pane::Pane;
    use deve_editor::Pointer::Press;
    let mut pane = Pane::new(&mut session.editor, deve_render::Mode::Source);
    let stamp = pane.update(&mut session.editor);
    let point = deve_render::Point::new(0.0, 0.0).unwrap();
    let act = |editor: &mut Editor, now| editor.pointer(now, &pane.view, &stamp, point, Press);
    session.call(act).unwrap();
    session.held_back = true;
}

fn answer_that_brings_a_deletion(
    wait: u64,
    entries: usize,
    arrives: bool,
    before: fn(&mut Session),
) {
    let mut world = World::new(Setting {
        write: 8,
        there: 1000,
        back: None,
        refuses: None,
        arrives,
    });
    world.host.memory = Memory::new("甲", None);
    world.session = Session::open(&world.host.memory.file, 0);
    world.write_letter('一', false);
    world.session.call(Editor::end_step);
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(1), Pos(2));
    world.session.call(delete).unwrap();
    world.write_letter('二', false);
    world.session.call(Editor::end_step);
    before(&mut world.session);
    let pass = |world: &mut World, time| {
        for _ in 0..time {
            let (kept, host) = world.kill();
            world.check(&kept, &host);
            world.now += 1;
            world.session.tick(world.now);
            world.work();
        }
    };
    world.work();
    pass(&mut world, wait);
    assert_eq!(world.disk.len(), entries);

    // The host tells of both in one report.
    let (_, id, submission) = world.host.wire.pop_front().unwrap();
    let mine = world.host.memory.write(&submission);
    world.host.records.insert(id, true);
    let theirs = world.host.memory.file("一");
    let (
        HostEvent::Changed {
            from,
            changes: first,
            answer,
            ..
        },
        HostEvent::Changed { to, changes, .. },
    ) = (mine, theirs)
    else {
        panic!("this host takes both")
    };
    let changes = first.then(&changes).unwrap();
    world.session.take(HostEvent::Changed {
        from,
        to,
        changes,
        answer,
    });
    // At once, and in this order. A later write would leave a moment in which
    // the text is out and the file does not say so.
    let asked = &world.session.requests;
    let in_order = matches!(
        &asked[..],
        [Request::Backup(kept), Request::Submit { edit, .. }]
            if matches!(&kept[..], [text] if text.edit == Some(*edit))
    );
    assert!(in_order, "{asked:?}");
    world.work();
    pass(&mut world, 3 * 8);
    assert_eq!(world.host.wire.len(), 1, "only the text went out");
    let (kept, host) = world.kill();
    assert_eq!(host.memory.text(), if arrives { "一二" } else { "一" });
    let text = Kept {
        edit: None,
        perhaps: true,
        words: vec![Swap {
            gone: String::new(),
            come: "二".into(),
        }],
    };
    assert_eq!(kept, [text]);
}
