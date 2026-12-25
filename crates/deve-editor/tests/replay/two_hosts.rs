//! Two hosts in memory get one input stream. One takes every write, the other
//! refuses one (ADR 0026, "Consequences", proof 1). A host that only ever says
//! yes would prove nothing.

use crate::session::{Life, Session, Submission};
use deve_editor::{
    Action, Answer, Builder, Changes, Code, Confirmed, Editor, Half, HostEvent, Name, NameRun,
    Names, Pos, Revision, RunId, Selection, Swap, Then,
};

/// Input as a shell would send it.
#[derive(Clone, Copy, Debug)]
enum Input {
    Type(&'static str),
    /// Selects from the first position to the second.
    Select(u32, u32),
    Backspace,
    /// The user stops typing, so the batch may leave.
    Pause,
    /// Another writer inserts text at a position of the host's text.
    Other(u32, &'static str),
    /// Another program writes the file. All that the host sees is its text.
    File(&'static str),
    /// The host answers what it has.
    Answer,
    /// It sends its whole text, unasked.
    Snapshot,
}

/// A host that is not Deve: it keeps one text and numbers its versions. It
/// takes an edit only against its latest text.
///
/// What it does for the names: what comes with one version has the version for
/// its name. The crate's own type keeps them beside the text.
#[derive(Clone)]
pub struct Memory {
    pub file: Confirmed,
    pub revision: u64,
    /// The write that it refuses, counted from 1.
    refuses: Option<u32>,
    writes: u32,
}

/// The name of a scalar that came with a version. A host that lives longer than
/// one process adds a number that it draws at its start, so that a version that
/// is counted again after a restore is not the same name.
fn name(revision: u64, offset: u32) -> Name {
    let mut run = [0; 32];
    run[..8].copy_from_slice(&revision.to_le_bytes());
    let run = RunId(run);
    Name { run, offset }
}

impl Memory {
    pub fn new(text: &str, refuses: Option<u32>) -> Self {
        let len = text.chars().count() as u32;
        let names = Names::new([NameRun::new(name(0, 0), len).unwrap()]);
        Self {
            file: Confirmed::new(text.try_into().unwrap(), names.unwrap()).unwrap(),
            revision: 0,
            refuses,
            writes: 0,
        }
    }

    pub fn text(&self) -> String {
        self.file.text().to_string()
    }

    pub fn write(&mut self, submission: &Submission) -> HostEvent {
        let edit = submission.edit;
        let code = Code::from("no");
        let refused = |then| HostEvent::Refused { edit, code, then };
        let Action::Splices(splices) = &submission.action else {
            return refused(Then::Draft);
        };
        if submission.base != Revision(self.revision) {
            return refused(Then::Again);
        }
        self.writes += 1;
        if self.refuses == Some(self.writes) {
            return refused(Then::Draft);
        }
        let mut report = Builder::new(self.file.text().len());
        let lens = splices.iter().map(|splice| splice.text.chars().count());
        let mut own: usize = lens.sum();
        let all = own;
        for splice in splices.iter().rev() {
            own -= splice.text.chars().count();
            let name = name(self.revision + 1, own as u32);
            report.delete(splice.at, splice.len).unwrap();
            report.insert(splice.at, &splice.text, name).unwrap();
        }
        let names = NameRun::new(name(self.revision + 1, 0), all as u32);
        let answer = Answer {
            edit,
            names: vec![names.unwrap()],
            place: None,
        };
        self.commit(report.finish().unwrap(), Some(answer))
    }

    pub fn other(&mut self, at: u32, text: &str) -> HostEvent {
        let mut report = Builder::new(self.file.text().len());
        let name = name(self.revision + 1, 0);
        report.insert(Pos(at), text, name).unwrap();
        self.commit(report.finish().unwrap(), None)
    }

    /// A plain text does not say what stayed. So the host decides: what is
    /// equal at both ends.
    pub fn file(&mut self, new: &str) -> HostEvent {
        let old: Vec<char> = self.file.text().to_string().chars().collect();
        let new: Vec<char> = new.chars().collect();
        let equal = |(a, b): &(&char, &char)| a == b;
        let head = old.iter().zip(&new).take_while(equal).count();
        let ends = old[head..].iter().rev().zip(new[head..].iter().rev());
        let tail = ends.take_while(equal).count();
        let come: String = new[head..new.len() - tail].iter().collect();
        let mut report = Builder::new(old.len() as u32);
        let (at, gone) = (Pos(head as u32), old.len() - head - tail);
        report.delete(at, gone as u32).unwrap();
        let name = name(self.revision + 1, 0);
        report.insert(at, &come, name).unwrap();
        self.commit(report.finish().unwrap(), None)
    }

    fn commit(&mut self, changes: Changes, answer: Option<Answer>) -> HostEvent {
        let nothing = Changes::identity(self.file.text().len());
        self.file.take(&nothing, &[], &changes).unwrap();
        self.revision += 1;
        HostEvent::Changed {
            from: Revision(self.revision - 1),
            to: Revision(self.revision),
            changes,
            answer,
        }
    }
}

struct Run {
    session: Session,
    host: Memory,
    sent: Option<Submission>,
    /// The view after every input.
    views: Vec<String>,
}

impl Run {
    fn new(text: &str, refuses: Option<u32>) -> Self {
        let host = Memory::new(text, refuses);
        Self {
            session: Session::open(&host.file, 0),
            host,
            sent: None,
            views: Vec::new(),
        }
    }

    fn input(&mut self, input: Input) {
        match input {
            Input::Type(text) => {
                self.session.replace(text, true);
            }
            Input::Select(anchor, head) => {
                self.session.select(Selection {
                    anchor: Pos(anchor),
                    head: Pos(head),
                });
            }
            Input::Backspace => {
                let head = self.session.editor.selection().head;
                let from = self.session.editor.view().prev_grapheme(head);
                let delete = |editor: &mut Editor, now| editor.delete(now, from, head);
                self.session.call(delete).unwrap();
            }
            Input::Pause => self.session.call(Editor::end_step),
            Input::Other(at, text) => {
                let event = self.host.other(at, text);
                self.session.take(event);
            }
            Input::File(text) => {
                let event = self.host.file(text);
                self.session.take(event);
            }
            Input::Answer => self.answer(),
            Input::Snapshot => {
                let file = &self.host.file;
                self.session.take(HostEvent::Snapshot {
                    revision: Revision(self.host.revision),
                    text: file.text().clone(),
                    names: file.names().clone(),
                    answer: None,
                });
            }
        }
        self.session.check();
        if let Some(submission) = self.session.sent.pop_front() {
            assert!(self.sent.replace(submission).is_none(), "one in flight");
        }
        self.views.push(self.session.view());
    }

    fn answer(&mut self) {
        if let Some(submission) = self.sent.take() {
            let event = self.host.write(&submission);
            self.session.take(event);
        }
    }

    fn all(mut self, stream: &[Input]) -> Self {
        for input in stream {
            self.input(*input);
        }
        while self.session.life() != Life::Idle {
            self.input(Input::Pause);
            self.input(Input::Answer);
        }
        self
    }
}

const STREAM: &[Input] = &[
    Input::Select(5, 5),
    Input::Type("，世"),
    Input::Type("界"),
    Input::Pause,
    Input::Answer,
    // The second write: a word is replaced, and typing goes on.
    Input::Select(0, 5),
    Input::Type("Hi"),
    Input::Pause,
    Input::Type("!"),
    Input::Answer,
    // The third write waits while someone else inserts, so it is stale first.
    Input::Select(0, 0),
    Input::Type("e\u{301}"),
    Input::Backspace,
    Input::Type("«"),
    Input::Pause,
    Input::Other(0, "# "),
    Input::Answer,
];

#[test]
fn both_hosts_replay_one_stream() {
    let takes = Run::new("Hello", None).all(STREAM);
    let refuses = Run::new("Hello", Some(2)).all(STREAM);

    assert_eq!(takes.host.text(), "«# Hi!，世界");
    assert_eq!(takes.session.view(), takes.host.text());
    assert!(takes.session.drafts().is_empty());

    // The refused replacement is out of the text, with what was typed behind
    // it, and not lost.
    assert_eq!(refuses.host.text(), "«# Hello，世界");
    assert_eq!(refuses.session.view(), refuses.host.text());
    let [draft] = refuses.session.drafts() else {
        panic!("one draft");
    };
    assert!(draft.perhaps().is_none());
    let (gone, come) = ("Hello".into(), "Hi!".into());
    assert_eq!(*draft.rest().unwrap().words(), [Swap { gone, come }]);

    // Until the refusal, the screens are the same.
    let refusal = STREAM.iter().take(9).count();
    assert_eq!(takes.views[..refusal], refuses.views[..refusal]);
    assert_ne!(takes.views[refusal], refuses.views[refusal]);
}

#[test]
fn a_replay_gives_the_same_screens() {
    for refuses in [None, Some(1), Some(2), Some(3)] {
        let first = Run::new("Hello", refuses).all(STREAM);
        let second = Run::new("Hello", refuses).all(STREAM);
        assert_eq!(first.views, second.views);
        assert_eq!(first.session.view(), first.host.text());
        assert_eq!(first.session.drafts().len(), usize::from(refuses.is_some()));
    }
}

#[test]
fn a_draft_goes_back_where_it_was() {
    let mut run = Run::new("Hello", Some(2)).all(STREAM);
    run.session.put_back(0, Half::Rest);
    let run = run.all(&[]);
    assert_eq!(run.host.text(), "«# Hi!，世界");
    assert!(run.session.drafts().is_empty());
}

/// What an application with a plain text gets. Another program changes the
/// file while the user types and has text selected.
#[test]
fn a_host_with_a_plain_text() {
    let mut run = Run::new("one two three", None);
    let before = [
        Input::Select(4, 7),
        Input::Type("2"),
        Input::Pause,
        Input::Type("!"),
        Input::File("One two three"),
        Input::Answer,
        Input::Snapshot,
    ];
    before.into_iter().for_each(|input| run.input(input));
    assert_eq!(run.session.view(), "One 2! three");
    // Now the ends differ, so this host says that every character is new. The
    // edit has lost its place, and nothing that the user typed.
    run.input(Input::File("A one, two and three."));
    let run = run.all(&[]);
    assert_eq!(run.host.text(), "2!A one, two and three.");
}
