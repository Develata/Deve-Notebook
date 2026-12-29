//! A connection to one peer, apart from every store. A session has it while
//! there is something to exchange. Between two sessions the process looks
//! after it, and no store needs to be open.
use super::session::io::Port;
use super::session::{Binding, Progress, Retry};
use deve_ledger::store::DeliveryPosition;
use deve_model::{
    RepoId, SignerKey,
    wire::{Bytes, Digest, sync::*},
};
use deve_protocol::{
    sync::{ReadError, Socket},
    transport,
};
use std::{
    cell::Cell,
    future::poll_fn,
    pin::{Pin, pin},
    rc::Rc,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::{self, Instant, Sleep},
};

type Result<T> = std::result::Result<T, Abort>;
type Report = Box<dyn Fn(bool, &Progress)>;

const SILENCE: Duration = Duration::from_secs(30);
const PING: Duration = Duration::from_secs(10);

pub(in crate::host) trait Stream: AsyncRead + AsyncWrite + Unpin {}
impl<S: AsyncRead + AsyncWrite + Unpin> Stream for S {}

// The codec hides control frames. Observe incoming bytes below it so
// that pongs keep a queued or quiet connection alive. The separate
// fixed deadlines for partial frames, pushes and assembly still apply.
pub(super) struct Watched(Box<dyn Stream>, Rc<Cell<Instant>>);
impl Watched {
    pub fn new(io: impl Stream + 'static) -> (Self, Rc<Cell<Instant>>) {
        let last_read = Rc::new(Cell::new(Instant::now()));
        (Self(Box::new(io), last_read.clone()), last_read)
    }
}
impl AsyncRead for Watched {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let n = buf.filled().len();
        let result = Pin::new(&mut self.0).poll_read(cx, buf);
        if buf.filled().len() > n {
            self.1.set(Instant::now())
        }
        result
    }
}
impl AsyncWrite for Watched {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// The socket with the clocks that hold whether or not a store is open.
pub(super) struct Wire {
    binding: Digest,
    socket: Socket<Watched>,
    last_read: Rc<Cell<Instant>>,
    silence: Pin<Box<Sleep>>,
    ping: Pin<Box<Sleep>>,
    /// Read, and not yet taken by its lane.
    pub pending: Option<Push>,
    #[cfg(test)]
    pub handoff: Box<dyn Fn(&Push) -> bool>,
    #[cfg(test)]
    pub ignore: Box<dyn Fn(&Push) -> bool>,
}
impl Wire {
    /// The peer has said nothing for too long, not even a pong, or `earlier`
    /// has passed.
    pub fn silent(&mut self, cx: &mut Context<'_>, earlier: Option<Instant>) -> bool {
        let silence = self.last_read.get() + SILENCE;
        let end = earlier.map_or(silence, |t| t.min(silence));
        if self.silence.deadline() != end {
            self.silence.as_mut().reset(end)
        }
        self.silence.as_mut().poll(cx).is_ready()
    }

    /// Read at most one push. A credit goes to its lane at once, data waits in
    /// `pending`. The answer is the last word of the peer.
    pub fn read(&mut self, lanes: &Lanes, cx: &mut Context<'_>) -> Result<Option<Result<()>>> {
        let Poll::Ready(input) = self.socket.poll_read(cx) else {
            return Ok(None);
        };
        let push = input.map_err(|e| match e {
            ReadError::Abort(a) => a,
            _ => Abort::Reset,
        })?;
        #[cfg(test)]
        if (self.ignore)(&push) {
            cx.waker().wake_by_ref();
            return Ok(None);
        }
        match push {
            Push::Stop(key) | Push::Abort(key, _) if key != self.binding => Err(Abort::Protocol),
            Push::Stop(_) => Ok(Some(Ok(()))),
            Push::Abort(_, reason) => Ok(Some(Err(reason))),
            Push::Credit { ref lane, .. } => {
                lanes.of(lane).credit(lanes.remote(), push)?;
                cx.waker().wake_by_ref();
                Ok(None)
            }
            Push::Data { .. } => {
                self.pending = Some(push);
                Ok(None)
            }
        }
    }

    pub fn flush(&mut self, cx: &mut Context<'_>) -> Poll<Result<()>> {
        self.socket.poll_flush(cx).map_err(|_| Abort::Reset)
    }

    /// Only after a flush, and only to a peer that may still hear from us.
    pub fn start(&mut self, push: &Push) -> Result<()> {
        #[cfg(test)]
        if !(self.handoff)(push) {
            return Err(Abort::Reset);
        }
        self.socket.start(push).map_err(|_| Abort::Reset)
    }

    /// After a flush: show the peer that we are here. True if a ping is on its
    /// way out.
    pub fn ping(&mut self, cx: &mut Context<'_>) -> Result<bool> {
        if self.ping.as_mut().poll(cx).is_pending() {
            return Ok(false);
        }
        self.socket.ping().map_err(|_| Abort::Reset)?;
        self.ping.as_mut().reset(Instant::now() + PING);
        cx.waker().wake_by_ref();
        Ok(true)
    }

    /// Say why the connection ends, if that needs no waiting.
    pub async fn leave(&mut self, reason: Abort) {
        poll_fn(|cx| {
            if matches!(self.flush(cx), Poll::Ready(Ok(())))
                && self
                    .socket
                    .start(&Push::Abort(self.binding, reason.clone()))
                    .is_ok()
            {
                let _ = self.flush(cx);
            }
            Poll::Ready(())
        })
        .await
    }

    /// The last push of this end, for as long as a write may take.
    pub async fn finish(&mut self, result: &Result<()>) {
        let last = match result {
            Err(reason) => Push::Abort(self.binding, reason.clone()),
            Ok(()) => Push::Stop(self.binding),
        };
        let _ = time::timeout(Duration::from_secs(5), async {
            poll_fn(|cx| self.socket.poll_flush(cx)).await?;
            self.socket.start(&last)?;
            poll_fn(|cx| self.socket.poll_flush(cx)).await
        })
        .await;
    }
}

/// What both ends have counted, and who hears about it. Our own lane first.
pub(super) struct Lanes {
    pub ports: [Port; 2],
    pub retry: Rc<Retry>,
    pub report: Report,
}
impl Lanes {
    pub fn local(&self) -> &EndPoint {
        &self.ports[0].source
    }
    pub fn remote(&self) -> &EndPoint {
        &self.ports[1].source
    }
    pub fn of(&self, lane: &EndPoint) -> &Port {
        &self.ports[usize::from(lane != self.local())]
    }
}

/// Where both ends stood when nothing was left to exchange.
pub(super) struct Rested {
    pub at: DeliveryPosition,
    /// The rules that the peer can check, from its Hello.
    pub versions: Arc<Bytes>,
}

pub(in crate::host) struct Peer {
    pub key: SignerKey,
    pub repo: RepoId,
    pub(super) wire: Wire,
    pub(super) lanes: Lanes,
    /// None until the first comparison is over, and while a session runs.
    pub(super) rested: Option<Rested>,
}
impl Peer {
    pub(super) fn new(
        (key, repo): (SignerKey, RepoId),
        local: EndPoint,
        Binding(binding): Binding,
        (socket, last_read): (Socket<Watched>, Rc<Cell<Instant>>),
        retry: Rc<Retry>,
        report: impl Fn(bool, &Progress) + 'static,
    ) -> Box<Self> {
        let remote = match local {
            EndPoint::Dialler => EndPoint::Acceptor,
            EndPoint::Acceptor => EndPoint::Dialler,
        };
        Box::new(Self {
            key,
            repo,
            wire: Wire {
                binding,
                socket,
                last_read,
                silence: Box::pin(time::sleep(SILENCE)),
                ping: Box::pin(time::sleep(PING)),
                pending: None,
                #[cfg(test)]
                handoff: Box::new(|_| true),
                #[cfg(test)]
                ignore: Box::new(|_| false),
            },
            lanes: Lanes {
                ports: [local, remote].map(|e| Port::new(binding, e, repo)),
                retry,
                report: Box::new(report),
            },
            rested: None,
        })
    }

    /// The position that a peer at rest has confirmed.
    pub(super) fn at(&self) -> DeliveryPosition {
        self.rested.as_ref().expect("at rest").at
    }

    /// Give back everything that belongs to an opening of the store, and the
    /// buffers of the codec.
    pub(super) async fn put_away(self: Box<Self>) -> Box<Self> {
        let mut peer = *self;
        for port in &peer.lanes.ports {
            port.forget();
        }
        peer.wire.socket = peer.wire.socket.rest().await;
        Box::new(peer)
    }

    /// Keep the connection until `other` is there. `None`: the peer has begun
    /// to speak. That push waits here, and nothing behind it is read.
    pub(super) async fn rest<T>(
        &mut self,
        allowed: impl Fn() -> bool,
        other: impl Future<Output = T>,
    ) -> Result<Option<T>> {
        let mut other = pin!(other);
        let Self { wire, lanes, .. } = self;
        poll_fn(|cx| {
            if let Poll::Ready(other) = other.as_mut().poll(cx) {
                return Poll::Ready(Ok(Some(other)));
            }
            if wire.silent(cx, None) {
                return Poll::Ready(Err(Abort::Timeout));
            }
            if !allowed() {
                return Poll::Ready(Err(Abort::Authority));
            }
            if wire.pending.is_none() {
                if let Some(end) = wire.read(lanes, cx)? {
                    return Poll::Ready(Err(end.err().unwrap_or(Abort::Reset)));
                }
                if wire.pending.is_some() {
                    return Poll::Ready(Ok(None));
                }
            }
            if let Poll::Ready(done) = wire.flush(cx) {
                done?;
                wire.ping(cx)?;
            }
            Poll::Pending
        })
        .await
    }
}

/// An upgrade that failed carries no protocol verdict but its clock.
pub(super) fn upgrade_failed(e: transport::Error) -> Abort {
    match e {
        transport::Error::Timeout(_) => Abort::Timeout,
        _ => Abort::Reset,
    }
}
