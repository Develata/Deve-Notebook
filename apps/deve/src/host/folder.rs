//! Local controls on the existing engine queue. No folder filesystem
//! calls here. A logical fault is a refusal on this call alone.
use deve_core::{
    Engine,
    folder::{Controls, Error as Fault},
};
use deve_ledger::store::StoreError;
use deve_model::{code::Code, wire::*};

mod link;
mod review;
mod watcher;
mod worker;

pub(super) use link::{Answer, Link, Tail};

pub(super) enum Request {
    Attach(FolderAttach),
    Detach,
    Scan(FolderScan),
    Resume(FolderTarget),
    Restore(FolderTarget),
    Move(FolderPath),
    Kept(FolderOffset),
    Export(FolderExport),
    Discard(FolderCopy),
    Candidates(FolderOffset),
    CandidateShow(FolderShowCandidate),
    Marks(FolderMarks),
    MarkShow(FolderShowMark),
    MarkClear(FolderMarkId),
    Problems(FolderOffset),
    Status,
    Forget(FolderForget),
}

impl Request {
    pub fn asynchronous(&self) -> bool {
        !matches!(self, Self::Status | Self::Forget(_) | Self::Problems(_))
    }
}

pub(super) fn run(
    snapshot: Option<&link::Snapshot>,
    controls: &mut Controls,
    engine: &mut Engine,
    call: Request,
) -> Result<Result<Reply<'static>, Error<'static>>, StoreError> {
    let progress = snapshot.map(|s| s.progress.as_ref());
    let result = match call {
        Request::Problems(item) => {
            let all = progress.map_or(&[][..], |s| s.problems.as_slice());
            let (range, next) = review::page(item.offset, all.len());
            let problems = all[range]
                .iter()
                .map(|p| FolderProblem {
                    doc: p.node,
                    path: p
                        .path
                        .as_ref()
                        .map(|p| Bytes(p.as_os_str().as_encoded_bytes().to_vec())),
                    code: p.code.and_then(|c| ErrorCode::from_name(c.name())),
                    system: p.system.map(|n| n as u32),
                    missing: p.missing,
                    since: p.since,
                })
                .collect();
            Ok(Reply::FolderProblems(FolderProblemPage { problems, next }))
        }
        Request::Status => controls.status(engine).map(|s| {
            Reply::FolderStatus(FolderStatusResult {
                id: s.id,
                path: Bytes(s.path),
                author: s.author,
                exchange: s.exchange,
                identity: s.identity,
                can_ask: s.can_ask,
                candidates: s.candidates,
                code: s
                    .code
                    .and_then(|c| ErrorCode::from_name(c.name()))
                    .or_else(|| snapshot.and_then(|s| s.code)),
                deveignore_line: snapshot
                    .filter(|_| s.code.is_none())
                    .and_then(|s| s.deveignore_line),
                system: snapshot.filter(|_| s.code.is_none()).and_then(|s| s.system),
                scanning: snapshot.is_some_and(|s| s.scanning),
                watcher: snapshot.is_some_and(|s| s.watcher),
                since: snapshot.and_then(|s| s.since),
                last_scan: progress.and_then(|s| s.last_scan),
                problems: progress.map_or(0, |s| s.problems.len() as u64),
                largest: progress
                    .and_then(|s| s.largest)
                    .map(|(n, _)| Bytes(n.to_vec())),
                largest_size: progress.and_then(|s| s.largest).map_or(0, |(_, n)| n),
                holder: progress.and_then(|s| s.holder),
                changed: progress.and_then(|s| s.restored).map(|v| v.0),
                recognised: progress.and_then(|s| s.restored).map(|v| v.1),
                missing: progress.and_then(|s| s.restored).map(|v| v.2),
            })
        }),
        Request::Forget(req) => controls
            .forget(engine, req.id, req.yes)
            .map(|()| Reply::FolderForget(Empty {})),
        _ => unreachable!("folder thread request"),
    };
    match result {
        Ok(reply) => Ok(Ok(reply)),
        Err(Fault::Store(error)) if !error.is_folder_error() => Err(error),
        Err(Fault::Confirm(info)) => Ok(Err(Error::NeedsConfirmation(FolderConfirmation {
            old: info.old.into_iter().map(Bytes).collect(),
            publishes: info.publishes.into_iter().map(Bytes).collect(),
            incomplete: info.incomplete,
        }))),
        Err(e) => Ok(Err(refusal(e.code()))),
    }
}

fn describe(e: Fault) -> Error<'static> {
    match e {
        Fault::Ignore { code, line } => {
            let issue = FolderIssue {
                deveignore_line: Some(line),
            };
            if code == Code::NotUtf8 {
                Error::NotUtf8(issue)
            } else {
                Error::FolderIo(issue)
            }
        }
        Fault::MissingAuthor { device, author } => Error::FolderAuthorMissing(FolderGrant {
            device: Some(device),
            author,
        }),
        Fault::Unsupported {
            filesystem,
            operation,
            ..
        } => Error::FolderUnsupported(FolderTrial {
            filesystem: Bytes(filesystem.into_bytes()),
            operation: Bytes(operation.as_bytes().to_vec()),
        }),
        _ => refusal(e.code()),
    }
}

fn refusal(code: Code) -> Error<'static> {
    match code {
        Code::FolderBoundElsewhere => Error::FolderBoundElsewhere(Empty {}),
        Code::FolderUnsupported => Error::FolderUnsupported(FolderTrial {
            filesystem: Bytes(Vec::new()),
            operation: Bytes(Vec::new()),
        }),
        Code::LowSpace => Error::LowSpace(Empty {}),
        Code::OldFilesFull => Error::OldFilesFull(Empty {}),
        Code::PathBlocked => Error::PathBlocked(Empty {}),
        Code::NotUtf8 => Error::NotUtf8(FolderIssue {
            deveignore_line: None,
        }),
        Code::FileTooLarge => Error::FileTooLarge(Empty {}),
        Code::KeptFull => Error::KeptFull(Empty {}),
        Code::Ignored => Error::Ignored(Empty {}),
        Code::HardLinked => Error::HardLinked(Empty {}),
        Code::WatcherFailed => Error::WatcherFailed(Empty {}),
        Code::BaseNotRepresentable => Error::BaseNotRepresentable(Empty {}),
        Code::TooManyChanges => Error::TooManyChanges(Empty {}),
        Code::CapacityExceeded => Error::CapacityExceeded(Empty {}),
        Code::FolderCorrupt => Error::FolderCorrupt(Empty {}),
        Code::FolderVersionUnsupported => Error::FolderVersionUnsupported(Empty {}),
        Code::FolderAlreadyAttached => Error::FolderAlreadyAttached(Empty {}),
        Code::FolderInUse => Error::FolderInUse(Empty {}),
        Code::FolderHalted => Error::FolderHalted(Empty {}),
        Code::FolderRestored => Error::FolderRestored(Empty {}),
        Code::FolderAuthorMissing => Error::FolderAuthorMissing(FolderGrant {
            device: None,
            author: None,
        }),
        Code::ClockUnavailable => Error::ClockUnavailable(Empty {}),
        Code::NoFolder => Error::NoFolder(Empty {}),
        Code::FolderIo => Error::FolderIo(FolderIssue {
            deveignore_line: None,
        }),
        Code::SignRefused => Error::SignRefused(Empty {}),
        Code::DeviceKeyUnavailable => Error::DeviceKeyUnavailable(Empty {}),
        // The ledger can also reject a plan for a reason this builder
        // did not anticipate. The original reason stays in the core
        // error. As for doc.edit, the wire detail is empty.
        _ => Error::BuilderDefect(Empty {}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_rejections_are_not_disk_failures() {
        let later = Fault::Rejected("LaterReason".into());
        assert!(later.to_string().contains("LaterReason"));
        for (error, expected) in [
            (later, ErrorCode::BuilderDefect),
            (Fault::Code(Code::BuilderDefect), ErrorCode::BuilderDefect),
            (Fault::Code(Code::SignRefused), ErrorCode::SignRefused),
            (
                Fault::Code(Code::DeviceKeyUnavailable),
                ErrorCode::DeviceKeyUnavailable,
            ),
            (
                Fault::Code(Code::ClockUnavailable),
                ErrorCode::ClockUnavailable,
            ),
            (
                Fault::Io(std::io::Error::other("drive")),
                ErrorCode::FolderIo,
            ),
        ] {
            assert_eq!(describe(error).code(), expected);
        }
    }
}
