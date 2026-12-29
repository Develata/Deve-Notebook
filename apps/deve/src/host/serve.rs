//! One local task owns both the listener and the idle decision.
use super::{
    Point, Repository, RunError,
    answer::Connection,
    engine::Job,
    instance::{Instance, Open},
    log::{Event, Log},
};
use deve_local::key_file::uid;
use deve_model::{code::Code, wire::StartFailure};
use deve_protocol::{server, transport};
use std::{
    collections::BTreeMap,
    future::{pending, poll_fn},
    io::{self, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    pin::{Pin, pin},
    task::Poll,
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    sync::oneshot,
    task::JoinSet,
    time::{Instant, sleep, sleep_until, timeout_at},
};

pub(super) struct Process {
    pub open: Open,
    pub instances: BTreeMap<PathBuf, Instance>,
    pub _lock: deve_local::key_file::Directory,
    pub process_log: Log,
    pub pools: std::rc::Rc<super::sync::resources::Pools>,
    pub peer_uid: fn(&UnixStream) -> io::Result<u32>,
    pub challenge: fn(&mut [u8; 32]) -> io::Result<()>,
    pub stop: oneshot::Receiver<()>,
}

type Request = Box<server::Greeting<UnixStream>>;
type Tasks = JoinSet<Option<Request>>;

enum Wake {
    Named(Request),
    Stop,
    Expired,
    Changed,
    Pressure,
    Accepted(io::Result<UnixStream>),
}

fn same_user(peer: u32) -> bool {
    peer == uid()
}

#[test]
fn ipc_peer_uid_refusal_decision() {
    let local = uid();
    assert!(same_user(local));
    assert!(!same_user(local.wrapping_add(1)));
    assert!(!same_user(local.wrapping_sub(1)));
}

fn reject(stream: UnixStream, hooks: &dyn super::Hooks) {
    // A single small write on a nonblocking socket. A peer unable to
    // take even that sees a disconnect. Never wait in the accept loop.
    if let Ok(mut stream) = stream.into_std() {
        let _ = stream.write_all(transport::BUSY);
    }
    hooks.reached(Point::Rejected)
}

fn refuse(tasks: &mut Tasks, request: Request, failure: StartFailure) {
    tasks.spawn_local(async move {
        let _ = request.refuse(failure).await;
        None
    });
}

fn repository(request: &server::Greeting<UnixStream>) -> Result<Repository, StartFailure> {
    let store = Path::new(std::ffi::OsStr::from_bytes(&request.instance.0));
    if !store.is_absolute()
        || request.instance.0.len() > libc::PATH_MAX as usize
        || request.instance.0.contains(&0)
    {
        return Err(StartFailure::new(Code::StoreMissing));
    }
    let descriptor = request
        .descriptor
        .as_ref()
        .map(|d| deve_ledger::Descriptor {
            root_key: d.root_key,
            nonce: d.nonce,
        });
    if let Some(d) = &descriptor
        && deve_ledger::repo_id(&d.root_key, &d.nonce) != request.repo
    {
        return Err(StartFailure::new(Code::StoreCorrupt));
    }
    Ok(Repository {
        repo: request.repo,
        store: store.to_owned(),
        descriptor,
    })
}

impl Process {
    async fn attach(&mut self, request: Request, tasks: &mut Tasks, conn: u64) -> io::Result<()> {
        let target = match repository(&request) {
            Ok(t) => t,
            Err(e) => {
                refuse(tasks, request, e);
                return Ok(());
            }
        };
        let path = target.store.clone();
        if !self.instances.contains_key(&path) {
            if self.instances.len() >= self.open.config.instances() {
                refuse(tasks, request, StartFailure::new(Code::DeviceBusy));
                return Ok(());
            }
            match self.open.next().start(target, self.pools.clone()).await {
                Ok(i) => {
                    i.log.event(Event::Ready);
                    i.log.memory(&self.open.config);
                    self.instances.insert(path.clone(), i);
                }
                Err(RunError::Start { failure, .. }) => {
                    refuse(tasks, request, failure);
                    return Ok(());
                }
                Err(e) => return Err(io::Error::other(e)),
            }
        }
        let instance = &self.instances[&path];
        if instance.context.repo != request.repo || instance.context.instance != request.instance {
            refuse(tasks, request, StartFailure::new(Code::PinMismatch));
            return Ok(());
        }
        let worker = &instance.worker;
        let Some(reservation) = self.pools.admission.reserve_for(worker.whole_text) else {
            refuse(tasks, request, StartFailure::new(Code::DeviceBusy));
            return Ok(());
        };
        let queue = &worker.queue;
        queue.hooks.reached(Point::Reserved);
        let mut context = instance.context.clone();
        (self.challenge)(&mut context.challenge.0)?;
        let (tx, inbox) = server::channel();
        let inbox = inbox.with_tip(worker.tip.clone());
        let opening = Some(tx.clone());
        queue.send(Job::Register {
            conn,
            tx,
            guard: reservation.codec_guard(),
        });
        let host = Connection {
            conn,
            queue: queue.clone(),
            closed: false,
            binding: worker.binding,
            hello: worker.hello.clone(),
            opening,
        };
        instance.log.event(Event::Connected(conn));
        let owner =
            std::sync::Arc::from(Path::new(std::ffi::OsStr::from_bytes(&context.instance.0)));
        tasks.spawn_local(super::log::OWNER.scope(owner, async move {
            let _ = request.serve(reservation, context, host, inbox).await;
            None
        }));
        Ok(())
    }
    pub async fn run(&mut self, listener: UnixListener) -> io::Result<()> {
        let mut tasks = Tasks::new();
        let mut next = 0;
        let mut deadline = None;
        let result = loop {
            let queue = self
                .instances
                .values()
                .find(|i| !i.worker.queue.idle())
                .map(|i| i.worker.queue.clone());
            let empty = tasks.is_empty();
            let idle = self.open.config.spawned && empty && queue.is_none();
            if !idle {
                deadline = None;
            } else if deadline.is_none() {
                deadline = Some(Instant::now() + self.open.config.idle);
                self.open.hooks.reached(Point::IdleArmed);
            }
            let wake = {
                let mut timer = pin!(async {
                    if let Some(end) = deadline {
                        sleep_until(end).await;
                    } else {
                        pending().await
                    }
                });
                let mut pressure = pin!(self.open.budgets.pressure.notified());
                let mut retired = pin!(async {
                    if let Some(q) = &queue {
                        q.wait_idle().await
                    }
                });
                // Poll controls first even under a continuous stream of accepts.
                poll_fn(|cx| {
                    if Pin::new(&mut self.stop).poll(cx).is_ready() {
                        return Poll::Ready(Wake::Stop);
                    }
                    for i in self.instances.values_mut() {
                        if let Poll::Ready(cause) = Pin::new(&mut i.worker.stopped).poll(cx) {
                            i.log.event(Event::StoreFailed(cause.unwrap_or("?")));
                            return Poll::Ready(Wake::Stop);
                        }
                    }
                    if !empty && let Poll::Ready(Some(done)) = tasks.poll_join_next(cx) {
                        return Poll::Ready(
                            done.expect("connection task")
                                .map_or(Wake::Changed, Wake::Named),
                        );
                    }
                    if self.open.config.spawned
                        && empty
                        && !idle
                        && retired.as_mut().poll(cx).is_ready()
                    {
                        return Poll::Ready(Wake::Changed);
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
            };
            match wake {
                Wake::Stop => {
                    drop(listener);
                    break Ok(());
                }
                Wake::Expired => {
                    drop(listener);
                    self.open.hooks.reached(Point::IdleExpired);
                    break Ok(());
                }
                Wake::Changed => continue,
                Wake::Pressure => {
                    let count = self.instances.len();
                    for i in self.instances.values_mut() {
                        i.trim(&self.open.config, count)
                    }
                }
                Wake::Named(request) => {
                    next += 1;
                    if let Err(e) = self.attach(request, &mut tasks, next).await {
                        break Err(e);
                    }
                }
                Wake::Accepted(Err(e)) => {
                    self.process_log
                        .event(Event::Accept(e.raw_os_error().unwrap_or(0)));
                    if matches!(
                        e.raw_os_error(),
                        Some(libc::EMFILE | libc::ENFILE | libc::ECONNABORTED | libc::EINTR)
                    ) {
                        sleep(Duration::from_millis(25)).await;
                        continue;
                    }
                    drop(listener);
                    break Err(e);
                }
                Wake::Accepted(Ok(stream)) => {
                    match (self.peer_uid)(&stream) {
                        Ok(peer) if same_user(peer) => (),
                        Ok(peer) => {
                            self.process_log.event(Event::Peer(peer));
                            continue;
                        }
                        Err(_) => {
                            self.process_log.event(Event::Credentials);
                            continue;
                        }
                    }
                    let limits = &self.open.config.limits;
                    if self.pools.admission.full()
                        || tasks.len() >= limits.connections as usize + 16
                    {
                        reject(stream, &*self.open.hooks);
                        continue;
                    }
                    let limits = limits.clone();
                    tasks.spawn_local(async move {
                        server::greet(stream, &limits)
                            .await
                            .ok()
                            .flatten()
                            .map(Box::new)
                    });
                }
            }
        };

        let end = Instant::now() + self.open.config.drain;
        let mut replies = Vec::new();
        for instance in self.instances.values() {
            let queue = &instance.worker.queue;
            queue.draining.set(true);
            let (done, drained) = oneshot::channel();
            queue.send(Job::Drain(done));
            replies.push(drained);
            queue.hooks.reached(Point::Draining);
            instance.log.event(Event::Draining);
        }
        let flush = async {
            while let Some(task) = tasks.join_next().await {
                task.expect("connection task");
            }
        };
        if timeout_at(end, flush).await.is_err() {
            tasks.shutdown().await;
        }
        // Transport cancellation is bounded. Durable work has no such cutoff.
        for drained in replies {
            drained.await.expect("engine drain");
        }
        result
    }
}
