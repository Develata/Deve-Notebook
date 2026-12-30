//! Local WebSocket upgrade, framing and per-message clocks.
mod tracker;
use crate::limits::HostLimits;
use futures_util::{Sink, Stream};
use std::{
    pin::{Pin, pin},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    time::{self, Instant, Sleep},
};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async_with_config, client_async_with_config,
    tungstenite::{
        Error as WsError, Message, Utf8Bytes,
        client::IntoClientRequest,
        error::{ProtocolError, SubProtocolError},
        handshake::server::{Request, Response},
        http::{self, header::SEC_WEBSOCKET_PROTOCOL as PROTOCOL},
        protocol::{CloseFrame, Role, WebSocketConfig},
    },
};
pub(crate) use tracker::GREETING_BYTES;
use tracker::Tracked;

const NAME: &str = "deve.v1";
/// A complete HTTP rejection for a listener with no room to upgrade.
pub const BUSY: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// Shared by both endpoints and the allocation probes.
pub fn config(limits: &HostLimits) -> WebSocketConfig {
    let max = Some(limits.wire.message_bytes as usize);
    WebSocketConfig::default()
        .read_buffer_size(limits.read_buffer_bytes)
        .write_buffer_size(0)
        .max_write_buffer_size(limits.write_buffer_bytes() as usize)
        .max_frame_size(max)
        .max_message_size(max)
}

/// Failure outside the JSON-RPC protocol.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// HTTP 503.
    #[error("connection limit reached")]
    Busy,
    /// The peer does not speak this protocol.
    #[error("the peer does not take {NAME}")]
    Subprotocol,
    /// A different WebSocket profile was refused.
    #[error("the peer does not take {0}")]
    Profile(&'static str),
    /// Handshake, hello, read or write.
    #[error("{0} deadline expired")]
    Timeout(&'static str),
    /// No more messages.
    #[error("connection ended")]
    Closed,
    /// The peer said why it ends the connection.
    #[error("the peer closed the connection: {code} {reason}")]
    PeerClosed {
        /// The close code.
        code: u16,
        /// The reason, which may be empty.
        reason: String,
    },
    /// Upgrade or framing error.
    #[error("websocket: {0}")]
    Socket(#[source] Box<dyn std::error::Error + Send + Sync>),
}
impl From<WsError> for Error {
    fn from(e: WsError) -> Self {
        match e {
            WsError::Http(r) if r.status() == 503 => Self::Busy,
            WsError::Http(r) if refuses_subprotocol(&r) => Self::Subprotocol,
            WsError::Protocol(ProtocolError::SecWebSocketSubProtocolError(_)) => Self::Subprotocol,
            _ => Self::Socket(Box::new(e)),
        }
    }
}

/// Whether this is the answer to an offer without the peer's protocol, as the wire document
/// has it: 400 with an empty body. A 400 of another shape says nothing about that.
fn refuses_subprotocol(answer: &http::Response<Option<Vec<u8>>>) -> bool {
    let length = answer.headers().get(http::header::CONTENT_LENGTH);
    answer.status() == 400
        && length.is_some_and(|length| length == "0")
        && answer.body().as_ref().is_none_or(Vec::is_empty)
}

pub(crate) fn ms(n: u32) -> Duration {
    Duration::from_millis(n.into())
}

pub(crate) async fn busy(mut io: impl AsyncWrite + Unpin, limit: u32) -> Result<(), Error> {
    time::timeout(ms(limit), async {
        io.write_all(BUSY).await?;
        io.flush().await
    })
    .await
    .map_err(|_| Error::Timeout("handshake"))?
    .map_err(WsError::Io)?;
    Ok(())
}

pub(crate) enum Event {
    Text(Utf8Bytes),
    Binary(usize),
    TooLarge,
    Invalid(u16),
    PeerClose,
    Control,
}

pub(crate) struct Socket<S> {
    ws: WebSocketStream<Tracked<S>>,
    role: Role,
    /// The codec has given out every whole message it has read.
    empty: bool,
    write: Option<Instant>,
    write_time: Duration,
    control: bool,
    alarm: Option<Pin<Box<Sleep>>>,
    /// What the peer's Close says.
    closed: Option<CloseFrame>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Socket<S> {
    pub async fn upgrade(io: S, limits: &HostLimits, server: bool) -> Result<Self, Error> {
        Self::profile(io, limits, server, NAME, "ws://localhost/").await
    }

    pub(crate) async fn profile(
        io: S,
        limits: &HostLimits,
        server: bool,
        name: &'static str,
        uri: &str,
    ) -> Result<Self, Error> {
        let mut io = Tracked::new(io, ms(limits.wire.read_deadline_ms));
        let cfg = Some(config(limits));
        let mut ws = time::timeout(ms(limits.handshake_ms), async {
            if server {
                accept_hdr_async_with_config(
                    io,
                    |req: &Request, mut res: Response| {
                        if req.headers().get_all(PROTOCOL).iter().any(|h| {
                            h.to_str()
                                .is_ok_and(|s| s.split(',').any(|p| p.trim() == name))
                        }) {
                            res.headers_mut().insert(PROTOCOL, name.parse().unwrap());
                            Ok(res)
                        } else {
                            Err(http::Response::builder()
                                .status(400)
                                .header("Content-Length", "0")
                                .header("Connection", "close")
                                .body(None)
                                .unwrap())
                        }
                    },
                    cfg,
                )
                .await
            } else {
                io.client_upgrade();
                let mut req = uri.into_client_request()?;
                req.headers_mut().insert(PROTOCOL, name.parse().unwrap());
                let (ws, res) = client_async_with_config(req, io, cfg).await?;
                // The codec checks the first value against the offered list.
                if res.headers().get_all(PROTOCOL).iter().count() != 1 {
                    return Err(ProtocolError::SecWebSocketSubProtocolError(
                        SubProtocolError::InvalidSubProtocol,
                    )
                    .into());
                }
                Ok(ws)
            }
        })
        .await
        .map_err(|_| Error::Timeout("handshake"))?
        .map_err(|e| match Error::from(e) {
            Error::Subprotocol if name != NAME => Error::Profile(name),
            e => e,
        })?;
        ws.get_mut().upgraded().map_err(WsError::Io)?;
        Ok(Self {
            ws,
            role: if server { Role::Server } else { Role::Client },
            empty: false,
            write: None,
            write_time: ms(limits.write_ms),
            control: false,
            alarm: None,
            closed: None,
        })
    }

    /// The same connection with a codec as new, for a peer that will be
    /// quiet. The buffers of a codec grow to its largest message and never
    /// shrink. A codec that still holds a byte of either direction stays.
    pub(crate) async fn rest(mut self) -> Self {
        if self.empty && self.write.is_none() && self.ws.get_ref().between_messages() {
            let config = Some(*self.ws.get_config());
            let io = self.ws.into_inner();
            self.ws = WebSocketStream::from_raw_socket(io, self.role, config).await;
        }
        self
    }

    /// Runs or pauses the read deadline. One that has passed is not paused
    /// away: it is the end, as at [Socket::check].
    pub fn reading(&mut self, enabled: bool) -> Result<(), Error> {
        let now = Instant::now();
        let io = self.ws.get_mut();
        if !enabled && io.deadline.is_some_and(|end| end <= now) {
            return Err(Error::Timeout("read"));
        }
        io.reading(enabled, now);
        Ok(())
    }
    pub fn check(&self) -> Result<(), Error> {
        let now = Instant::now();
        if self.write.is_some_and(|end| end <= now) {
            return Err(Error::Timeout("write"));
        }
        if self.ws.get_ref().deadline.is_some_and(|end| end <= now) {
            return Err(Error::Timeout("read"));
        }
        Ok(())
    }
    // Register the earliest wakeup *after* polling the codec: a Pending
    // read can have consumed any number of partial frames.
    pub fn arm(&mut self, cx: &mut Context<'_>, other: Option<Instant>) {
        if let Some(end) = [other, self.write, self.ws.get_ref().deadline]
            .into_iter()
            .flatten()
            .min()
        {
            let alarm = self
                .alarm
                .get_or_insert_with(|| Box::pin(time::sleep_until(end)));
            if alarm.deadline() != end {
                alarm.as_mut().reset(end);
            }
            if alarm.as_mut().poll(cx).is_ready() {
                cx.waker().wake_by_ref();
            }
        }
    }
    pub(crate) fn read_greeting(&mut self, cx: &mut Context<'_>) -> Poll<Result<Event, Error>> {
        if self.ws.get_mut().prefix.get_or_insert_default().full() {
            return Poll::Ready(Ok(Event::TooLarge));
        }
        let event = self.read(cx);
        let prefix = self.ws.get_mut().prefix.as_mut().unwrap();
        if prefix.full() {
            return Poll::Ready(Ok(Event::TooLarge));
        }
        if matches!(event, Poll::Ready(Ok(Event::Text(_) | Event::Binary(_)))) {
            prefix.ahead -= 1;
        }
        event
    }

    pub(crate) fn named(&mut self) -> Result<(), Error> {
        self.ws.get_mut().prefix = None;
        self.reading(false)
    }

    pub fn read(&mut self, cx: &mut Context<'_>) -> Poll<Result<Event, Error>> {
        if self.control {
            return Poll::Pending;
        }
        self.ws.get_mut().reads = 8;
        let item = Pin::new(&mut self.ws).poll_next(cx);
        self.empty = item.is_pending();
        let item = std::task::ready!(item).ok_or(Error::Closed)?;
        Poll::Ready(Ok(match item {
            Ok(Message::Text(s)) => Event::Text(s),
            Ok(Message::Binary(b)) => Event::Binary(b.len()),
            Ok(m @ (Message::Ping(_) | Message::Close(_))) => {
                self.control = true;
                self.write
                    .get_or_insert_with(|| Instant::now() + self.write_time);
                if let Message::Close(frame) = m {
                    self.closed = frame;
                    Event::PeerClose
                } else {
                    Event::Control
                }
            }
            Ok(_) => Event::Control,
            Err(WsError::Capacity(_)) => Event::TooLarge,
            Err(WsError::Utf8(_)) => Event::Invalid(1007),
            Err(WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake)) => {
                return Poll::Ready(Err(Error::Closed));
            }
            Err(WsError::Protocol(_)) => Event::Invalid(1002),
            Err(e) => return Poll::Ready(Err(e.into())),
        }))
    }
    // Only after a successful flush. The sink takes ownership synchronously,
    // even on WouldBlock. No queue between the two session slots and the codec.
    fn send(&mut self, msg: Message) -> Result<(), Error> {
        // Reading a ping can start the pong clock between flush and handoff.
        self.check()?;
        self.write
            .get_or_insert_with(|| Instant::now() + self.write_time);
        Pin::new(&mut self.ws).start_send(msg)?;
        Ok(())
    }
    pub fn ping(&mut self) -> Result<(), Error> {
        self.send(Message::Ping(Default::default()))
    }
    pub fn text(&mut self, text: String) -> Result<(), Error> {
        self.send(Message::text(text))
    }
    pub fn close(&mut self, code: u16, reason: &'static str) -> Result<(), Error> {
        self.send(Message::Close(Some(CloseFrame {
            code: code.into(),
            reason: reason.into(),
        })))
    }
    pub fn flush(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        if self.write.is_some() {
            std::task::ready!(Pin::new(&mut self.ws).poll_flush(cx))?;
            self.check()?;
            self.write = None;
            self.control = false;
        }
        Poll::Ready(Ok(()))
    }
}

pub(crate) type Text = Utf8Bytes;
impl<S: AsyncRead + AsyncWrite + Unpin> Socket<S> {
    pub(crate) async fn drained(&mut self) -> Result<(), Error> {
        std::future::poll_fn(|cx| {
            self.check()?;
            let r = self.flush(cx);
            self.arm(cx, None);
            r
        })
        .await
    }
    pub async fn exchange(&mut self, request: String) -> Result<Text, Error> {
        self.text(request)?;
        self.drained().await?;
        self.message().await
    }
    /// The next text message. A wait that is dropped leaves the read
    /// deadline running and may leave a pong unsent, so the socket is not for
    /// use after it: a caller drops both.
    pub async fn message(&mut self) -> Result<Text, Error> {
        match self.message_or(pin!(std::future::pending())).await? {
            Some(text) => Ok(text),
            None => unreachable!("a pending future never completes"),
        }
    }
    /// [Socket::message], given up when `stop` completes: `None`, and the
    /// socket stays in use, which dropping the future would not allow. `stop`
    /// is polled only while a message is awaited, never while a pong or a close
    /// is on its way out. A message that is half here when this returns, with
    /// or without a whole one before it, keeps what is left of its read
    /// deadline, which does not run until the next call.
    pub async fn message_or(
        &mut self,
        mut stop: Pin<&mut impl Future<Output = ()>>,
    ) -> Result<Option<Text>, Error> {
        self.reading(true)?;
        loop {
            let event = std::future::poll_fn(|cx| {
                // A deadline that has passed is the end, whatever the caller
                // would give up.
                self.check()?;
                if stop.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Ok(None));
                }
                let r = self.read(cx);
                self.arm(cx, None);
                r.map_ok(Some)
            })
            .await?;
            let Some(event) = event else {
                self.reading(false)?;
                return Ok(None);
            };
            match event {
                Event::Text(s) => {
                    self.reading(false)?;
                    return Ok(Some(s));
                }
                Event::Control => self.drained().await?,
                other => {
                    let code = match other {
                        Event::Invalid(c) => Some(c),
                        Event::TooLarge => Some(1009),
                        Event::Binary(_) => Some(1003),
                        _ => None,
                    };
                    self.reading(false)?;
                    if let Some(code) = code {
                        self.close(code, "")?;
                    }
                    let said = self.closed.take();
                    // The peer that has closed may be gone before the answer to that is out.
                    let drained = self.drained().await;
                    if let Some(said) = said {
                        return Err(Error::PeerClosed {
                            code: said.code.into(),
                            reason: said.reason.to_string(),
                        });
                    }
                    drained?;
                    return Err(Error::Closed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
