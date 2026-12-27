//! One outstanding call, and the streams' staging. Invalid input is terminal.
mod check;
mod driver;
mod heads;
mod stage;
pub use check::fingerprint;
pub use driver::{CallClock, Client};
pub use heads::Heads;
pub use stage::{Content, Event, Installable};

use crate::limits::HostLimits;
use deve_model::{
    ActorId, RepoId, SignerKey,
    json::{self, Encode, Incoming, Outgoing},
    session::proof_message,
    wire::*,
};

/// Local errors. Valid wire errors are returned as [Response::Error].
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    /// Invalid transition, including a second outstanding call.
    #[error("client session is not ready for this operation")]
    State,
    /// Unexpected, malformed or inconsistent answer.
    #[error("invalid server answer")]
    Protocol,
    /// A decoded edit result contradicted the outstanding call. Only
    /// returned in isolation mode. The shared connection remains usable.
    #[error("inconsistent edit evidence")]
    Contradiction,
    /// The endpoint answered for a different store.
    #[error("unexpected repository or instance")]
    Identity,
    /// Cannot encode inside the negotiated limits.
    #[error("outgoing request exceeds limits")]
    Size,
    /// The injected signer declined.
    #[error("session signing failed")]
    Signing,
    /// The host stopped during an internal acknowledgement.
    #[error("stream acknowledgement interrupted by {0:?}")]
    Acknowledgement(ErrorCode),
    /// Socket, upgrade or timeout.
    #[error(transparent)]
    Transport(#[from] crate::transport::Error),
}

/// Did the host stop, and if so was it over damage? A closed connection
/// without an answer is also a loss. A refusal that closes only this
/// caller's connection (for instance a failed proof) stays a refusal.
/// Supply the cause with `StoreStopped`.
pub fn ends(said: Result<(ErrorCode, Option<ErrorCode>), &Failure>) -> Option<bool> {
    use crate::transport::Error::PeerClosed;
    use ErrorCode::StoreCorrupt;
    match said {
        Err(Failure::Transport(PeerClosed { reason, .. })) => Some(reason == StoreCorrupt.name()),
        Err(Failure::Acknowledgement(code)) => Some(*code == StoreCorrupt),
        Err(Failure::Contradiction) => None,
        Err(_) => Some(false),
        Ok((code, cause)) => {
            let why = cause.unwrap_or(code);
            (code.disposition().connection == Connection::Closed
                && why.disposition().close == Some(1011))
            .then_some(why == StoreCorrupt)
        }
    }
}

#[cfg(test)]
#[test]
fn a_stop_reports_its_cause_on_every_carrier() {
    use ErrorCode::*;
    for code in [StoreCorrupt, StoreIo, CounterOverflow] {
        let damaged = Some(code == StoreCorrupt);
        assert_eq!(ends(Ok((code, None))), damaged);
        assert_eq!(ends(Ok((StoreStopped, Some(code)))), damaged);
        let closed = crate::transport::Error::PeerClosed {
            code: 1011,
            reason: code.name().into(),
        };
        assert_eq!(ends(Err(&Failure::Transport(closed))), damaged);
        assert_eq!(ends(Err(&Failure::Acknowledgement(code))), damaged);
    }
    assert_eq!(ends(Err(&Failure::Protocol)), Some(false));
    for code in [ClockUnavailable, BadSessionProof, MessageTooLarge] {
        assert_eq!(ends(Ok((code, None))), None);
    }
}

/// A checked response borrowing the received JSON.
#[derive(Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "Only one response is outstanding. Keep the packed hello inline to avoid boxing every success."
)]
pub enum Response<'a> {
    /// Success, including a rejected receipt.
    Result(Reply<'a>),
    /// Addressed JSON-RPC error.
    Error(Error<'a>),
}

struct Peer {
    host: SignerKey,
    key: SignerKey,
    author: Option<ActorId>,
    challenge: Bytes32,
    limits: Limits,
}

struct Pending {
    id: String,
    method: Method,
    check: check::Expected,
    /// The subscription a `stream.close` names.
    closes: Option<u32>,
    /// The scope a `stream.open` or `stream.resume` names is the tree.
    tree: bool,
    /// A `stream.ack`: its subscription and message.
    acks: Option<(u32, u64)>,
    /// The end that this `stream.ack` installs, when [Session::installed]
    /// made it.
    installs: Option<u64>,
}

/// Client protocol state independent of a clock or transport.
pub struct Session {
    repo: RepoId,
    instance: Bytes,
    peer: Option<Peer>,
    local_max: usize,
    /// The most subscriptions at a time, ended ones not yet taken included.
    subscriptions: usize,
    next: u64,
    pending: Option<Pending>,
    closed: bool,
    isolate_edits: bool,
    bind_allowed: bool,
    streams: stage::Streams,
}

impl Session {
    /// Pin both expected values before sending hello.
    pub fn new(repo: RepoId, instance: Bytes) -> Self {
        Self {
            repo,
            instance,
            peer: None,
            local_max: MESSAGE_BYTES,
            subscriptions: HostLimits::default().subscriptions as usize,
            next: 1,
            pending: None,
            closed: false,
            isolate_edits: false,
            bind_allowed: true,
            streams: stage::Streams::default(),
        }
    }
    /// The next snapshot, commit or reset that is complete. A closed session
    /// offers none.
    pub fn event(&mut self) -> Option<Event> {
        if self.closed {
            return None;
        }
        self.streams.event()
    }
    /// Limits negotiated by hello.
    pub fn limits(&self) -> Option<&Limits> {
        self.peer.as_ref().map(|p| &p.limits)
    }
    /// The host's own key, which every session has until it is bound to another.
    pub fn host_key(&self) -> Option<SignerKey> {
        self.peer.as_ref().map(|p| p.host)
    }
    /// The author of this session's key. The host names its own key's only, at hello.
    pub fn author(&self) -> Option<ActorId> {
        let peer = self.peer.as_ref().filter(|p| p.key == p.host)?;
        peer.author
    }
    fn message_limit(&self) -> usize {
        self.limits().map_or(self.local_max, |w| {
            self.local_max.min(w.message_bytes as usize)
        })
    }
    /// Whether further calls are forbidden.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// The `stream.ack` that says `done` is installed. Once the host answers
    /// it, what was kept past a version without heads is staged. A plain
    /// `stream.ack` made with [Session::start] releases nothing. `done` belongs
    /// to the connection that gave it: nothing checks that, and another's would
    /// release this one's hold by its message number.
    pub fn installed(&mut self, done: &Installable) -> Result<String, Failure> {
        let payload = self.start(&Call::StreamAck(StreamAck {
            subscription: done.subscription,
            consumed_message: done.message,
            applied_cursor: Some(done.cursor.clone()),
        }))?;
        if let Some(pending) = &mut self.pending {
            pending.installs = Some(done.message);
        }
        Ok(payload)
    }

    /// Encode a single call. Use bind for proofs and the upload helpers
    /// for write.finish (which also needs the original request method). A
    /// `stream.ack` past the end of a snapshot or commit of its subscription
    /// that [Session::event] has not given, or whose version came without its
    /// heads and is not yet installed, is [Failure::State]. So with a host that
    /// keeps to its credit a subscription holds at most one snapshot or commit
    /// within `snapshot_bytes`, and after it one window of messages.
    pub fn start(&mut self, call: &Call<'_>) -> Result<String, Failure> {
        if matches!(call, Call::SessionBind(_) | Call::WriteFinish(_)) {
            return Err(Failure::State);
        }
        self.begin(call, call.method())
    }
    /// Sign the bare S2 message. The signer supplies its local domain once.
    pub fn bind(
        &mut self,
        key: SignerKey,
        sign: impl FnOnce(&[u8; 99]) -> Option<Signature>,
    ) -> Result<String, Failure> {
        let peer = self.peer.as_ref().ok_or(Failure::State)?;
        if !self.bind_allowed || self.closed || self.pending.is_some() {
            return Err(Failure::State);
        }
        let signature =
            sign(&proof_message(self.repo, &peer.challenge.0, key)).ok_or(Failure::Signing)?;
        self.begin(
            &Call::SessionBind(SessionBind { key, signature }),
            Method::SessionBind,
        )
    }
    fn begin(&mut self, call: &Call<'_>, original: Method) -> Result<String, Failure> {
        let method = call.method();
        if self.closed || self.pending.is_some() || (method == Method::Hello) != self.peer.is_none()
        {
            return Err(Failure::State);
        }
        if matches!(call, Call::StreamOpen(_) | Call::StreamResume(_))
            && self.streams.count() >= self.subscriptions
        {
            return Err(Failure::State);
        }
        // Credit given back past what the application still owes would let the
        // host send without end into the queue of events, or past the one
        // window that is kept behind a version without heads.
        if let Call::StreamAck(a) = call
            && self
                .streams
                .owed_end(a.subscription)
                .is_some_and(|end| a.consumed_message > end)
        {
            return Err(Failure::State);
        }
        let id = self.next.to_string();
        let message = Outgoing::Call(&id, call);
        if message.encoded_len() > self.message_limit() {
            return Err(Failure::Size);
        }
        let payload = message.to_json();
        self.next = self.next.checked_add(1).ok_or(Failure::State)?;
        self.pending = Some(Pending {
            id,
            method,
            check: check::Expected::from_call(call, original),
            closes: match call {
                Call::StreamClose(c) => Some(c.subscription),
                _ => None,
            },
            tree: match call {
                Call::StreamOpen(o) => o.scope == Scope::Tree,
                Call::StreamResume(r) => r.scope == Scope::Tree,
                _ => false,
            },
            acks: match call {
                Call::StreamAck(a) => Some((a.subscription, a.consumed_message)),
                _ => None,
            },
            installs: None,
        });
        self.bind_allowed &= !method.class().is_write() && method != Method::SessionBind;
        Ok(payload)
    }
    /// Consume one message: the reply to the outstanding ID, or a push, which
    /// is staged and gives `None`. Anything else, a push of no subscription or
    /// one that disagrees with what was staged closes the session for good.
    pub fn receive<'a>(&mut self, text: &'a str) -> Result<Option<Response<'a>>, Failure> {
        if self.staged(text)? {
            return Ok(None);
        }
        self.reply(text).map(Some)
    }
    /// A message that `staged` found to be no push.
    fn reply<'a>(&mut self, text: &'a str) -> Result<Response<'a>, Failure> {
        let result = self.accept(text);
        if !matches!(result, Ok(_) | Err(Failure::Contradiction)) {
            self.close();
        }
        result
    }
    /// No further calls, and what was staged is dropped with them.
    fn close(&mut self) {
        self.closed = true;
        self.streams = Default::default();
    }
    /// Stage `text` if it is a push, so that it is parsed only once.
    fn staged(&mut self, text: &str) -> Result<bool, Failure> {
        let staged = self.stage_push(text);
        if staged.is_err() {
            self.close();
        }
        staged
    }
    fn stage_push(&mut self, text: &str) -> Result<bool, Failure> {
        if self.closed || text.len() > self.message_limit() {
            return Err(Failure::Protocol);
        }
        let Incoming::Push(push) = json::incoming(text).map_err(|_| Failure::Protocol)? else {
            return Ok(false);
        };
        let limit = self.limits().ok_or(Failure::Protocol)?.snapshot_bytes;
        self.streams.push(push, text, limit)?;
        Ok(true)
    }
    fn accept<'a>(&mut self, text: &'a str) -> Result<Response<'a>, Failure> {
        let pending = self.pending.take().ok_or(Failure::Protocol)?;
        match json::incoming(text).map_err(|_| Failure::Protocol)? {
            Incoming::Result(r) if r.id == pending.id => {
                let reply = r.decode(pending.method).map_err(|_| Failure::Protocol)?;
                match &reply {
                    Reply::Hello(h) => {
                        if h.repo != self.repo || h.instance != self.instance {
                            return Err(Failure::Identity);
                        }
                        let limits = HostLimits {
                            wire: h.limits.clone(),
                            ..HostLimits::default()
                        };
                        if !limits.valid()
                            || !h.capabilities.is_empty()
                            || !pending.check.compatible()
                        {
                            return Err(Failure::Protocol);
                        }
                        self.peer = Some(Peer {
                            host: h.host_key,
                            key: h.host_key,
                            author: h.author,
                            challenge: h.challenge.clone(),
                            limits: limits.wire,
                        });
                    }
                    Reply::SessionBind(b) => {
                        let peer = self.peer.as_mut().ok_or(Failure::Protocol)?;
                        let author = if peer.host == b.key {
                            peer.author
                        } else {
                            None
                        };
                        if Some(b.key) != pending.check.key || b.author != author {
                            return Err(Failure::Protocol);
                        }
                        peer.key = b.key;
                    }
                    Reply::RepoStatus(s) if s.repo != self.repo || s.instance != self.instance => {
                        return Err(Failure::Identity);
                    }
                    Reply::StreamOpen(s) => {
                        self.streams
                            .add(s.subscription, true, pending.tree, s.window_bytes)?;
                    }
                    Reply::StreamResume(s) => {
                        self.streams
                            .add(s.subscription, false, pending.tree, s.window_bytes)?;
                    }
                    Reply::StreamAck(_) => {
                        let (id, message) = pending.acks.ok_or(Failure::Protocol)?;
                        let limit = self.limits().ok_or(Failure::Protocol)?.snapshot_bytes;
                        self.streams.acked(id, message, pending.installs, limit)?;
                    }
                    Reply::StreamClose(_) => self
                        .streams
                        .remove(pending.closes.ok_or(Failure::Protocol)?),
                    _ => {}
                }
                if !pending.check.reply(
                    &reply,
                    self.repo,
                    self.peer.as_ref().ok_or(Failure::Protocol)?,
                ) {
                    // Only a correlated and decoded result, with no
                    // change to binding, stream state or upload credit.
                    if self.isolate_edits
                        && matches!(
                            reply,
                            Reply::Command(_)
                                | Reply::WriteFinish(_)
                                | Reply::RequestStatus(_)
                                | Reply::RequestDetail(_)
                                | Reply::ViewInclusion(_)
                                | Reply::HistoryList(_)
                        )
                    {
                        return Err(Failure::Contradiction);
                    }
                    return Err(Failure::Protocol);
                }
                Ok(Response::Result(reply))
            }
            Incoming::Error(Some(id), e)
                if id == pending.id && pending.check.error(&e, pending.method) =>
            {
                if e.code().disposition().connection == Connection::Closed {
                    self.close();
                }
                Ok(Response::Error(e))
            }
            _ => Err(Failure::Protocol),
        }
    }
}
