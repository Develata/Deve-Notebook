//! One request at a time. The listener offers its catalogue first.
//! A connection that cannot qualify for any disclosure gets no verdict.
mod roots;
use super::super::{
    places::Follower,
    session::{Binding, Progress, Retry, io::Watched},
};
use super::{
    Authority, Resources,
    rights::{Kind, Rights, Shown, Trust},
};
use crate::{
    device::{
        DeviceKey, KeyStore,
        sync::{Channel, Statement},
    },
    host::engine::Queue,
};
use deve_model::{
    OpId, SignerKey,
    wire::{
        Bytes, Bytes32, Signature,
        sync::{Abort, Before as Msg, EndPoint, ITEMS, PART, Slot, Verdict},
    },
};
use deve_protocol::sync::{ReadError, Socket};
use std::{cell::Cell, future::poll_fn, rc::Rc, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, timeout_at},
};

type Result<T> = std::result::Result<T, Abort>;

pub(in crate::host) struct Contact<'a> {
    #[cfg(test)]
    pub trace: &'a dyn Fn(bool, &mut Msg) -> bool,
    pub key: &'a DeviceKey,
    // Only the dialler has a pinned remote key.
    pub expected: Option<SignerKey>,
    pub channel: Channel<'a>,
}
struct Proof<'a, S> {
    #[cfg(test)]
    trace: &'a dyn Fn(bool, &mut Msg) -> bool,
    #[cfg(test)]
    listener: bool,
    auth: &'a Arc<Authority>,
    socket: Socket<S>,
    queue: &'a Queue,
    place: Arc<Follower>,
    peer: Option<SignerKey>,
    shown: Shown,
    deadline: Instant,
}
struct Cancel(Arc<Follower>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.attempt.cancel()
    }
}

impl Resources {
    pub(in crate::host) async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        queue: Queue,
        io: S,
        contact: Contact<'_>,
        retry: Rc<Retry>,
        report: impl Fn(bool, &Progress) + 'static,
    ) -> Result<()> {
        let auth = self.authority.as_ref().ok_or(Abort::Authority)?;
        if auth.me != contact.key.public_key() || auth.me == auth.root {
            return Err(Abort::Authority);
        }
        let place = self.places.proof().ok_or(Abort::Busy)?;
        if contact.expected.is_some() && !auth.begin_dial() {
            return Err(Abort::Authority);
        }
        let guard = Cancel(place.clone());
        let listener = contact.expected.is_none();
        let last = Cell::new(Instant::now());
        let deadline = last.get() + Duration::from_secs(5);
        let socket = timeout_at(
            deadline,
            Socket::upgrade(Watched(io, &last), listener, "ws://localhost/sync"),
        )
        .await
        .map_err(|_| Abort::Timeout)?
        .map_err(|e| match e {
            deve_protocol::transport::Error::Timeout(_) => Abort::Timeout,
            _ => Abort::Reset,
        })?;
        let mut p = Proof {
            #[cfg(test)]
            trace: contact.trace,
            #[cfg(test)]
            listener,
            queue: &queue,
            auth,
            place,
            socket,
            peer: None,
            shown: vec![],
            deadline,
        };
        let (binding, first) = timeout_at(deadline, p.prove(contact))
            .await
            .map_err(|_| Abort::Timeout)??;
        let peer = p.peer.ok_or(Abort::Protocol)?;
        let end = Instant::now() + Duration::from_secs(30);
        p.deadline = end;
        timeout_at(end, async {
            if listener {
                p.offer().await?;
                let digest = p.read().await?;
                p.receive(digest).await
            } else {
                let digest = match first {
                    Some(msg) => msg,
                    None => p.read().await?,
                };
                p.receive(digest).await?;
                p.offer().await
            }
        })
        .await
        .map_err(|_| Abort::Timeout)??;
        // A Decision may be sent only to someone we can still name.
        let end = Instant::now() + Duration::from_secs(5);
        p.deadline = end;
        timeout_at(end, async {
            let verdict = auth.inspect(|r, t| r.verdict(auth.me, peer, t));
            p.write(
                Msg::Decision {
                    verdict: verdict.clone(),
                },
                |p, r, t| {
                    p.class(r, t) != Trust::Stranger
                        && (verdict != Verdict::Yes || r.verdict(auth.me, peer, t) == Verdict::Yes)
                },
            )
            .await?;
            let Msg::Decision { verdict: other } = p.read().await? else {
                return Err(Abort::Protocol);
            };
            if verdict == Verdict::Busy || other == Verdict::Busy {
                return Err(Abort::Busy);
            }
            if verdict != Verdict::Yes || other != Verdict::Yes {
                return Err(Abort::Authority);
            }
            Ok(())
        })
        .await
        .map_err(|_| Abort::Timeout)??;
        // The five-second clock bounds the two decisions. After both
        // answers the only wait is for local owners, including a writer
        // already in a transaction. Its release belongs to one successor.
        let local = if listener {
            EndPoint::Acceptor
        } else {
            EndPoint::Dialler
        };
        let session = self
            .places
            .replace(&p.place, peer, (auth.me < peer) != listener)
            .await
            .ok_or(Abort::Busy)
            .and_then(|follower| {
                auth.attach(&follower.attempt, peer)?;
                self.session(&queue, Binding(binding), local, retry, report, follower)
            });
        if matches!(session, Err(Abort::Busy)) {
            if auth.inspect(|r, t| r.verdict(auth.me, peer, t) == Verdict::Yes) {
                let _ = p
                    .socket
                    .start(&deve_model::wire::sync::Push::Abort(binding, Abort::Busy));
                poll_fn(|cx| {
                    let _ = p.socket.poll_flush(cx);
                    std::task::Poll::Ready(())
                })
                .await;
            }
            return Err(Abort::Busy);
        };
        drop(guard);
        let socket = p.socket;
        drop(p.place);
        drop(queue);
        session?.connected(socket, &last).await
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Proof<'_, S> {
    fn failed(&self, e: deve_ledger::store::StoreError) -> Abort {
        self.queue.send(crate::host::engine::Work::StoreFailed(e));
        Abort::Store
    }
    async fn write(
        &mut self,
        msg: Msg,
        mut allowed: impl FnMut(&Self, &Rights, Option<u64>) -> bool,
    ) -> Result<()> {
        let mut check = |p: &Self| {
            if Instant::now() >= p.deadline {
                return Err(Abort::Timeout);
            }
            p.auth
                .inspect(|r, t| allowed(p, r, t))
                .then_some(())
                .ok_or(Abort::Authority)
        };
        check(self)?;
        #[cfg(test)]
        let mut msg = msg;
        #[cfg(test)]
        if !(self.trace)(self.listener, &mut msg) {
            return Err(Abort::Reset);
        }
        self.socket.before(&msg).map_err(|_| Abort::Reset)?;
        poll_fn(|cx| {
            check(self)?;
            self.socket.poll_flush(cx).map_err(|_| Abort::Reset)
        })
        .await
    }
    async fn send(&mut self, msg: Msg) -> Result<()> {
        self.write(msg, |_, _, _| true).await
    }
    async fn read(&mut self) -> Result<Msg> {
        if Instant::now() >= self.deadline {
            return Err(Abort::Timeout);
        }
        poll_fn(|cx| self.socket.poll_before(cx))
            .await
            .map_err(|e| match e {
                ReadError::Abort(a) => a,
                _ => Abort::Reset,
            })
    }
    fn class(&self, r: &Rights, t: Option<u64>) -> Trust {
        self.peer
            .map_or(Trust::Stranger, |key| r.trust(key, &self.shown, t))
    }
    fn check_peer(&self, key: SignerKey) -> Result<()> {
        if key == self.auth.me || key == self.auth.root || !deve_ledger::key_is_valid(&key) {
            Err(Abort::Authority)
        } else {
            Ok(())
        }
    }
    async fn prove(&mut self, c: Contact<'_>) -> Result<([u8; 32], Option<Msg>)> {
        let me = self.auth.me;
        let repo = self.auth.reader.repo();
        let mut fresh = [0; 32];
        getrandom::getrandom(&mut fresh).map_err(|_| Abort::Authority)?;
        let challenge = Bytes32(fresh);
        let (peer, binding) = if let Some(expected) = c.expected {
            let Msg::Challenge {
                key,
                challenge: other,
            } = self.read().await?
            else {
                return Err(Abort::Protocol);
            };
            if key != expected {
                return Err(Abort::Authority);
            }
            self.check_peer(key)?;
            let s = Statement {
                repo,
                dialler: (me, fresh),
                listener: (key, other.0),
                channel: c.channel,
            };
            let signature = Signature(c.key.prove_sync(&s).ok_or(Abort::Authority)?);
            self.send(Msg::DialProof {
                repo,
                key: me,
                challenge,
                signature,
            })
            .await?;
            let Msg::ListenProof { signature } = self.read().await? else {
                return Err(Abort::Protocol);
            };
            if !s.verify(key, &signature.0) {
                return Err(Abort::Authority);
            }
            (key, s.binding())
        } else {
            self.send(Msg::Challenge { key: me, challenge }).await?;
            let Msg::DialProof {
                repo: asked,
                key,
                challenge: other,
                signature,
            } = self.read().await?
            else {
                return Err(Abort::Protocol);
            };
            self.check_peer(key)?;
            if asked != repo {
                return Err(Abort::Authority);
            }
            let s = Statement {
                repo,
                dialler: (key, other.0),
                listener: (me, fresh),
                channel: c.channel,
            };
            if !s.verify(key, &signature.0) {
                return Err(Abort::Authority);
            }
            let signature = Signature(c.key.prove_sync(&s).ok_or(Abort::Authority)?);
            self.send(Msg::ListenProof { signature }).await?;
            (key, s.binding())
        };
        self.peer = Some(peer);
        let dial = c.expected.is_some();
        if dial {
            self.live(false).await?
        }
        let msg = self.read().await?;
        let first = match msg {
            Msg::LiveGrants { bytes } => {
                self.shown = self.shown_grants(peer, &bytes.0)?;
                None
            }
            Msg::RootDigest { .. } if dial => Some(msg),
            _ => return Err(Abort::Protocol),
        };
        match self.auth.inspect(|r, t| self.class(r, t)) {
            Trust::Stranger => return Err(Abort::Authority),
            Trust::All if !dial => self.live(true).await?,
            _ => {}
        }
        Ok((binding, first))
    }
    fn shown_grants(&self, key: SignerKey, mut bytes: &[u8]) -> Result<Shown> {
        let mut shown = Vec::new();
        let mut fresh = false;
        let mut last = None;
        while !bytes.is_empty() {
            let len =
                u32::from_be_bytes(bytes.get(..4).ok_or(Abort::Copy)?.try_into().unwrap()) as usize;
            let (frame, rest) = bytes
                .split_at_checked(len.checked_add(68).ok_or(Abort::Limit)?)
                .ok_or(Abort::Copy)?;
            // The peer proof used one check. An exact original has
            // already passed the ledger's signature check (B5 A.4).
            let (d, _) = deve_ledger::decode_frame(frame).map_err(|_| Abort::Copy)?;
            let (id, k) = if d.op.signer == self.auth.root
                && self
                    .auth
                    .reader
                    .at_cut(|cut| cut.original(d.id, |raw| raw == frame))
                    .map_err(|e| self.failed(e))?
                    == Some(true)
            {
                (d.id, Kind::of(&d.op.payload).ok_or(Abort::Copy)?)
            } else {
                if fresh {
                    return Err(Abort::Limit);
                }
                fresh = true;
                self.verify(frame)?
            };
            let Kind::Grant {
                key: target,
                main: true,
                end,
            } = k
            else {
                return Err(Abort::Authority);
            };
            let order = (std::cmp::Reverse((end == 0, end)), id);
            if target != key || last.is_some_and(|v| v >= order) {
                return Err(Abort::Authority);
            }
            last = Some(order);
            shown.push((id, k));
            bytes = rest;
        }
        Ok(shown)
    }
    async fn live(&mut self, listener: bool) -> Result<()> {
        let me = self.auth.me;
        let slots = self.auth.inspect(|r, t| r.own(me, t));
        let mut bytes = Vec::with_capacity(slots.iter().map(|s| s.length as usize).sum());
        for slot in &slots {
            self.copy(slot, &mut bytes)?
        }
        self.write(
            Msg::LiveGrants {
                bytes: Bytes(bytes),
            },
            |p, r, t| (!listener || p.class(r, t) == Trust::All) && r.own(me, t) == slots,
        )
        .await
    }
}
