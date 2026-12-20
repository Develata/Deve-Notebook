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
    fn advance(&mut self, bytes: &mut &[u8]) {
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
    pub reads: usize,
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
            reads: usize::MAX,
        }
    }
    pub fn upgraded(&mut self) {
        self.http = 4;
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
            self.frames.advance(&mut bytes);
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
        self.observe(&buf.filled()[start..], Instant::now());
        Poll::Ready(Ok(()))
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for Tracked<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests;
