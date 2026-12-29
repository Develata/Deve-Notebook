//! After `hello`, which the I/O thread answers, this thread is the only
//! producer of a connection's completions. Control messages bypass the reply
//! slot, so a slow reader cannot block its own ReplyFree or Closed.
use super::{
    Config, Hooks, Point,
    lease::Lease,
    log::{Event, Log},
    missing::Missing,
    read::{self, Reads},
    receipt, settle,
    stream::{Binding, Streams},
    sync::resources::Pools,
};
use deve_core::{Engine, Session};
use deve_ledger::store::{
    DeliveryPosition, ErrorClass, StoreError,
    codec::{RequestKey, Section},
};
use deve_model::{RepoId, SignerKey, wire::*};
use deve_protocol::{
    parts::Payload,
    server::{CodecGuard, Completion, Pull, SendError, Sender, Ticket},
};
use sha2::{Digest as _, Sha256};
use std::{
    cell::Cell,
    collections::VecDeque,
    io,
    os::unix::ffi::OsStringExt,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use tokio::sync::{Notify, oneshot, watch};

pub(super) type HostClock = Arc<dyn Fn() -> Option<u64> + Send + Sync>;

pub(super) enum Source {
    Bytes(Vec<u8>),
    // Keep the assembly charged through settlement.
    Assembled(Payload),
}

impl Source {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Assembled(payload) => payload.bytes(),
        }
    }
}

#[cfg_attr(not(test), allow(dead_code, reason = "no Open authority until 5-5"))]
#[path = "sync/turns.rs"]
pub(super) mod turns;

pub(super) enum Work {
    #[cfg_attr(not(test), allow(dead_code, reason = "no Open authority until 5-5"))]
    Sync(turns::Visit),
    Register {
        conn: u64,
        tx: Sender,
        guard: CodecGuard,
    },
    /// The session `hello` was answered with, which the connection keeps.
    Open(u64, Session),
    Bind(u64, Ticket, SignerKey),
    Status(u64, Ticket),
    Folder(u64, Ticket, super::folder::Request),
    Projection(deve_core::folder::Job),
    FolderReply(u64, Ticket, Box<super::folder::Answer>),
    FolderIdle {
        writer: Box<deve_core::folder::Connection>,
        resume: mpsc::Sender<deve_core::folder::Connection>,
        reader: Option<u64>,
    },
    FolderFailed(StoreError),
    #[cfg_attr(not(test), allow(dead_code, reason = "no Open authority until 5-5"))]
    StoreFailed(StoreError),
    RequestStatus(u64, Ticket, RequestStatus),
    RequestDetail(u64, Ticket, RequestDetail),
    Refuse(u64, Ticket, Error<'static>),
    Missing(u64, Ticket, RequestMissing),
    Read(u64, Ticket, read::Call),
    FrontierFinish(u64, Ticket, Payload),
    Resume(u64, Ticket, StreamResume),
    /// One push of a stream. It has no call behind it.
    Pull(u64, Pull),
    Write {
        conn: u64,
        ticket: Ticket,
        creating_key: SignerKey,
        request_id: RequestId,
        digest: Digest,
        // The repository the host serves. Settlement checks the request's own against it.
        pin: RepoId,
        source: Source,
    },
    ReplyFree(u64),
    Closed(u64),
    Trim {
        views: u64,
        replicas: u64,
        done: oneshot::Sender<()>,
    },
}

/// The only payload accepted by the writer's work queues. A connection,
/// its abandoned requests and the workers it starts may share one lease.
struct Job {
    work: Work,
    lease: Lease,
}

// A fixed channel slot is cheaper than allocating every job separately.
// Only the two lifecycle instructions may bypass leasing.
#[allow(clippy::large_enum_variant)]
enum Mail {
    Run(Job),
    Drain(oneshot::Sender<()>),
    Shutdown,
}

/// A thread working for this instance also holds the route back to it.
#[derive(Clone)]
pub(super) struct Route {
    tx: mpsc::Sender<Mail>,
    lease: Lease,
}

impl Route {
    pub fn send(&self, work: Work) -> Result<(), ()> {
        self.tx
            .send(Mail::Run(Job {
                work,
                lease: self.lease.clone(),
            }))
            .map_err(|_| ())
    }
}

/// The idle instance can drain or shut down. It cannot submit work.
pub(super) struct Port {
    pub repo: RepoId,
    tx: mpsc::Sender<Mail>,
    pub draining: Cell<bool>,
    pub hooks: Arc<dyn Hooks>,
    pub tip: watch::Receiver<u64>,
    /// How far the store has come, for peers. A commit is here before its
    /// lease goes back.
    pub position: watch::Receiver<DeliveryPosition>,
    /// Published after every commit, even when the next call blocks the writer.
    pub hello: watch::Receiver<Opening>,
}

impl Port {
    pub fn attach(self: &Rc<Self>, lease: Lease) -> Queue {
        Queue {
            port: self.clone(),
            lease,
        }
    }

    pub fn drain(&self, done: oneshot::Sender<()>) {
        self.draining.set(true);
        self.tx.send(Mail::Drain(done)).expect("engine receiver");
        self.hooks.reached(Point::Draining);
    }
}

#[derive(Clone)]
pub(super) struct Queue {
    port: Rc<Port>,
    lease: Lease,
}

impl std::ops::Deref for Queue {
    type Target = Port;

    fn deref(&self) -> &Port {
        &self.port
    }
}

impl Queue {
    /// No connection, queued work or worker holds the store besides this copy.
    #[cfg(test)]
    pub fn alone(&self) -> bool {
        self.lease.alone()
    }

    pub fn key(&self) -> &super::lease::Key {
        self.lease.key()
    }

    pub fn route(&self) -> Route {
        Route {
            tx: self.tx.clone(),
            lease: self.lease.clone(),
        }
    }

    pub fn send(&self, work: Work) {
        self.tx
            .send(Mail::Run(Job {
                work,
                lease: self.lease.clone(),
            }))
            .expect("engine receiver");
    }
}

pub(super) struct Services {
    pub clock: HostClock,
    pub hooks: Arc<dyn Hooks>,
    pub log: Option<Log>,
    /// For tests only: what `Env::engine_scope` holds.
    #[cfg(feature = "testkit")]
    pub scope: Option<super::EngineScope>,
}

/// What `hello` is answered with.
pub(super) type Opening = Result<Session, ErrorCode>;

pub(super) struct Worker {
    #[cfg_attr(not(test), allow(dead_code, reason = "listener in 5-5b"))]
    pub sync: Option<Rc<super::sync::resources::Resources>>,
    pub port: Rc<Port>,
    #[cfg(test)]
    pub queue: Queue,
    pub whole_text: bool,
    /// Carries the code of the cause that stops this instance.
    pub stopped: oneshot::Receiver<&'static str>,
    pub binding: Binding,
    thread: EngineThread,
}

pub(super) type EngineThread = thread::JoinHandle<Closed>;

/// Keep the store on its own thread. A retiring folder can schedule
/// its join on the device runtime without blocking either event loop.
pub(super) fn spawn(f: impl FnOnce() -> Closed + Send + 'static) -> io::Result<EngineThread> {
    // A standalone test writer without a folder can run synchronously.
    let runtime = tokio::runtime::Handle::try_current().ok();
    thread::Builder::new()
        .name("deve-engine".into())
        .spawn(move || {
            let _entered = runtime.as_ref().map(|r| r.enter());
            f()
        })
}

pub(super) struct Closed {
    pub result: Result<(), StoreError>,
    pub folders: Vec<super::folder::Tail>,
}

/// Only Send values cross the startup channel. Construct the local handles
/// (including the queue's drain switch) on the I/O thread.
pub(super) type Ready = Box<dyn FnOnce(Rc<Pools>, EngineThread) -> Worker + Send>;

impl Worker {
    /// `session` is the host key's, as `engine` opens it now.
    #[cfg(test)]
    pub fn start(
        engine: Engine,
        session: Session,
        host: SignerKey,
        config: &Config,
        instance: &[u8],
        services: Services,
    ) -> io::Result<Self> {
        Self::start_sync(engine, session, host, config, instance, services, None)
    }
    #[cfg(test)]
    pub fn start_sync(
        engine: Engine,
        session: Session,
        host: SignerKey,
        config: &Config,
        instance: &[u8],
        services: Services,
        sync: Option<super::sync::resources::Prepared>,
    ) -> io::Result<Self> {
        let budgets = super::size::Budgets::new(config)?;
        debug_assert_eq!(session.key(), host);
        let (ready, writer) = Self::prepare(
            engine,
            session,
            &budgets,
            config,
            (config.initial.as_ref().unwrap().repo, instance),
            services,
            sync,
        )?;
        let thread = spawn(move || writer.serve(Lease::isolated()))?;
        let admission = deve_protocol::server::Admission::new(config.limits.clone())
            .map_err(io::Error::other)?;
        Ok(ready(
            Pools::new(config, admission, budgets.moved.clone()),
            thread,
        ))
    }

    pub fn prepare(
        mut engine: Engine,
        session: Session,
        budgets: &super::size::Budgets,
        config: &Config,
        (repo, instance): (RepoId, &[u8]),
        services: Services,
        mut sync: Option<super::sync::resources::Prepared>,
    ) -> io::Result<(Ready, Writer)> {
        let host = session.key();
        let authority = sync
            .as_mut()
            .map(|s| s.activate(host, services.clock.clone(), budgets.moved.clone()));
        if let Some(a) = authority.clone() {
            a.publish().map_err(io::Error::other)?;
            engine.watch_rights(move || a.changed());
        }
        let Services {
            clock,
            hooks,
            log,
            #[cfg(feature = "testkit")]
            scope,
        } = services;
        let (tx, rx) = mpsc::channel();
        let (stop, stopped) = oneshot::channel();
        let owner = super::instance::Owner::default();
        let refs = super::versions::Refs::new(budgets.versions.clone(), owner.clone());
        let reads = Reads::shared(refs, config.reads.units);
        let position = engine.delivery_position();
        let binding = Binding {
            instance_hash: Sha256::digest(instance).into(),
            repo,
            generation: position.generation,
        };
        let (tip, seen) = watch::channel(position.number);
        let (position, reached) = watch::channel(position);
        let (opening, hello) = watch::channel(Ok(session));
        let snapshot_bytes = config.limits.wire.snapshot_bytes;
        let units = config.reads.units.view;
        let store = std::path::PathBuf::from(std::ffi::OsString::from_vec(instance.to_vec()));
        let sender = tx.clone();
        let listener = hooks.clone();
        let whole_text = engine.accepts_whole_text();
        let missing = Missing::shared(config.missing, budgets.missing.clone(), owner.clone());
        let ready: Ready = Box::new(move |pools, thread| {
            let port = Rc::new(Port {
                repo,
                tx,
                draining: Cell::default(),
                hooks: listener,
                tip: seen,
                position: reached,
                hello,
            });
            Worker {
                whole_text,
                sync: sync
                    .map(|s| super::sync::resources::Resources::attach(s, pools, owner).into()),
                #[cfg(test)]
                queue: port.attach(Lease::isolated()),
                port,
                stopped,
                binding,
                thread,
            }
        });
        let writer = Writer {
            #[cfg(feature = "testkit")]
            scope,
            authority,
            folders: None,
            store,
            sender,
            link: None,
            retired: Vec::new(),
            projection: None,
            pending: Default::default(),
            engine,
            missing,
            reads,
            binding,
            tip,
            position,
            moved: budgets.moved.clone(),
            opening,
            snapshot_bytes,
            units,
            clock,
            host,
            log,
            rx,
            ring: VecDeque::new(),
            turns: Default::default(),
            hooks,
            stop: Some(stop),
            failure: None,
            drain: None,
            closing: false,
        };
        Ok((ready, writer))
    }
    /// What the store says to this peer. `None`: nothing, it has no right.
    pub fn standing(&self, peer: SignerKey) -> Option<super::sync::parking::Standing> {
        let at = *self.port.position.borrow();
        let until = self.sync.as_ref()?.authority.as_ref()?.until(peer)?;
        Some(super::sync::parking::Standing { at, until })
    }

    fn stop(self) -> EngineThread {
        self.port.tx.send(Mail::Shutdown).expect("engine receiver");
        self.thread
    }

    pub async fn close(self) -> Closed {
        let thread = self.stop();
        tokio::task::spawn_blocking(move || thread.join().expect("engine thread"))
            .await
            .expect("engine join")
    }

    #[cfg(test)]
    pub fn shutdown(self) -> Result<(), StoreError> {
        self.stop().join().expect("engine thread").result
    }
}

struct Client {
    conn: u64,
    tx: Sender,
    // Keep even empty connections charged until the engine sees Closed.
    _guard: CodecGuard,
    session: Option<Session>,
    jobs: VecDeque<Job>,
    busy: bool,
    closed: bool,
    sent_close: bool,
}

impl Client {
    fn request_key(&self, request_id: RequestId) -> RequestKey {
        RequestKey {
            creating_key: self.session.as_ref().expect("hello before request").key(),
            request_id,
        }
    }

    fn send(&mut self, completion: Completion, hooks: &dyn Hooks) {
        // The driver reads nothing behind it, and nothing is owed there: a call
        // read once the stop has begun is dropped, those read before are in the
        // list ahead of the Drain, and a list is retired only when empty, never
        // between a job and its answer.
        debug_assert!(!self.sent_close, "nothing follows a Close");
        let point = match &completion {
            Completion::Answer(_) | Completion::Resumed(..) => {
                self.busy = true;
                Point::Answer(self.conn)
            }
            Completion::Pages(..) => {
                self.busy = true;
                Point::Page(self.conn)
            }
            Completion::Halt(_) => Point::Halt(self.conn),
            Completion::Close(_) => {
                self.sent_close = true;
                Point::Close(self.conn)
            }
            Completion::Bound(..) => Point::Bound(self.conn),
            Completion::Opened(..) => unreachable!("hello is answered on the I/O thread"),
        };
        match self.tx.send(completion) {
            Ok(()) => hooks.reached(point),
            Err(SendError::Closed) => (),
            Err(SendError::Full) => panic!("completion slot overflow"),
        }
    }
}

pub(super) struct Writer {
    #[cfg(feature = "testkit")]
    scope: Option<super::EngineScope>,
    authority: Option<Arc<super::sync::resources::Authority>>,
    folders: Option<deve_core::folder::Controls>,
    store: std::path::PathBuf,
    sender: mpsc::Sender<Mail>,
    link: Option<super::folder::Link>,
    retired: Vec<super::folder::Tail>,
    projection: Option<(deve_core::folder::Job, Lease)>,
    pending: std::collections::BTreeSet<u64>,
    log: Option<Log>,
    clock: HostClock,
    missing: Missing,
    reads: Reads,
    binding: Binding,
    tip: watch::Sender<u64>,
    position: watch::Sender<DeliveryPosition>,
    moved: Arc<Notify>,
    opening: watch::Sender<Opening>,
    snapshot_bytes: u64,
    units: usize,
    engine: Engine,
    host: SignerKey,
    rx: mpsc::Receiver<Mail>,
    ring: VecDeque<Client>,
    turns: turns::Turns,
    hooks: Arc<dyn Hooks>,
    stop: Option<oneshot::Sender<&'static str>>,
    failure: Option<StoreError>,
    drain: Option<oneshot::Sender<()>>,
    closing: bool,
}

/// Testkit: a store error for one step of the engine thread, set from its
/// scope. Each fires once.
#[cfg(feature = "testkit")]
pub(super) mod faults {
    use deve_ledger::store;
    use std::cell::Cell;

    thread_local! {
        /// The read that builds a committed command's answer.
        pub(in crate::host) static ANSWER: Cell<bool> = const { Cell::new(false) };
        /// The read of the host key's session after a commit.
        pub(in crate::host) static REFRESH: Cell<bool> = const { Cell::new(false) };
        /// The read that builds a run of pushes of a stream.
        pub(in crate::host) static PULL: Cell<bool> = const { Cell::new(false) };
    }

    pub(in crate::host) fn fire(fault: &Cell<bool>) -> store::Result<()> {
        match fault.take() {
            true => Err(std::io::Error::other("engine test fault").into()),
            false => Ok(()),
        }
    }
}

impl Writer {
    pub fn serve(mut self, opening: Lease) -> Closed {
        #[cfg(feature = "testkit")]
        if let Some(scope) = self.scope.take() {
            let mut once = Some(opening);
            scope(&mut || self.run(once.take().unwrap()));
            return self.close();
        }
        self.run(opening);
        self.close()
    }

    pub fn close(mut self) -> Closed {
        self.stop_folder();
        let closed = self.engine.close();
        self.hooks.reached(Point::StoreClosed);
        if let Some(thread) = self.link.take() {
            self.retired.push(thread.finish());
        }
        if closed.is_err()
            && let Some(log) = &self.log
        {
            log.event(Event::CloseFailed);
        }
        // The first cause outranks what closing answers.
        self.retired.retain(|t| !t.is_finished());
        Closed {
            result: self.failure.map_or(closed, Err),
            folders: self.retired,
        }
    }

    fn folder_thread(&mut self, requested: bool, lease: &Lease) -> bool {
        if self.closing || self.failure.is_some() {
            return false;
        }
        let attached = self.folders.as_ref().is_some_and(|f| f.attached());
        if self.link.is_some() {
            return true;
        }
        if !requested && !attached {
            return false;
        }
        match super::folder::Link::start(
            &mut self.engine,
            self.store.clone(),
            self.clock.clone(),
            Route {
                tx: self.sender.clone(),
                lease: lease.clone(),
            },
            #[cfg(feature = "testkit")]
            self.hooks.clone(),
        ) {
            Ok(thread) => {
                self.link = Some(thread);
                true
            }
            Err(_) => false,
        }
    }

    /// A folder request may wait for a device indefinitely. Hold the
    /// connection's place, never the engine or another client.
    fn send_folder(
        &mut self,
        c: &mut Client,
        ticket: Ticket,
        request: super::folder::Request,
        lease: &Lease,
    ) -> Option<Completion> {
        let failed = Error::FolderIo(FolderIssue {
            deveignore_line: None,
        });
        if !self.folder_thread(true, lease) {
            return Some(answer(ticket, Err(&failed)));
        }
        match self.link.as_ref().unwrap().submit(c.conn, ticket, request) {
            Ok(()) => {
                c.busy = true;
                self.pending.insert(c.conn);
                None
            }
            Err(ticket) => Some(answer(ticket, Err(&failed))),
        }
    }

    fn stop_folder(&mut self) {
        if let Some(thread) = &self.link {
            thread.stop();
        }
        self.projection = None;
        // The protocol's drain closes outstanding asynchronous calls.
        // Never let a later worker result follow that close.
        for client in &mut self.ring {
            if self.pending.remove(&client.conn) {
                client.busy = false;
            }
        }
    }

    /// The connection waits for each job to return before submitting
    /// another. Service at most one before each turn of the client ring.
    fn advance_folder(&mut self) {
        if let Some((job, _lease)) = self.projection.take()
            && self.failure.is_none()
            && !self.closing
        {
            if let Err(error) = job.run(&mut self.engine) {
                self.fail(error);
            }
            self.publish();
            if self.failure.is_some() {
                self.stop_for_failure();
            }
        }
    }
    fn refresh_binding(&mut self, lease: &Lease) {
        match deve_core::folder::Controls::open(&self.engine) {
            Ok(folders) => {
                self.folders = Some(folders);
                self.folder_thread(false, lease);
            }
            Err(error) => {
                self.fail(error);
                self.stop_for_failure();
            }
        }
    }

    fn run(&mut self, opening: Lease) {
        self.refresh_binding(&opening);
        drop(opening);
        loop {
            while let Ok(job) = self.rx.try_recv() {
                if !self.receive(job) {
                    return;
                }
            }
            self.advance_folder();
            self.retire();
            if self.failure.is_some() || self.closing {
                self.turns = Default::default();
            } else if let Some(visit) = self.turns.next(
                self.ring
                    .iter()
                    .filter(|c| !c.busy && !c.jobs.is_empty())
                    .map(|c| c.conn),
            ) {
                if !visit.peer.cancelled() && visit.peer.allowed().is_ok() {
                    let answer = (visit.work)(&mut self.engine);
                    match answer {
                        Ok(reply) => {
                            self.publish();
                            if self.failure.is_none() && !visit.peer.cancelled() {
                                reply()
                            }
                        }
                        Err(e) => self.fail(e),
                    }
                    if self.failure.is_some() {
                        self.stop_for_failure()
                    }
                }
                // Re-enter through the drain above before placing the marker.
                continue;
            }
            if let Some(i) = self.ring.iter().position(|c| !c.busy && !c.jobs.is_empty()) {
                self.ring.rotate_left(i);
                let mut client = self.ring.pop_front().unwrap();
                let Job { work, lease } = client.jobs.pop_front().unwrap();
                let healthy = self.failure.is_none();
                let reply = self.perform(&mut client, work, &lease);
                self.ring.push_back(client);
                self.publish();
                if healthy && self.failure.is_some() {
                    self.stop_for_failure();
                }
                // A stop or disconnect may have arrived during the store call.
                // Observe it before handing the answer to the driver.
                let id = self.ring.back().unwrap().conn;
                while let Ok(job) = self.rx.try_recv() {
                    if !self.receive(job) {
                        return;
                    }
                }
                if let Some(reply) = reply
                    && !self.client(id).closed
                {
                    let hooks = self.hooks.clone();
                    self.client(id).send(reply, &*hooks);
                }
                continue;
            }
            let Ok(job) = self.rx.recv() else { return };
            if !self.receive(job) {
                return;
            }
        }
    }

    /// After a commit: wake the streams, and read the host key's session
    /// again, since only a commit changes its grants. It happens before the
    /// job's answer, so a client that has the answer finds the new session.
    /// After a failure neither happens: core may hold a position that no view
    /// was built for (P6, "Failures").
    fn publish(&mut self) {
        if self.failure.is_some() {
            return;
        }
        if let Some(a) = &self.authority
            && let Err(e) = a.publish()
        {
            self.fail(e);
            return;
        }
        let at = self.engine.delivery_position();
        let committed = self
            .position
            .send_if_modified(|seen| std::mem::replace(seen, at) != at);
        if committed {
            self.tip.send_replace(at.number);
            self.moved.notify_one();
            let session = self.engine.open_session(self.host);
            #[cfg(feature = "testkit")]
            let session = session.and_then(|s| faults::REFRESH.with(faults::fire).map(|()| s));
            match session {
                Ok(session) => {
                    let _ = self.opening.send_replace(Ok(session));
                }
                Err(error) => self.fail(error),
            }
        }
    }

    /// Tell every open connection to take no more calls: for a drain, or
    /// with the store's fatal cause. Nothing follows a Close.
    fn halt(&mut self, cause: Option<ErrorCode>) {
        for c in &mut self.ring {
            if !c.closed && !c.sent_close {
                c.send(Completion::Halt(cause), &*self.hooks);
            }
        }
    }

    /// The store has failed. Every connection, the one just served included,
    /// has the cause before any answer that follows, and before the greeting's
    /// watch and the host say it.
    fn stop_for_failure(&mut self) {
        self.stop_folder();
        let cause = self.cause();
        self.halt(Some(cause));
        let _ = self.opening.send_replace(Err(cause));
        let _ = self.stop.take().unwrap().send(cause.name());
    }

    fn client(&mut self, id: u64) -> &mut Client {
        self.ring
            .iter_mut()
            .find(|c| c.conn == id)
            .expect("registered connection")
    }

    fn receive(&mut self, message: Mail) -> bool {
        let Job { work, lease } = match message {
            Mail::Shutdown => return false,
            Mail::Drain(done) => {
                self.closing = true;
                self.stop_folder();
                self.drain = Some(done);
                self.halt(None);
                return true;
            }
            Mail::Run(job) => job,
        };
        match work {
            Work::Register { conn, tx, guard } => {
                let mut client = Client {
                    conn,
                    tx,
                    _guard: guard,
                    session: None,
                    jobs: VecDeque::new(),
                    busy: false,
                    closed: false,
                    sent_close: false,
                };
                // It was in no broadcast: the cause is the first it hears.
                if self.failure.is_some() {
                    client.send(Completion::Halt(Some(self.cause())), &*self.hooks);
                }
                self.ring.push_back(client);
            }
            Work::Projection(work) => {
                if !self.closing && self.failure.is_none() {
                    debug_assert!(self.projection.is_none());
                    self.projection = Some((work, lease));
                }
            }
            Work::FolderReply(id, ticket, result) => {
                // An attach may have installed its row even if a later
                // operation failed or the requesting client left.
                if !self.closing
                    && self.failure.is_none()
                    && matches!(
                        ticket.method(),
                        Some(Method::FolderAttach | Method::FolderDetach)
                    )
                {
                    self.refresh_binding(&lease);
                }
                #[cfg(feature = "testkit")]
                self.hooks.reached(Point::FolderReply);
                if self.pending.remove(&id)
                    && let Some(client) = self
                        .ring
                        .iter_mut()
                        .find(|c| c.conn == id && !c.closed && !c.sent_close)
                {
                    client.send(answer(ticket, result.as_ref().as_ref()), &*self.hooks);
                }
            }
            Work::FolderIdle {
                writer,
                resume,
                reader,
            } => {
                // Only this queue can submit another call. Returning the
                // connection here closes the race between a new call and
                // an unbound worker deciding it has no work left.
                if !self.closing && self.failure.is_none() {
                    let reading = self
                        .ring
                        .iter()
                        .any(|c| Some(c.conn) == reader && !c.closed);
                    if self.pending.is_empty() && !reading {
                        if let Some(link) = self.link.take() {
                            self.retired.retain(|t| !t.is_finished());
                            self.retired.push(link.finish());
                        }
                    } else {
                        let _ = resume.send(*writer);
                    }
                }
            }
            Work::FolderFailed(error) | Work::StoreFailed(error) => {
                if !self.closing && self.failure.is_none() {
                    self.fail(error);
                    self.stop_for_failure();
                }
            }
            Work::ReplyFree(id) => self.client(id).busy = false,
            Work::Closed(id) => {
                // A queued attach still owns its place until its reply,
                // even if it no longer has a client to answer.
                let c = self.client(id);
                c.closed = true;
                c.busy = false;
                c.jobs
                    .retain(|job| matches!(job.work, Work::Write { .. } | Work::Folder(..)));
            }
            Work::Trim {
                views,
                replicas,
                done,
            } => {
                self.engine.trim_caches(views, replicas);
                let _ = done.send(());
            }
            Work::Sync(v) => self.turns.push(v),
            // No job of this connection can be ahead of it.
            Work::Open(id, session) => {
                self.client(id).session = Some(session);
                self.hooks.reached(Point::SessionOpened);
            }
            Work::Status(id, _)
            | Work::Folder(id, ..)
            | Work::RequestStatus(id, ..)
            | Work::RequestDetail(id, ..)
            | Work::Bind(id, ..)
            | Work::Refuse(id, ..)
            | Work::Missing(id, ..)
            | Work::Read(id, ..)
            | Work::FrontierFinish(id, ..)
            | Work::Resume(id, ..)
            | Work::Pull(id, _)
            | Work::Write { conn: id, .. } => {
                self.client(id).jobs.push_back(Job { work, lease });
            }
        }
        true
    }

    fn retire(&mut self) {
        let cause = self.failure.is_some().then(|| self.cause());
        self.ring.retain_mut(|c| {
            if c.jobs.is_empty() {
                if c.closed {
                    return false;
                }
                if self.closing && !c.sent_close {
                    c.send(Completion::Close(cause), &*self.hooks);
                }
            }
            true
        });
        if self.ring.is_empty()
            && let Some(done) = self.drain.take()
        {
            let _ = done.send(());
        }
    }

    fn streams(&mut self) -> Streams<'_> {
        Streams {
            engine: &mut self.engine,
            reads: &mut self.reads,
            binding: &self.binding,
            snapshot_bytes: self.snapshot_bytes,
            units: self.units,
            log: self.log.as_ref(),
        }
    }

    /// Only records the failure: [Writer::stop_for_failure] says it, once the
    /// served connection is back among the others.
    fn fail(&mut self, error: StoreError) {
        self.failure = Some(error);
    }

    /// One job. `None`: a pull whose store failed, which no call waits for.
    fn perform(&mut self, c: &mut Client, job: Work, lease: &Lease) -> Option<Completion> {
        if let Work::Pull(_, pull) = job {
            if self.failure.is_some() {
                return None;
            }
            let run = self.streams().run(&pull);
            #[cfg(feature = "testkit")]
            let run = run.and_then(|pages| faults::PULL.with(faults::fire).map(|()| pages));
            return match run {
                Ok(pages) => Some(Completion::Pages(pull.subscription, pages)),
                Err(error) => {
                    self.fail(error);
                    None
                }
            };
        }
        if self.failure.is_none()
            && let Work::Folder(_, t, request) = job
        {
            // The same rule covers both worker and engine requests.
            if t.method().is_some_and(|m| m.class().is_write())
                && c.session.as_ref().expect("hello before folder call").key() != self.host
            {
                return Some(answer(t, Err(&Error::CommandNeedsHostSession(Empty {}))));
            }
            if request.asynchronous() {
                return self.send_folder(c, t, request, lease);
            }
            return Some(self.call(c, Work::Folder(c.conn, t, request), lease));
        }
        Some(self.call(c, job, lease))
    }

    fn call(&mut self, c: &mut Client, job: Work, lease: &Lease) -> Completion {
        let write = matches!(job, Work::Write { .. });
        let (ticket, error) = match job {
            Work::Refuse(_, t, _)
            | Work::RequestStatus(_, t, _)
            | Work::RequestDetail(_, t, _)
            | Work::Missing(_, t, _)
            | Work::Read(_, t, _)
            | Work::FrontierFinish(_, t, _)
            | Work::Resume(_, t, _)
            | Work::Write { ticket: t, .. }
            | Work::Bind(_, t, _)
            | Work::Folder(_, t, _)
            | Work::Status(_, t)
                if self.failure.is_some() =>
            {
                return answer(t, Err(&self.stopped()));
            }
            Work::Refuse(_, t, e) => return answer(t, Err(&e)),
            Work::RequestStatus(_, t, s) => {
                let key = c.request_key(s.request_id);
                match self
                    .engine
                    .request_status(key, s.digest)
                    .and_then(receipt::status)
                {
                    Ok(result) => return answer(t, Ok(&Reply::RequestStatus(result))),
                    Err(e) => (t, e),
                }
            }
            Work::RequestDetail(_, t, d) => {
                let key = c.request_key(d.request_id);
                let section = match d.section {
                    1 => Section::Ops,
                    2 => Section::Detail,
                    _ => unreachable!("validated request.detail section"),
                };
                match self
                    .engine
                    .request_detail(key, d.digest, d.fingerprint, section, d.page)
                {
                    Err(e) => (t, e),
                    Ok(page) => match receipt::detail(page, section) {
                        Err(Error::StoreCorrupt(_)) => {
                            (t, StoreError::StoreCorrupt("receipt page"))
                        }
                        result => return answer(t, result.map(Reply::RequestDetail).as_ref()),
                    },
                }
            }
            Work::Missing(_, t, page) => {
                let key = c
                    .session
                    .as_ref()
                    .expect("hello before request.missing")
                    .key();
                let result = self.missing.page(key, page).map(Reply::RequestMissing);
                return answer(t, result.as_ref());
            }
            Work::Read(_, mut t, call) => {
                let mut shrink = 0;
                loop {
                    let outcome = self.reads.run(&mut self.engine, &call, shrink);
                    let sent = match outcome {
                        Ok(reply) => t.answer(Ok(&reply)),
                        Err(read::Failure::Refused(e)) => t.answer(Err(&e)),
                        Err(read::Failure::Store(e)) => break (t, e),
                    };
                    match sent {
                        Ok(answer) => return Completion::Answer(answer),
                        // Asked again for half as much: a refusal can be too large
                        // as well, with the candidates of an ambiguous path.
                        Err(back) if self.reads.can_shrink(&call, shrink) => {
                            t = back;
                            shrink += 1;
                        }
                        // One unit, and the answer still does not fit beside its
                        // versions: the wire document's last word on a read.
                        Err(back) => {
                            return answer(back, Err(&Error::ResourceExhaustedVersions(Empty {})));
                        }
                    }
                }
            }
            Work::FrontierFinish(_, t, payload) => match self.reads.register(&payload) {
                Ok(reply) => return answer(t, Ok(&reply)),
                Err(read::Failure::Refused(e)) => return answer(t, Err(&e)),
                Err(read::Failure::Store(e)) => (t, e),
            },
            Work::Resume(_, t, call) => match self.streams().resume(&call) {
                Ok(result) => return Completion::Resumed(t, result),
                Err(e) => (t, e),
            },
            Work::Write {
                ticket,
                creating_key,
                request_id,
                digest,
                pin,
                source,
                ..
            } => {
                let method = ticket.method().expect("a write has a method");
                let reply = match method {
                    Method::Command(_) => Reply::Command,
                    Method::EntrySubmit => Reply::EntrySubmit,
                    Method::WriteFinish => Reply::WriteFinish,
                    _ => unreachable!("a write has a settling method"),
                };
                let mut writer = settle::Writer {
                    engine: &mut self.engine,
                    missing: &mut self.missing,
                    reads: &mut self.reads,
                    clock: &*self.clock,
                    session: c.session.as_ref().expect("hello before write"),
                    log: self.log.as_ref(),
                };
                let key = RequestKey {
                    creating_key,
                    request_id,
                };
                match writer.write(key, pin, digest, method, source.bytes()) {
                    Ok(result) => return answer(ticket, result.map(reply).as_ref()),
                    Err(e) => (ticket, e),
                }
            }
            Work::Bind(_, t, key) => {
                if key == self.host {
                    return Completion::Bound(t, None);
                }
                match self.engine.open_session(key) {
                    Ok(session) => {
                        c.session = Some(session);
                        self.hooks.reached(Point::SessionSwitched(c.conn));
                        return Completion::Bound(t, session.author());
                    }
                    Err(e) => (t, e),
                }
            }
            Work::Folder(_, t, request) => {
                let snapshot = self.link.as_ref().map(|l| l.snapshot());
                match super::folder::run(
                    snapshot.as_deref(),
                    self.folders.as_mut().expect("healthy writer"),
                    &mut self.engine,
                    request,
                ) {
                    Ok(reply) => {
                        self.folder_thread(false, lease);
                        return answer(t, reply.as_ref());
                    }
                    Err(error) => (t, error),
                }
            }
            Work::Status(_, t) => {
                self.hooks.reached(Point::Status);
                match self.engine.repo_status() {
                    Ok(s) => {
                        return answer(
                            t,
                            Ok(&Reply::RepoStatus(RepoStatusResult {
                                repo: s.repo,
                                instance: Bytes(s.directory.into_os_string().into_vec()),
                                state: if s.initialized {
                                    RepoState::Initialized
                                } else {
                                    RepoState::Uninitialized
                                },
                                readable_versions: s.readable_versions,
                            })),
                        );
                    }
                    Err(e) => (t, e),
                }
            }
            _ => unreachable!("control in work queue"),
        };
        self.fail(error);
        let detail = FatalDetail {
            outcome: write.then_some(FatalOutcome::Unknown),
        };
        let error = match self.cause() {
            ErrorCode::StoreCorrupt => Error::StoreCorrupt(detail),
            ErrorCode::CounterOverflow => Error::CounterOverflow(detail),
            _ => Error::StoreIo(detail),
        };
        answer(ticket, Err(&error))
    }

    /// The code of the first cause, once there is one.
    fn cause(&self) -> ErrorCode {
        match self.failure.as_ref().map(StoreError::class) {
            Some(ErrorClass::Corrupt) => ErrorCode::StoreCorrupt,
            Some(ErrorClass::CounterOverflow) => ErrorCode::CounterOverflow,
            _ => ErrorCode::StoreIo,
        }
    }

    fn stopped(&self) -> Error<'static> {
        Error::StoreStopped(StopCause {
            cause: self.cause(),
        })
    }
}

pub(super) fn answer(ticket: Ticket, reply: Result<&Reply<'_>, &Error<'_>>) -> Completion {
    // All three write replies encode identically. Check the variant before JSON erases it.
    #[cfg(test)]
    if let (Some(Method::WriteFinish), Ok(result)) = (ticket.method(), reply) {
        assert!(matches!(result, Reply::WriteFinish(_)));
    }
    Completion::Answer(ticket.answer(reply).ok().expect("bounded reply"))
}
#[cfg(test)]
mod tests;
