//! One local task owns both the listener and the idle decision.
use super::{
    Config, Point,
    answer::Connection,
    engine::Job,
    instance::Instance,
    log::{Event, Log},
};
use deve_local::key_file::uid;
use deve_protocol::{limits::HostLimits, server};
use std::{
    future::{pending, poll_fn},
    io,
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
    pub config: Config,
    pub instance: Instance,
    pub budgets: std::sync::Arc<super::size::Budgets>,
    pub process_log: Log,
    pub device: crate::device::DeviceKey,
    pub pools: std::rc::Rc<super::sync::resources::Pools>,
    pub peer_uid: fn(&UnixStream) -> io::Result<u32>,
    pub challenge: fn(&mut [u8; 32]) -> io::Result<()>,
    pub stop: oneshot::Receiver<()>,
}

enum Wake {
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

async fn reject(stream: UnixStream, mut limits: HostLimits, hooks: &dyn super::Hooks) {
    limits.handshake_ms = 1000;
    let _ = server::reject(stream, &limits).await;
    hooks.reached(Point::Rejected);
}

impl Process {
    pub async fn run(&mut self, listener: UnixListener) -> io::Result<()> {
        debug_assert_eq!(
            self.instance.context.host_key,
            crate::device::KeyStore::public_key(&self.device)
        );
        let mut tasks = JoinSet::new();
        let mut next = 0;
        let mut deadline = None;
        let result = loop {
            let queue = &self.instance.worker.queue;
            let empty = tasks.is_empty();
            let idle = self.config.spawned && empty && queue.idle();
            if !idle {
                deadline = None;
            } else if deadline.is_none() {
                deadline = Some(Instant::now() + self.config.idle);
                queue.hooks.reached(Point::IdleArmed);
            }
            let wake = {
                let mut timer = pin!(async {
                    if let Some(end) = deadline {
                        sleep_until(end).await;
                    } else {
                        pending().await
                    }
                });
                let mut pressure = pin!(self.budgets.pressure.notified());
                let mut retired = pin!(queue.wait_idle());
                // Poll controls first even under a continuous stream of accepts.
                poll_fn(|cx| {
                    if Pin::new(&mut self.stop).poll(cx).is_ready() {
                        return Poll::Ready(Wake::Stop);
                    }
                    if let Poll::Ready(cause) = Pin::new(&mut self.instance.worker.stopped).poll(cx)
                    {
                        self.instance
                            .log
                            .event(Event::StoreFailed(cause.unwrap_or("?")));
                        return Poll::Ready(Wake::Stop);
                    }
                    if !empty && let Poll::Ready(Some(done)) = tasks.poll_join_next(cx) {
                        done.expect("connection task");
                        return Poll::Ready(Wake::Changed);
                    }
                    if self.config.spawned && empty && !idle && retired.as_mut().poll(cx).is_ready()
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
                    queue.hooks.reached(Point::IdleExpired);
                    // Only this task can accept and register new work.
                    assert!(tasks.is_empty() && queue.idle());
                    break Ok(());
                }
                Wake::Changed => continue,
                Wake::Pressure => self.instance.trim(&self.config, 1),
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
                    let Some(reservation) = self
                        .pools
                        .admission
                        .reserve_for(self.instance.worker.whole_text)
                    else {
                        reject(stream, self.config.limits.clone(), &*queue.hooks).await;
                        continue;
                    };
                    queue.hooks.reached(Point::Reserved);
                    let mut context = self.instance.context.clone();
                    if let Err(e) = (self.challenge)(&mut context.challenge.0) {
                        drop(listener);
                        break Err(e);
                    }
                    next += 1;
                    let conn = next;
                    let (tx, inbox) = server::channel();
                    let inbox = inbox.with_tip(self.instance.worker.tip.clone());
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
                        binding: self.instance.worker.binding,
                        hello: self.instance.worker.hello.clone(),
                        opening,
                    };
                    self.instance.log.event(Event::Connected(conn));
                    let owner = std::sync::Arc::from(self.config.store.as_path());
                    tasks.spawn_local(super::log::OWNER.scope(owner, async move {
                        let _ = server::serve(stream, reservation, context, host, inbox).await;
                    }));
                }
            }
        };

        let queue = &self.instance.worker.queue;
        queue.draining.set(true);
        let end = Instant::now() + self.config.drain;
        let (done, drained) = oneshot::channel();
        queue.send(Job::Drain(done));
        queue.hooks.reached(Point::Draining);
        self.instance.log.event(Event::Draining);
        let flush = async {
            while let Some(task) = tasks.join_next().await {
                task.expect("connection task");
            }
        };
        if timeout_at(end, flush).await.is_err() {
            tasks.shutdown().await;
        }
        // Transport cancellation is bounded. Durable work has no such cutoff.
        drained.await.expect("engine drain");
        result
    }
}
