//! Synchronous transitions. All times are driver-supplied monotonic milliseconds.
use super::{
    Reservation, Ticket,
    admission::Flights,
    assembly::Assembler,
    streams::{Page, Position, Pull, StreamScope, Streams},
};
use crate::parts::{Identity, Payload};
use deve_model::{
    ActorId, BranchId, RepoId, SignerKey,
    json::{self, Encode, Outgoing, Refusal},
    session::proof_message,
    wire::*,
};

/// Constants supplied before the first call.
#[derive(Clone)]
pub struct Context {
    /// Host repository.
    pub repo: RepoId,
    /// Opaque instance bytes.
    pub instance: Bytes,
    /// Device key.
    pub host_key: SignerKey,
    /// Never bind this key.
    pub root_key: SignerKey,
    /// Fresh challenge.
    pub challenge: Bytes32,
}

/// Nonblocking callbacks for one connection. Queue owned work before returning
/// and never pin frame storage. A queued job may retain at most [Ticket::bytes]
/// of the call. A decoded call can be larger, so keep the canonical bytes or
/// charge any excess to a separate budget. The canonical bytes are at most 4/3
/// of the message; `HostLimits::reservation_bytes` reserves that third as
/// `call_bytes / 3`.
///
/// While the connection is open, return every admitted [Ticket] in a
/// [Completion](super::Completion). Drop an outstanding ticket only after
/// [closed](Self::closed). Dropping it frees its charge but wakes nothing
/// and leaves the client without an answer.
///
/// Encode an answer only when the host reply slot is free. An encoded answer
/// waiting for the slot has no charge. After sending one, wait for
/// [reply_free](Self::reply_free) before encoding the next.
pub trait Host {
    /// Verify the bare S2 message. The host adds the local domain once.
    fn verify(&mut self, key: SignerKey, message: &[u8; 99], signature: &Signature) -> bool;
    /// Return the ticket and initial author via Session::opened.
    fn open(&mut self, ticket: Ticket);
    /// Return the ticket via Session::bound after switching the engine session.
    /// For the host key keep the session opened at hello, opening no new one.
    fn bind(&mut self, ticket: Ticket, key: SignerKey);
    /// Every call the session does not answer itself; of the streams only
    /// `stream.resume`, which is answered with
    /// [Completion::Resumed](super::Completion::Resumed).
    fn call(&mut self, ticket: Ticket, text: &str, call: Call<'_>);
    /// Build a run of pushes of a stream and return it in
    /// [Completion::Pages](super::Completion::Pages). At most one is
    /// outstanding on a connection.
    fn pull(&mut self, pull: Pull);
    /// The commit a live cursor names, when it is one of this instance,
    /// repository, generation, branch and scope. It asks nothing of the engine.
    fn applied(&mut self, cursor: &Token, branch: BranchId, scope: StreamScope) -> Option<u64>;
    /// Check these bytes on the engine thread.
    fn finish(&mut self, ticket: Ticket, payload: Payload);
    /// The transport took the host's answer. Another may now be encoded and sent.
    fn reply_free(&mut self);
    /// No further calls. Already queued writes still settle.
    fn closed(&mut self);
    /// Asked before a message is taken: whether a drain has begun. From then
    /// on no call is taken (P6, "Starting a host", state 8).
    fn draining(&self) -> bool {
        false
    }
    /// A message came while [Host::draining], and was dropped.
    fn refused(&mut self) {}
    /// The code of the store's fatal cause, once there is one. It is asked
    /// before a call is taken, a push starts, a run is asked for and the
    /// Close is sent. From then on every call is `StoreStopped`, nothing more
    /// is asked for, nothing that still waits may start, and the driver
    /// closes with this code (P6, "Failures").
    fn failed(&self) -> Option<ErrorCode> {
        None
    }
}

/// Transport framing verdict.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    /// A header or sum exceeded the limit.
    TooLarge,
    /// Binary message length.
    Binary(usize),
    /// Complete UTF-8 text.
    Text(&'a str),
}

/// Read eligibility also depends on the slots and call budgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for a compatible hello.
    AwaitHello,
    /// Waiting for the default session.
    Opening,
    /// Ordinary dispatch.
    Ready,
    /// Waiting for the switch to this key.
    Binding(SignerKey),
    /// No further reads.
    Closed,
}

/// Driver errors, never wire refusals.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SessionError {
    /// No read was permitted.
    #[error("session is not readable")]
    Paused,
    /// A completion does not match this connection and phase.
    #[error("unexpected host completion")]
    Unexpected,
    /// Inconsistent injected configuration.
    #[error("hello result exceeds the message budget")]
    HelloSize,
}

/// What the engine found a `stream.resume` to continue from.
pub struct Resumed {
    /// The call's branch.
    pub branch: BranchId,
    /// The call's scope.
    pub scope: Scope,
    /// The call's window.
    pub window_bytes: u32,
    /// The cursor's position, verified.
    pub from: Position,
}

/// Encoded job response. The ticket remains live through transport handoff.
pub struct Answer {
    error: bool,
    text: String,
    ticket: Ticket,
}

fn encode(message: Outgoing<'_>, max: usize) -> Option<String> {
    let n = message.encoded_len();
    if n > max {
        return None;
    }
    let mut buf = Vec::with_capacity(n);
    message.write_json(&mut buf).expect("in-memory JSON");
    Some(String::from_utf8(buf).expect("JSON is UTF-8"))
}
impl Ticket {
    /// Encode on the host thread. If too large, return the ticket for paging.
    pub fn answer(self, result: Result<&Reply<'_>, &Error<'_>>) -> Result<Answer, Self> {
        let msg = match result {
            Ok(r) => Outgoing::Result(self.id(), r),
            Err(e) => Outgoing::Error(Some(self.id()), e),
        };
        match encode(msg, self.message_limit()) {
            Some(text) => Ok(Answer {
                text,
                ticket: self,
                error: result.is_err(),
            }),
            None => Err(self),
        }
    }
}

struct Local {
    text: String,
    _ticket: Option<Ticket>,
}

/// Owns both answer slots and the sole open assembly.
pub struct Session<H: Host> {
    host: H,
    context: Context,
    key: SignerKey,
    author: Option<ActorId>,
    phase: Phase,
    halted: bool,
    sent_bind: bool,
    wrote: bool,
    flights: Flights,
    assembly: Assembler,
    local: Option<Local>,
    remote: Option<Answer>,
    close: Option<ErrorCode>,
    reservation: Reservation,
    streams: Streams,
}

impl<H: Host> Session<H> {
    /// Consume a reservation once. Keep its codec guard in the driver.
    pub fn new(
        reservation: Reservation,
        mut context: Context,
        host: H,
    ) -> Result<Self, SessionError> {
        let w = &reservation.limits().wire;
        if context.instance.0.len() > w.message_bytes as usize {
            return Err(SessionError::HelloSize);
        }
        context.instance.0.shrink_to_fit();
        let s = Self {
            host,
            key: context.host_key,
            context,
            author: None,
            phase: Phase::AwaitHello,
            halted: false,
            sent_bind: false,
            wrote: false,
            flights: Flights::default(),
            assembly: Assembler::default(),
            local: None,
            remote: None,
            close: None,
            reservation,
            streams: Streams::default(),
        };
        let largest = s.hello(Some(ActorId([0; 32])), Bytes(vec![]));
        // Include the longest ID, optional author and padded base64 instance.
        let overhead = Outgoing::Result("", &largest).encoded_len() + 128;
        if overhead + s.context.instance.0.len().div_ceil(3) * 4 > s.max() {
            return Err(SessionError::HelloSize);
        }
        Ok(s)
    }

    fn max(&self) -> usize {
        self.reservation.limits().wire.message_bytes as usize
    }
    fn hello(&self, author: Option<ActorId>, instance: Bytes) -> Reply<'static> {
        Reply::Hello(HelloResult {
            version: 1,
            capabilities: Default::default(),
            repo: self.context.repo,
            instance,
            host_key: self.context.host_key,
            author,
            challenge: self.context.challenge.clone(),
            limits: self.reservation.limits().wire.clone(),
        })
    }
    /// Access the callback object.
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }
    /// Current phase.
    pub fn phase(&self) -> Phase {
        self.phase
    }
    /// A maximum message must fit before starting any read.
    pub fn can_read(&self) -> bool {
        !self.halted
            && matches!(self.phase, Phase::AwaitHello | Phase::Ready)
            && self.local.is_none()
            && self.flights.fits(self.reservation.limits())
    }
    /// Permanently stop reading, preserving both slots and accepting completions.
    pub fn halt(&mut self) {
        self.halted = true;
    }
    /// Next deadline, also while reads are paused.
    pub fn deadline(&self) -> Option<u64> {
        self.assembly.deadline()
    }
    /// Run even in the absence of traffic.
    pub fn expire(&mut self, now: u64) {
        self.assembly.expire(now);
    }
    /// Drop unsent answers and assembly on transport loss. Idempotent.
    pub fn disconnect(&mut self) {
        self.local = None;
        self.remote = None;
        self.close = None;
        if self.phase != Phase::Closed {
            self.phase = Phase::Closed;
            self.assembly = Assembler::default();
            self.streams = Streams::default();
            self.host.closed();
        }
    }
    /// The last commit's number, as the engine published it.
    pub fn tip(&mut self, number: u64) {
        self.streams.tip(number);
        self.pump();
    }
    /// Take the next push of a stream. Ask after both replies, so that the
    /// answer to `stream.open` or `stream.resume` precedes its first push.
    pub fn take_push(&mut self) -> Option<String> {
        // What is queued, and what a run still brings, never starts.
        if self.host.failed().is_some() {
            self.streams.drop_queued();
        }
        let push = self.streams.take();
        if push.is_some() {
            self.pump();
        }
        push
    }
    /// The engine's run of pushes, or what else it found. Pages of a
    /// subscription that has ended are dropped, as is every page after one that
    /// cannot be taken.
    pub fn pages(&mut self, subscription: u32, pages: impl IntoIterator<Item = Page>) {
        if self.phase != Phase::Closed {
            self.streams
                .pages(subscription, pages, self.reservation.limits());
            self.pump();
        }
        self.host.reply_free();
    }
    /// The engine's judgment of a `stream.resume`; the subscription's limits
    /// are applied here, after the cursor's checks.
    pub fn resumed(
        &mut self,
        t: Ticket,
        result: Result<Resumed, Box<Error<'static>>>,
    ) -> Result<(), SessionError> {
        if self.phase == Phase::Closed {
            drop(t);
            self.host.reply_free();
            return Ok(());
        }
        let result = result.map_err(|e| *e).and_then(|r| {
            let window = self
                .streams
                .admit(self.reservation.limits(), r.window_bytes)?;
            let id = self.streams.add(r.branch, &r.scope, window, Some(r.from));
            Ok(Reply::StreamResume(Subscription {
                subscription: id,
                window_bytes: window,
            }))
        });
        let answer = t
            .answer(result.as_ref())
            .ok()
            .ok_or(SessionError::Unexpected)?;
        self.reply(answer).map_err(|_| SessionError::Unexpected)?;
        self.pump();
        Ok(())
    }
    fn pump(&mut self) {
        if !self.halted
            && matches!(self.phase, Phase::Ready | Phase::Binding(_))
            && self.host.failed().is_none()
            && let Some(pull) = self.streams.next_pull(self.reservation.limits())
        {
            self.host.pull(pull);
        }
    }
    fn stop(&mut self, code: ErrorCode) {
        self.disconnect();
        self.close = Some(code);
    }
    /// Take the terminal reason once, after the final error if any.
    /// ErrorCode::disposition gives the WebSocket code.
    pub fn take_close(&mut self) -> Option<ErrorCode> {
        if self.local.is_some() {
            None
        } else {
            self.close.take()
        }
    }
    /// Hand an answer to the transport and release its ID. Take only
    /// when ready to enqueue this message without another holding queue.
    pub fn take_reply(&mut self) -> Option<String> {
        if let Some(Answer { text, ticket, .. }) = self.remote.take() {
            drop(ticket);
            self.host.reply_free();
            return Some(text);
        }
        self.local.take().map(|r| r.text)
    }
    /// Fill the single host slot. On a full slot, closed connection or
    /// misrouted completion, return the answer with its ticket intact.
    pub fn reply(&mut self, answer: Answer) -> Result<(), Answer> {
        if self.phase == Phase::Closed
            || self.remote.is_some()
            || !self.reservation.owns(&answer.ticket)
        {
            return Err(answer);
        }
        if let Some(method @ (Method::Hello | Method::SessionBind)) = answer.ticket.method() {
            if !answer.error
                || !matches!(
                    (self.phase, method),
                    (Phase::Opening, Method::Hello) | (Phase::Binding(_), Method::SessionBind)
                )
            {
                return Err(answer);
            }
            self.halt();
        }
        self.remote = Some(answer);
        Ok(())
    }
    fn success(&mut self, t: Ticket, r: Reply<'_>) {
        let text =
            encode(Outgoing::Result(t.id(), &r), self.max()).expect("bounded session answer");
        self.local = Some(Local {
            text,
            _ticket: Some(t),
        });
    }
    fn refuse(&mut self, t: Option<Ticket>, error: Error<'_>) {
        let code = error.code();
        if code.disposition().connection == Connection::Closed {
            self.stop(code);
        }
        let text = encode(
            Outgoing::Error(t.as_ref().map(Ticket::id), &error),
            self.max(),
        )
        .expect("bounded refusal");
        self.local = Some(Local { text, _ticket: t });
    }
    /// `StoreStopped`, which unlike a refusal leaves the connection to the
    /// host's Close, as the host's own answers with that code do.
    fn stopped(&mut self, t: Ticket, cause: ErrorCode) {
        let error = Error::StoreStopped(StopCause { cause });
        let text =
            encode(Outgoing::Error(Some(t.id()), &error), self.max()).expect("bounded refusal");
        self.local = Some(Local {
            text,
            _ticket: Some(t),
        });
    }
    /// Complete the suspended hello. Input resumes only after handoff.
    pub fn opened(&mut self, t: Ticket, author: Option<ActorId>) -> Result<(), SessionError> {
        if self.phase != Phase::Opening
            || !self.reservation.owns(&t)
            || t.method() != Some(Method::Hello)
        {
            return Err(SessionError::Unexpected);
        }
        self.author = author;
        self.phase = Phase::Ready;
        let instance = Bytes(std::mem::take(&mut self.context.instance.0));
        self.success(t, self.hello(author, instance));
        Ok(())
    }
    /// Complete the suspended bind. Never re-read the author.
    pub fn bound(&mut self, t: Ticket) -> Result<(), SessionError> {
        let Phase::Binding(key) = self.phase else {
            return Err(SessionError::Unexpected);
        };
        if !self.reservation.owns(&t) || t.method() != Some(Method::SessionBind) {
            return Err(SessionError::Unexpected);
        }
        self.key = key;
        if key != self.context.host_key {
            self.author = None;
        }
        self.phase = Phase::Ready;
        self.success(
            t,
            Reply::SessionBind(SessionBindResult {
                key,
                author: self.author,
            }),
        );
        Ok(())
    }

    /// Steps 1–5. The driver only reads while can_read() is true.
    pub fn receive(&mut self, now: u64, input: Input<'_>) -> Result<(), SessionError> {
        self.expire(now);
        if !self.can_read() {
            return Err(SessionError::Paused);
        }
        if self.host.draining() {
            // No answer and no effect: the Close says why.
            self.host.refused();
            return Ok(());
        }
        match input {
            Input::Text(s) if s.len() <= self.max() => self.text(now, s),
            Input::Binary(n) if n <= self.max() => self.refuse(
                None,
                Error::InvalidRequest(InvalidRequestDetail {
                    reason: InvalidRequestReason::Binary,
                }),
            ),
            _ => self.refuse(
                None,
                Error::MessageTooLarge(ByteLimit {
                    limit: self.max() as u32,
                }),
            ),
        }
        Ok(())
    }

    fn text(&mut self, now: u64, text: &str) {
        let env = match json::parse_call(text) {
            Ok(None) => return,
            Err(Refusal::Close(code)) => return self.stop(code),
            Err(Refusal::Answer(e)) => return self.refuse(None, e),
            Ok(Some(env)) => env,
        };
        if self.flights.contains(&env.id) {
            return self.stop(ErrorCode::DuplicateCallId);
        }
        let pending = env.method(self.phase == Phase::Ready);
        let t = self.flights.issue(
            &self.reservation,
            &env.id,
            text.len(),
            pending.as_ref().ok().map(|p| p.method),
        );
        // After a fatal cause every call is answered alike, the calls this
        // session answers itself among them. The host's Close follows.
        if let Some(cause) = self.host.failed() {
            return self.stopped(t, cause);
        }
        let p = match pending {
            Ok(p) => p,
            Err(e) => return self.refuse(Some(t), e),
        };
        // Mark before decoding. Only the previous mark decides AlreadySent.
        let already = self.sent_bind;
        self.sent_bind |= p.method.class() == Class::Bind;
        self.wrote |= p.method.class().is_write();
        let options = json::Options {
            window_min_bytes: self.reservation.limits().wire.window_min_bytes,
            whole_text: self.reservation.limits().whole_text,
        };
        let mut scratch = json::Scratch::default();
        let call = match p.decode(options, &mut scratch) {
            Ok(call) => call,
            Err(e) => return self.refuse(Some(t), e),
        };
        self.dispatch(t, text, call, already, now);
    }

    fn check_key(&self, key: SignerKey) -> Result<(), Error<'static>> {
        if key == self.key {
            Ok(())
        } else {
            Err(Error::CreatingKeyMismatch(SessionKey {
                session_key: self.key,
            }))
        }
    }
    fn check_bind(&mut self, b: &SessionBind, already: bool) -> Result<(), Error<'static>> {
        let reason = if already {
            BindReason::AlreadySent
        } else if self.wrote {
            BindReason::AfterWrite
        } else if b.key == self.context.root_key {
            BindReason::RootKey
        } else {
            let bytes = proof_message(self.context.repo, &self.context.challenge.0, b.key);
            return if self.host.verify(b.key, &bytes, &b.signature) {
                Ok(())
            } else {
                Err(Error::BadSessionProof(Empty {}))
            };
        };
        Err(Error::BindNotAllowed(BindDetail { reason }))
    }

    fn dispatch(&mut self, t: Ticket, text: &str, call: Call<'_>, already: bool, now: u64) {
        let result = match call {
            Call::Hello(h) if h.required_capabilities.is_empty() => {
                self.phase = Phase::Opening;
                return self.host.open(t);
            }
            Call::Hello(_) => Err(Error::IncompatibleClient(IncompatibleDetail {
                reason: IncompatibleReason::Capability(MissingCapability { index: 0 }),
            })),
            Call::SessionBind(b) => match self.check_bind(&b, already) {
                Ok(()) => {
                    self.phase = Phase::Binding(b.key);
                    return self.host.bind(t, b.key);
                }
                Err(e) => Err(e),
            },
            Call::StreamOpen(o) => self
                .streams
                .admit(self.reservation.limits(), o.window_bytes)
                .map(|window| {
                    Reply::StreamOpen(Subscription {
                        subscription: self.streams.add(o.branch, &o.scope, window, None),
                        window_bytes: window,
                    })
                }),
            Call::StreamAck(a) => {
                let host = &mut self.host;
                let applied = a
                    .applied_cursor
                    .as_ref()
                    .map(|cursor| move |branch, scope| host.applied(cursor, branch, scope));
                self.streams
                    .ack(a.subscription, a.consumed_message, applied)
                    .map(|()| Reply::StreamAck(Empty {}))
            }
            Call::StreamClose(c) => self
                .streams
                .close(c.subscription)
                .map(|()| Reply::StreamClose(Empty {})),
            Call::WriteBegin(b) => self
                .check_key(b.creating_key)
                .and_then(|()| {
                    self.assembly.begin(
                        &self.reservation,
                        now,
                        write(b.creating_key, b.request_id, b.digest),
                        b.total_bytes,
                        b.part_count,
                    )
                })
                .map(Reply::WriteBegin),
            Call::FrontierBegin(b) => self
                .assembly
                .begin(
                    &self.reservation,
                    now,
                    Identity::Frontier(b.digest),
                    b.total_bytes,
                    b.part_count,
                )
                .map(Reply::FrontierBegin),
            Call::WritePart(p) => self
                .assembly
                .part(
                    p.upload_id,
                    Some(write(p.creating_key, p.request_id, p.digest)),
                    p.index,
                    p.data,
                )
                .map(Reply::WritePart),
            Call::FrontierPart(p) => self
                .assembly
                .part(p.upload_id, None, p.index, p.data)
                .map(Reply::FrontierPart),
            Call::WriteAbort(a) => self
                .assembly
                .abort(
                    a.upload_id,
                    Some(write(a.creating_key, a.request_id, a.digest)),
                )
                .map(Reply::WriteAbort),
            Call::FrontierAbort(a) => self
                .assembly
                .abort(a.upload_id, None)
                .map(Reply::FrontierAbort),
            Call::WriteFinish(f) => {
                return self.finish(
                    t,
                    f.upload_id,
                    Some(write(f.creating_key, f.request_id, f.digest)),
                );
            }
            Call::FrontierFinish(f) => return self.finish(t, f.upload_id, None),
            other => {
                let key = match &other {
                    Call::Command(c) => Some(c.creating_key),
                    Call::EntrySubmit(e) => Some(e.creating_key),
                    _ => None,
                };
                if let Some(key) = key
                    && let Err(e) = self.check_key(key)
                {
                    return self.refuse(Some(t), e);
                }
                return self.host.call(t, text, other);
            }
        };
        match result {
            Ok(r) => self.success(t, r),
            Err(e) => self.refuse(Some(t), e),
        }
        self.pump();
    }
    fn finish(&mut self, t: Ticket, id: u32, identity: Option<Identity>) {
        match self.assembly.finish(id, identity) {
            Ok(payload) => self.host.finish(t, payload),
            Err(e) => self.refuse(Some(t), e),
        }
    }
}
impl<H: Host> Drop for Session<H> {
    fn drop(&mut self) {
        self.disconnect();
    }
}
fn write(creating_key: SignerKey, request_id: RequestId, digest: Digest) -> Identity {
    Identity::Write {
        creating_key,
        request_id,
        digest,
    }
}
