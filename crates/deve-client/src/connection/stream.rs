//! The last whole version offered to the shell is the only resume
//! point. Never carry a subscription or a frontier reference across hello.
mod endpoint;
mod install;
pub(super) use endpoint::Endpoint;
#[cfg(test)]
mod tests;

use super::{
    opening::Opening,
    socket::{Round, Socket},
    write::Settled,
};
use crate::{
    identity::Point,
    policy::Pause,
    proof::Proof,
    shell::{Hub, Message, Peer, Port},
};
use deve_editor::{Access, Code, EditId, HostEvent};
use deve_model::wire::*;
use deve_protocol::client::{Event, Failure};
use install::Staged;
use std::sync::Arc;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Duration, Instant},
};

const SNAPSHOT: Duration = Duration::from_secs(30);

pub(super) struct Stream {
    pub port: Endpoint,
    pub up: bool,
    pub subscription: Option<u32>,
    pub closing: Option<u32>,
    opening: Opening,
    point: Option<Arc<Point>>,
    reference: Option<FrontierRef>,
    staged: Option<Box<Staged>>,
    proof: Option<Box<Proof>>,
    terminal: Option<HostEvent>,
    snapshot: Option<Duration>,
    too_large: bool,
    resets: Pause,
    faults: Pause,
    retry: Option<Instant>,
    paused: Option<Code>,
}

impl Stream {
    pub fn new(port: Arc<Port>) -> Self {
        Self::open(Endpoint::Document(port))
    }

    pub fn open(port: Endpoint) -> Self {
        Self {
            port,
            up: false,
            subscription: None,
            closing: None,
            opening: Opening::default(),
            point: None,
            reference: None,
            staged: None,
            proof: None,
            terminal: None,
            snapshot: None,
            too_large: false,
            resets: Pause::default(),
            faults: Pause::default(),
            retry: None,
            paused: None,
        }
    }

    pub fn lost(&mut self) {
        self.opening.lost();
        self.up = false;
        self.subscription = None;
        self.closing = None;
        self.staged = None;
        self.reference = None;
        if let Some(proof) = &mut self.proof {
            proof.restart(false);
        }
    }

    pub fn settled(&mut self, edit: EditId, answer: Settled) {
        if self.port.document().and_then(Port::request) != Some(edit) {
            return;
        }
        self.proof = None;
        self.terminal = None;
        match answer {
            Settled::Committed(p) => self.proof = Some(p),
            Settled::Event(e) => self.terminal = Some(e),
        }
    }

    pub fn access(&self, peer: Peer, blocked: Option<Code>) {
        let access = if let Some(code) = blocked.or_else(|| self.paused.clone()) {
            if self.point.is_none()
                && let Some(port) = self.port.document()
            {
                port.waiting(crate::Waiting::Host(code.clone()));
            }
            Access::Paused(code)
        } else if !self.up {
            Access::Paused("Settling".into())
        } else if peer.author.is_some() {
            Access::ReadWrite
        } else {
            Access::ReadOnly(ErrorCode::AuthorNotBound.name().into())
        };
        self.port.access(peer, access);
    }

    pub fn staging(&self) -> bool {
        self.staged.is_some()
    }

    fn detach(&mut self) {
        self.staged = None;
        if let Some(id) = self.subscription.take() {
            self.closing = Some(id);
        }
        if let Some(p) = &mut self.proof {
            p.restart(false);
        }
    }

    fn snapshot(&mut self, reason: Option<ErrorCode>) {
        self.detach();
        if reason == Some(ErrorCode::SnapshotTooLarge)
            && std::mem::replace(&mut self.too_large, true)
        {
            self.port.end(ErrorCode::SnapshotTooLarge.name().into());
            return;
        }
        if self.snapshot.is_some() {
            self.retry = Some(Instant::now() + self.resets.next());
        } else {
            self.snapshot = Some(self.port.active().0);
        }
        if reason == Some(ErrorCode::ResourceExhaustedVersions) {
            self.later(ErrorCode::ResourceExhaustedVersions);
        }
    }

    fn later(&mut self, code: ErrorCode) {
        self.paused = Some(code.name().into());
        self.retry = Some(Instant::now() + self.faults.next());
    }

    pub fn prompt(&mut self) {
        // Retain the original snapshot deadline and all reset counts.
        self.retry = None;
    }

    pub fn until(&self) -> Option<Instant> {
        let expires = self.snapshot.and_then(|start| {
            let (elapsed, running) = self.port.active();
            let remaining = SNAPSHOT.saturating_sub(elapsed - start);
            (running || remaining.is_zero()).then(|| Instant::now() + remaining)
        });
        expires.into_iter().chain(self.retry).min()
    }

    /// Process requests for a new snapshot and release the window even
    /// when the next turn will be a write or a call for a different file.
    pub fn update(&mut self) {
        self.retry.take_if(|at| *at <= Instant::now());
        if let Some(edit) = self.port.document().and_then(Port::resync) {
            if let Some(p) = &mut self.proof
                && Some(p.edit) == edit
            {
                p.restart(true);
            }
            self.snapshot(None);
        }
        if let Some(start) = self.snapshot
            && self.port.active().0 - start >= SNAPSHOT
        {
            self.port.end("SnapshotTimeout".into());
            return;
        }
        if let Some(doc) = self.port.document()
            && !doc.full()
            && let Some(event) = self.terminal.take()
        {
            doc.push(Message::new(event, None, 0));
        }
        if self.port.full() {
            self.detach();
        }
    }

    pub fn receive(&mut self, event: Event, limits: &Limits) -> Round<()> {
        match event {
            Event::Reset { code, .. } => {
                self.subscription = None;
                self.snapshot(Some(code));
            }
            Event::Installable(raw) => self.staged = Some(Box::new(Staged::new(raw, limits)?)),
        }
        Ok(())
    }

    pub async fn turn<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        hub: &Hub,
        socket: &mut Socket<S>,
    ) -> Round<bool> {
        if self.port.full() || self.retry.is_some() {
            return Ok(false);
        }
        if self.subscription.is_none() {
            if self.point.is_none()
                && let Some(doc) = self.port.document()
                && !self
                    .opening
                    .ready(doc, hub.repo, &hub.store, socket.peer.key)
            {
                match self.opening.step(socket).await? {
                    Err(code) => self.later(code),
                    Ok(ran) => return Ok(ran || self.port.ended()),
                }
            } else {
                self.subscribe(socket).await?;
            }
            return Ok(true);
        }
        if !self.staging() && self.snapshot.is_some() {
            return Ok(false);
        }
        self.install(socket).await
    }

    async fn subscribe<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        socket: &mut Socket<S>,
    ) -> Round<()> {
        let (branch, scope) = self.port.address();
        let window_bytes = socket.limits.window_min_bytes;
        let call = match &self.point {
            Some(point) if self.snapshot.is_none() => Call::StreamResume(StreamResume {
                branch,
                scope,
                window_bytes,
                cursor: point.cursor.clone(),
                frontier_fingerprint: point.fingerprint,
            }),
            _ => Call::StreamOpen(StreamOpen {
                branch,
                scope,
                window_bytes,
            }),
        };
        match socket.call(&call).await? {
            Ok(Reply::StreamOpen(s)) => {
                self.subscription = Some(s.subscription);
            }
            Ok(Reply::StreamResume(s)) => {
                self.subscription = Some(s.subscription);
                self.up = true;
            }
            Err(ErrorCode::ResourceExhaustedVersions) => {
                self.later(ErrorCode::ResourceExhaustedVersions);
                return Ok(());
            }
            Err(code) if matches!(call, Call::StreamResume(_)) => self.snapshot(Some(code)),
            Err(code) => self.port.end(code.name().into()),
            _ => return Err(Failure::Protocol.into()),
        }
        self.paused = None;
        Ok(())
    }
}
