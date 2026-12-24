//! Two hosts in memory get one input stream. One takes every write, the other
//! refuses one (ADR 0026, "Consequences", proof 1). A host that only ever says
//! yes would prove nothing.

use crate::session::{Action, End, Session, Submission};
use deve_editor::{Builder, Changes, Pos, Selection, Text};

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
/// takes an edit only against its latest text.
struct Memory {
    text: Text,
    revision: u64,
    /// The write that it refuses, counted from 1.
    refuses: Option<u32>,
    writes: u32,
}

enum Answer {
    Accepted(Changes),
    Stale,
    Refused,
}

impl Memory {
    fn write(&mut self, submission: &Submission) -> Answer {
        let Action::Edit(edit) = &submission.action else {
            return Answer::Refused;
        };
        if submission.base != self.revision {
            return Answer::Stale;
        }
        self.writes += 1;
        if self.refuses == Some(self.writes) {
            return Answer::Refused;
        }
        self.text.apply(edit).unwrap();
        self.revision += 1;
        // The same edit as a report, with every scalar labelled.
        let mut report = Builder::new(edit.len_before());
        let (mut at, mut own) = (0, 0);
        let mut done = 0;
        for splice in edit.splices() {
            at += splice.at.0 - done;
            done = splice.at.0 + splice.len;
            report.delete(Pos(at), splice.len).unwrap();
            report.insert(Pos(at), &splice.text, Some(own)).unwrap();
            let len = splice.text.chars().count() as u32;
            (at, own) = (at + len, own + len);
        }
        Answer::Accepted(report.finish().unwrap())
    }

    fn other(&mut self, at: u32, text: &str) -> Changes {
        let mut report = Builder::new(self.text.len());
        report.insert(Pos(at), text, None).unwrap();
        let report = report.finish().unwrap();
        self.text.apply(&report).unwrap();
        self.revision += 1;
        report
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
        Self {
            session: Session::open(text, 0),
            host: Memory {
                text: Text::try_from(text).unwrap(),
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
                self.session.selection = Selection {
                    anchor: Pos(anchor),
                    head: Pos(head),
                };
            }
            Input::Backspace => {
                let head = self.session.selection.head;
                self.session.selection.anchor = self.session.view.prev_grapheme(head);
                self.session.replace("", false);
            }
            Input::Pause => {
                if let Some(submission) = self.session.submit() {
                    self.sent = Some(submission);
                }
            }
            Input::Other(at, text) => {
                let from = self.host.revision;
                let report = self.host.other(at, text);
                let to = self.host.revision;
                self.session.changed(from, to, &report, false);
            }
            Input::Answer => self.answer(),
        }
        self.session.check();
        self.views.push(self.session.view.to_string());
    }

    fn answer(&mut self) {
        let Some(submission) = self.sent.take() else {
            return;
        };
        let from = self.host.revision;
        match self.host.write(&submission) {
            Answer::Accepted(report) => {
                let to = self.host.revision;
                self.session.changed(from, to, &report, true);
            }
            Answer::Stale => {
                self.session.end(End::Rebase);
            }
            Answer::Refused => {
                self.session.end(End::Refused);
            }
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
    let splices = draft.changes.splices();
    assert_eq!(splices.len(), 1);
    assert_eq!((splices[0].len, splices[0].text.as_str()), (5, "Hi!"));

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
    run.session.put_back(0);
    let run = run.all(&[]);
    assert_eq!(run.host.text.to_string(), "«# Hi!，世界");
    assert!(run.session.drafts.is_empty());
}
