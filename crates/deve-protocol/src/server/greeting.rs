//! The unattached end of a local socket. Only a checked hello crosses
//! the wait for an instance. It can become exactly one session.
use super::{Context, DriverError, Host, Inbox, Reservation, Session, driver::drive};
use crate::{
    limits::HostLimits,
    transport::{self, Event, Socket, ms},
};
use deve_model::{
    RepoId,
    json::{self, Encode, Outgoing, Refusal},
    wire::*,
};
use std::future::poll_fn;
use tokio::io::{AsyncRead, AsyncWrite};

/// A valid first call, without a store, engine queue or client slot.
pub struct Greeting<S> {
    socket: Socket<S>,
    id: Box<str>,
    bytes: usize,
    /// The client's external pin.
    pub repo: RepoId,
    /// Raw absolute path as resolved by the client.
    pub instance: Bytes,
    /// Public creation material, supplied by init alone.
    pub descriptor: Option<Creation>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Greeting<S> {
    /// Report an opening or admission error and end this attempt.
    pub async fn refuse(mut self, failure: StartFailure) -> Result<(), transport::Error> {
        answer(&mut self.socket, Some(&self.id), Error::OpenFailed(failure)).await?;
        Ok(())
    }

    /// Use the same socket, including any frames already buffered at upgrade.
    pub async fn serve(
        self,
        reservation: Reservation,
        context: Context,
        host: impl Host,
        inbox: Inbox,
    ) -> Result<(), DriverError> {
        let _guard = reservation.codec_guard();
        let mut session = Session::new(reservation, context, host)?;
        session.named(&self.id, self.bytes);
        drive(self.socket, session, inbox, None).await
    }
}

async fn answer<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    id: Option<&str>,
    e: Error<'_>,
) -> Result<bool, transport::Error> {
    socket.text(Outgoing::Error(id, &e).to_json())?;
    socket.drained().await?;
    let code = e.code();
    if let Some(n) = code.disposition().close {
        socket.close(n, code.name())?;
        socket.drained().await?;
        return Ok(false);
    }
    Ok(true)
}

/// Only upgrade and receipt of a valid name have a server deadline.
/// Opening, repair and waiting for capacity do not run the hello clock.
pub async fn greet<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    limits: &HostLimits,
) -> Result<Option<Greeting<S>>, transport::Error> {
    let socket = Socket::upgrade(io, limits, true).await?;
    tokio::time::timeout(ms(limits.hello_ms), first(socket, limits))
        .await
        .map_err(|_| transport::Error::Timeout("hello"))?
}

async fn first<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: Socket<S>,
    limits: &HostLimits,
) -> Result<Option<Greeting<S>>, transport::Error> {
    loop {
        let event = poll_fn(|cx| {
            socket.check()?;
            let read = socket.read_greeting(cx);
            socket.arm(cx, None);
            read
        })
        .await?;
        let mut id = None;
        let error = match event {
            Event::Text(text) => {
                let result = match json::parse_call(&text) {
                    Ok(None) => continue,
                    Err(Refusal::Close(code)) => {
                        socket.close(code.disposition().close.unwrap(), code.name())?;
                        socket.drained().await?;
                        return Ok(None);
                    }
                    Err(Refusal::Answer(e)) => Err(e),
                    Ok(Some(env)) => {
                        id = Some(env.id.to_string());
                        decode(env, limits)
                    }
                };
                match result {
                    Ok((repo, instance, descriptor)) => {
                        socket.named()?;
                        return Ok(Some(Greeting {
                            socket,
                            id: id.unwrap().into_boxed_str(),
                            bytes: text.len(),
                            repo,
                            instance,
                            descriptor,
                        }));
                    }
                    Err(e) => e,
                }
            }
            Event::Control => {
                socket.drained().await?;
                continue;
            }
            Event::PeerClose => {
                socket.drained().await?;
                return Ok(None);
            }
            Event::Invalid(code) => {
                socket.close(code, "")?;
                socket.drained().await?;
                return Ok(None);
            }
            Event::TooLarge => Error::MessageTooLarge(ByteLimit {
                limit: limits.wire.message_bytes.min(transport::GREETING_BYTES),
            }),
            Event::Binary(_) => Error::InvalidRequest(InvalidRequestDetail {
                reason: InvalidRequestReason::Binary,
            }),
        };
        if !answer(&mut socket, id.as_deref(), error).await? {
            return Ok(None);
        }
    }
}

fn decode(
    env: json::Envelope<'_>,
    limits: &HostLimits,
) -> Result<(RepoId, Bytes, Option<Creation>), Error<'static>> {
    let options = json::Options {
        window_min_bytes: limits.wire.window_min_bytes,
        whole_text: false,
    };
    let mut scratch = json::Scratch::default();
    let Call::Hello(h) = env.method(false)?.decode(options, &mut scratch)? else {
        unreachable!("hello required")
    };
    if !h.required_capabilities.is_empty() {
        return Err(Error::IncompatibleClient(IncompatibleDetail {
            reason: IncompatibleReason::Capability(MissingCapability { index: 0 }),
        }));
    }
    Ok((h.repo, h.instance, h.descriptor))
}
