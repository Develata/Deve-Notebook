//! What a command says (P7, "Output, exit codes and waiting"). Nothing else in the CLI
//! writes to standard output or standard error, `deve host` and `deve recover` apart.

use super::{entry::Notices, error::Failure};
use crate::session::{CallError, Stopped};
use deve_local::state::StateError;
use deve_model::{RepoId, json::Encode, wire::Bytes};
use std::io::{self, Write};

mod fish;

/// A script goes straight to stdout. No journal entry can be pending.
pub(super) fn completions(
    shell: clap_complete::Shell,
    tree: &clap::Command,
    out: &mut dyn Write,
) -> Outcome {
    use clap_complete::{Generator, Shell};
    let written = if shell == Shell::Fish {
        fish::generate(tree, out)
    } else {
        shell.try_generate(tree, out)
    };
    match written.and_then(|()| out.flush()) {
        Ok(()) => Outcome::Done,
        Err(_) => Outcome::Refused,
    }
}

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

/// How a command stops before its end.
#[derive(Debug)]
pub enum End {
    /// It failed.
    Failed(Failure),
    /// It has no host any more. What to say of that depends on the store's place.
    Stopped(Stopped),
    /// Nobody gets the answer: standard output is closed or full.
    Unwritten(io::Error),
}

/// The end of a command. `Ok` has the result for programs, which a listing has given in its
/// pages.
pub type Answer = Result<Option<Box<dyn Encode>>, End>;

impl From<Stopped> for End {
    fn from(stopped: Stopped) -> Self {
        Self::Stopped(stopped)
    }
}

impl From<CallError> for End {
    fn from(error: CallError) -> Self {
        Self::Stopped(error.into())
    }
}

impl<E: Into<Failure>> From<E> for End {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

/// A JSON value that is already written.
pub(super) struct Json(pub(super) String);

impl Encode for Json {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(self.0.as_bytes())
    }
}

/// A JSON object, written member by member.
pub(super) struct Object(String);

impl Object {
    pub(super) fn new() -> Self {
        Self("{".to_owned())
    }

    /// A member, but for an option without a value.
    pub(super) fn put(self, key: &str, value: &(impl Encode + ?Sized)) -> Self {
        match value.absent() {
            true => self,
            false => self.json(key, &value.to_json()),
        }
    }

    pub(super) fn value(self) -> Json {
        Json(self.end())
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

    pub(super) fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// Standard output for people.
pub struct Paper<'a> {
    out: &'a mut dyn Write,
    terminal: bool,
}

impl Paper<'_> {
    /// Text of a document. It goes out as it is, except to a terminal.
    pub fn content(&mut self, text: &str) -> io::Result<()> {
        match self.terminal {
            true => self.out.write_all(printable(text).as_bytes()),
            false => self.out.write_all(text.as_bytes()),
        }
    }

    /// A piece of a file of JSON lines. It goes out as it is, except to a terminal.
    pub fn json(&mut self, text: &str) -> io::Result<()> {
        match self.terminal {
            true => self.out.write_all(escaped(text).as_bytes()),
            false => self.out.write_all(text.as_bytes()),
        }
    }
}

impl Write for Paper<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.out.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// The two streams of one command, in one of the two forms.
pub struct Output<'a> {
    json: bool,
    terminal: bool,
    command: String,
    host: Option<(RepoId, Bytes)>,
    /// The command's own write, if it made one.
    request: Option<Json>,
    /// Whether a request that this command answers for is still in the journal.
    unsettled: bool,
    /// How the command ended already, although it has more to say.
    concluded: Option<Outcome>,
    /// What a command without a method found, if it failed all the same.
    table: Option<Json>,
    /// What the command found in the journal and leaves there.
    notices: Option<Notices>,
    first_scan: Option<String>,
    /// Why an entry that is gone may be there again after a power loss.
    unsynced: Option<String>,
    /// Why a receipt could not be written.
    unwritten: Option<io::Error>,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

impl<'a> Output<'a> {
    /// The output of `command`, whose words these are. `terminal` says whether `out` is one.
    pub fn new(
        json: bool,
        command: String,
        terminal: bool,
        out: &'a mut dyn Write,
        err: &'a mut dyn Write,
    ) -> Self {
        Self {
            json,
            terminal,
            command,
            host: None,
            request: None,
            unsettled: false,
            concluded: None,
            table: None,
            notices: None,
            first_scan: None,
            unsynced: None,
            unwritten: None,
            out,
            err,
        }
    }

    /// A host of this repository and instance answered.
    pub fn reached(&mut self, repo: RepoId, instance: Bytes) {
        self.host = Some((repo, instance));
    }

    /// Whether a write goes on in the form for programs, which are asked nothing.
    pub fn is_json(&self) -> bool {
        self.json
    }

    /// The command made this write.
    pub(super) fn made(&mut self, request: Json) {
        self.request = Some(request);
    }

    /// From now on a failure is one with a request in the journal that has no terminal
    /// receipt, or no longer so.
    pub fn unsettled(&mut self, unsettled: bool) {
        self.unsettled = unsettled;
    }

    /// The command is done, or was refused for good: its result is given and its entry is
    /// gone. Nothing that fails after this changes the exit code.
    pub fn concluded(&mut self, outcome: Outcome) {
        self.unsettled = false;
        self.concluded = Some(outcome);
    }

    /// An entry is gone, but perhaps not for good. It takes nothing from the result, if one
    /// was `given`.
    pub(super) fn unsynced(&mut self, error: &StateError, given: bool) {
        let what = match given {
            true => {
                "an entry that was given and removed may be back after a power loss, with the same result"
            }
            false => {
                "a request that was given up may be back after a power loss, and may still be carried out"
            }
        };
        self.unsynced = Some(format!("{what}: {error}"));
    }

    /// What a command without a method found, although it fails.
    pub(super) fn table(&mut self, table: Json) {
        self.table = Some(table);
    }

    /// What is said of the journal, however the command ends.
    pub(super) fn notices(&mut self, notices: Notices) {
        self.notices = Some(notices);
    }

    pub(super) fn first_scan_failed(&mut self, code: String) {
        self.first_scan = Some(code);
    }

    /// A terminal receipt, in the only line that has it. It is written and flushed before
    /// its entry goes (O5), so whoever calls learns whether it was.
    pub(super) fn settled(&mut self, settled: Object, people: &[String]) -> bool {
        let written = match self.json {
            true => self.line(Object::new().json("settled", &settled.end())),
            false => {
                let mut lines = String::new();
                for (n, line) in people.iter().enumerate() {
                    lines.push_str(if n == 0 { "" } else { "  " });
                    lines.push_str(&printable(line));
                    lines.push('\n');
                }
                let written = self.out.write_all(lines.as_bytes());
                written.and_then(|()| self.out.flush())
            }
        };
        match written {
            Ok(()) => true,
            Err(error) => {
                self.unwritten = Some(error);
                self.unsettled = true;
                false
            }
        }
    }

    /// The end of a command that could not give a receipt.
    pub fn not_given(&mut self) -> End {
        let error = self.unwritten.take();
        End::Unwritten(error.unwrap_or_else(|| io::ErrorKind::BrokenPipe.into()))
    }

    /// One page of a listing: programs get the wire's own value, and people what `people`
    /// writes.
    pub fn page(
        &mut self,
        page: &dyn Encode,
        people: impl FnOnce(&mut Paper<'_>) -> io::Result<()>,
    ) -> Result<(), End> {
        if self.json {
            self.line(Object::new().json("page", &page.to_json()))
                .map_err(End::Unwritten)
        } else {
            self.people(people)
        }
    }

    /// What only people get here. Programs get it in a line of the output.
    pub fn people(
        &mut self,
        people: impl FnOnce(&mut Paper<'_>) -> io::Result<()>,
    ) -> Result<(), End> {
        if self.json {
            return Ok(());
        }
        people(&mut Paper {
            out: self.out,
            terminal: self.terminal,
        })
        .map_err(End::Unwritten)
    }

    /// The command is at its end. `why` explains one that has no host any more.
    pub fn end(mut self, end: Answer, why: impl FnOnce(Stopped) -> Failure) -> Outcome {
        let written = end.and_then(|result| {
            if !self.json {
                self.out.flush().map_err(End::Unwritten)?;
                // Whether that could be said or not, the command is done.
                let _ = self.noticed();
                return Ok(());
            }
            let result = result.map(|result| Json(result.to_json()));
            let last = self.last(Outcome::Done, result, None);
            self.line(last).map_err(End::Unwritten)
        });
        match written {
            Ok(()) => Outcome::Done,
            Err(End::Failed(failure)) => self.failed(&failure),
            Err(End::Stopped(stopped)) => self.failed(&why(stopped)),
            Err(End::Unwritten(error)) => self.unwritten(&error),
        }
    }

    /// The command failed.
    pub fn failed(mut self, failure: &Failure) -> Outcome {
        let outcome = self.outcome(failure.outcome);
        let hint = failure
            .start
            .as_ref()
            .and_then(|start| start.hint.as_deref());
        let written = if self.json {
            let mut error = Object::new().put("code", failure.code.as_str());
            if let Some(detail) = &failure.detail {
                error = error.json("detail", detail);
            }
            error = error.put("message", explanation(failure).as_str());
            let table = self.table.take();
            let last = self.last(outcome, table, Some((error.value(), hint)));
            self.line(last)
        } else {
            self.told(failure).and_then(|()| self.noticed())
        };
        // Whether it could be said or not, it failed.
        let _ = written;
        outcome
    }

    /// The class of a failure, which depends on what the command leaves in the journal.
    fn outcome(&self, outcome: Outcome) -> Outcome {
        match (outcome, self.concluded, self.unsettled) {
            (_, Some(concluded), _) => concluded,
            (Outcome::Refused, None, true) => Outcome::Unsettled,
            (outcome, None, _) => outcome,
        }
    }

    /// The last line. An error comes with what to do about it, if there is something.
    fn last(
        &self,
        outcome: Outcome,
        result: Option<Json>,
        error: Option<(Json, Option<&str>)>,
    ) -> Object {
        let mut last = Object::new()
            .put("outcome", outcome.name())
            .put("command", self.command.as_str());
        if let Some((repo, instance)) = &self.host {
            last = last.put("repo", repo).put("instance", instance);
        }
        last = last.put("request", &self.request).put("result", &result);
        let (error, hint) = error.unzip();
        last = last.put("error", &error);
        let hint = hint.flatten();
        let notices = self.notices.as_ref().map(Notices::object);
        if notices.is_none()
            && hint.is_none()
            && self.unsynced.is_none()
            && self.first_scan.is_none()
        {
            return last;
        }
        let notices = notices.unwrap_or_else(Object::new).put("hint", &hint);
        let notices = notices.put("unsynced", &self.unsynced.as_deref());
        let notices = notices.put("first_scan", &self.first_scan.as_deref());
        last.put("notices", &notices.value())
    }

    fn noticed(&mut self) -> io::Result<()> {
        if let Some(code) = &self.first_scan {
            writeln!(
                self.err,
                "deve: attached, first scan incomplete ({code}). Check deve folder status."
            )?;
        }
        let lines = self.notices.as_ref().map(Notices::lines);
        let unsynced = self.unsynced.as_ref().map(|why| format!("deve: {why}"));
        for said in lines.into_iter().flatten().chain(unsynced) {
            writeln!(self.err, "{}", line(&said))?;
        }
        self.err.flush()
    }

    fn line(&mut self, object: Object) -> io::Result<()> {
        let mut line = object.end();
        if self.terminal {
            line = escaped(&line);
        }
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
                "deve {}: the answer could not be written: {}",
                self.command,
                line(&error.to_string())
            );
            let _ = self.noticed();
        }
        self.outcome(Outcome::Refused)
    }
}

/// `text` in one line, as a terminal may get it: a name or a message, not a document.
pub fn line(text: &str) -> String {
    printable(text).replace('\n', "\\n").replace('\t', "\\t")
}

/// What people get after the code, and programs as the `message` (D105): one line of
/// explanation, then the end of what a host wrote.
fn explanation(failure: &Failure) -> String {
    let start = failure.start.as_deref();
    // What to do is that line where there is something to do (D98).
    let hint = start.and_then(|start| start.hint.as_ref());
    let text = hint.unwrap_or(&failure.text);
    let mut said = match failure.outcome {
        // The parser's text has lines of its own.
        Outcome::Usage => printable(text),
        _ => line(text),
    };
    let host_said = start.and_then(|start| start.host_said.as_deref());
    for words in host_said.into_iter().flat_map(str::lines) {
        said.push_str("\n  ");
        said.push_str(&line(words));
    }
    said
}

/// `text` as a terminal may get it: a control character other than a newline and a tab,
/// and one that changes the direction of text, is spelled out.
pub fn printable(text: &str) -> String {
    let hidden = |c| steers(c) && c != '\n' && c != '\t';
    spelled(text, hidden, |c| c.escape_unicode().to_string())
}

/// JSON lines as a terminal may get them. Such a character is only ever in a string, and
/// there this is the same value. A newline is only ever the end of a line.
fn escaped(json: &str) -> String {
    let hidden = |c| steers(c) && c != '\n';
    spelled(json, hidden, |c| format!("\\u{:04x}", u32::from(c)))
}

/// Whether a terminal may take it for more than a character to show.
fn steers(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn spelled(text: &str, hidden: impl Fn(char) -> bool, how: impl Fn(char) -> String) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        match hidden(c) {
            true => shown.push_str(&how(c)),
            false => shown.push(c),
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

    fn never(stopped: Stopped) -> Failure {
        panic!("{stopped:?}")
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
        let mut output = Output::new(json, "repo status".to_owned(), false, &mut out, &mut err);
        if reached {
            output.reached(RepoId([0xab; 32]), Bytes(b"/s".to_vec()));
        }
        let outcome = match failure {
            Some(failure) => output.failed(failure),
            None => {
                let end = output.people(|out| out.write_all(b"state: value\n"));
                let end = end.map(|()| Some(Box::new("value") as Box<dyn Encode>));
                output.end(end, never)
            }
        };
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (outcome.code(), text(out), text(err))
    }

    /// A receipt is given once it is written and flushed. One that cannot be leaves its
    /// request in the journal, whatever comes next.
    #[test]
    fn a_receipt_that_cannot_be_written_is_not_given() {
        let settled = || {
            Object::new()
                .put("method", "doc.create")
                .put("none", &None::<&str>)
        };
        let people = ["one".to_owned(), "a\u{1b}b".to_owned()];
        for json in [false, true] {
            let mut err = Vec::new();
            let mut closed = Closed;
            let mut output = Output::new(json, "x".to_owned(), false, &mut closed, &mut err);
            assert!(!output.settled(settled(), &people));
            let end = output.not_given();
            assert_eq!(output.end(Err(end), never), Outcome::Unsettled);
            let err = String::from_utf8(err).unwrap();
            assert_eq!(err.is_empty(), json, "{err}");
        }
        for (json, expected) in [
            (true, "{\"settled\":{\"method\":\"doc.create\"}}\n"),
            (false, "one\n  a\\u{1b}b\n"),
        ] {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut output = Output::new(json, "x".to_owned(), false, &mut out, &mut err);
            assert!(output.settled(settled(), &people));
            assert_eq!(String::from_utf8(out).unwrap(), expected);
        }
    }

    /// The class of a failure follows the journal, but for a usage error.
    #[test]
    fn a_failure_with_a_request_in_the_journal_is_unsettled() {
        for (outcome, unsettled, code) in [
            (Outcome::Refused, true, 3),
            (Outcome::Refused, false, 1),
            (Outcome::Usage, true, 2),
        ] {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut output = Output::new(true, "x".to_owned(), false, &mut out, &mut err);
            output.unsettled(unsettled);
            assert_eq!(output.failed(&failure(outcome)).code(), code);
        }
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

    /// Takes this many bytes, and then fails with this error.
    struct Full(usize, io::Result<()>);

    impl Write for Full {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            match self.0.min(bytes.len()) {
                0 if self.1.is_err() => std::mem::replace(&mut self.1, Ok(())).map(|()| 0),
                count => {
                    self.0 -= count;
                    Ok(count)
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            std::mem::replace(&mut self.1, Ok(()))
        }
    }

    /// The end is a failure where only a part of the answer went out, and where only the
    /// flush failed. The error's own text steers no terminal.
    #[test]
    fn a_part_of_an_answer_is_no_success() {
        for json in [false, true] {
            for room in [0, 3, 1000] {
                let wrong = io::Error::other("\u{1b}[2J\u{202e}\n\tx");
                let (mut out, mut err) = (Full(room, Err(wrong)), Vec::new());
                let name = "repo status".to_owned();
                let mut output = Output::new(json, name, false, &mut out, &mut err);
                let end = output.people(|out| out.write_all(b"state: value\n"));
                let end = end.map(|()| Some(Box::new("value") as Box<dyn Encode>));
                assert_eq!(output.end(end, never), Outcome::Refused, "{json} {room}");
                let said = match json {
                    true => "",
                    false => {
                        "deve repo status: the answer could not be written: \\u{1b}[2J\\u{202e}\\n\\tx\n"
                    }
                };
                assert_eq!(String::from_utf8(err).unwrap(), said);
            }
        }
    }

    /// Only the lines are the CLI's. A tab is as much of the host as the rest.
    #[test]
    fn what_a_host_wrote_is_shown_line_by_line() {
        let start = Start {
            host_said: Some("bad\tvalue\nnext".to_owned()),
            ..Start::default()
        };
        let failure = Failure {
            text: "a\tb\nc".to_owned(),
            start: Some(Box::new(start)),
            ..failure(Outcome::Refused)
        };
        assert_eq!(explanation(&failure), "a\\tb\\nc\n  bad\\tvalue\n  next");
    }

    #[test]
    fn an_answer_that_cannot_be_written_is_no_success() {
        for json in [false, true] {
            let (mut out, mut err) = (Closed, Vec::new());
            let name = || "repo status".to_owned();
            let output = Output::new(json, name(), false, &mut out, &mut err);
            assert_eq!(
                output.end(Ok(Some(Box::new("value"))), never),
                json_only(json)
            );
            let mut output = Output::new(json, name(), false, &mut out, &mut err);
            let page = output.page(&"value", |out| out.write_all(b"value"));
            assert!(matches!(page, Err(End::Unwritten(_))));
            assert_eq!(output.end(page.map(|()| None), never), Outcome::Refused);
            assert_eq!(err.is_empty(), json);
        }
    }

    /// Where people got nothing to read, nothing was lost.
    fn json_only(json: bool) -> Outcome {
        match json {
            true => Outcome::Refused,
            false => Outcome::Done,
        }
    }

    #[test]
    fn a_listing_is_its_pages_and_then_the_last_line() {
        let listing = |json, end: fn() -> Answer| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut output = Output::new(json, "tree list".to_owned(), false, &mut out, &mut err);
            for page in ["one", "two"] {
                output
                    .page(&page, |out| writeln!(out, "row {page}"))
                    .unwrap();
            }
            let outcome = output.end(end(), never);
            let text = |bytes| String::from_utf8(bytes).unwrap();
            (outcome, text(out), text(err))
        };
        let pages = "{\"page\":\"one\"}\n{\"page\":\"two\"}\n";
        let (outcome, out, err) = listing(true, || Ok(None));
        assert_eq!((outcome, &err[..]), (Outcome::Done, ""));
        assert_eq!(
            out,
            pages.to_owned() + "{\"outcome\":\"done\",\"command\":\"tree list\"}\n"
        );
        let (outcome, out, _) = listing(false, || Ok(None));
        assert_eq!((outcome, &out[..]), (Outcome::Done, "row one\nrow two\n"));

        // It stopped between two pages: those before stay, and the last line says it.
        let (outcome, out, _) = listing(true, || Err(Failure::deadline().into()));
        assert_eq!(outcome, Outcome::Refused);
        let last = out.strip_prefix(pages).unwrap();
        assert!(last.starts_with("{\"outcome\":\"refused\""), "{last}");
        let (outcome, out, err) = listing(false, || Err(Failure::deadline().into()));
        assert_eq!(
            (outcome, &out[..]),
            (Outcome::Refused, "row one\nrow two\n")
        );
        assert!(err.starts_with("deve tree list: DeadlineExceeded\n"));
    }

    #[test]
    fn text_goes_out_as_it_is_but_to_a_terminal() {
        let text = "a\u{1b}[31m\n\tb\u{202e}";
        for (terminal, shown) in [(false, text), (true, "a\\u{1b}[31m\n\tb\\u{202e}")] {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut output = Output::new(false, String::new(), terminal, &mut out, &mut err);
            output.people(|out| out.content(text)).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), shown);
        }
    }

    #[test]
    fn nothing_that_steers_a_terminal_is_printed() {
        assert_eq!(printable("a\tb\né"), "a\tb\né");
        assert_eq!(line("a\tb\né\u{1b}"), "a\\tb\\né\\u{1b}");
        assert_eq!(
            printable("\u{7}\u{9b}\u{202e}\u{2066}"),
            "\\u{7}\\u{9b}\\u{202e}\\u{2066}"
        );
    }
}
