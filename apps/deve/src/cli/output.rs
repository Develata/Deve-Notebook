//! What a command says (P7, "Output, exit codes and waiting"). Nothing else in the CLI
//! writes to standard output or standard error, `deve host` and `deve recover` apart.

use super::error::Failure;
use deve_model::{RepoId, json::Encode, wire::Bytes};
use std::io::{self, Write};

/// How a command ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Done, "already achieved" included.
    Done,
    /// Refused or failed. No request of the command is in the journal.
    Refused,
    /// The arguments cannot be understood, or break a bound that the CLI checks.
    Usage,
    /// A request of the command is in the journal without a terminal receipt.
    Unsettled,
}

impl Outcome {
    /// The exit code.
    pub fn code(self) -> u8 {
        match self {
            Self::Done => 0,
            Self::Refused => 1,
            Self::Usage => 2,
            Self::Unsettled => 3,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Refused => "refused",
            Self::Usage => "usage",
            Self::Unsettled => "unsettled",
        }
    }
}

/// A JSON object, written member by member.
struct Object(String);

impl Object {
    fn new() -> Self {
        Self("{".to_owned())
    }

    fn put(self, key: &str, value: &(impl Encode + ?Sized)) -> Self {
        self.json(key, &value.to_json())
    }

    fn json(mut self, key: &str, value: &str) -> Self {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        self.0.push_str(&key.to_json());
        self.0.push(':');
        self.0.push_str(value);
        self
    }

    fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// The two streams of one command, in one of the two forms.
pub struct Output<'a> {
    json: bool,
    command: String,
    host: Option<(RepoId, Bytes)>,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

impl<'a> Output<'a> {
    /// The output of `command`, whose words these are.
    pub fn new(
        json: bool,
        command: String,
        out: &'a mut dyn Write,
        err: &'a mut dyn Write,
    ) -> Self {
        Self {
            json,
            command,
            host: None,
            out,
            err,
        }
    }

    /// A host of this repository and instance answered.
    pub fn reached(&mut self, repo: RepoId, instance: Bytes) {
        self.host = Some((repo, instance));
    }

    /// The command is done. `result` is the wire's own value, and `people` writes the same
    /// for people.
    pub fn done(
        mut self,
        result: &dyn Encode,
        people: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> Outcome {
        let written = if self.json {
            let last = self.last(Outcome::Done).put("result", result);
            self.line(last)
        } else {
            people(self.out).and_then(|()| self.out.flush())
        };
        match written {
            Ok(()) => Outcome::Done,
            Err(error) => self.unwritten(&error),
        }
    }

    /// The command failed.
    pub fn failed(mut self, failure: &Failure) -> Outcome {
        let written = if self.json {
            let mut error = Object::new().put("code", failure.code.as_str());
            if let Some(detail) = &failure.detail {
                error = error.json("detail", detail);
            }
            error = error.put("message", explanation(failure).as_str());
            let mut last = self.last(failure.outcome).json("error", &error.end());
            if let Some(hint) = failure
                .start
                .as_ref()
                .and_then(|start| start.hint.as_deref())
            {
                last = last.json("notices", &Object::new().put("hint", hint).end());
            }
            self.line(last)
        } else {
            self.told(failure)
        };
        // Whether it could be said or not, it failed.
        let _ = written;
        failure.outcome
    }

    fn last(&self, outcome: Outcome) -> Object {
        let last = Object::new()
            .put("outcome", outcome.name())
            .put("command", self.command.as_str());
        match &self.host {
            Some((repo, instance)) => last.put("repo", repo).put("instance", instance),
            None => last,
        }
    }

    fn line(&mut self, object: Object) -> io::Result<()> {
        let mut line = object.end();
        line.push('\n');
        self.out.write_all(line.as_bytes())?;
        self.out.flush()
    }

    fn told(&mut self, failure: &Failure) -> io::Result<()> {
        let mut said = String::from("deve");
        if !self.command.is_empty() {
            said.push(' ');
            said.push_str(&self.command);
        }
        said.push_str(": ");
        said.push_str(&failure.code);
        if let Some(reason) = failure
            .start
            .as_ref()
            .and_then(|start| start.reason.as_ref())
        {
            said.push_str(&format!(":{reason:?}"));
        }
        said.push('\n');
        said.push_str(&explanation(failure));
        said.push('\n');
        self.err.write_all(said.as_bytes())?;
        self.err.flush()
    }

    /// Standard output is closed or full. There the last line is missing, which says so.
    fn unwritten(&mut self, error: &io::Error) -> Outcome {
        if !self.json {
            let _ = writeln!(
                self.err,
                "deve {}: the answer could not be written: {error}",
                self.command
            );
        }
        Outcome::Refused
    }
}

/// What people get after the code, and programs as the `message` (D105): one line of
/// explanation, then the end of what a host wrote.
fn explanation(failure: &Failure) -> String {
    let start = failure.start.as_deref();
    // What to do is that line where there is something to do (D98).
    let hint = start.and_then(|start| start.hint.as_ref());
    let mut said = printable(hint.unwrap_or(&failure.text));
    let host_said = start.and_then(|start| start.host_said.as_deref());
    for line in host_said.into_iter().flat_map(str::lines) {
        said.push_str("\n  ");
        said.push_str(&printable(line));
    }
    said
}

/// `text` as a terminal may get it: a control character other than a newline and a tab,
/// and one that changes the direction of text, is spelled out.
pub fn printable(text: &str) -> String {
    let direction = |c| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if (c.is_control() && c != '\n' && c != '\t') || direction(c) {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::super::error::Start;
    use super::*;

    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn failure(outcome: Outcome) -> Failure {
        Failure {
            outcome,
            code: "StoreCorrupt".to_owned(),
            detail: Some(r#"{"found":4}"#.to_owned()),
            text: "a\u{1b}[31m row".to_owned(),
            start: Some(Box::new(Start {
                reason: None,
                hint: Some("copy \"it\"".to_owned()),
                host_said: Some("one\ntwo\r".to_owned()),
            })),
        }
    }

    /// Gives the exit code and both streams.
    fn said(json: bool, reached: bool, failure: Option<&Failure>) -> (u8, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut output = Output::new(json, "repo status".to_owned(), &mut out, &mut err);
        if reached {
            output.reached(RepoId([0xab; 32]), Bytes(b"/s".to_vec()));
        }
        let outcome = match failure {
            Some(failure) => output.failed(failure),
            None => output.done(&"value", |out| out.write_all(b"state: value\n")),
        };
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (outcome.code(), text(out), text(err))
    }

    #[test]
    fn the_last_line_names_the_class_of_the_exit_code() {
        let host = format!(r#""repo":"{}","instance":"L3M=""#, "ab".repeat(32));
        assert_eq!(
            said(true, true, None),
            (
                0,
                format!(r#"{{"outcome":"done","command":"repo status",{host},"result":"value"}}"#)
                    + "\n",
                String::new()
            )
        );
        for (outcome, code, name) in [
            (Outcome::Refused, 1, "refused"),
            (Outcome::Usage, 2, "usage"),
            (Outcome::Unsettled, 3, "unsettled"),
        ] {
            let expected = format!(
                r#"{{"outcome":"{name}","command":"repo status","error":{{"code":"StoreCorrupt","detail":{{"found":4}},"message":"copy \"it\"\n  one\n  two\\u{{d}}"}},"notices":{{"hint":"copy \"it\""}}}}"#
            ) + "\n";
            let failure = failure(outcome);
            assert_eq!(
                said(true, false, Some(&failure)),
                (code, expected, String::new())
            );
        }
    }

    #[test]
    fn people_get_the_answer_on_one_stream_and_the_rest_on_the_other() {
        assert_eq!(
            said(false, true, None),
            (0, "state: value\n".to_owned(), String::new())
        );
        let (code, out, err) = said(false, false, Some(&failure(Outcome::Refused)));
        assert_eq!((code, &out[..]), (1, ""));
        assert_eq!(
            err,
            "deve repo status: StoreCorrupt\ncopy \"it\"\n  one\n  two\\u{d}\n"
        );
    }

    /// The message is what people get after the code, and carries no more and nothing raw.
    #[test]
    fn programs_get_the_text_that_people_get() {
        let hinted = failure(Outcome::Refused);
        let bare = Failure {
            start: None,
            ..failure(Outcome::Refused)
        };
        for (failure, text) in [
            (hinted, "copy \"it\"\n  one\n  two\\u{d}"),
            (bare, "a\\u{1b}[31m row"),
        ] {
            let (_, _, people) = said(false, false, Some(&failure));
            assert_eq!(people, format!("deve repo status: StoreCorrupt\n{text}\n"));
            let (_, line, _) = said(true, false, Some(&failure));
            let line: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(line["error"]["message"], text);
        }
    }

    #[test]
    fn an_answer_that_cannot_be_written_is_no_success() {
        for json in [false, true] {
            let (mut out, mut err) = (Closed, Vec::new());
            let output = Output::new(json, "repo status".to_owned(), &mut out, &mut err);
            let outcome = output.done(&"value", |out| out.write_all(b"value"));
            assert_eq!(outcome, Outcome::Refused);
            assert_eq!(err.is_empty(), json);
        }
    }

    #[test]
    fn nothing_that_steers_a_terminal_is_printed() {
        assert_eq!(printable("a\tb\né"), "a\tb\né");
        assert_eq!(
            printable("\u{7}\u{9b}\u{202e}\u{2066}"),
            "\\u{7}\\u{9b}\\u{202e}\\u{2066}"
        );
    }
}
