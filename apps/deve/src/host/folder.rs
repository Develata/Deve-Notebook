//! Local controls on the existing engine queue. No folder filesystem
//! calls here. A logical fault is a refusal on this call alone.
use deve_core::{
    Engine,
    folder::{Controls, Error as Fault},
};
use deve_ledger::store::StoreError;
use deve_model::{code::Code, wire::*};

pub(super) enum Request {
    Status,
    Forget(FolderForget),
}

pub(super) fn run(
    controls: &mut Controls,
    engine: &mut Engine,
    call: Request,
) -> Result<Result<Reply<'static>, Error<'static>>, StoreError> {
    let result = match call {
        Request::Status => controls.status(engine).map(|s| {
            Reply::FolderStatus(FolderStatusResult {
                id: s.id,
                path: Bytes(s.path),
                author: s.author,
                exchange: s.exchange,
                identity: s.identity,
                can_ask: s.can_ask,
                code: s
                    .code
                    .map(|c| ErrorCode::from_name(c.name()).expect("status code on wire")),
            })
        }),
        Request::Forget(req) => controls
            .forget(engine, req.id, req.yes)
            .map(|()| Reply::FolderForget(Empty {})),
    };
    match result {
        Ok(reply) => Ok(Ok(reply)),
        Err(Fault::Store(error)) if !error.is_folder_error() => Err(error),
        Err(Fault::Confirm(info)) => Ok(Err(Error::NeedsConfirmation(FolderConfirmation {
            old: info.old.into_iter().map(Bytes).collect(),
            publishes: info.publishes.into_iter().map(Bytes).collect(),
            incomplete: info.incomplete,
        }))),
        Err(e) => Ok(Err(match e.code() {
            Code::FolderCorrupt => Error::FolderCorrupt(Empty {}),
            Code::FolderVersionUnsupported => Error::FolderVersionUnsupported(Empty {}),
            Code::FolderAlreadyAttached => Error::FolderAlreadyAttached(Empty {}),
            Code::FolderInUse => Error::FolderInUse(Empty {}),
            Code::NoFolder => Error::NoFolder(Empty {}),
            _ => Error::FolderIo(Empty {}),
        })),
    }
}
