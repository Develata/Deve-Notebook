//! From every error to its one stable code (S2 §8; P7, "Codes of the CLI only").

#[cfg(feature = "owner")]
mod owner;

use super::{
    output::{Outcome, printable},
    path::PathError,
};
use crate::{
    checkout::CheckoutError,
    device::DeviceKeyError,
    journal::{
        EntryId,
        step::{Open, Unsendable},
    },
    session::{CallError, Heard, Refusal, Stopped, Worked},
};
use deve_local::{
    endpoint, launch,
    state::{LookupError, StateError},
};
use deve_model::{
    RepoId,
    code::Code,
    json::Encode,
    request::FieldError,
    wire::{self, EndpointReason, StartDetail},
};
use std::{
    ffi::OsStr,
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// What a failed command says.
#[derive(Debug)]
pub struct Failure {
    /// The class, and with it the exit code.
    pub outcome: Outcome,
    /// The stable code.
    pub code: String,
    /// The wire's detail of it, as JSON.
    pub detail: Option<String>,
    /// One line for people.
    pub text: String,
    /// More, after a host that did not start.
    pub start: Option<Box<Start>>,
}

/// What a start that failed leaves to say.
#[derive(Debug, Default)]
pub struct Start {
    /// For people, after the code: the reason of an `EndpointRefused`, which is in the
    /// detail of the wire's code.
    pub reason: Option<EndpointReason>,
    /// What to do about it.
    pub hint: Option<String>,
    /// The end of what the host wrote.
    pub host_said: Option<String>,
}

impl Failure {
    fn new(code: &str, text: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::Refused,
            code: code.to_owned(),
            detail: None,
            text: text.into(),
            start: None,
        }
    }

    fn after(self, start: Start) -> Self {
        Self {
            start: Some(Box::new(start)),
            ..self
        }
    }

    /// This failure, whose text tells of `cause` too. What to do about that one is still
    /// said, and what its host wrote.
    pub fn instead_of(self, cause: Self) -> Self {
        let Some(start) = cause.start else {
            return self;
        };
        let hint = start.hint.map(|hint| format!("{}. {hint}", self.text));
        self.after(Start {
            reason: None,
            hint,
            host_said: start.host_said,
        })
    }

    /// The arguments cannot be understood.
    pub fn usage(text: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::Usage,
            ..Self::new("Usage", text)
        }
    }

    /// This machine cannot say what time it is.
    #[cfg(feature = "owner")]
    pub fn no_clock() -> Self {
        Self::new(
            Code::ClockUnavailable.name(),
            "--lease needs the time of this machine, whose clock is before 1970",
        )
    }

    /// An error on the way to a host.
    pub fn host_io(error: impl ToString) -> Self {
        Self::new("HostIo", error.to_string())
    }

    /// The path leads to a directory, and the command reads a document.
    pub fn not_a_document() -> Self {
        Self::new("PathNotADocument", "the path leads to a directory")
    }

    /// The path leads to a document, and the command reads a directory.
    pub fn not_a_directory() -> Self {
        Self::new(
            Code::PathNotADirectory.name(),
            "the path leads to a document",
        )
    }

    /// What the host would answer to an argument that breaks a bound of its field.
    pub fn field(error: FieldError) -> Self {
        use deve_model::code::InvalidParamsReason::{InvalidName, MessageTooLong, ReservedNode};
        let (field, text) = match error {
            FieldError::InvalidParams(ReservedNode) => ("node", "/ and the trash stay as they are"),
            FieldError::InvalidParams(MessageTooLong) => ("message", "the message is too long"),
            FieldError::InvalidParams(InvalidName) => ("name", "this is no name"),
            FieldError::AliasReserved => ("name", "main cannot be given or taken"),
            FieldError::SplicesOutOfOrder(_) => (
                "input",
                "a splice starts before the end of the one before it",
            ),
            FieldError::Unsupported => (
                "input",
                "whole text is unavailable here. Use --splices to give the changes",
            ),
        };
        let error = match error {
            FieldError::InvalidParams(reason) => {
                wire::Error::InvalidParams(wire::InvalidParamsDetail {
                    field: field.into(),
                    rule: wire::ParamRule::Field(reason),
                })
            }
            FieldError::AliasReserved => wire::Error::AliasReserved(wire::Empty {}),
            FieldError::SplicesOutOfOrder(index) => {
                wire::Error::SplicesOutOfOrder(wire::SpliceIndex {
                    index: index as u32,
                })
            }
            FieldError::Unsupported => wire::Error::InvalidParams(wire::InvalidParamsDetail {
                field: field.into(),
                rule: wire::ParamRule::Unsupported,
            }),
        };
        let refusal = Refusal::from(error);
        Self {
            outcome: Outcome::Usage,
            detail: Some(refusal.detail),
            ..Self::new(refusal.code.name(), text)
        }
    }

    /// The input of a `doc edit` cannot be read, or is not what it should be.
    pub fn input(file: &Path, why: impl AsRef<str>) -> Self {
        Self::new("InputUnreadable", format!("{file:?}: {}", why.as_ref()))
    }

    /// The input, or the request made of it, is over the bound of a request.
    pub fn too_large(limit: u32) -> Self {
        let refusal = Refusal::from(wire::Error::RequestTooLarge(wire::ByteLimit { limit }));
        Self {
            detail: Some(refusal.detail),
            ..Self::new(
                refusal.code.name(),
                format!("a request has at most {limit} bytes"),
            )
        }
    }

    /// The system has no random bytes.
    pub fn random(error: impl ToString) -> Self {
        Self::new("RandomUnavailable", error.to_string())
    }

    /// The repository has no first grant yet.
    pub fn not_initialized() -> Self {
        Self::new(
            Code::NotInitialized.name(),
            "the repository has no owner yet: run `deve init`",
        )
    }

    /// The host's key speaks for nobody, or for several.
    pub fn no_author() -> Self {
        Self::new(
            Code::AuthorNotBound.name(),
            "this device has no author of its own here: beside external editors, its grants \
             name nobody, or several",
        )
    }

    /// The user has to say yes, and did not.
    pub fn needs_confirmation(text: &str) -> Self {
        Self::new("NeedsConfirmation", text)
    }

    const RECOVERED: &str = "RecoveredPending";

    /// A result of an earlier command of this action was given (S2 §1.8). `left`: what
    /// became of the others.
    pub fn recovered(left: &str) -> Self {
        let mut text = "an earlier request of this action has its result now, and this command did nothing: run it again if it is still wanted".to_owned();
        if !left.is_empty() {
            text.push_str(&format!(". Not settled: {left}"));
        }
        Self::new(Self::RECOVERED, text)
    }

    /// Whether the command ended there.
    #[cfg(feature = "owner")]
    pub fn is_recovered(&self) -> bool {
        self.code == Self::RECOVERED
    }

    /// Another process works on the entry.
    pub fn in_flight(what: &str) -> Self {
        Self::new(
            "RequestInFlight",
            format!("another command works on this request: {what}"),
        )
    }

    /// No entry has this ID.
    pub fn no_entry(id: EntryId) -> Self {
        Self::new(
            "EntryNotFound",
            format!("the journal has no {id}: `deve request list` names what it has"),
        )
    }

    /// The entry stays, since its request may still take effect.
    pub fn not_abandonable(why: &str) -> Self {
        Self::new("NotAbandonable", format!("the request stays: {why}"))
    }

    /// The result of a request is a rejection.
    pub fn rejected(code: Code) -> Self {
        Self::new(code.name(), "the host rejected the request")
    }

    /// What the user can do about a rejection, where its code alone does not say. It is
    /// said with the receipt, or with its status, on standard output, and nowhere else, so
    /// a later run says it too and no run says it twice.
    pub fn advice(code: Code) -> Option<&'static str> {
        match code {
            Code::TooManyChanges => {
                Some("the edit takes more than 10,000 operations: send the change in parts")
            }
            _ => None,
        }
    }

    /// Whether a resend can still settle an entry that stays. Where it cannot, for good or
    /// as the host's key and grants are now, [`open`](Self::open) says so and names
    /// `request abandon`.
    pub fn may_settle(open: Open, worked: &Worked) -> bool {
        match (open, &worked.heard) {
            (Open::Unsendable(Unsendable::Corrupt), _) | (_, Some(Heard::Conflict)) => false,
            (_, Some(Heard::Refused(refusal))) => !matches!(
                refusal.code,
                wire::ErrorCode::CommandNeedsHostSession | wire::ErrorCode::AuthorNotBound
            ),
            _ => true,
        }
    }

    /// Why an entry stays without a result.
    pub fn open(open: Open, worked: &Worked) -> Self {
        match (open, &worked.heard) {
            (Open::Host(_), Some(Heard::Refused(refusal))) => {
                let mut text = refusal.text.clone();
                text.push_str(match refusal.code {
                    wire::ErrorCode::CommandNeedsHostSession => {
                        ": it was made under a key that is not the host's now, and `deve request abandon` clears it, together with its input"
                    }
                    // Unlike the other, it can still be with the host that is asked.
                    wire::ErrorCode::AuthorNotBound => {
                        ": its author is not this device's author now, and `deve request abandon` clears it, together with its input. If it was sent before, the host may still carry it out"
                    }
                    _ => "",
                });
                Self {
                    detail: Some(refusal.detail.clone()),
                    ..Self::new(refusal.code.name(), text)
                }
            }
            (Open::Host(_), Some(Heard::Waiting(waiting))) => {
                let mut text =
                    "the request waits for operations that this store does not have".to_owned();
                if let Some(waiting) = waiting {
                    text.push_str(&format!(" ({})", waiting.count));
                }
                Self {
                    detail: waiting.as_ref().map(Encode::to_json),
                    ..Self::new("RequestWaiting", text)
                }
            }
            (Open::Host(_), Some(Heard::Conflict)) => Self::new(
                Code::RequestConflict.name(),
                "another request has the same ID, so this one can never settle: `deve request abandon` keeps its content and clears it",
            ),
            (Open::Unsendable(Unsendable::Corrupt), _) => Self::new(
                "JournalCorrupt",
                "the entry is damaged, and is never sent: `deve request abandon` clears it, together with its input",
            ),
            (Open::Unsendable(Unsendable::Instance), _) => Self::new(
                "JournalInstanceMismatch",
                "the request was made for another store, or for another place of this one",
            ),
            (Open::Unsendable(Unsendable::Key), _) => Self::new(
                "JournalKeyUnavailable",
                "the request was made under another device key, which is not here",
            ),
            _ => Self::new(
                "RequestUnanswered",
                format!(
                    "the host gave no answer after three reconnections: {}",
                    worked
                        .missed
                        .as_deref()
                        .unwrap_or("the connection was lost")
                ),
            ),
        }
    }

    /// Why a command has no answer, or stopped at an entry.
    pub fn stopped(stopped: Stopped, store: &Path, repo: RepoId) -> Self {
        let text = stopped.to_string();
        match stopped {
            Stopped::State(error) => error.into(),
            Stopped::Store(error) => error.into(),
            Stopped::Start(error) => Self::start(error, store, repo),
            Stopped::Deadline => Self::deadline(),
            Stopped::Call(error) => Self::call(error),
            Stopped::Damaged(refusal) => {
                let way = advice(Code::StoreCorrupt, store, repo).expect("it has one");
                let failed = Self {
                    detail: Some(refusal.detail),
                    ..Self::new(Code::StoreCorrupt.name(), text)
                };
                failed.after(Start {
                    hint: Some(format!("the store is damaged: restore a backup, or {way}")),
                    ..Start::default()
                })
            }
        }
    }

    fn call(error: CallError) -> Self {
        let text = error.to_string();
        match error {
            CallError::Refused(refusal) => Self {
                detail: Some(refusal.detail),
                ..Self::new(refusal.code.name(), text)
            },
            CallError::NoBranch(_) => Self::new("BranchNotFound", text),
            CallError::Connection(_) | CallError::Unexpected(_) => Self::host_io(text),
        }
    }

    fn incompatible() -> Self {
        Self::new(
            Code::IncompatibleClient.name(),
            "the running host is of another version: stop it, and run the command again",
        )
    }

    /// `--deadline-ms` ran out.
    pub fn deadline() -> Self {
        Self::new("DeadlineExceeded", "the time of --deadline-ms ran out")
    }

    /// Why the store's host could not be reached or started.
    pub fn start(error: launch::StartError, store: &Path, repo: RepoId) -> Self {
        use launch::{FinalError, StartError};
        match error {
            StartError::Failed {
                failure,
                diagnostic,
            } => {
                let mut text = explained(failure.code).to_owned();
                let more = told(&failure.detail);
                if !more.is_empty() {
                    text = format!("{text}: {more}");
                }
                let failed = Self {
                    detail: Some(failure.detail.to_json()),
                    ..Self::new(failure.code.name(), text)
                };
                failed.after(Start {
                    reason: failure.detail.reason,
                    hint: advice(failure.code, store, repo),
                    host_said: diagnostic,
                })
            }
            StartError::Final(FinalError::Peer) => {
                Self::new("PeerMismatch", "the endpoint belongs to another user")
            }
            StartError::Final(FinalError::Version | FinalError::Capability) => Self::incompatible(),
            StartError::Incompatible(detail) => Self {
                detail: Some(Refusal::from(wire::Error::IncompatibleClient(detail)).detail),
                ..Self::incompatible()
            },
            StartError::Final(FinalError::Repository) => Self::new(
                "RepositoryMismatch",
                "the endpoint's host serves another repository or store",
            ),
            StartError::StoreLocked => Self::new("StoreLocked", explained(Code::StoreLocked)),
            StartError::HostStartTimeout { reason, diagnostic } => {
                let text = format!("no host answered in time: {reason:?}");
                Self::new("HostStartTimeout", text).after(Start {
                    host_said: diagnostic,
                    ..Start::default()
                })
            }
            StartError::HostDied { status, diagnostic } => {
                let text = format!("the host ended twice: {status}");
                Self::new("HostDied", text).after(Start {
                    host_said: diagnostic,
                    ..Start::default()
                })
            }
            StartError::Io(error) => Self::host_io(error),
        }
    }
}

impl From<DeviceKeyError> for Failure {
    fn from(error: DeviceKeyError) -> Self {
        if matches!(error, DeviceKeyError::Deadline) {
            return Self::deadline();
        }
        Self::new(error.code(), error.to_string())
    }
}

impl From<PathError> for Failure {
    fn from(error: PathError) -> Self {
        Self {
            outcome: Outcome::Usage,
            ..Self::new("InvalidPath", error.to_string())
        }
    }
}

fn at(path: &Path, source: &io::Error) -> String {
    format!("{path:?}: {source}")
}

impl From<StateError> for Failure {
    fn from(error: StateError) -> Self {
        match error {
            StateError::Insecure { path } => Self::new(
                "StateInsecure",
                format!(
                    "{path:?} must be yours alone: a directory with mode 0700, or a file with 0600, and without an ACL"
                ),
            ),
            StateError::InsideStore { path } => Self::new(
                "StateInsecure",
                format!(
                    "{path:?} is inside the store: what is there would be lost with it, so give another --state-dir"
                ),
            ),
            StateError::Io { path, source } => Self::new("StateIo", at(&path, &source)),
        }
    }
}

impl From<LookupError> for Failure {
    fn from(error: LookupError) -> Self {
        let nothing = |path: PathBuf| format!("nothing is at {path:?}");
        match error {
            LookupError::StoreMissing { path } => Self::new("StoreMissing", nothing(path)),
            LookupError::StoreIo { path, source } => Self::new("StoreIo", at(&path, &source)),
            LookupError::State(error) => error.into(),
            LookupError::Corrupt { path } => Self::new(
                "RepoConfigCorrupt",
                format!("{path:?} does not hold a repository ID"),
            ),
            LookupError::Unknown => Self::new(
                "RepositoryUnknown",
                "this store has no configuration here: run `deve init`, `deve init --adopt`, or give --repo",
            ),
            LookupError::PinMismatch => Self::new(
                "PinMismatch",
                "--repo is another repository than the one configured for this store",
            ),
        }
    }
}

impl From<CheckoutError> for Failure {
    fn from(error: CheckoutError) -> Self {
        match error {
            CheckoutError::Exists(path) => Self::new(
                "CheckoutRefused:Exists",
                format!("{path:?} is there already: a checkout makes a new file"),
            ),
            CheckoutError::InsideData(path) => Self::new(
                "CheckoutRefused:InsideData",
                format!("{path:?} is inside the store or the state root"),
            ),
            CheckoutError::Io { path, source } => Self::new("CheckoutIo", at(&path, &source)),
            CheckoutError::Link { path, source } => Self::new(
                "CheckoutIo",
                format!(
                    "{}. The place may have no hard links: leave --output out, and the checkout goes to standard output",
                    at(&path, &source)
                ),
            ),
        }
    }
}

/// What the detail of a start says beside its reason.
pub(super) fn told(detail: &StartDetail) -> String {
    use std::fmt::Write;
    let mut more = String::new();
    if let Some(found) = detail.found {
        write!(more, "found={found}").expect("a string takes everything");
    }
    if let (Some(reason), Some(path)) = (&detail.reason, &detail.path) {
        write!(more, "{:?}", OsStr::from_bytes(&path.0)).expect("a string takes everything");
        if let Some(errno) = detail.errno {
            write!(more, " errno={errno}").expect("a string takes everything");
        }
        if *reason == EndpointReason::TooLong {
            let (length, limit) = (path.0.len(), endpoint::MAX_PATH_BYTES);
            write!(more, " ({length} bytes, limit {limit})").expect("a string takes everything");
        }
        #[cfg(target_os = "macos")]
        more.push_str(" (remove ACLs with chmod -N if applicable)");
        #[cfg(target_os = "linux")]
        more.push_str(" (remove ACLs with setfacl -b -k if applicable)");
        more.push_str(" or use --runtime-dir with a private 0700 directory");
    }
    more
}

/// What to do about a store that a host refused: the copy first (D98). `store` is the real
/// path of the one that was refused.
pub(super) fn advice(code: Code, store: &Path, repo: RepoId) -> Option<String> {
    if !matches!(code, Code::StoreCorrupt | Code::DerivedMissing) {
        return None;
    }
    Some(format!(
        "copy the store directory, then run `deve recover --store {} --repo {}`",
        quoted(store),
        launch::repo_to_hex(repo)
    ))
}

/// A path as one word of a shell. One that would steer the terminal or break the line, or
/// that is no text, takes the form that spells its bytes out. Their digits are octal: every
/// shell ends such a byte after three of them.
fn quoted(path: &Path) -> String {
    use std::fmt::Write;
    if let Some(text) = path.to_str()
        && printable(text) == text
        && !text.contains(['\n', '\t'])
    {
        return format!("'{}'", text.replace('\'', r"'\''"));
    }
    let mut word = String::from("$'");
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'\'' | b'\\' => write!(word, "\\{byte:03o}"),
            b' '..=b'~' => write!(word, "{}", byte as char),
            _ => write!(word, "\\{byte:03o}"),
        }
        .expect("a string takes everything");
    }
    word.push('\'');
    word
}

fn explained(code: Code) -> &'static str {
    match code {
        Code::StoreMissing => "there is no ledger at this path",
        Code::StoreLocked => {
            "another process holds this store. Use its device directory or wait for it to close"
        }
        Code::DeviceLocked => "the device is locked and no host answered in this runtime directory",
        Code::DeviceBusy => {
            "the device is busy. Try again after a connection or folder is released"
        }
        Code::RepeatedCrash => {
            "this store has been involved in three crashes. Stop the device host and start deve host with --store and --repo to open it explicitly"
        }
        Code::FolderStopping => {
            "the previous folder worker is still stopping. Try again when it ends"
        }
        Code::LocksUnsupported => "the store's file system has no file locks",
        Code::SchemaUnsupported => "this version cannot read the store's schema",
        Code::StoreCorrupt => "the store is damaged",
        Code::DerivedMissing => "the store's derived tables are missing or damaged",
        Code::StoreIo => "the system failed on the store's files",
        Code::CounterOverflow => "the store's commit counter is used up",
        Code::PinMismatch => "the store holds another repository",
        Code::LimitsLowered => "the store was written with higher limits than these",
        Code::DeviceKeyUnavailable => "this device's key cannot be read",
        Code::EndpointRefused => "the directory of the sockets cannot be used",
        _ => "the host refused to start",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_local::launch::{FinalError, StartError, TimeoutReason};
    use deve_model::{
        json::{self, Incoming},
        testkit,
        wire::StartFailure,
    };

    const REPO: RepoId = RepoId([0x11; 32]);

    fn start(error: StartError) -> Failure {
        Failure::start(error, Path::new("/no such/store's"), REPO)
    }

    fn refused(code: Code, detail: StartDetail) -> Failure {
        start(StartError::Failed {
            failure: StartFailure { code, detail },
            diagnostic: Some("last words".to_owned()),
        })
    }

    const EMPTY: StartDetail = StartDetail {
        path: None,
        reason: None,
        errno: None,
        found: None,
    };

    /// O11: a file system without hard links has a way out, and the text names it.
    #[test]
    fn a_place_without_hard_links_leads_to_standard_output() {
        let failure = Failure::from(CheckoutError::Link {
            path: "/mnt/new".into(),
            source: io::Error::from_raw_os_error(libc::EOPNOTSUPP),
        });
        assert_eq!(failure.code, "CheckoutIo");
        assert!(failure.text.contains("standard output"), "{}", failure.text);
    }

    #[test]
    fn every_local_failure_has_its_code_and_ends_before_a_request() {
        let io = || io::Error::from(io::ErrorKind::Other);
        let path = || PathBuf::from("/p");
        let cases: [(Failure, &str); 19] = [
            (
                StateError::Insecure { path: path() }.into(),
                "StateInsecure",
            ),
            (StateError::io(path())(io()).into(), "StateIo"),
            (
                LookupError::StoreMissing { path: path() }.into(),
                "StoreMissing",
            ),
            (
                LookupError::StoreIo {
                    path: path(),
                    source: io(),
                }
                .into(),
                "StoreIo",
            ),
            (
                LookupError::State(StateError::io(path())(io())).into(),
                "StateIo",
            ),
            (
                LookupError::Corrupt { path: path() }.into(),
                "RepoConfigCorrupt",
            ),
            (LookupError::Unknown.into(), "RepositoryUnknown"),
            (LookupError::PinMismatch.into(), "PinMismatch"),
            (
                Failure::call(CallError::NoBranch("b".to_owned())),
                "BranchNotFound",
            ),
            (Failure::call(CallError::Unexpected("x")), "HostIo"),
            (
                Failure::call(CallError::Connection(
                    deve_protocol::client::Failure::Protocol,
                )),
                "HostIo",
            ),
            (start(StartError::Final(FinalError::Peer)), "PeerMismatch"),
            (
                start(StartError::Final(FinalError::Version)),
                "IncompatibleClient",
            ),
            (
                start(StartError::Final(FinalError::Capability)),
                "IncompatibleClient",
            ),
            (
                start(StartError::Final(FinalError::Repository)),
                "RepositoryMismatch",
            ),
            (start(StartError::StoreLocked), "StoreLocked"),
            (
                start(StartError::HostStartTimeout {
                    reason: TimeoutReason::Opening,
                    diagnostic: None,
                }),
                "HostStartTimeout",
            ),
            (start(StartError::Io(io())), "HostIo"),
            (Failure::deadline(), "DeadlineExceeded"),
        ];
        for (failure, code) in cases {
            assert_eq!(
                (&failure.code[..], failure.outcome),
                (code, Outcome::Refused)
            );
            assert!(
                !failure.text.is_empty() && !failure.text.contains('\n'),
                "{failure:?}"
            );
            assert!(failure.detail.is_none(), "{code}");
            assert!(failure.start.is_none_or(|start| start.hint.is_none()));
        }
        for (failure, code) in [
            (Failure::usage("no such flag"), "Usage"),
            (PathError::Relative.into(), "InvalidPath"),
        ] {
            assert_eq!((&failure.code[..], failure.outcome), (code, Outcome::Usage));
        }
    }

    #[test]
    fn a_refused_start_keeps_the_hosts_code_and_detail() {
        let found = refused(
            Code::SchemaUnsupported,
            StartDetail {
                found: Some(42),
                ..EMPTY
            },
        );
        assert_eq!(found.code, "SchemaUnsupported");
        assert_eq!(found.detail.as_deref(), Some(r#"{"found":42}"#));
        assert!(found.text.ends_with(": found=42"), "{}", found.text);
        let start = found.start.unwrap();
        assert_eq!(start.host_said.as_deref(), Some("last words"));
        assert_eq!(start.hint, None);

        let long = StartDetail {
            path: Some(deve_model::wire::Bytes(b"/r\x1b".to_vec())),
            reason: Some(EndpointReason::TooLong),
            ..EMPTY
        };
        let long = refused(Code::EndpointRefused, long);
        assert_eq!(long.code, "EndpointRefused");
        assert_eq!(long.start.unwrap().reason, Some(EndpointReason::TooLong));
        assert!(long.text.contains("(3 bytes, limit 103)"), "{}", long.text);
        assert!(!long.text.contains('\u{1b}'));

        for code in [Code::StoreCorrupt, Code::DerivedMissing] {
            let command = format!(
                "copy the store directory, then run `deve recover --store '/no such/store'\\''s' --repo {}`",
                "11".repeat(32)
            );
            assert_eq!(refused(code, EMPTY).start.unwrap().hint, Some(command));
        }
    }

    /// Pasted back, the word is the path, and on the way it steers no terminal.
    #[test]
    fn a_path_in_the_advice_is_one_word_of_a_shell() {
        for path in [
            &b"/plain"[..],
            b"/the user's store \\ $HOME `x`",
            b"/\x1b]0;title\x07 it's \\ here",
            "/\u{202e}\u{e9}".as_bytes(),
            b"/two\nlines\tand 1",
            b"/no text \xff1",
        ] {
            let path = Path::new(OsStr::from_bytes(path));
            let word = quoted(path);
            assert_eq!(printable(&word), word);
            assert_eq!(word.lines().count(), 1, "{word}");
            let script = format!("printf %s {word}");
            let out = std::process::Command::new("bash")
                .args(["-c", &script])
                .output()
                .unwrap();
            assert_eq!(OsStr::from_bytes(&out.stdout), path.as_os_str(), "{word}");
        }
        // D98's form, wherever it can be read.
        assert_eq!(quoted(Path::new("/é it's")), r"'/é it'\''s'");
    }

    /// The detail of every error of the shared examples, taken from the error's own JSON.
    #[test]
    fn the_detail_of_a_refusal_is_the_wires() {
        let mut seen = 0;
        for example in testkit::examples().examples {
            let Some(message) = example.reply.filter(|reply| reply.contains("\"error\":{")) else {
                continue;
            };
            let Ok(Incoming::Error(_, error)) = json::incoming(&message) else {
                panic!("{message}")
            };
            let failure = Failure::call(CallError::Refused(error.into()));
            let value: serde_json::Value = serde_json::from_str(&message).unwrap();
            let code = &value["error"]["data"]["code"];
            assert_eq!(failure.code, *code);
            let detail: serde_json::Value = serde_json::from_str(&failure.detail.unwrap()).unwrap();
            assert_eq!(detail, value["error"]["data"]["detail"], "{code}");
            seen += 1;
        }
        assert!(seen > 30, "{seen} errors");
    }
}
