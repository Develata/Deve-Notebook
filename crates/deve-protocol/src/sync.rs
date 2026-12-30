//! A lane sees both directions in handoff order. No clock, socket or ledger.
//! The driver owns the two-lane Hello and Cut barriers and retires both
//! lanes on any error, terminal push or loss.
use crate::{limits::PARTS, window::Window};
use deve_model::{
    OpId, RepoId,
    json::Encode,
    wire::{Bytes, Digest, sync::*},
};
mod compare;
mod stage;
mod transfer;
pub use stage::{Assembly, Frames};

type Result<T> = std::result::Result<T, Abort>;
fn require(ok: bool) -> Result<()> {
    ok.then_some(()).ok_or(Abort::Protocol)
}
fn bit(mask: &Bytes, i: usize) -> bool {
    mask.0[i / 8] & (1 << (i % 8)) != 0
}
fn bits(mask: &Bytes, n: usize) -> Result<()> {
    require(mask.0.len() == n.div_ceil(8) && (n.is_multiple_of(8) || mask.0[n / 8] >> (n % 8) == 0))
}

/// A lost transport carries no protocol verdict.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The link ended or the transport failed.
    #[error(transparent)]
    Transport(#[from] crate::transport::Error),
    /// A wire violation or deadline, if authority still permits reporting it.
    #[error("sync abort: {0:?}")]
    Abort(Abort),
}

/// Upgraded peer byte stream. Admission and reading while a write is
/// pending belong to the driver. Only text messages carry pushes.
pub struct Socket<S>(crate::transport::Socket<S>);
impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> Socket<S> {
    /// Listen or dial on an already connected stream. URI is for the dialler.
    pub async fn upgrade(
        io: S,
        server: bool,
        uri: &str,
    ) -> std::result::Result<Self, crate::transport::Error> {
        let mut limits = crate::limits::HostLimits::default();
        limits.wire.message_bytes = MESSAGE as u32;
        crate::transport::Socket::profile(io, &limits, server, "deve.sync.v1", uri)
            .await
            .map(Self)
    }
    /// Give back the buffers that long messages have left behind. Nothing
    /// that has been read or is still to be written is lost.
    pub async fn rest(self) -> Self {
        Self(self.0.rest().await)
    }
    /// Hand off one pre-Open message on this same upgraded connection.
    pub fn before(&mut self, message: &Before) -> std::result::Result<(), crate::transport::Error> {
        self.0.text(message.to_json())
    }
    /// Read only from the pre-Open catalogue.
    pub fn poll_before(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::result::Result<Before, ReadError>> {
        self.poll_message(cx, Before::parse)
    }
    /// Start one send after checking authority and lane credit.
    pub fn start(&mut self, push: &Push) -> std::result::Result<(), crate::transport::Error> {
        if let Push::Data { body, .. } = push {
            body.check().map_err(|_| crate::transport::Error::Closed)?;
        }
        self.0.text(push.to_json())
    }
    /// Send an empty WebSocket ping. Flush it like a data write.
    pub fn ping(&mut self) -> std::result::Result<(), crate::transport::Error> {
        self.0.ping()
    }
    /// Flush with the transport deadline. Keep polling reads during this wait.
    pub fn poll_flush(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::result::Result<(), crate::transport::Error>> {
        self.0.check()?;
        let r = self.0.flush(cx);
        self.0.arm(cx, None);
        r
    }
    /// Poll alongside poll_flush so a full outgoing socket cannot hide Credit.
    pub fn poll_read(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::result::Result<Push, ReadError>> {
        self.poll_message(cx, Push::parse)
    }
    fn poll_message<T>(
        &mut self,
        cx: &mut std::task::Context<'_>,
        parse: fn(&str) -> Result<T>,
    ) -> std::task::Poll<std::result::Result<T, ReadError>> {
        use crate::transport::{Error, Event};
        use std::task::Poll;
        let error = |e| match e {
            Error::Timeout(_) => ReadError::Abort(Abort::Timeout),
            e => ReadError::Transport(e),
        };
        self.0.check().map_err(error)?;
        self.0.reading(true).map_err(error)?;
        let event = self.0.read(cx);
        self.0.arm(cx, None);
        match std::task::ready!(event).map_err(error)? {
            Event::Text(t) => {
                self.0.reading(false).map_err(error)?;
                Poll::Ready(parse(&t).map_err(ReadError::Abort))
            }
            Event::Control => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            Event::PeerClose => Poll::Ready(Err(Error::Closed.into())),
            Event::TooLarge => Poll::Ready(Err(ReadError::Abort(Abort::Limit))),
            _ => Poll::Ready(Err(ReadError::Abort(Abort::Protocol))),
        }
    }
}
fn add(n: u64, extra: u64) -> Result<u64> {
    n.checked_add(extra).ok_or(Abort::Protocol)
}

/// Driver-owned, spillable witnesses for facts that cannot fit in a lane.
/// Implement with the frozen directory and a fresh set per comparison or plan.
pub trait Scratch {
    /// Count local heads of a group omitted by Diff. Verify the digest first.
    fn inferred(&self, group: u8, digest: Digest) -> Result<u64>;
    /// First occurrence among heads and probes (None), or within the named
    /// plan (Some position number). Refuse a duplicate or unavailable space.
    fn insert(&mut self, plan: Option<u64>, id: OpId) -> Result<()>;
}

#[derive(Default)]
enum Step {
    #[default]
    Hello,
    Cut,
    Diff(u64),
    Dir,
    Heads,
    Have(u64, usize),
    Search,
    Hint(u64),
    Plan,
    Grant(bool),
    Page,
    Want,
    Parts,
    Receipt,
    End,
    Finish(u64),
    Closed,
}

/// One direction of comparison and transfer, including its reverse replies.
pub struct Lane<S> {
    binding: Digest,
    source: EndPoint,
    repo: RepoId,
    scratch: S,
    windows: [Window<()>; 2],
    step: Step,
    search: compare::Search,
    unit: transfer::Unit,
    position: Option<Position>,
    follow: bool,
    gap: bool,
}

impl<S: Scratch> Lane<S> {
    /// Begin after authority establishes the binding.
    pub fn new(binding: Digest, source: EndPoint, repo: RepoId, scratch: S) -> Self {
        Self {
            binding,
            source,
            repo,
            scratch,
            windows: Default::default(),
            step: Step::Hello,
            search: Default::default(),
            unit: Default::default(),
            position: None,
            follow: false,
            gap: false,
        }
    }

    /// At a completed unit boundary. An unexpected EOF during a unit is
    /// always a short exchange, even if no more data parts are required.
    pub fn between_units(&self) -> bool {
        self.follow && matches!(self.step, Step::Plan)
    }

    /// Covers **everything received** from the other end. Call only after
    /// all of it is staged, including the latest validated Part.
    /// Hand it off via send before sending more data.
    pub fn credit(&self, by: &EndPoint) -> Option<Push> {
        let w = &self.windows[usize::from(*by == self.source)];
        (w.sent > w.consumed && !matches!(self.step, Step::Closed)).then(|| Push::Credit {
            binding: self.binding,
            lane: self.source.clone(),
            through: w.sent,
        })
    }

    /// Commit a local handoff. False means wait for credit, leaving the
    /// action untouched. Keep servicing incoming pushes while blocked.
    pub fn send(&mut self, by: &EndPoint, push: &Push) -> Result<bool> {
        let result = self.advance(by, push);
        if result.is_err() {
            self.step = Step::Closed;
        }
        result
    }

    /// A peer must already have credit. Drop the lane on a decode error too.
    pub fn receive(&mut self, by: &EndPoint, push: &Push) -> Result<()> {
        if !self.send(by, push)? {
            self.step = Step::Closed;
            return Err(Abort::Protocol);
        }
        Ok(())
    }

    fn advance(&mut self, by: &EndPoint, push: &Push) -> Result<bool> {
        require(!matches!(self.step, Step::Closed))?;
        let from = usize::from(*by != self.source);
        match push {
            Push::Stop(binding) | Push::Abort(binding, _) => {
                require(*binding == self.binding)?;
                self.step = Step::Closed;
            }
            Push::Credit {
                binding,
                lane,
                through,
            } => {
                let w = &mut self.windows[1 - from];
                require(*binding == self.binding && *lane == self.source && *through <= w.sent)?;
                w.release(*through, |_| {});
            }
            Push::Data {
                binding,
                lane,
                m,
                reply,
                body,
            } => {
                let w = &self.windows[from];
                require(*binding == self.binding && *lane == self.source && *m == add(w.sent, 1)?)?;
                body.check()?;
                let size = push.encoded_len();
                if size > MESSAGE {
                    return Err(Abort::Limit);
                }
                let reference = match self.step {
                    Step::Diff(n) | Step::Have(n, _) | Step::Hint(n) | Step::Finish(n) => Some(n),
                    Step::Grant(_) => Some(self.unit.plan),
                    Step::Want | Step::Receipt => Some(self.unit.page),
                    _ => None,
                };
                require(*reply == reference && (from == 1) == reference.is_some())?;
                if w.sent - w.consumed >= PARTS as u64 || size as u64 > w.room(WINDOW as u32) {
                    return Ok(false);
                }
                self.step = match (&self.step, body) {
                    (Step::Hello, Body::Hello { repo, .. }) if *repo == self.repo => Step::Cut,
                    (
                        Step::Cut,
                        Body::Cut {
                            position,
                            heads,
                            digests,
                        },
                    ) => {
                        self.position = Some(position.clone());
                        self.search.cut(*m, *heads, digests)
                    }
                    (
                        Step::Diff(_)
                        | Step::Dir
                        | Step::Heads
                        | Step::Have(..)
                        | Step::Search
                        | Step::Hint(_),
                        _,
                    ) => self.search.next(&self.step, *m, body, &mut self.scratch)?,
                    (
                        Step::Plan,
                        Body::Plan {
                            position,
                            pages,
                            slots,
                            skipped_versions,
                            ..
                        },
                    ) => {
                        if !self.follow {
                            require(self.search.missing != 0 || *pages == 0)?;
                            // Negatives are distinct and outside the closure of positives.
                            // Even a recorded or deferred original occupies an offer slot.
                            require(
                                *slots >= self.search.missing
                                    || skipped_versions.0.iter().any(|&b| b != 0),
                            )?;
                        }
                        let old = self.position.as_ref().ok_or(Abort::Protocol)?;
                        require(if self.follow {
                            position.generation == old.generation && position.number > old.number
                        } else {
                            position == old
                        })?;
                        self.position = Some(position.clone());
                        self.unit
                            .begin(*m, body, self.follow || self.search.exact)?
                    }
                    (
                        Step::Finish(_),
                        Body::Done {
                            position,
                            head_gap,
                            states,
                        },
                    ) if !self.gap => {
                        require(
                            Some(position) == self.position.as_ref()
                                && head_gap.is_some() != self.follow
                                && (self.unit.slots == 0) == (states.0[0] == 0),
                        )?;
                        self.follow = true;
                        Step::Plan
                    }
                    (Step::Finish(_), Body::Incomplete { position }) if self.gap => {
                        require(Some(position) == self.position.as_ref())?;
                        self.follow = true;
                        Step::Plan
                    }
                    _ => self
                        .unit
                        .next(&self.step, *m, body, &mut self.scratch, &mut self.gap)?,
                };
                self.windows[from].push(size as u32, ());
            }
        }
        Ok(true)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn local_rejects_peer_upgrade() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (a, b) = tokio::net::UnixStream::pair().unwrap();
                let limits = crate::limits::HostLimits::default();
                let (peer, local) = futures_util::future::join(
                    Socket::upgrade(a, false, "ws://localhost/sync"),
                    crate::transport::Socket::upgrade(b, &limits, true),
                )
                .await;
                assert!(peer.err().unwrap().to_string().contains("deve.sync.v1"));
                assert!(local.is_err());
            });
    }
}
