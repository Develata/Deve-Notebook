//! Poll the codec and both lane futures with the same task waker.
//! One input and one pending handoff per lane. Only the pump touches the socket.
use super::*;
use std::{pin::Pin, task::Context, time::Duration};
use tokio::time::{self, Instant};

pub(super) async fn within<T>(secs: u64, work: impl Future<Output = T>) -> Result<T> {
    time::timeout(Duration::from_secs(secs), work)
        .await
        .map_err(|_| Abort::Timeout)
}
use deve_model::{OpId, RepoId};
use deve_protocol::sync::{Lane, Scratch as Facts};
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

/// Our lane has offered everything up to the tip. A session put away now goes
/// on from here.
pub(super) struct Settled {
    pub tip: watch::Receiver<DeliveryPosition>,
    pub rested: Rested,
}

pub(in crate::host::sync) struct Port {
    binding: Digest,
    pub(in crate::host::sync) source: EndPoint,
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
    pub(super) settled: RefCell<Option<Settled>>,
    pub(super) progress: RefCell<Progress>,
    gap: Cell<bool>,
    completed: Cell<bool>,
}
impl Port {
    pub(in crate::host::sync) fn new(binding: Digest, source: EndPoint, repo: RepoId) -> Self {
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
            settled: Default::default(),
            progress: Default::default(),
            gap: Cell::new(false),
            completed: Cell::new(false),
        }
    }
    pub(super) fn attach(&self, cut: &Arc<Frozen>, pool: &Scratch) {
        *self.facts.0.try_lock().unwrap() = Some(Witness::new(cut, pool));
    }
    /// Drop what belongs to one opening of the store. The counters stay.
    pub(in crate::host::sync) fn forget(&self) {
        *self.facts.0.try_lock().unwrap() = None;
        self.settled.take();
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
    pub(super) async fn release(&self, session: &Session) -> Result<()> {
        let facts = self.facts.clone();
        let pool = session.pool.clone();
        session
            .compare(move || {
                *facts.0.lock().unwrap() = Some(Witness::following(&pool));
                Ok(())
            })
            .await
    }
    pub(super) fn assemble(&self, admission: &Admission) -> Result<Assembly> {
        Assembly::new(
            self.lane.borrow().as_ref().ok_or(Abort::Protocol)?,
            admission,
            0,
        )
    }
    pub(super) async fn send(&self, body: Body, reply: Option<u64>) -> Result<()> {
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
    pub(super) async fn recv(&self) -> Result<(u64, Body)> {
        within(30, self.wait()).await
    }
    pub(super) async fn wait(&self) -> (u64, Body) {
        poll_fn(|_| self.input.take().map_or(Poll::Pending, Poll::Ready)).await
    }
    fn dispatch(&self, session: &Session, by: &EndPoint, push: Push, incoming: bool) -> Result<()> {
        let mut lane = self.lane.take().ok_or(Abort::Protocol)?;
        let by = by.clone();
        let check = session
            .comparison
            .dispatch(&session.queue, &session.follower, move |_| {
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
    pub(in crate::host::sync) fn credit(&self, peer: &EndPoint, p: Push) -> Result<()> {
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

/// Runs the work until one of the two ends is done, or both have nothing left.
pub(super) async fn pump(
    wire: &mut Wire,
    lanes: &Lanes,
    work: impl Future<Output = Result<()>>,
    session: &Session,
) -> Result<Exit> {
    let mut work = std::pin::pin!(work);
    let mut first = 0;
    let follower = &session.follower;
    let mut retry = None;
    let mut idle = false;
    let mut rest = None;
    let ports = &lanes.ports;
    let (by, peer) = (lanes.local(), lanes.remote());
    poll_fn(|cx| {
        let credit = ports
            .iter()
            .filter_map(|p| p.deadlines.borrow().front().copied())
            .min();
        if wire.silent(cx, credit) {
            return Poll::Ready(Err(Abort::Timeout));
        }
        if follower.attempt.cancelled() {
            return Poll::Ready(Ok(Exit::Displaced));
        }
        // Only an idle follower is asked, and nothing here has moved since.
        // What has come from outside meanwhile is found at rest.
        if idle && follower.asked() {
            return Poll::Ready(Ok(Exit::Rest));
        }
        for port in ports {
            port.complete(cx, peer)?;
        }
        if let Poll::Ready(done) = work.as_mut().poll(cx) {
            return Poll::Ready(done.map(|_| Exit::Local));
        }
        let gap = ports.iter().any(|p| p.gap.get());
        let complete = ports.iter().all(|p| p.completed.get());
        if !gap && complete {
            lanes.retry.0.set(0);
        }
        let due = gap
            && retry
                .get_or_insert_with(|| Box::pin(time::sleep(lanes.retry.next())))
                .as_mut()
                .poll(cx)
                .is_ready();
        // A peer can send a bound Busy and close immediately after Decision.
        // Consume a waiting terminal before attempting our first Hello write.
        follower.attempt.allowed()?;
        if wire.pending.is_none()
            && ports.iter().all(|p| p.input.borrow().is_none())
            && let Some(end) = wire.read(lanes, cx)?
        {
            return Poll::Ready(Ok(Exit::Peer(end)));
        }
        let quiet = wire.pending.is_none() && ports.iter().all(|p| p.quiet(by));
        follower.attempt.allowed()?;
        let flushed = wire.flush(cx);
        {
            let settled = ports[0].settled.borrow();
            let still = settled.as_ref().filter(|_| quiet && flushed.is_ready());
            idle = can_park(still.is_some(), complete, gap);
            follower.observe(still.filter(|_| idle).map(|s| &s.tip), cx.waker());
        }
        if let Poll::Ready(done) = flushed {
            done?;
            if due && quiet {
                return Poll::Ready(Ok(Exit::Local));
            }
            if !idle {
                rest = None;
            } else if rest
                .get_or_insert_with(|| Box::pin(time::sleep(session.quiet)))
                .as_mut()
                .poll(cx)
                .is_ready()
            {
                return Poll::Ready(Ok(Exit::Rest));
            }
            follower.attempt.allowed()?;
            if wire.ping(cx)? {
                return Poll::Pending;
            }
            'priority: for credit in [true, false] {
                for i in [first, 1 - first] {
                    if let Some(p) = ports[i].output(by, credit, session, cx)? {
                        follower.attempt.allowed()?;
                        wire.start(&p)?;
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
        if let Some(push) = wire.pending.take() {
            let Push::Data { lane, .. } = &push else {
                unreachable!("only data waits")
            };
            let port = lanes.of(lane);
            if port.lane.borrow().is_none() || port.checked.get() || port.input.borrow().is_some() {
                wire.pending = Some(push);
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
