//! The same host-signed request, whether made by an editor or by the
//! tree. One turn transfers at most one part or one detail page.
use super::socket::{Lost, Round, Socket, observe};
use crate::{
    Driver,
    files::Writing,
    policy::{Evidence, Next, decide},
    submission::Frozen,
};
use deve_editor::Code;
use deve_model::wire::*;
use deve_protocol::client::Failure;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

pub(super) async fn status<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    q: RequestStatus,
) -> Round<Result<Next, ErrorCode>> {
    match socket.call(&Call::RequestStatus(q)).await? {
        Ok(Reply::RequestStatus(s)) => Ok(Ok(decide(Evidence::Status(s.outcome)))),
        Err(code) => Ok(Err(code)),
        _ => Err(Failure::Protocol.into()),
    }
}

/// None means another part is due. The sender records the first attempt
/// only after the negotiated request bound has been checked.
pub(super) async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    work: &Frozen,
    upload: &mut Option<RequestId>,
    parts: bool,
    on_send: impl FnOnce(),
) -> Round<Option<Next>> {
    if work.plan.bytes().len() > socket.limits.request_bytes as usize {
        return Ok(Some(Next::Hold(ErrorCode::RequestTooLarge)));
    }
    on_send();
    let r = if work.wide || parts {
        match socket.step(&work.plan).await? {
            Ok(None) => {
                *upload = Some(work.id());
                return Ok(None);
            }
            result => {
                *upload = None;
                result.map(Option::unwrap)
            }
        }
    } else {
        match socket.call(&work.direct()).await? {
            Err(ErrorCode::RequestTooLarge) => {
                // Only the JSON envelope did not fit.
                return Ok(None);
            }
            result => result,
        }
    };
    Ok(Some(match r {
        Ok(Reply::Command(w) | Reply::WriteFinish(w)) => {
            let WriteOutcome::Receipt(r) = w.outcome else {
                return Err(Failure::Protocol.into());
            };
            decide(Evidence::Answer(r))
        }
        Err(code) => decide(Evidence::Error(code)),
        _ => return Err(Failure::Protocol.into()),
    }))
}

type Written = io::Result<Option<Box<Writing>>>;

pub(super) async fn page<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    driver: &Driver,
    writing: Box<Writing>,
) -> Round<Result<Written, ErrorCode>> {
    let call = Call::RequestDetail(writing.next.clone());
    match socket.call(&call).await? {
        Ok(Reply::RequestDetail(RequestDetailResult {
            content: DetailPage::Detail(b),
        })) => {
            if !writing.expects(&b.0) {
                return Err(Lost::Contradiction);
            }
            let io = record(
                driver,
                tokio::time::sleep(crate::policy::SLOW),
                move |files| writing.append(files, &b.0),
            )
            .await?;
            Ok(Ok(io))
        }
        Err(code) => Ok(Err(code)),
        _ => Err(Failure::Protocol.into()),
    }
}

/// None in the reason means RequestConflict, whose record has no receipt.
pub(super) async fn reject(
    driver: &Driver,
    work: &Frozen,
    next: Next,
) -> Round<(Written, Option<Code>)> {
    debug_assert!(matches!(next, Next::Record(_) | Next::RecordConflict));
    let (key, digest) = work.identity();
    let id = work.id();
    let plan = work.plan.clone();
    let receipt = if let Next::Record(r) = next {
        Some(r)
    } else {
        None
    };
    let reason = receipt.as_ref().map(|r| match &r.state {
        ReceiptState::Rejected(rejection) => Code::from(rejection.code.name()),
        _ => unreachable!("already classified"),
    });
    let io = record(
        driver,
        tokio::time::sleep(crate::policy::SLOW),
        move |files| files.record(key, id, digest, plan.bytes(), receipt.as_deref()),
    )
    .await?;

    Ok((io, reason))
}

pub(super) async fn record(
    driver: &Driver,
    alarm: impl Future,
    write: impl FnOnce(&crate::Files) -> io::Result<Option<Box<Writing>>> + Send + 'static,
) -> Round<io::Result<Option<Box<Writing>>>> {
    let mut alarm = std::pin::pin!(alarm);
    let operation = async {
        driver
            .records
            .write(write)?
            .await
            .map_err(io::Error::other)?
    };
    // Only shutdown can detach an overdue local write.
    observe(&driver.hub, operation, false, |cx, slow| {
        slow || alarm.as_mut().poll(cx).is_ready()
    })
    .await
}
