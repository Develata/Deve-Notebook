//! Passive RFC 6455 frame boundaries. Validation belongs to the codec.
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::Instant,
};

/// A WebSocket codec can reserve the declared frame size as soon as it
/// sees the header. Before admission a socket can hold only a greeting.
/// Count complete messages *ahead* of an oversize header: the first may
/// be a valid hello, making the second an ordinary, larger call.
pub(crate) const GREETING_BYTES: u32 = 64 << 10;

#[derive(Default)]
pub(super) struct Prefix {
    declared: u64,
    pub ahead: usize,
}

impl Prefix {
    fn frame(&mut self, n: u64, last: bool) {
        self.declared = self.declared.saturating_add(n);
        if last && self.declared <= u64::from(GREETING_BYTES) {
            self.declared = 0;
            self.ahead += 1;
        }
    }

    pub fn full(&self) -> bool {
        self.ahead == 0 && self.declared > u64::from(GREETING_BYTES)
    }
}

#[derive(Default)]
struct Frames {
    header: [u8; 10],
    used: usize,
    remaining: u64,
    fragmented: bool,
}

impl Frames {
    fn idle(&self) -> bool {
        self.used == 0 && self.remaining == 0 && !self.fragmented
    }

    // Consume at most one frame. Count the mask with the payload.
    fn advance(&mut self, bytes: &mut &[u8], prefix: Option<&mut Prefix>) {
        if self.remaining == 0 {
            while let Some((&b, rest)) = bytes.split_first() {
                *bytes = rest;
                self.header[self.used] = b;
                self.used += 1;
                if self.used < 2 {
                    continue;
                }
                let n = self.header[1] & 127;
                let len = match n {
                    126 if self.used == 4 => {
                        u16::from_be_bytes(self.header[2..4].try_into().unwrap()) as u64
                    }
                    127 if self.used == 10 => {
                        u64::from_be_bytes(self.header[2..].try_into().unwrap())
                    }
                    126 | 127 => continue,
                    _ => u64::from(n),
                };
                self.used = 0;
                if self.header[0] & 8 == 0 {
                    self.fragmented = self.header[0] & 128 == 0;
                    if let Some(prefix) = prefix {
                        prefix.frame(len, !self.fragmented);
                    }
                }
                self.remaining = len.saturating_add(if self.header[1] & 128 != 0 { 4 } else { 0 });
                break;
            }
        }
        let n = self.remaining.min(bytes.len() as u64);
        self.remaining -= n;
        *bytes = &bytes[n as usize..];
    }
}

pub(super) struct Tracked<S> {
    io: S,
    frames: Frames,
    budget: Duration,
    pub deadline: Option<Instant>,
    paused: Option<Duration>,
    http: usize,
    client_upgrade: bool,
    write_error: Option<io::Error>,
    pub reads: usize,
    pub prefix: Option<Prefix>,
}

impl<S> Tracked<S> {
    pub fn new(io: S, budget: Duration) -> Self {
        Self {
            io,
            budget,
            frames: Frames::default(),
            deadline: None,
            paused: None,
            http: 0,
            client_upgrade: false,
            write_error: None,
            reads: usize::MAX,
            prefix: None,
        }
    }
    pub fn between_messages(&self) -> bool {
        self.frames.idle()
    }
    pub fn client_upgrade(&mut self) {
        self.client_upgrade = true;
    }
    // A host at capacity can send 503 and close before our first write.
    // Defer a disconnect just long enough for the handshake parser to
    // read the response under the original deadline. Never accept a 101
    // after a failed request, or defer errors on WebSocket frames.
    fn disconnected(&self, error: &io::Error) -> bool {
        use io::ErrorKind::*;
        self.client_upgrade
            && matches!(
                error.kind(),
                BrokenPipe | ConnectionReset | ConnectionAborted | NotConnected
            )
    }
    pub fn upgraded(&mut self) -> io::Result<()> {
        self.client_upgrade = false;
        self.http = 4;
        match self.write_error.take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
    pub fn reading(&mut self, enabled: bool, now: Instant) {
        if enabled {
            if let Some(left) = self.paused.take() {
                self.deadline = Some(now + left);
            }
        } else if let Some(end) = self.deadline.take() {
            self.paused = Some(end.saturating_duration_since(now));
        }
    }
    fn observe(&mut self, mut bytes: &[u8], now: Instant) {
        // A client handshake can read the first frames with the HTTP response.
        while self.http < 4 {
            let Some((&b, rest)) = bytes.split_first() else {
                return;
            };
            bytes = rest;
            self.http = if b == b"\r\n\r\n"[self.http] {
                self.http + 1
            } else {
                usize::from(b == b'\r')
            };
        }
        while !bytes.is_empty() {
            if self.frames.idle() {
                self.deadline = Some(now + self.budget);
            }
            self.frames.advance(&mut bytes, self.prefix.as_mut());
            if self.frames.idle() {
                self.deadline = None;
            }
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Tracked<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        // Even an always-ready source of non-final fragments must yield
        // to the timer, other connections and the host channel.
        if self.reads == 0 || self.deadline.is_some_and(|end| Instant::now() >= end) {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.reads -= 1;
        let start = buf.filled().len();
        std::task::ready!(Pin::new(&mut self.io).poll_read(cx, buf))?;
        let now = Instant::now();
        // Bytes that came after the deadline end nothing: the codec gets none,
        // and the deadline stays to be seen as passed.
        if self.deadline.is_some_and(|end| now >= end) {
            buf.set_filled(start);
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.observe(&buf.filled()[start..], now);
        if self.prefix.as_ref().is_some_and(Prefix::full) {
            // read_greeting returns TooLarge on this same poll. Keep the
            // header from the codec, leaving the write side usable.
            buf.set_filled(start);
            return Poll::Pending;
        }
        Poll::Ready(Ok(()))
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for Tracked<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.io).poll_write(cx, bytes) {
            Poll::Ready(Err(e)) if self.disconnected(&e) => {
                self.write_error = Some(e);
                Poll::Ready(Ok(bytes.len()))
            }
            result => result,
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.write_error.is_some() {
            return Poll::Ready(Ok(()));
        }
        match Pin::new(&mut self.io).poll_flush(cx) {
            Poll::Ready(Err(e)) if self.disconnected(&e) => {
                self.write_error = Some(e);
                Poll::Ready(Ok(()))
            }
            result => result,
        }
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests;
