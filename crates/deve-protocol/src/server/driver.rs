//! One future owns the reservation, codec and synchronous session.
use super::{
    Answer, Context, Host, Input, Page, Phase, Reservation, Resumed, Session, SessionError, Ticket,
};
use crate::{
    limits::HostLimits,
    transport::{self, Event, Socket, ms},
};
use deve_model::{ActorId, wire::Error, wire::ErrorCode};
use std::{future::poll_fn, task::Poll, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{mpsc, watch},
    time::Instant,
};

/// Completions are sent in order and Close last. A host may answer `hello`
/// from another task; one producer sends everything after that answer.
pub enum Completion {
    /// Session created at hello.
    Opened(Ticket, Option<ActorId>),
    /// Session switch completed, with the engine's author for a new key.
    Bound(Ticket, Option<ActorId>),
    /// One outstanding until Host::reply_free, including a suspended call's error.
    Answer(Answer),
    /// A `stream.resume` judged. It counts as the one outstanding answer.
    Resumed(Ticket, Result<Resumed, Box<Error<'static>>>),
    /// A stream's run of pushes. It counts as the one outstanding answer.
    Pages(u32, Vec<Page>),
    /// Stop input but continue accepting answers. With the store's fatal
    /// cause, also drop the pushes that wait ([Session::fail]).
    Halt(Option<ErrorCode>),
    /// Drain both slots, then send Close: with the store's fatal cause, else
    /// 1001. The sender decides which when it sends this, and the driver takes
    /// nothing after it.
    Close(Option<ErrorCode>),
}

/// Engine end of the bounded completion channel. A host that answers `hello`
/// without its engine holds a second one until it has.
#[derive(Clone)]
pub struct Sender(mpsc::Sender<Completion>);
/// I/O end, consumed by [serve].
pub struct Inbox {
    completions: mpsc::Receiver<Completion>,
    tip: Option<watch::Receiver<u64>>,
}

impl Inbox {
    /// The last commit's number, which wakes streams that have caught up.
    pub fn with_tip(mut self, tip: watch::Receiver<u64>) -> Self {
        self.tip = Some(tip);
        self
    }
    /// The next completion, for a host that drives a [Session] without [serve].
    pub fn try_recv(&mut self) -> Option<Completion> {
        self.completions.try_recv().ok()
    }
}

/// At most one suspended call (reads stop), one answer or run of pushes
/// (until reply_free), two halts (a drain's and a fatal cause's) and one Close
/// can coexist, even before the first receiver poll. This includes a bind queued
/// behind an ordinary call.
pub fn channel() -> (Sender, Inbox) {
    let (tx, rx) = mpsc::channel(5);
    (
        Sender(tx),
        Inbox {
            completions: rx,
            tip: None,
        },
    )
}

impl Sender {
    /// Never waits. A closed connection drops the message and its ticket.
    /// Full indicates a violation of the producer contract.
    pub fn send(&self, message: Completion) -> Result<(), SendError> {
        self.0.try_send(message).map_err(|e| match e {
            mpsc::error::TrySendError::Closed(_) => SendError::Closed,
            mpsc::error::TrySendError::Full(_) => SendError::Full,
        })
    }
}

/// Failed host delivery.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SendError {
    /// The driver is gone.
    #[error("disconnected")]
    Closed,
    /// Too many simultaneous completions.
    #[error("host completion contract violated")]
    Full,
}

/// Driver failure.
#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    /// WebSocket or deadline.
    #[error(transparent)]
    Transport(#[from] transport::Error),
    /// Broken host contract.
    #[error(transparent)]
    Session(#[from] SessionError),
}

/// The WebSocket code of a cause that closes the connection.
fn fatal(cause: ErrorCode) -> u16 {
    cause.disposition().close.expect("a code that closes")
}

async fn changed(mut tip: watch::Receiver<u64>) -> Option<(u64, watch::Receiver<u64>)> {
    tip.changed().await.ok()?;
    let number = *tip.borrow_and_update();
    Some((number, tip))
}

/// Write the fixed HTTP 503 without polling the reader. Use on failed admission.
pub async fn reject(
    io: impl AsyncWrite + Unpin,
    limits: &HostLimits,
) -> Result<(), transport::Error> {
    transport::busy(io, limits.handshake_ms).await
}

/// Upgrade and run until termination. Cancellation drops the inbox, codec,
/// session (notifying the host) and guard. Outstanding tickets still own admission.
///
/// Every `serve` that shares one [`Admission`] must run on one thread: the host
/// reserves a single decode, and two threads could decode at once.
pub async fn serve<S: AsyncRead + AsyncWrite + Unpin, H: Host>(
    io: S,
    reservation: Reservation,
    context: Context,
    host: H,
    inbox: Inbox,
) -> Result<(), DriverError> {
    let _guard = reservation.codec_guard();
    let limits = reservation.limits().clone();
    let session = Session::new(reservation, context, host)?;
    let socket = Socket::upgrade(io, &limits, true).await?;
    drive(
        socket,
        session,
        inbox,
        Some(Instant::now() + ms(limits.hello_ms)),
    )
    .await
}

pub(super) async fn drive<S: AsyncRead + AsyncWrite + Unpin, H: Host>(
    mut socket: Socket<S>,
    mut session: Session<H>,
    inbox: Inbox,
    mut hello: Option<Instant>,
) -> Result<(), DriverError> {
    let mut rx = inbox.completions;
    let mut tip = inbox.tip.map(|mut rx| {
        session.tip(*rx.borrow_and_update());
        Box::pin(changed(rx))
    });
    let start = Instant::now();
    // The host asked for the Close, with this reason; a protocol fault found one.
    let mut closing: Option<Option<ErrorCode>> = None;
    let mut invalid = None;
    let mut sent_close = false;
    poll_fn(|cx| {
        socket.check()?;
        let now = Instant::now();
        let elapsed = (now - start).as_millis() as u64;
        session.expire(elapsed);
        if hello.is_some_and(|end| now >= end) {
            return Poll::Ready(Err(transport::Error::Timeout("hello").into()));
        }
        while let Some(next) = tip.as_mut()
            && let Poll::Ready(result) = next.as_mut().poll(cx)
        {
            tip = result.map(|(number, rx)| {
                session.tip(number);
                Box::pin(changed(rx))
            });
        }
        // Consume pending control messages before allowing another read, up
        // to the host's Close, which is its last word.
        while closing.is_none()
            && !sent_close
            && invalid.is_none()
            && session.phase() != Phase::Closed
        {
            match rx.poll_recv(cx) {
                Poll::Pending => break,
                Poll::Ready(None) => return Poll::Ready(Err(transport::Error::Closed.into())),
                Poll::Ready(Some(message)) => match message {
                    Completion::Opened(t, author) => session.opened(t, author)?,
                    Completion::Bound(t, author) => session.bound(t, author)?,
                    Completion::Answer(a) => {
                        session.reply(a).map_err(|_| SessionError::Unexpected)?
                    }
                    Completion::Resumed(t, result) => session.resumed(t, result)?,
                    Completion::Pages(subscription, pages) => session.pages(subscription, pages),
                    Completion::Halt(cause) => {
                        match cause {
                            Some(_) => session.fail(),
                            None => session.halt(),
                        }
                        hello = None;
                    }
                    Completion::Close(reason) => {
                        session.halt();
                        hello = None;
                        closing = Some(reason);
                    }
                },
            }
        }

        let mut progress = false;
        if let Poll::Ready(result) = socket.flush(cx) {
            result?;
            if sent_close {
                return Poll::Ready(Ok(()));
            }
            if let Some(text) = session.take_reply().or_else(|| session.take_push()) {
                socket.text(text)?;
                progress = true;
            } else if let Some((code, reason)) = if let Some(reason) = closing {
                Some(match reason {
                    Some(cause) => (fatal(cause), cause.name()),
                    None => (1001, ""),
                })
            } else {
                invalid
                    .take()
                    .map(|code| (code, ""))
                    .or_else(|| session.take_close().map(|e| (fatal(e), e.name())))
            } {
                socket.close(code, reason)?;
                sent_close = true;
                progress = true;
            }
        }

        let readable = session.can_read();
        socket.reading(readable)?;
        if readable && let Poll::Ready(event) = socket.read(cx) {
            progress = true;
            match event? {
                Event::Text(text) => session.receive(elapsed, Input::Text(&text))?,
                Event::Binary(len) => session.receive(elapsed, Input::Binary(len))?,
                Event::TooLarge => session.receive(elapsed, Input::TooLarge)?,
                Event::Invalid(code) => {
                    session.disconnect();
                    invalid = Some(code);
                }
                Event::PeerClose => {
                    session.disconnect();
                    sent_close = true;
                }
                Event::Control => {}
            }
            if session.phase() != Phase::AwaitHello {
                hello = None;
            }
            socket.reading(session.can_read())?;
        }
        let assembly = session.deadline().map(|d| start + Duration::from_millis(d));
        socket.arm(cx, hello.into_iter().chain(assembly).min());
        if progress {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}
