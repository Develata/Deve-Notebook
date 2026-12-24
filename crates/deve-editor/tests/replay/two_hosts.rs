//! Two hosts in memory get one input stream. One takes every write, the other
//! refuses one (ADR 0026, "Consequences", proof 1). A host that only ever says
//! yes would prove nothing.

use crate::session::{Action, Answer, Event, Session, Submission, Then};
use deve_editor::{Builder, Changes, Confirmed, Name, NameRun, Names, Pos, RunId, Selection, Text};

/// Input as a shell would send it.
#[derive(Clone, Copy, Debug)]
enum Input {
    Type(&'static str),
    /// Selects from the first position to the second.
    Select(u32, u32),
    Backspace,
    /// The batch is closed and may leave.
    Pause,
    /// Another writer inserts text at a position of the host's text.
    Other(u32, &'static str),
    /// The host answers what it has.
    Answer,
}

/// A host that is not Deve: it keeps one text and numbers its versions. It
/// takes an edit only against its latest text. What comes with one version has
/// the version for its name.
struct Memory {
    text: Text,
    revision: u64,
    /// The write that it refuses, counted from 1.
    refuses: Option<u32>,
    writes: u32,
}

/// The name of a scalar that came with a version.
fn name(revision: u64, offset: u32) -> Option<Name> {
    let mut run = [0; 16];
    run[..8].copy_from_slice(&revision.to_le_bytes());
    let run = RunId(run);
    Some(Name { run, offset })
}

impl Memory {
    fn write(&mut self, submission: &Submission) -> Event {
        let edit = submission.edit;
        let refused = |then| Event::Refused { edit, then };
        let Action::Edit(changes) = &submission.action else {
            return refused(Then::Draft);
        };
        if submission.base != self.revision {
            return refused(Then::Again);
        }
        self.writes += 1;
        if self.refuses == Some(self.writes) {
            return refused(Then::Draft);
        }
        let mut report = Builder::new(changes.len_before());
        let mut own: usize = changes
            .splices()
            .iter()
            .map(|splice| splice.text.chars().count())
            .sum();
        let all = own;
        for splice in changes.splices().iter().rev() {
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

    fn other(&mut self, at: u32, text: &str) -> Event {
        let mut report = Builder::new(self.text.len());
        let name = name(self.revision + 1, 0);
        report.insert(Pos(at), text, name).unwrap();
        self.commit(report.finish().unwrap(), None)
    }

    fn commit(&mut self, changes: Changes, answer: Option<Answer>) -> Event {
        self.text.apply(&changes).unwrap();
        self.revision += 1;
        Event::Changed {
            from: self.revision - 1,
            to: self.revision,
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
        let text = Text::try_from(text).unwrap();
        let names = Names::new([NameRun::new(name(0, 0), text.len()).unwrap()]);
        let confirmed = Confirmed::new(text.clone(), names.unwrap()).unwrap();
        Self {
            session: Session::open(confirmed, 0),
            host: Memory {
                text,
                revision: 0,
                refuses,
                writes: 0,
            },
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
                let head = self.session.selection.head;
                let anchor = self.session.view.prev_grapheme(head);
                self.session.select(Selection { anchor, head });
                self.session.replace("", false);
            }
            Input::Pause => {
                if let Some(submission) = self.session.submit() {
                    self.sent = Some(submission);
                }
            }
            Input::Other(at, text) => {
                let event = self.host.other(at, text);
                self.session.take(event);
            }
            Input::Answer => self.answer(),
        }
        self.session.check();
        self.views.push(self.session.view.to_string());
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
        while !self.session.is_idle() {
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

    assert_eq!(takes.host.text.to_string(), "«# Hi!，世界");
    assert_eq!(takes.session.view, takes.host.text);
    assert!(takes.session.drafts.is_empty());

    // The refused replacement is out of the text, with what was typed behind
    // it, and not lost.
    assert_eq!(refuses.host.text.to_string(), "«# Hello，世界");
    assert_eq!(refuses.session.view, refuses.host.text);
    let [draft] = refuses.session.drafts.as_slice() else {
        panic!("one draft");
    };
    assert!(draft.perhaps.is_none());
    let rest = draft.rest.as_ref().unwrap();
    assert_eq!(rest.words, [("Hello".into(), "Hi!".into())]);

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
        assert_eq!(first.session.view, first.host.text);
        assert_eq!(first.session.drafts.len(), usize::from(refuses.is_some()));
    }
}

#[test]
fn a_draft_goes_back_where_it_was() {
    let mut run = Run::new("Hello", Some(2)).all(STREAM);
    run.session.put_back(0, false);
    let run = run.all(&[]);
    assert_eq!(run.host.text.to_string(), "«# Hi!，世界");
    assert!(run.session.drafts.is_empty());
}
