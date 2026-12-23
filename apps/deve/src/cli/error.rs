//! From every error to its one stable code (S2 §8; P7, "Codes of the CLI only").

use super::{output::Outcome, path::PathError};
use crate::{
    endpoint, launch,
    session::CallError,
    state::{LookupError, StateError},
};
use deve_model::{
    RepoId,
    code::Code,
    json::Encode,
    wire::{EndpointReason, StartDetail},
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
    /// What to do about it. Bytes, so that a path in it stays the path.
    pub hint: Option<Vec<u8>>,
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

    /// The arguments cannot be understood.
    pub fn usage(text: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::Usage,
            ..Self::new("Usage", text)
        }
    }

    /// An error on the way to a host.
    pub fn host_io(error: impl ToString) -> Self {
        Self::new("HostIo", error.to_string())
    }

    /// `--deadline-ms` ran out before a request was published.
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
            StartError::Final(FinalError::Version | FinalError::Capability) => Self::new(
                "IncompatibleClient",
                "the running host is of another version: stop it, and run the command again",
            ),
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
                format!("{path:?} must be a directory of yours alone, mode 0700, without an ACL"),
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

impl From<CallError> for Failure {
    fn from(error: CallError) -> Self {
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

/// What to do about a store that a host refused: the copy first (D98).
pub(super) fn advice(code: Code, store: &Path, repo: RepoId) -> Option<Vec<u8>> {
    if !matches!(code, Code::StoreCorrupt | Code::DerivedMissing) {
        return None;
    }
    let store = store.canonicalize().unwrap_or_else(|_| store.to_owned());
    let mut said = b"copy the store directory, then run `deve recover --store ".to_vec();
    quote(&mut said, store.as_os_str().as_bytes());
    said.extend_from_slice(format!(" --repo {}`", launch::repo_to_hex(repo)).as_bytes());
    Some(said)
}

/// One word of a POSIX shell.
fn quote(out: &mut Vec<u8>, word: &[u8]) {
    out.push(b'\'');
    for &byte in word {
        match byte {
            b'\'' => out.extend_from_slice(b"'\\''"),
            byte => out.push(byte),
        }
    }
    out.push(b'\'');
}

fn explained(code: Code) -> &'static str {
    match code {
        Code::StoreMissing => "there is no ledger at this path",
        Code::StoreLocked => "another process holds the store, and answers at no endpoint here",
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
    use crate::launch::{FinalError, StartError, TimeoutReason};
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
            (CallError::NoBranch("b".to_owned()).into(), "BranchNotFound"),
            (CallError::Unexpected("x").into(), "HostIo"),
            (
                CallError::Connection(deve_protocol::client::Failure::Protocol).into(),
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
            assert_eq!(
                refused(code, EMPTY).start.unwrap().hint,
                Some(command.into_bytes())
            );
        }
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
            let code = error.code().name();
            let failure = Failure::from(CallError::Refused(error.into()));
            assert_eq!(failure.code, code);
            let value: serde_json::Value = serde_json::from_str(&message).unwrap();
            let detail: serde_json::Value = serde_json::from_str(&failure.detail.unwrap()).unwrap();
            assert_eq!(detail, value["error"]["data"]["detail"], "{code}");
            seen += 1;
        }
        assert!(seen > 30, "{seen} errors");
    }
}
