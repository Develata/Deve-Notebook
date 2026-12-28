//! Poll the codec and both lane futures with the same task waker.
//! One input and one pending handoff per lane. Only the pump touches the socket.
use super::*;
use std::time::Duration;
use tokio::time::{self, Instant};

pub(super) async fn within<T>(secs: u64, work: impl Future<Output = T>) -> Result<T> {
    time::timeout(Duration::from_secs(secs), work)
        .await
        .map_err(|_| Abort::Timeout)
}
use deve_model::{OpId, RepoId};
use deve_protocol::sync::{Lane, ReadError, Scratch as Facts};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
struct Evidence(Rc<RefCell<Option<Witness>>>);
impl Facts for Evidence {
    fn inferred(&self, g: u8, d: Digest) -> Result<u64> {
        self.0.borrow().as_ref().ok_or(Abort::Reset)?.inferred(g, d)
    }
    fn insert(&mut self, p: Option<u64>, id: OpId) -> Result<()> {
        self.0
            .borrow_mut()
            .as_mut()
            .ok_or(Abort::Reset)?
            .insert(p, id)
    }
}

pub(super) struct Port {
    binding: Digest,
    source: EndPoint,
    facts: Evidence,
    lane: RefCell<Lane<Evidence>>,
    out: RefCell<Option<Push>>,
    input: RefCell<Option<(u64, Body)>>,
    sent: Cell<u64>,
    ack: Cell<u64>,
    parked: RefCell<Option<watch::Receiver<u64>>>,
    gap: Cell<bool>,
}
impl Port {
    pub fn new(binding: Digest, source: EndPoint, repo: RepoId) -> Self {
        let facts = Evidence::default();
        Self {
            binding,
            source: source.clone(),
            lane: RefCell::new(Lane::new(binding, source, repo, facts.clone())),
            facts,
            out: Default::default(),
            input: Default::default(),
            sent: Cell::new(0),
            ack: Cell::new(0),
            parked: Default::default(),
            gap: Cell::new(false),
        }
    }
    pub fn attach(&self, cut: &Arc<Frozen>, pool: &Scratch) {
        self.facts.0.replace(Some(Witness::new(cut, pool)));
    }
    pub fn park(&self, tip: Option<watch::Receiver<u64>>) {
        self.parked.replace(tip);
    }
    fn quiet(&self, by: &EndPoint) -> bool {
        let lane = self.lane.borrow();
        lane.between_units()
            && self.sent.get() == self.ack.get()
            && lane.credit(by).is_none()
            && self.input.borrow().is_none()
            && self.out.borrow().is_none()
    }
    pub fn release(&self, pool: &Scratch) {
        self.facts.0.replace(Some(Witness::following(pool)));
    }
    pub fn assemble(&self, permit: &Reservation) -> Result<Assembly> {
        Assembly::new(&self.lane.borrow(), permit, 0)
    }
    pub async fn send(&self, body: Body, reply: Option<u64>) -> Result<()> {
        let m = self.sent.get().checked_add(1).ok_or(Abort::Protocol)?;
        self.out.replace(Some(Push::Data {
            binding: self.binding,
            lane: self.source.clone(),
            m,
            reply,
            body,
        }));
        within(
            30,
            poll_fn(|_| {
                if self.out.borrow().is_none() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }),
        )
        .await?;
        Ok(())
    }
    pub async fn recv(&self) -> Result<(u64, Body)> {
        within(30, self.wait()).await
    }
    pub async fn wait(&self) -> (u64, Body) {
        poll_fn(|_| self.input.take().map_or(Poll::Pending, Poll::Ready)).await
    }
    fn accept(&self, peer: &EndPoint, p: Push) -> Result<()> {
        self.lane.borrow_mut().receive(peer, &p)?;
        if matches!(
            p,
            Push::Data {
                body: Body::Deferred { .. },
                ..
            }
        ) {
            self.gap.set(true)
        }
        match p {
            Push::Data { m, body, .. } => {
                self.input.replace(Some((m, body)));
            }
            Push::Credit { through, .. } => self.ack.set(self.ack.get().max(through)),
            _ => return Err(Abort::Reset),
        }
        Ok(())
    }
    fn output(&self, by: &EndPoint, credit: bool) -> Result<Option<Push>> {
        let mut lane = self.lane.borrow_mut();
        if credit {
            if self.input.borrow().is_none()
                && let Some(push) = lane.credit(by)
            {
                lane.send(by, &push)?;
                return Ok(Some(push));
            }
        } else if let Some(push) = self.out.take() {
            if lane.send(by, &push)? {
                if matches!(
                    push,
                    Push::Data {
                        body: Body::Deferred { .. },
                        ..
                    }
                ) {
                    self.gap.set(true)
                }
                self.sent.set(self.sent.get() + 1);
                return Ok(Some(push));
            }
            self.out.replace(Some(push));
        }
        Ok(None)
    }
}

pub(super) async fn pump<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    ports: &[Port; 2],
    work: impl Future<Output = Result<()>>,
    session: &Session,
) -> Result<()> {
    let mut work = std::pin::pin!(work);
    let mut first = 0;
    let follower = &session.follower;
    let mut retry = None;
    let mut ping = Box::pin(time::sleep(Duration::from_secs(10)));
    let by = &ports[0].source;
    let peer = &ports[1].source;
    poll_fn(|cx| {
        if follower.attempt.cancelled() {
            return Poll::Ready(Err(Abort::Reset));
        }
        if let Poll::Ready(done) = work.as_mut().poll(cx) {
            return Poll::Ready(done);
        }
        let gap = ports.iter().any(|p| p.gap.get());
        let due = gap
            && retry
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(session.retry.next())))
                .as_mut()
                .poll(cx)
                .is_ready();
        let quiet = ports.iter().all(|p| p.quiet(by));
        let parked = ports[0].parked.borrow();
        follower.observe(
            quiet && !gap && parked.is_some(),
            parked.as_ref().unwrap_or(&session.tip),
            cx.waker(),
        );
        if let Poll::Ready(done) = socket.poll_flush(cx) {
            done.map_err(|_| Abort::Reset)?;
            if due && quiet {
                return Poll::Ready(Ok(()));
            }
            if ping.as_mut().poll(cx).is_ready() {
                socket.ping().map_err(|_| Abort::Reset)?;
                ping.as_mut()
                    .reset(Instant::now() + Duration::from_secs(10));
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            'priority: for credit in [true, false] {
                for i in [first, 1 - first] {
                    if let Some(p) = ports[i].output(by, credit)? {
                        #[cfg(test)]
                        if !(session.handoff)(&p) {
                            return Poll::Ready(Err(Abort::Reset));
                        }
                        socket.start(&p).map_err(|_| Abort::Reset)?;
                        first = 1 - i;
                        cx.waker().wake_by_ref();
                        if !credit {
                            return Poll::Pending;
                        }
                        break 'priority;
                    }
                }
            }
        }
        if ports.iter().all(|p| p.input.borrow().is_none())
            && let Poll::Ready(input) = socket.poll_read(cx)
        {
            let push = input.map_err(|e| match e {
                ReadError::Abort(a) => a,
                _ => Abort::Reset,
            })?;
            let i = match &push {
                Push::Data { lane, .. } | Push::Credit { lane, .. } => usize::from(lane != by),
                _ => 0,
            };
            ports[i].accept(peer, push)?;
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}
