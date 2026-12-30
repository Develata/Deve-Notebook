//! One task owns the listener, the table and the decision to grant a
//! lease or close a store. It never waits for an opener, a writer or a
//! peer while it could still admit somebody else.
mod local;
#[cfg(all(test, feature = "testkit"))]
mod tests;
use super::{
    Point, Repository, RunError,
    engine::{Closed, Queue},
    instance::{Instance, Open},
    lease::{Key, Lease},
    log::{Event, Log, OWNER},
    sync::{
        parking::{Back, Parking},
        peer::Peer,
        resources::Pools,
    },
    table::{Order, Table},
};
use deve_ledger::store::StoreError;
use deve_model::{code::Code, wire::StartFailure};
use deve_protocol::server;
use std::{
    collections::BTreeMap,
    future::{pending, poll_fn},
    io, mem,
    pin::{Pin, pin},
    rc::Rc,
    sync::Arc,
    task::Poll,
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::{Instant, sleep, sleep_until, timeout_at},
};

const CAPACITY_WAIT: Duration = Duration::from_secs(5);
const FOLDER_STOP: Duration = Duration::from_secs(5);
type Greeting = Box<server::Greeting<UnixStream>>;

/// Who waits for a store.
enum Request {
    Local(Greeting),
    /// It was at rest, and has begun to speak.
    Peer(Box<Peer>),
    /// Work with a lease and nothing else.
    #[cfg(test)]
    Hold(oneshot::Sender<Queue>),
}
impl Request {
    fn local(&self) -> bool {
        matches!(self, Self::Local(_))
    }
}

pub(super) struct Process {
    open: Open,
    instances: BTreeMap<Key, Instance>,
    table: Table<Key, (Repository, Request)>,
    /// Every connection that needs no store now.
    parked: Parking,
    returns: mpsc::UnboundedSender<Key>,
    released: mpsc::UnboundedReceiver<Key>,
    greetings: JoinSet<Option<Greeting>>,
    changes: JoinSet<Change>,
    folders: JoinSet<Key>,
    next: u64,
    pools: Rc<Pools>,
    process_log: Log,
    peer_uid: fn(&UnixStream) -> io::Result<u32>,
    challenge: fn(&mut [u8; 32]) -> io::Result<()>,
    stop: oneshot::Receiver<()>,
}

enum Change {
    Opened(Lease, Box<Result<Instance, RunError>>),
    Closed(Key, Closed),
}

enum Wake {
    Named(Greeting),
    Moved,
    Rested(Box<Peer>, Queue),
    Back(Back),
    Stop,
    Expired,
    Changed,
    Pressure,
    Released(Key),
    Failed(Key, &'static str),
    Finished(Change),
    Ended(Key),
    Accepted(io::Result<UnixStream>),
}

impl Process {
    pub fn new(
        open: Open,
        admission: server::Admission,
        process_log: Log,
        peer_uid: fn(&UnixStream) -> io::Result<u32>,
        challenge: fn(&mut [u8; 32]) -> io::Result<()>,
        stop: oneshot::Receiver<()>,
    ) -> Self {
        let (returns, released) = mpsc::unbounded_channel();
        Self {
            table: Table::new(open.config.instances(), open.config.grace),
            instances: BTreeMap::new(),
            pools: Pools::new(&open.config, admission, open.budgets.moved.clone()),
            parked: Parking::new(&open.config, open.clock.clone()),
            greetings: JoinSet::new(),
            changes: JoinSet::new(),
            folders: JoinSet::new(),
            next: 0,
            open,
            returns,
            released,
            process_log,
            peer_uid,
            challenge,
            stop,
        }
    }

    pub fn config(&self) -> &super::Config {
        &self.open.config
    }

    /// Only an explicit host command opens a store before publication.
    pub async fn first(&mut self, target: Repository) -> Result<Log, RunError> {
        let key: Key = Arc::from(target.store.as_path());
        self.table.first(key.clone());
        let opening = Lease::new(key, self.returns.clone());
        let instance = self
            .open
            .next()
            .start(target, true, opening.clone(), self.pools.clone())
            .await?;
        let log = instance.log.clone();
        self.opened(instance);
        Ok(log)
    }

    fn opened(&mut self, instance: Instance) {
        self.table.opened(&instance.key, Instant::now().into_std());
        // A second copy is still in the opening result. Its return cannot
        // overtake this registration, even for a writer with no folder.
        self.table.acquire(&instance.key);
        let key = instance.key.clone();
        self.instances.insert(key.clone(), instance);
        // A restored store, or a raised limit, moves nothing from here on.
        self.compare(&key);
    }

    /// Wake each peer at rest for which this store now has something, with a
    /// lease of its own. True: the store must stay open for one of them.
    fn compare(&mut self, key: &Key) -> bool {
        let Some(instance) = self.instances.get(key) else {
            return false;
        };
        let worker = &instance.worker;
        let mut woken = false;
        self.parked.compare(
            key,
            |peer| worker.standing(peer),
            || {
                woken = true;
                self.table.acquire(key);
                let lease = Lease::new(instance.key.clone(), self.returns.clone());
                worker.port.attach(lease)
            },
        );
        woken
    }

    /// The opening that this lease belongs to, unless it has failed since.
    fn holder(&mut self, queue: &Queue) -> Option<&mut Instance> {
        self.instances
            .get_mut(queue.key())
            .filter(|i| Arc::ptr_eq(&i.key, queue.key()))
    }

    /// A session has nothing left to do. Its lease goes back only after the
    /// position has been compared once more: a commit before the row was
    /// there has woken nobody.
    fn rest(&mut self, peer: Box<Peer>, queue: Queue) {
        let Some(instance) = self.holder(&queue) else {
            return;
        };
        let Some(now) = instance.worker.standing(peer.key) else {
            return;
        };
        let key = instance.key.clone();
        let speaking = |(_, r): &&(_, Request)| matches!(r, Request::Peer(_));
        let others = self.table.requests().filter(speaking).count();
        self.parked.admit(key.clone(), peer, now.until, others);
        self.compare(&key);
    }

    fn wait_for(&mut self, key: Key, target: Repository, request: Request) {
        let until = (Instant::now() + CAPACITY_WAIT).into_std();
        self.table.wait(key, (target, request), until);
    }

    fn begin(&mut self, key: Key) {
        let target = self.table.waiting(&key).next().expect("request").0.clone();
        let open = self.open.next();
        let pools = self.pools.clone();
        let opening = Lease::new(key.clone(), self.returns.clone());
        self.changes.spawn_local(OWNER.scope(key, async move {
            let result = open.start(target, false, opening.clone(), pools).await;
            Change::Opened(opening, Box::new(result))
        }));
    }

    fn close(&mut self, key: Key, failure: Option<&'static str>) {
        let instance = self.instances.remove(&key).expect("open");
        let end = Instant::now() + self.open.config.drain;
        if let Some(cause) = failure {
            instance.log.event(Event::StoreFailed(cause));
            self.process_log.store_failed(&key, cause);
        }
        self.table.closing(&key);
        self.changes
            .spawn_local(OWNER.scope(key.clone(), async move {
                let instance = if failure.is_some() {
                    instance.drain(end).await
                } else {
                    instance
                };
                Change::Closed(key, instance.close().await)
            }));
    }

    fn orders(&mut self) -> io::Result<()> {
        loop {
            let peers = |key: &Key| self.instances.get(key)?.worker.sync.as_ref();
            let at_tip = |key: &Key, leases| peers(key)?.at_tip(leases);
            let Some(order) = self.table.next(Instant::now().into_std(), at_tip) else {
                return Ok(());
            };
            match order {
                Order::Open(key) => self.begin(key),
                Order::Close(key) => {
                    if !self.compare(&key) {
                        self.close(key, None)
                    }
                }
                Order::Park(key) => peers(&key).expect("at the tip").ask(),
                Order::Attach(key, (_, request)) => {
                    OWNER.sync_scope(key.clone(), || self.attach(key, request))?
                }
                Order::Busy((_, r)) => self.refuse(r, StartFailure::new(Code::DeviceBusy)),
                Order::Stuck((_, r)) => self.refuse(r, StartFailure::new(Code::FolderStopping)),
            }
        }
    }

    fn finish_change(&mut self, change: Change) {
        match change {
            Change::Opened(opening, result) => match *result {
                Ok(instance) => {
                    instance.log.event(Event::Ready);
                    instance.log.memory(&self.open.config);
                    self.opened(instance);
                }
                Err(e) => {
                    let key = opening.key();
                    let Some((first, _)) = self.table.waiting(key).next() else {
                        self.table.ended(key);
                        return;
                    };
                    let repo = first.repo;
                    let creating = first.descriptor.is_some();
                    let failure = match e {
                        RunError::Start { failure, .. } => failure,
                        _ => StartFailure::new(Code::StoreIo),
                    };
                    // A missing store is not a refusal of init. A bad pin
                    // only refuses the waiters that presented that pin.
                    let until = (Instant::now() + CAPACITY_WAIT).into_std();
                    let refused = self.table.refused(key, until, |(r, _)| match failure.code {
                        Code::StoreMissing => creating || r.descriptor.is_none(),
                        Code::PinMismatch => r.repo == repo,
                        _ => true,
                    });
                    for (_, request) in refused {
                        self.refuse(request, failure.clone());
                    }
                }
            },
            Change::Closed(key, closed) => {
                // Also the cause of a writer that has stopped by itself.
                if let Err(_error) = closed.result {
                    self.parked.fail(&key);
                    #[cfg(feature = "testkit")]
                    self.open.hooks.instance_failed(_error);
                }
                if closed.folders.is_empty() {
                    self.table.ended(&key);
                } else {
                    self.table.stuck(&key);
                    self.folders
                        .spawn_local(OWNER.scope(key.clone(), async move {
                            for folder in closed.folders {
                                folder.await.expect("folder exit");
                            }
                            key
                        }));
                }
            }
        }
    }

    fn pressure(&mut self) {
        let stores = self.instances.len();
        for (key, i) in &mut self.instances {
            i.trim(&self.open.config, stores, || {
                self.table.acquire(key);
                Lease::new(key.clone(), self.returns.clone())
            });
        }
    }

    async fn wait(&mut self, listener: &UnixListener, deadline: Option<Instant>) -> Wake {
        let mut timer = pin!(async {
            match deadline {
                Some(end) => sleep_until(end).await,
                None => pending().await,
            }
        });
        let mut pressure = pin!(self.open.budgets.pressure.notified());
        let mut moved = pin!(self.open.budgets.moved.notified());
        poll_fn(|cx| {
            if Pin::new(&mut self.stop).poll(cx).is_ready() {
                return Poll::Ready(Wake::Stop);
            }
            for (key, i) in &mut self.instances {
                if let Poll::Ready(cause) = Pin::new(&mut i.worker.stopped).poll(cx) {
                    return Poll::Ready(Wake::Failed(key.clone(), cause.expect("writer cause")));
                }
                while let Poll::Ready(Some(done)) = i.sessions.poll_join_next(cx) {
                    done.expect("local session");
                }
                while let Poll::Ready(Some(done)) = i.peers.poll_join_next(cx) {
                    if let Some((peer, queue)) = done.expect("peer session") {
                        return Poll::Ready(Wake::Rested(peer, queue));
                    }
                }
            }
            if let Poll::Ready(Some(done)) = self.changes.poll_join_next(cx) {
                return Poll::Ready(Wake::Finished(done.expect("instance transition")));
            }
            if let Poll::Ready(Some(done)) = self.folders.poll_join_next(cx) {
                return Poll::Ready(Wake::Ended(done.expect("folder exit")));
            }
            if let Poll::Ready(Some(key)) = self.released.poll_recv(cx) {
                return Poll::Ready(Wake::Released(key));
            }
            if moved.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Wake::Moved);
            }
            if let Poll::Ready(Some(back)) = self.parked.poll_back(cx) {
                return Poll::Ready(Wake::Back(back));
            }
            if let Poll::Ready(Some(done)) = self.greetings.poll_join_next(cx) {
                return Poll::Ready(done.expect("greeting").map_or(Wake::Changed, Wake::Named));
            }
            if pressure.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Wake::Pressure);
            }
            if timer.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Wake::Expired);
            }
            listener
                .poll_accept(cx)
                .map(|r| Wake::Accepted(r.map(|(s, _)| s)))
        })
        .await
    }

    pub async fn run(&mut self, listener: UnixListener) -> io::Result<()> {
        let mut idle = None;
        let result = loop {
            if let Err(e) = self.orders() {
                break Err(e);
            }
            if !self.open.config.spawned
                || !self.greetings.is_empty()
                || !self.table.is_empty()
                || !self.parked.is_empty()
            {
                idle = None;
            } else if idle.is_none() {
                idle = Some(Instant::now() + self.open.config.idle);
                self.open.hooks.reached(Point::IdleArmed);
            }
            let deadline = idle
                .into_iter()
                .chain(self.table.deadline().map(Instant::from_std))
                .chain(self.instances.values().filter_map(|i| i.clear_at))
                .min();
            let wake = self.wait(&listener, deadline).await;
            // An hour is complete even when its last instant is also
            // the end of grace, a stop or a handoff at capacity.
            let now = Instant::now();
            for i in self.instances.values_mut() {
                if i.clear_at.take_if(|at| *at <= now).is_some() {
                    self.open.suspects.stable(&i.key);
                }
            }
            match wake {
                Wake::Stop => break Ok(()),
                Wake::Expired if idle.is_some() => {
                    drop(listener);
                    self.open.hooks.reached(Point::IdleExpired);
                    return Ok(());
                }
                Wake::Accepted(Err(e)) => {
                    self.process_log
                        .event(Event::Accept(e.raw_os_error().unwrap_or(0)));
                    if matches!(
                        e.raw_os_error(),
                        Some(libc::EMFILE | libc::ENFILE | libc::ECONNABORTED | libc::EINTR)
                    ) {
                        sleep(Duration::from_millis(25)).await;
                    } else {
                        break Err(e);
                    }
                }
                wake => self.handle(wake),
            }
        };
        drop(listener);
        self.drain().await;
        result
    }

    fn handle(&mut self, wake: Wake) {
        match wake {
            Wake::Stop | Wake::Accepted(Err(_)) => unreachable!("ends the loop"),
            Wake::Expired | Wake::Changed | Wake::Back(Back::Ended) => (),
            Wake::Released(key) => {
                // A failed instance may still have a folder on its way
                // out. Its return must never debit a new opening.
                if self
                    .instances
                    .get(&key)
                    .is_some_and(|i| Arc::ptr_eq(&key, &i.key))
                    && self.table.release(&key, Instant::now().into_std())
                {
                    self.open.hooks.reached(Point::Grace);
                }
            }
            Wake::Moved => {
                let open: Vec<_> = self.instances.keys().cloned().collect();
                for key in open {
                    self.compare(&key);
                }
            }
            Wake::Rested(peer, queue) => self.rest(peer, queue),
            Wake::Back(Back::Woken(peer, queue)) => {
                if let Some(instance) = self.holder(&queue) {
                    instance.resume(peer, queue);
                }
            }
            Wake::Back(Back::Spoke(key, peer)) => {
                let target = Repository {
                    store: key.to_path_buf(),
                    repo: peer.repo,
                    descriptor: None,
                };
                self.wait_for(key, target, Request::Peer(peer));
            }
            Wake::Failed(key, cause) => self.close(key, Some(cause)),
            Wake::Finished(change) => self.finish_change(change),
            Wake::Ended(key) => {
                self.table.ended(&key);
                self.open.hooks.reached(Point::FolderEnded);
            }
            Wake::Pressure => self.pressure(),
            Wake::Named(request) => self.queue(request),
            Wake::Accepted(Ok(stream)) => self.accept(stream),
        }
    }

    async fn drain(&mut self) {
        self.parked.clear();
        self.table.retain(|_, _| false);
        let end = Instant::now() + self.open.config.drain;
        let mut drains = JoinSet::new();
        for (key, instance) in mem::take(&mut self.instances) {
            drains.spawn_local(OWNER.scope(key, instance.drain(end)));
        }
        let flush = async {
            while let Some(task) = self.greetings.join_next().await {
                task.expect("greeting");
            }
        };
        if timeout_at(end, flush).await.is_err() {
            self.greetings.shutdown().await;
        }
        while let Some(done) = drains.join_next().await {
            let i = done.expect("drained");
            self.instances.insert(i.key.clone(), i);
        }
        // A repair or close that started before the signal must finish.
        while let Some(done) = self.changes.join_next().await {
            self.finish_change(done.expect("instance transition"));
        }
    }

    /// Once the socket is removed all stores may close. Only the final
    /// wait for folder threads is bounded, once for the whole device.
    pub async fn finish(&mut self) -> Result<(), StoreError> {
        let mut closing = JoinSet::new();
        for (key, i) in mem::take(&mut self.instances) {
            closing.spawn_local(OWNER.scope(key, i.close()));
        }
        let mut result = Ok(());
        let mut tails = Vec::new();
        while let Some(done) = closing.join_next().await {
            let closed = done.expect("writer stopped");
            result = result.and(closed.result);
            tails.extend(closed.folders);
        }
        let _ = tokio::time::timeout(FOLDER_STOP, async {
            for t in tails {
                t.await.expect("folder exit")
            }
            while let Some(f) = self.folders.join_next().await {
                f.expect("folder exit");
            }
        })
        .await;
        result
    }
}
