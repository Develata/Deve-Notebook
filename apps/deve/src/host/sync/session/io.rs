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
use std::{cell::RefCell, sync::Mutex};

#[derive(Clone, Default)]
struct Evidence(Arc<Mutex<Option<Witness>>>);
impl Facts for Evidence {
    fn inferred(&self, g: u8, d: Digest) -> Result<u64> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .ok_or(Abort::Reset)?
            .inferred(g, d)
    }
    fn insert(&mut self, p: Option<u64>, id: OpId) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .as_mut()
            .ok_or(Abort::Reset)?
            .insert(p, id)
    }
}

// Only these messages consult the spillable witness. Keep the lane out of
// reach until validation completes, including while a merge is blocked.
fn uses_facts(p: &Push) -> bool {
    matches!(
        p,
        Push::Data {
            body: Body::Heads { .. } | Body::Probe { .. } | Body::Page { .. } | Body::Diff { .. },
            ..
        }
    )
}
struct Checked {
    lane: Lane<Evidence>,
    push: Push,
    incoming: bool,
    accepted: bool,
}
type Check = tokio::sync::oneshot::Receiver<Result<Checked>>;

pub(super) struct Port {
    binding: Digest,
    source: EndPoint,
    facts: Evidence,
    lane: RefCell<Option<Lane<Evidence>>>,
    check: RefCell<Option<Check>>,
    checked: Cell<bool>,
    blocked: Cell<bool>,
    out: RefCell<Option<Push>>,
    input: RefCell<Option<(u64, Body)>>,
    sent: Cell<u64>,
    ack: Cell<u64>,
    lent_credit: Cell<bool>,
    // One deadline per uncredited message, bounded by the lane's 64 sizes.
    deadlines: RefCell<std::collections::VecDeque<Instant>>,
    parked: RefCell<Option<watch::Receiver<u64>>>,
    gap: Cell<bool>,
    completed: Cell<bool>,
}
impl Port {
    pub fn new(binding: Digest, source: EndPoint, repo: RepoId) -> Self {
        let facts = Evidence::default();
        Self {
            binding,
            source: source.clone(),
            lane: RefCell::new(Some(Lane::new(binding, source, repo, facts.clone()))),
            check: Default::default(),
            checked: Cell::new(false),
            blocked: Cell::new(false),
            facts,
            out: Default::default(),
            input: Default::default(),
            sent: Cell::new(0),
            ack: Cell::new(0),
            lent_credit: Cell::new(false),
            deadlines: Default::default(),
            parked: Default::default(),
            gap: Cell::new(false),
            completed: Cell::new(false),
        }
    }
    pub fn attach(&self, cut: &Arc<Frozen>, pool: &Scratch) {
        *self.facts.0.try_lock().unwrap() = Some(Witness::new(cut, pool));
    }
    pub fn park(&self, tip: Option<watch::Receiver<u64>>) {
        self.parked.replace(tip);
    }
    fn quiet(&self, by: &EndPoint) -> bool {
        let lane = self.lane.borrow();
        let Some(lane) = lane.as_ref() else {
            return false;
        };
        lane.between_units()
            && self.sent.get() == self.ack.get()
            && lane.credit(by).is_none()
            && self.input.borrow().is_none()
            && self.out.borrow().is_none()
    }
    pub async fn release(&self, session: &Session) -> Result<()> {
        let facts = self.facts.clone();
        let pool = session.pool.clone();
        session
            .compare(move || {
                *facts.0.lock().unwrap() = Some(Witness::following(&pool));
                Ok(())
            })
            .await
    }
    pub fn assemble(&self, admission: &Admission) -> Result<Assembly> {
        Assembly::new(
            self.lane.borrow().as_ref().ok_or(Abort::Protocol)?,
            admission,
            0,
        )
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
                if self.sent.get() == m {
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
    fn dispatch(&self, session: &Session, by: &EndPoint, push: Push, incoming: bool) -> Result<()> {
        let mut lane = self.lane.take().ok_or(Abort::Protocol)?;
        let by = by.clone();
        let check = session.comparison.dispatch(&session.follower, move || {
            let accepted = if incoming {
                lane.receive(&by, &push)?;
                true
            } else {
                lane.send(&by, &push)?
            };
            Ok(Checked {
                lane,
                push,
                incoming,
                accepted,
            })
        })?;
        self.check.replace(Some(check));
        Ok(())
    }
    // Do not let a credit for the borrowed lane stop the other lane's
    // reads. Validate against actual handoffs, never the pending send.
    fn credit(&self, peer: &EndPoint, p: Push) -> Result<()> {
        let Push::Credit {
            binding,
            lane,
            through,
        } = &p
        else {
            return Err(Abort::Protocol);
        };
        if *binding != self.binding || lane != &self.source || *through > self.sent.get() {
            return Err(Abort::Protocol);
        }
        if *through <= self.ack.get() {
            return Ok(());
        }
        if let Some(lane) = self.lane.borrow_mut().as_mut() {
            lane.receive(peer, &p)?;
        } else {
            self.lent_credit.set(true);
        }
        self.blocked.set(false);
        self.deadlines
            .borrow_mut()
            .drain(..(*through - self.ack.get()) as usize);
        self.ack.set(*through);
        Ok(())
    }
    fn complete(&self, cx: &mut Context<'_>, peer: &EndPoint) -> Result<()> {
        let mut slot = self.check.borrow_mut();
        if let Some(rx) = slot.as_mut()
            && let Poll::Ready(answer) = Pin::new(rx).poll(cx)
        {
            *slot = None;
            let mut done = answer.map_err(|_| Abort::Reset)??;
            let credited = self.lent_credit.replace(false);
            if credited {
                done.lane.receive(
                    peer,
                    &Push::Credit {
                        binding: self.binding,
                        lane: self.source.clone(),
                        through: self.ack.get(),
                    },
                )?;
            }
            self.lane.replace(Some(done.lane));
            if done.incoming {
                self.accept(done.push)?;
            } else {
                self.checked.set(done.accepted);
                self.blocked.set(!done.accepted && !credited);
                self.out.replace(Some(done.push));
            }
        }
        Ok(())
    }
    fn observe_unit(&self, push: &Push) {
        if let Push::Data { body, .. } = push {
            match body {
                Body::Deferred { .. } => self.gap.set(true),
                Body::Done { .. } => self.completed.set(true),
                _ => {}
            }
        }
    }
    fn accept(&self, p: Push) -> Result<()> {
        self.observe_unit(&p);
        match p {
            Push::Data { m, body, .. } => {
                self.input.replace(Some((m, body)));
            }
            _ => return Err(Abort::Protocol),
        }
        Ok(())
    }
    fn output(
        &self,
        by: &EndPoint,
        credit: bool,
        session: &Session,
        cx: &mut Context<'_>,
    ) -> Result<Option<Push>> {
        let mut slot = self.lane.borrow_mut();
        let Some(lane) = slot.as_mut() else {
            return Ok(None);
        };
        if credit {
            if self.input.borrow().is_none()
                && let Some(push) = lane.credit(by)
            {
                lane.send(by, &push)?;
                return Ok(Some(push));
            }
        } else if !self.blocked.get()
            && let Some(push) = self.out.take()
        {
            if !self.checked.get() && uses_facts(&push) {
                drop(slot);
                self.dispatch(session, by, push, false)?;
                cx.waker().wake_by_ref();
                return Ok(None);
            }
            if self.checked.replace(false) || lane.send(by, &push)? {
                self.observe_unit(&push);
                self.deadlines
                    .borrow_mut()
                    .push_back(Instant::now() + Duration::from_secs(30));
                self.sent.set(self.sent.get() + 1);
                return Ok(Some(push));
            }
            self.out.replace(Some(push));
        }
        Ok(None)
    }
}

// The codec hides control frames. Observe incoming bytes below it so
// that pongs keep a queued or quiet connection alive. The separate
// fixed deadlines for partial frames, pushes and assembly still apply.
pub(in crate::host::sync) struct Watched<'a, S>(pub S, pub &'a Cell<Instant>);
use std::{pin::Pin, task::Context};
impl<S: AsyncRead + Unpin> AsyncRead for Watched<'_, S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let n = buf.filled().len();
        let result = Pin::new(&mut self.0).poll_read(cx, buf);
        if buf.filled().len() > n {
            self.1.set(Instant::now())
        }
        result
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<'_, S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
pub(super) async fn pump<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    last_read: &Cell<Instant>,
    ports: &[Port; 2],
    work: impl Future<Output = Result<()>>,
    session: &Session,
) -> Result<Exit> {
    let mut work = std::pin::pin!(work);
    let mut first = 0;
    let mut pending = None;
    let follower = &session.follower;
    let mut retry = None;
    let mut silence = Box::pin(time::sleep(Duration::from_secs(30)));
    let mut ping = Box::pin(time::sleep(Duration::from_secs(10)));
    let by = &ports[0].source;
    let peer = &ports[1].source;
    poll_fn(|cx| {
        let mut end = last_read.get() + Duration::from_secs(30);
        for port in ports {
            if let Some(&credit) = port.deadlines.borrow().front() {
                end = end.min(credit);
            }
        }
        if silence.deadline() != end {
            silence.as_mut().reset(end)
        }
        if silence.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(Abort::Timeout));
        }
        if follower.attempt.cancelled() {
            return Poll::Ready(Ok(Exit::Displaced));
        }
        for port in ports {
            port.complete(cx, peer)?;
        }
        if let Poll::Ready(done) = work.as_mut().poll(cx) {
            return Poll::Ready(done.map(|_| Exit::Local));
        }
        let gap = ports.iter().any(|p| p.gap.get());
        if !gap && ports.iter().all(|p| p.completed.get()) {
            session.retry.0.set(0);
        }
        let due = gap
            && retry
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(session.retry.next())))
                .as_mut()
                .poll(cx)
                .is_ready();
        // A peer can send a bound Busy and close immediately after Decision.
        // Consume a waiting terminal before attempting our first Hello write.
        if pending.is_none()
            && ports.iter().all(|p| p.input.borrow().is_none())
            && let Poll::Ready(input) = follower.attempt.allowed(|| socket.poll_read(cx))?
        {
            let push = input.map_err(|e| match e {
                ReadError::Abort(a) => a,
                _ => Abort::Reset,
            })?;
            #[cfg(test)]
            if (session.ignore)(&push) {
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            match push {
                Push::Stop(key) | Push::Abort(key, _) if key != session.binding.0 => {
                    return Poll::Ready(Err(Abort::Protocol));
                }
                Push::Stop(_) => return Poll::Ready(Ok(Exit::Peer(Ok(())))),
                Push::Abort(_, reason) => return Poll::Ready(Ok(Exit::Peer(Err(reason)))),
                Push::Credit { ref lane, .. } => {
                    ports[usize::from(lane != by)].credit(peer, push)?;
                    cx.waker().wake_by_ref();
                }
                Push::Data { .. } => {
                    pending = Some(push);
                }
            }
        }
        let quiet = pending.is_none() && ports.iter().all(|p| p.quiet(by));
        let parked = ports[0].parked.borrow();
        let flushed = follower.attempt.allowed(|| socket.poll_flush(cx))?;
        follower.observe(
            quiet && !gap && parked.is_some() && flushed.is_ready(),
            parked.as_ref().unwrap_or(&session.tip),
            cx.waker(),
        );
        #[cfg(test)]
        if gap {
            assert!(!follower.idle(), "gap counted as idle");
        }
        if let Poll::Ready(done) = flushed {
            done.map_err(|_| Abort::Reset)?;
            if due && quiet {
                return Poll::Ready(Ok(Exit::Local));
            }
            if ping.as_mut().poll(cx).is_ready() {
                follower
                    .attempt
                    .allowed(|| socket.ping())?
                    .map_err(|_| Abort::Reset)?;
                ping.as_mut()
                    .reset(Instant::now() + Duration::from_secs(10));
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            'priority: for credit in [true, false] {
                for i in [first, 1 - first] {
                    if let Some(p) = ports[i].output(by, credit, session, cx)? {
                        #[cfg(test)]
                        if !(session.handoff)(&p) {
                            return Poll::Ready(Err(Abort::Reset));
                        }
                        follower
                            .attempt
                            .allowed(|| socket.start(&p))?
                            .map_err(|_| Abort::Reset)?;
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
        if let Some(push) = pending.take() {
            let i = match &push {
                Push::Data { lane, .. } => usize::from(lane != by),
                _ => unreachable!(),
            };
            let port = &ports[i];
            if port.lane.borrow().is_none() || port.checked.get() || port.input.borrow().is_some() {
                pending = Some(push);
                return Poll::Pending;
            }
            if uses_facts(&push) {
                port.dispatch(session, peer, push, true)?;
            } else {
                port.lane
                    .borrow_mut()
                    .as_mut()
                    .unwrap()
                    .receive(peer, &push)?;
                port.accept(push)?;
            }
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}

#[test]
fn credit_during_loan() {
    let repo = crate::host::sync::scratch::support::repo("R1");
    let port = Port::new([1; 32], EndPoint::Dialler, repo);
    let _loan = port.lane.take();
    let credit = |n, through| Push::Credit {
        binding: [n; 32],
        lane: EndPoint::Dialler,
        through,
    };
    let peer = &EndPoint::Acceptor;
    port.sent.set(2);
    port.deadlines.borrow_mut().extend([Instant::now(); 2]);
    assert_eq!(port.credit(peer, credit(1, 3)), Err(Abort::Protocol));
    assert_eq!(port.credit(peer, credit(2, 1)), Err(Abort::Protocol));
    for n in [1, 1, 2, 1] {
        port.credit(peer, credit(1, n)).unwrap();
    }
    assert!(port.lent_credit.get() && port.deadlines.borrow().is_empty());
    assert_eq!(port.ack.get(), 2);
}
