//! Only this future borrows the protocol driver. Interrupting a wait for a
//! push uses event_or. An overdue call stays pinned until a click or exit.
use crate::{
    policy::SLOW,
    shell::{Hub, Peer},
};
use deve_editor::Code;
use deve_model::wire::*;
use deve_protocol::{
    client::{CallClock, Client, Event, Failure, Installable, Response, ends},
    parts::UploadPlan,
};
use std::{future::poll_fn, pin::pin, sync::Arc, task::Poll};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{self, Instant},
};

pub(super) enum Lost {
    Contradiction,
    RecordStopped,
    Connection { code: Code, damage: bool },
    Drop,
    Stop,
}

impl From<Failure> for Lost {
    fn from(f: Failure) -> Self {
        if matches!(f, Failure::Contradiction) {
            return Self::Contradiction;
        }
        let damage = ends(Err(&f)) == Some(true);
        let code = match &f {
            _ if damage => ErrorCode::StoreCorrupt.name(),
            Failure::Acknowledgement(code) => code.name(),
            Failure::Transport(deve_protocol::transport::Error::PeerClosed { reason, .. }) => {
                ErrorCode::from_name(reason).map_or("Disconnected", ErrorCode::name)
            }
            Failure::Protocol => "ClientProtocol",
            _ => "Disconnected",
        };
        Self::Connection {
            code: code.into(),
            damage,
        }
    }
}

pub(super) type Round<T> = Result<T, Lost>;
type ReplyTo<'a> = Round<Result<Reply<'a>, ErrorCode>>;

fn read(r: Response<'_>) -> ReplyTo<'_> {
    match r {
        Response::Result(reply) => Ok(Ok(reply)),
        Response::Error(e) => {
            let code = e.code();
            let cause = match &e {
                Error::StoreStopped(d) => Some(d.cause),
                _ => None,
            };
            // Only one assembly can be active and the scheduler never
            // begins a second. These two numbers are spent for good.
            if code.disposition().connection == Connection::Closed
                || matches!(
                    e,
                    Error::AssemblyLimit(AssemblyLimitDetail {
                        limit: AssemblyLimitKind::Connection
                    }) | Error::ResourceExhaustedSubscriptions(_)
                )
            {
                return Err(Lost::Connection {
                    code: cause.unwrap_or(code).name().into(),
                    damage: ends(Ok((code, cause))) == Some(true),
                });
            }
            Ok(Err(code))
        }
    }
}

pub(super) async fn wait(hub: &Hub, until: Option<Instant>) {
    let Some(until) = until else {
        return hub.wake.notified().await;
    };
    if until <= Instant::now() {
        return;
    }
    let mut notified = pin!(hub.wake.notified());
    let mut timer = pin!(time::sleep_until(until));
    poll_fn(|cx| {
        if notified.as_mut().poll(cx).is_ready() || timer.as_mut().poll(cx).is_ready() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

/// A connector has no socket clock. It can still be stopped at shutdown.
/// A separate interrupt leaves ordinary work for event_or's stop future.
pub(super) async fn watch<T>(
    hub: &Hub,
    clock: Option<&CallClock>,
    operation: impl Future<Output = T>,
) -> Round<T> {
    let mut timeout = pin!(time::sleep(SLOW));
    let mut since = None;
    observe(hub, operation, true, |cx, slow| {
        let current = clock.and_then(CallClock::since);
        let changed = current != since;
        if changed {
            since = current;
            if let Some(start) = since {
                timeout.as_mut().reset(start + SLOW);
            }
        }
        since.is_some() && ((!changed && slow) || timeout.as_mut().poll(cx).is_ready())
    })
    .await
}

pub(super) async fn observe<T>(
    hub: &Hub,
    operation: impl Future<Output = T>,
    interruptible: bool,
    mut overdue: impl FnMut(&mut std::task::Context<'_>, bool) -> bool,
) -> Round<T> {
    let mut op = pin!(operation);
    let mut signal = pin!(hub.interrupt.notified());
    let mut slow = false;
    let mut clicks = hub.clicks();
    let tell = |slow| {
        if let Some(tree) = hub.tree() {
            tree.slow(slow);
        }
        for p in hub.live() {
            p.slow(slow);
        }
    };
    let out = poll_fn(|cx| {
        if interruptible && hub.ending() {
            return Poll::Ready(Err(Lost::Stop));
        }
        if let Poll::Ready(value) = op.as_mut().poll(cx) {
            return Poll::Ready(Ok(value));
        }
        if signal.as_mut().poll(cx).is_ready() {
            signal.set(hub.interrupt.notified());
            cx.waker().wake_by_ref();
        }
        let next = overdue(cx, slow);
        // A record write gets the remainder of its original deadline.
        // The alarm itself may be the last wake after shutdown.
        if !interruptible && next && hub.ending() {
            return Poll::Ready(Err(Lost::RecordStopped));
        }
        if next != slow {
            slow = next;
            tell(slow);
        }
        let now = hub.clicks();
        if interruptible && now != clicks && slow {
            return Poll::Ready(Err(Lost::Drop));
        }
        clicks = now;
        Poll::Pending
    })
    .await;
    if slow {
        tell(false);
    }
    out
}

pub(super) struct Socket<S> {
    hub: Arc<Hub>,
    client: Client<S>,
    clock: CallClock,
    pub peer: Peer,
    pub limits: Limits,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Socket<S> {
    pub fn new(hub: Arc<Hub>, mut client: Client<S>) -> Self {
        client.isolate_edit_errors();
        let clock = client.call_clock();
        let peer = Peer {
            key: client.host_key().expect("checked hello"),
            author: client.author(),
        };
        let limits = client.limits().expect("checked hello").clone();
        Self {
            hub,
            client,
            clock,
            peer,
            limits,
        }
    }

    pub async fn call(&mut self, q: &Call<'_>) -> ReplyTo<'_> {
        let response = watch(&self.hub, Some(&self.clock), self.client.call(q)).await?;
        match response {
            Err(Failure::Size) => Ok(Err(ErrorCode::RequestTooLarge)),
            other => read(other?),
        }
    }

    pub async fn step(&mut self, plan: &UploadPlan) -> Round<Result<Option<Reply<'_>>, ErrorCode>> {
        let response = watch(&self.hub, Some(&self.clock), self.client.upload_step(plan)).await?;
        match response {
            Ok(None) => Ok(Ok(None)),
            Ok(Some(r)) => Ok(read(r)?.map(Some)),
            Err(Failure::Size) => Ok(Err(ErrorCode::RequestTooLarge)),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn ack(&mut self, done: &Installable) -> Round<()> {
        let r = watch(&self.hub, Some(&self.clock), self.client.installed(done)).await??;
        match read(r)? {
            Ok(Reply::StreamAck(_)) => Ok(()),
            _ => Err(Failure::Protocol.into()),
        }
    }

    pub async fn event(&mut self, until: Option<Instant>) -> Round<Option<Event>> {
        let push = self.client.event_or(wait(&self.hub, until));
        Ok(watch(&self.hub, Some(&self.clock), push).await??)
    }
}
