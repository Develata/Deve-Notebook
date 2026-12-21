//! A single producer of completions per connection. Control messages bypass
//! the reply slot, so a slow reader cannot block its own ReplyFree or Closed.
use super::{Hooks, Point};
use deve_core::{Engine, Session};
use deve_ledger::store::StoreError;
use deve_model::{SignerKey, wire::*};
use deve_protocol::server::{CodecGuard, Completion, SendError, Sender, Stop, Ticket};
use std::{
    cell::Cell,
    collections::VecDeque,
    io,
    os::unix::ffi::OsStringExt,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use tokio::sync::{Notify, oneshot};

pub(super) enum Job {
    Register {
        conn: u64,
        tx: Sender,
        guard: CodecGuard,
    },
    Open(u64, Ticket),
    Bind(u64, Ticket, SignerKey),
    Status(u64, Ticket),
    Refuse(u64, Ticket),
    ReplyFree(u64),
    Closed(u64),
    Drain(oneshot::Sender<()>),
    Shutdown,
    // Exercise real settlement and disconnect before part 4 adds wire writes.
    #[cfg(test)]
    Write(u64, Box<dyn FnOnce(&mut Engine) + Send>),
}

#[derive(Default)]
struct Activity {
    registrations: AtomicUsize,
    idle: Notify,
}

#[derive(Clone)]
pub(super) struct Queue {
    tx: mpsc::Sender<Job>,
    activity: Arc<Activity>,
    pub draining: Rc<Cell<bool>>,
    pub hooks: Arc<dyn Hooks>,
}
impl Queue {
    pub fn send(&self, job: Job) {
        // Register precedes every job. Retire it only after Closed AND the
        // last queued write. Thus zero covers running jobs and the mpsc gap.
        if matches!(job, Job::Register { .. }) {
            self.activity.registrations.fetch_add(1, Ordering::Release);
        }
        self.tx.send(job).expect("engine receiver");
    }
    pub fn idle(&self) -> bool {
        self.activity.registrations.load(Ordering::Acquire) == 0
    }
    pub async fn wait_idle(&self) {
        while !self.idle() {
            self.activity.idle.notified().await;
        }
    }
}

pub(super) struct Worker {
    pub queue: Queue,
    pub stopped: oneshot::Receiver<()>,
    thread: thread::JoinHandle<Result<(), StoreError>>,
}

impl Worker {
    pub fn start(engine: Engine, host: SignerKey, hooks: Arc<dyn Hooks>) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (stop, stopped) = oneshot::channel();
        let queue = Queue {
            tx,
            activity: Arc::default(),
            draining: Rc::default(),
            hooks: hooks.clone(),
        };
        let activity = queue.activity.clone();
        let thread = thread::Builder::new()
            .name("deve-engine".into())
            .spawn(move || {
                let mut writer = Writer {
                    engine,
                    host,
                    rx,
                    ring: VecDeque::new(),
                    activity,
                    hooks,
                    stop: Some(stop),
                    failure: None,
                    drain: None,
                    closing: false,
                };
                writer.run();
                let result = writer.engine.close();
                result.and(writer.failure.map_or(Ok(()), Err))
            })?;
        Ok(Self {
            queue,
            stopped,
            thread,
        })
    }
    pub fn shutdown(self) -> Result<(), StoreError> {
        self.queue.send(Job::Shutdown);
        self.thread.join().expect("engine thread")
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
    fn send(&mut self, completion: Completion, hooks: &dyn Hooks) {
        let point = match &completion {
            Completion::Answer(_) => {
                self.busy = true;
                Point::Answer(self.conn)
            }
            Completion::Halt => Point::Halt(self.conn),
            Completion::Close(_) => {
                self.sent_close = true;
                Point::Close(self.conn)
            }
            Completion::Bound(_) => Point::Bound(self.conn),
            Completion::Opened(..) => Point::SessionOpened,
        };
        match self.tx.send(completion) {
            Ok(()) => hooks.reached(point),
            Err(SendError::Closed) => (),
            Err(SendError::Full) => panic!("completion slot overflow"),
        }
    }
}

struct Writer {
    engine: Engine,
    host: SignerKey,
    rx: mpsc::Receiver<Job>,
    ring: VecDeque<Client>,
    activity: Arc<Activity>,
    hooks: Arc<dyn Hooks>,
    stop: Option<oneshot::Sender<()>>,
    failure: Option<StoreError>,
    drain: Option<oneshot::Sender<()>>,
    closing: bool,
}

impl Writer {
    fn run(&mut self) {
        loop {
            while let Ok(job) = self.rx.try_recv() {
                if !self.receive(job) {
                    return;
                }
            }
            self.retire();
            if let Some(i) = self.ring.iter().position(|c| !c.busy && !c.jobs.is_empty()) {
                self.ring.rotate_left(i);
                let mut client = self.ring.pop_front().unwrap();
                let job = client.jobs.pop_front().unwrap();
                let reply = self.perform(&mut client, job);
                self.ring.push_back(client);
                // A stop or disconnect may have arrived during the store call.
                // Observe it before handing the answer to the driver.
                let id = self.ring.back().unwrap().conn;
                while let Ok(job) = self.rx.try_recv() {
                    if !self.receive(job) {
                        return;
                    }
                }
                let client = self.client(id);
                if let Some(reply) = reply
                    && !client.closed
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

    fn client(&mut self, id: u64) -> &mut Client {
        self.ring
            .iter_mut()
            .find(|c| c.conn == id)
            .expect("registered connection")
    }

    fn receive(&mut self, job: Job) -> bool {
        match job {
            Job::Register { conn, tx, guard } => self.ring.push_back(Client {
                conn,
                tx,
                _guard: guard,
                session: None,
                jobs: VecDeque::new(),
                busy: false,
                closed: false,
                sent_close: false,
            }),
            Job::ReplyFree(id) => self.client(id).busy = false,
            Job::Closed(id) => {
                let c = self.client(id);
                c.closed = true;
                c.busy = false;
                c.jobs.retain(|job| match job {
                    #[cfg(test)]
                    Job::Write(..) => true,
                    _ => false,
                });
            }
            Job::Drain(done) => {
                self.closing = true;
                self.drain = Some(done);
                for c in &mut self.ring {
                    if !c.closed {
                        c.send(Completion::Halt, &*self.hooks);
                    }
                }
            }
            Job::Shutdown => return false,
            Job::Open(id, _) | Job::Status(id, _) | Job::Bind(id, ..) | Job::Refuse(id, _) => {
                self.client(id).jobs.push_back(job);
            }
            #[cfg(test)]
            Job::Write(id, _) => self.client(id).jobs.push_back(job),
        }
        true
    }

    fn retire(&mut self) {
        let reason = self.reason();
        self.ring.retain_mut(|c| {
            if c.jobs.is_empty() {
                if c.closed {
                    if self.activity.registrations.fetch_sub(1, Ordering::AcqRel) == 1 {
                        self.activity.idle.notify_one();
                    }
                    return false;
                }
                if self.closing && !c.sent_close {
                    c.send(Completion::Close(reason), &*self.hooks);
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

    fn reason(&self) -> Stop {
        match self.failure {
            None => Stop::Clean,
            Some(StoreError::StoreCorrupt(_)) => Stop::StoreCorrupt,
            Some(StoreError::CounterOverflow) => Stop::CounterOverflow,
            Some(_) => Stop::StoreIo,
        }
    }

    fn perform(&mut self, c: &mut Client, job: Job) -> Option<Completion> {
        let (ticket, error) = match job {
            Job::Refuse(_, t) | Job::Open(_, t) | Job::Bind(_, t, _) | Job::Status(_, t)
                if self.failure.is_some() =>
            {
                return Some(answer(t, Err(&self.stopped())));
            }
            Job::Refuse(_, t) => return Some(answer(t, Err(&Error::MethodNotFound(Empty {})))),
            Job::Open(_, t) => match self.engine.open_session(self.host) {
                Ok(session) => {
                    c.session = Some(session);
                    return Some(Completion::Opened(t, session.author()));
                }
                Err(e) => (t, e),
            },
            Job::Bind(_, t, key) => {
                if key == self.host {
                    return Some(Completion::Bound(t));
                }
                match self.engine.open_session(key) {
                    Ok(session) => {
                        c.session = Some(session);
                        self.hooks.reached(Point::SessionSwitched(c.conn));
                        return Some(Completion::Bound(t));
                    }
                    Err(e) => (t, e),
                }
            }
            Job::Status(_, t) => {
                self.hooks.reached(Point::Status);
                match self.engine.repo_status() {
                    Ok(s) => {
                        return Some(answer(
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
                        ));
                    }
                    Err(e) => (t, e),
                }
            }
            #[cfg(test)]
            Job::Write(_, write) => {
                write(&mut self.engine);
                return None;
            }
            _ => unreachable!("control in work queue"),
        };
        self.failure = Some(error);
        let _ = self.stop.take().unwrap().send(());
        let detail = FatalDetail { outcome: None };
        let error = match self.reason() {
            Stop::StoreCorrupt => Error::StoreCorrupt(detail),
            Stop::CounterOverflow => Error::CounterOverflow(detail),
            _ => Error::StoreIo(detail),
        };
        Some(answer(ticket, Err(&error)))
    }

    fn stopped(&self) -> Error<'static> {
        Error::StoreStopped(StopCause {
            cause: match self.reason() {
                Stop::StoreCorrupt => ErrorCode::StoreCorrupt,
                Stop::CounterOverflow => ErrorCode::CounterOverflow,
                _ => ErrorCode::StoreIo,
            },
        })
    }
}

fn answer(ticket: Ticket, reply: Result<&Reply<'_>, &Error<'_>>) -> Completion {
    Completion::Answer(ticket.answer(reply).ok().expect("bounded reply"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{DeviceKey, KeyStore};
    use deve_ledger::{
        Descriptor,
        store::{Options, RequestStatus, Store, codec::RequestKey},
    };
    use deve_model::request::RequestV1;
    use deve_protocol::server::{self, Admission};

    #[test]
    fn queued_write_survives_disconnect_and_drain() {
        let dir = tempfile::tempdir().unwrap();
        let key = DeviceKey::open_or_create(&dir.path().join("keys")).unwrap();
        let host = key.public_key();
        let descriptor = Descriptor {
            root_key: deve_ledger::public_key(&[9; 32]),
            nonce: [2; 16],
        };
        let repo = deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce);
        let store = Store::create(dir.path(), &descriptor, repo, Options::default(), &|| {
            Some(1)
        })
        .unwrap();
        let engine =
            Engine::new(store, dir.path(), 0, Box::new(key), Box::new(|| Some(1))).unwrap();
        let worker = Worker::start(engine, host, Arc::new(())).unwrap();
        let q = &worker.queue;
        let (tx, _inbox) = server::channel();
        let admission = Admission::new(Default::default()).unwrap();
        q.send(Job::Register {
            conn: 1,
            tx,
            guard: admission.reserve().unwrap().codec_guard(),
        });
        let (started, running) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        q.send(Job::Write(
            1,
            Box::new(move |_| {
                started.send(()).unwrap();
                gate.recv().unwrap();
            }),
        ));
        running.recv().unwrap();
        let request = RequestKey {
            creating_key: host,
            request_id: [1; 16],
        };
        use deve_model::{
            ActorId, ActorKind, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, Op,
            Payload, ProposalScope, Target,
        };
        let body = deve_ledger::encode(&Op {
            rules: deve_ledger::RULES_V1,
            repo,
            target: Target::Repository,
            branch: BranchId::MAIN,
            signer: descriptor.root_key,
            author: ActorId::ROOT,
            grant: None,
            intent: IntentId([1; 16]),
            parents: Frontier::root(),
            auth_deps: Frontier::root(),
            payload: Payload::Grant(Grant {
                grantee: host,
                authors: vec![AuthorEntry {
                    actor: ActorId([3; 32]),
                    kind: ActorKind::Person,
                    label: "Alice".into(),
                }],
                main: true,
                proposals: ProposalScope::Any,
                caps: Caps(Caps::ALL_V1),
                lease_term: 0,
                enrolment: None,
                label: "device".into(),
            }),
        });
        let frame = deve_ledger::encode_frame(&body, &deve_ledger::sign_op(&[9; 32], &body));
        let digest = RequestV1::signed_entry(repo, &[&frame]).unwrap().digest();
        q.send(Job::Write(
            1,
            Box::new(move |engine| {
                engine
                    .settle_entry(request, repo, digest, &[&frame], &|| Some(2))
                    .unwrap();
            }),
        ));
        let (done, drained) = oneshot::channel();
        q.send(Job::Drain(done));
        q.send(Job::Closed(1));
        assert!(!q.idle());
        release.send(()).unwrap();
        drained.blocking_recv().unwrap();
        assert!(q.idle());
        worker.shutdown().unwrap();
        let store = Store::open(dir.path(), repo, Options::default(), &|| None).unwrap();
        assert!(store.reader().initialized().unwrap());
        assert!(matches!(
            store.request_status(request, digest).unwrap(),
            RequestStatus::Receipt(_)
        ));
        store.close().unwrap();
    }
}
