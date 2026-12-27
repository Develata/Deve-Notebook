//! One call at a time; pushes that arrive meanwhile are staged. The response
//! borrows the last text until the next call.
use super::*;
use crate::{
    parts::UploadPlan,
    transport::{self, Socket},
};
use std::{
    pin::pin,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;

/// A read-only clock for the single outstanding call, including each
/// acknowledgement inside [Client::event_or] and each part of an upload.
#[derive(Clone, Default)]
pub struct CallClock(Arc<Mutex<Option<Instant>>>);

impl CallClock {
    /// When the current call started. Poll the call before reading this.
    /// A wait for a push by itself has no start.
    pub fn since(&self) -> Option<Instant> {
        *self.0.lock().unwrap()
    }
}

struct Timed<'a>(&'a Mutex<Option<Instant>>);

impl Drop for Timed<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}

/// Client over an already connected byte stream. Cancelling a call
/// abandons the socket, since the request may already be on the wire.
pub struct Client<S> {
    socket: Option<Socket<S>>,
    clock: Option<CallClock>,
    uploading: Option<(crate::parts::Identity, Upload)>,
    session: Session,
    text: Option<transport::Text>,
}
impl<S: AsyncRead + AsyncWrite + Unpin> Client<S> {
    /// Negotiate deve.v1. The first call must be hello.
    pub async fn connect(
        io: S,
        limits: &HostLimits,
        repo: RepoId,
        instance: Bytes,
    ) -> Result<Self, Failure> {
        if !limits.valid() {
            return Err(Failure::Size);
        }
        let socket = Socket::upgrade(io, limits, false).await?;
        Ok(Self {
            socket: Some(socket),
            clock: None,
            uploading: None,
            session: Session {
                local_max: limits.wire.message_bytes as usize,
                subscriptions: limits.subscriptions as usize,
                ..Session::new(repo, instance)
            },
            text: None,
        })
    }
    /// Isolate an inconsistent receipt, detail or inclusion/history
    /// proof as [Failure::Contradiction]. The default is to disconnect.
    /// Decoding and correlation failures always close the connection.
    pub fn isolate_edit_errors(&mut self) {
        self.session.isolate_edits = true;
    }

    /// Observe round trips even while the driver is mutably borrowed.
    pub fn call_clock(&mut self) -> CallClock {
        self.clock.get_or_insert_default().clone()
    }

    /// Check a connector's handoff before sharing document IDs or making
    /// recovery queries. Only a completed hello in host-signed mode fits.
    pub fn connected_to(&self, repo: RepoId, instance: &Bytes) -> bool {
        self.socket.is_some()
            && self.session.repo == repo
            && self.session.instance == *instance
            && self.session.peer.as_ref().is_some_and(|p| p.host == p.key)
    }

    /// The host's own key, known since hello.
    pub fn host_key(&self) -> Option<SignerKey> {
        self.session.host_key()
    }
    /// The author of this session's key, as far as the host has named it.
    pub fn author(&self) -> Option<ActorId> {
        self.session.author()
    }
    /// The limits negotiated by hello.
    pub fn limits(&self) -> Option<&Limits> {
        self.session.limits()
    }
    /// Send one typed request. A `stream.open` or `stream.resume` is
    /// [Failure::State], and not sent, while there are as many subscriptions
    /// as the `subscriptions` given to [Client::connect]. One that ended
    /// counts until its reset has been taken or it is closed. A reset keeps
    /// nothing else of it, so at most that many resets wait.
    pub async fn call(&mut self, call: &Call<'_>) -> Result<Response<'_>, Failure> {
        let payload = self.session.start(call)?;
        self.round(payload).await
    }
    /// Bind with the challenge received on this connection.
    pub async fn bind(
        &mut self,
        key: SignerKey,
        sign: impl FnOnce(&[u8; 99]) -> Option<Signature>,
    ) -> Result<Response<'_>, Failure> {
        let payload = self.session.bind(key, sign)?;
        self.round(payload).await
    }
    async fn round(&mut self, payload: String) -> Result<Response<'_>, Failure> {
        let mut socket = self.socket.take().ok_or(Failure::State)?;
        let _timed = self.clock.as_ref().map(|clock| {
            *clock.0.lock().unwrap() = Some(Instant::now());
            Timed(&clock.0)
        });
        self.text = None;
        let mut text = socket.exchange(payload).await?;
        while self.session.staged(&text)? {
            text = socket.message().await?;
        }
        let response = self.session.reply(self.text.insert(text));
        if !self.session.closed() {
            self.socket = Some(socket);
        }
        response
    }

    /// The next snapshot, commit or reset. Credit for staged parts is returned
    /// on the way, and with it that of the ends before them; the last end's
    /// comes back with [Client::installed]. Past a version that came without
    /// its heads the subscription offers nothing more until that call.
    ///
    /// Dropping this future, as a timeout around it does, drops the
    /// connection, as any error does: every later use is [Failure::State], and
    /// nothing that was staged is offered.
    /// A caller that gives up a wait and goes on uses [Client::event_or].
    pub async fn next_event(&mut self) -> Result<Event, Failure> {
        match self.event_or(std::future::pending()).await? {
            Some(event) => Ok(event),
            None => unreachable!("a pending future never completes"),
        }
    }

    /// [Client::next_event], given up when `stop` completes: `None`, and the
    /// connection stays usable. The acknowledgements owed are finished first,
    /// and `stop` ends only the wait for a push. They go one for each
    /// subscription in turn, and no event that is ready waits for more than one
    /// of each: at most as many round trips as there are subscriptions. That
    /// bounds their number and not their time, so a host that does not answer
    /// one holds the event back. An event already staged is returned even when
    /// `stop` has completed; `stop` is polled before the socket is read for a
    /// push, so one that is complete from the start waits for none.
    /// A read deadline that has passed comes before `stop`.
    /// A message that is half received can wait as long as the caller stays
    /// away: its read deadline does not run meanwhile. The host's write
    /// deadline does, and can close the connection. `stop` is the only way to
    /// give the wait up: dropping this future drops the connection, as at
    /// [Client::next_event].
    pub async fn event_or(
        &mut self,
        stop: impl Future<Output = ()>,
    ) -> Result<Option<Event>, Failure> {
        let mut stop = pin!(stop);
        // The last subscription acknowledged in this turn: each has one, in
        // order, before an event is offered, so that none holds another's back.
        let mut served = 0;
        loop {
            // A connection that is gone offers nothing, staged or not.
            if self.socket.is_none() {
                return Err(Failure::State);
            }
            if let Some((subscription, consumed_message)) = self.session.streams.owed(served) {
                served = subscription;
                let ack = Call::StreamAck(StreamAck {
                    subscription,
                    consumed_message,
                    applied_cursor: None,
                });
                if let Response::Error(error) = self.call(&ack).await? {
                    // An internal acknowledgement must not hide a fatal
                    // answer from the caller's recovery policy.
                    let code = match error {
                        Error::StoreStopped(stop) => stop.cause,
                        other => other.code(),
                    };
                    self.socket = None;
                    self.session.close();
                    if ends(Ok((code, None))).is_some() {
                        return Err(Failure::Acknowledgement(code));
                    }
                    return Err(Failure::Protocol);
                }
                continue;
            }
            if let Some(event) = self.session.event() {
                return Ok(Some(event));
            }
            if self.session.streams.owed(0).is_some() {
                served = 0;
                continue;
            }
            // Held here while it is read, so that only a wait that returns
            // gives it back: one that fails or is dropped can leave a read
            // deadline running or a pong unsent.
            let mut socket = self.socket.take().ok_or(Failure::State)?;
            let text = socket.message_or(stop.as_mut()).await?;
            self.socket = Some(socket);
            let Some(text) = text else {
                return Ok(None);
            };
            // With no call outstanding only a push is in order.
            if !matches!(self.session.staged(&text), Ok(true)) {
                self.session.close();
                self.socket = None;
                return Err(Failure::Protocol);
            }
            served = 0;
        }
    }

    /// Acknowledge a snapshot or commit as installed. It belongs to the
    /// connection that gave it (see [Session::installed]).
    pub async fn installed(&mut self, done: &Installable) -> Result<Response<'_>, Failure> {
        let payload = self.session.installed(done)?;
        self.round(payload).await
    }

    /// Send begin, every missing part, and finish. Return the first
    /// refusal or the final response. Repeating begin resumes a held prefix.
    pub async fn upload(&mut self, plan: &UploadPlan) -> Result<Response<'_>, Failure> {
        self.transfer(plan, false).await?.ok_or(Failure::State)
    }

    /// Advance the connection's one upload by one round trip. After None,
    /// other ordinary calls can take their turns before the next step of
    /// this same plan. A new connection starts with begin again.
    pub async fn upload_step(
        &mut self,
        plan: &UploadPlan,
    ) -> Result<Option<Response<'_>>, Failure> {
        self.transfer(plan, true).await
    }

    async fn transfer(
        &mut self,
        plan: &UploadPlan,
        one: bool,
    ) -> Result<Option<Response<'_>>, Failure> {
        let limits = self.session.limits().ok_or(Failure::State)?;
        let width = limits.part_bytes as usize;
        if plan.bytes.len() > limits.request_bytes as usize {
            return Err(Failure::Size);
        }
        if self
            .uploading
            .as_ref()
            .is_some_and(|(identity, _)| *identity != plan.identity)
        {
            return Err(Failure::State);
        }
        let count = plan.bytes.len().div_ceil(width) as u32;
        let mut sent = self.uploading.take().map(|(_, u)| u);
        loop {
            let payload = match &sent {
                None => self.session.start(&plan.begin(count))?,
                Some(u) if u.received == count => {
                    let finish = self.session.begin(&plan.finish(u.upload_id), plan.method)?;
                    return self.round(finish).await.map(Some);
                }
                Some(u) => {
                    let start = u.received as usize * width;
                    let end = (start + width).min(plan.bytes.len());
                    // Base64 contains no JSON escapes. Reuse the model's encoder.
                    let encoded = Bytes(plan.bytes[start..end].to_vec()).to_json();
                    let data = PartData::new(&encoded[1..encoded.len() - 1]);
                    self.session
                        .start(&plan.part(u.upload_id, u.received, data))?
                }
            };
            let next = match self.round(payload).await? {
                Response::Result(Reply::WriteBegin(u) | Reply::FrontierBegin(u)) => u,
                Response::Result(Reply::WritePart(p) | Reply::FrontierPart(p)) => {
                    let mut u = sent.expect("part follows begin");
                    if p.received != u.received + 1 {
                        self.socket = None;
                        return Err(Failure::Protocol);
                    }
                    u.received = p.received;
                    u
                }
                Response::Error(_) => break,
                _ => unreachable!("method selected by outstanding id"),
            };
            if next.received > count {
                self.socket = None;
                return Err(Failure::Protocol);
            }
            if one {
                self.uploading = Some((plan.identity, next));
                return Ok(None);
            }
            sent = Some(next);
        }
        // Borrow the already checked refusal outside the loop.
        match json::incoming(self.text.as_ref().unwrap()) {
            Ok(Incoming::Error(_, e)) => Ok(Some(Response::Error(e))),
            _ => unreachable!("checked refusal"),
        }
    }
}
