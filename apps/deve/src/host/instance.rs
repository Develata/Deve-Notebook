//! One owner for the store, from open through the last close. The I/O
//! thread receives only the handles needed to attach connections.
use super::{
    Config, Hooks, Point, Repository, RunError,
    answer::Connection,
    boot::{io_failure, store_failure},
    engine::{Closed, HostClock, Queue, Ready, Services, Work, Worker, Writer},
    lease::{Key, Lease},
    log::{Event, Log, OWNER},
    sync::peer::Peer,
};
use crate::device::{DeviceKey, KeyStore};
use deve_core::Engine;
use deve_ledger::store::{Options, Store, StoreError};
use deve_local::endpoint::{CheckedDirectory, InstanceName, Refusal};
use deve_model::wire::{Bytes, Bytes32, StartFailure};
use deve_protocol::server::{self, Context, Reservation};
use std::{os::unix::ffi::OsStrExt, sync::Arc, time::Instant};
use tokio::{net::UnixStream, sync::oneshot, task::JoinSet};

/// Identity of one opening, without any reference back to its store.
/// Even the same path after a close gets a new namespace.
#[derive(Clone, Default)]
pub(super) struct Owner {
    pub version_turn: Arc<std::sync::atomic::AtomicU64>,
}
impl PartialEq for Owner {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.version_turn, &other.version_turn)
    }
}
impl Eq for Owner {}

pub(super) struct Instance {
    pub key: Key,
    pub sessions: JoinSet<()>,
    /// Each ends, or comes back at rest with its lease.
    pub peers: JoinSet<Option<(Box<Peer>, Queue)>>,
    pub opened: tokio::time::Instant,
    pub clear_at: Option<tokio::time::Instant>,
    pub context: Context,
    pub worker: Worker,
    pub log: Log,
    trimming: Option<oneshot::Receiver<()>>,
}

impl Instance {
    pub fn attach(
        &mut self,
        request: server::Greeting<UnixStream>,
        lease: Lease,
        reservation: Reservation,
        conn: u64,
        challenge: [u8; 32],
    ) {
        let worker = &self.worker;
        let queue = worker.port.attach(lease);
        queue.hooks.reached(Point::Reserved);
        let mut context = self.context.clone();
        context.challenge = Bytes32(challenge);
        let (tx, inbox) = server::channel();
        let inbox = inbox.with_tip(queue.tip.clone());
        let opening = Some(tx.clone());
        queue.send(Work::Register {
            conn,
            tx,
            guard: reservation.codec_guard(),
        });
        let host = Connection {
            conn,
            closed: false,
            binding: worker.binding,
            hello: queue.hello.clone(),
            opening,
            queue,
        };
        self.log.event(Event::Connected(conn));
        self.sessions
            .spawn_local(OWNER.scope(self.key.clone(), async move {
                let _ = request.serve(reservation, context, host, inbox).await;
            }));
    }

    /// Go on with a peer that was at rest.
    pub fn resume(&mut self, peer: Box<Peer>, queue: Queue) {
        // The path may hold another repository by now.
        let Some(sync) = self.worker.sync.clone() else {
            return;
        };
        if peer.repo != self.context.repo {
            return;
        }
        self.peers
            .spawn_local(OWNER.scope(self.key.clone(), async move {
                let peer = sync.resume(&queue, peer).await?;
                Some((peer, queue))
            }));
    }

    pub async fn drain(mut self, end: tokio::time::Instant) -> Self {
        // A peer asks again. Only local clients get time for their answers.
        self.peers.shutdown().await;
        let (done, drained) = oneshot::channel();
        self.worker.port.drain(done);
        self.log.event(Event::Draining);
        let flush = async {
            while let Some(task) = self.sessions.join_next().await {
                task.expect("local session");
            }
        };
        if tokio::time::timeout_at(end, flush).await.is_err() {
            self.sessions.shutdown().await;
        }
        // A transport deadline never cuts short durable work.
        drained.await.expect("engine drain");
        self
    }

    pub async fn close(self) -> Closed {
        let closed = self.worker.close().await;
        if closed.result.is_ok() {
            self.log
                .event(Event::Closed(self.opened.elapsed().as_millis()));
        }
        closed
    }

    /// Coalesce pressure while this writer is busy. Its job, not another
    /// writer or the I/O thread, decides whether there is anything to evict.
    pub fn trim(&mut self, config: &Config, stores: usize, issue: impl FnOnce() -> Lease) {
        if let Some(wait) = &mut self.trimming
            && matches!(wait.try_recv(), Err(oneshot::error::TryRecvError::Empty))
        {
            return;
        }
        let (done, wait) = oneshot::channel();
        self.worker.port.attach(issue()).send(Work::Trim {
            views: config.view_budget / stores as u64,
            replicas: config.replica_budget / stores as u64,
            done,
        });
        self.trimming = Some(wait);
    }
}

pub(super) struct Open {
    pub suspects: Arc<super::suspects::File>,
    pub config: Config,
    pub budgets: Arc<super::size::Budgets>,
    pub device: DeviceKey,
    pub dir: Arc<CheckedDirectory>,
    pub clock: HostClock,
    pub options: Options<'static>,
    /// Serve other devices. Off until 5-5b listens for them.
    pub peers: bool,
    pub hooks: Arc<dyn Hooks>,
    pub anchor_clock: fn() -> Instant,
    #[cfg(feature = "testkit")]
    pub wrap_signer: Option<super::SignerWrapper>,
    #[cfg(feature = "testkit")]
    pub tune_engine: Option<super::EngineTuner>,
    #[cfg(feature = "testkit")]
    pub scope: Option<super::EngineScope>,
    #[cfg(feature = "testkit")]
    pub opening_scope: Option<super::EngineScope>,
}

impl Open {
    // Only the test instrumentation is one-shot. Each open receives
    // fresh handles to the same immutable settings and shared budgets.
    pub fn next(&mut self) -> Self {
        Self {
            suspects: self.suspects.clone(),
            config: self.config.clone(),
            budgets: self.budgets.clone(),
            device: self.device.clone(),
            dir: self.dir.clone(),
            clock: self.clock.clone(),
            options: self.options,
            peers: self.peers,
            hooks: self.hooks.clone(),
            anchor_clock: self.anchor_clock,
            #[cfg(feature = "testkit")]
            wrap_signer: self.wrap_signer.take(),
            #[cfg(feature = "testkit")]
            tune_engine: self.tune_engine.take(),
            #[cfg(feature = "testkit")]
            scope: self.scope.take(),
            #[cfg(feature = "testkit")]
            opening_scope: self.opening_scope.take(),
        }
    }
    pub async fn start(
        self,
        target: Repository,
        manual: bool,
        opening: Lease,
        pools: std::rc::Rc<super::sync::resources::Pools>,
    ) -> Result<Instance, RunError> {
        let (tx, rx) = oneshot::channel();
        let owner = opening.key().clone();
        let key = owner.clone();
        let thread = super::engine::spawn(move || {
            OWNER.sync_scope(owner, || {
                let history = self.suspects.clone();
                let built = if history.begin(opening.key(), manual) {
                    #[cfg(feature = "testkit")]
                    let built = self.observed_build(target);
                    #[cfg(not(feature = "testkit"))]
                    let built = self.build(target);
                    let watch = history.finished(opening.key());
                    built.map(|ready| (ready, watch))
                } else {
                    Err(super::boot::failure(deve_model::code::Code::RepeatedCrash).into())
                };
                match built {
                    Ok(((ready, context, log, writer), watch)) => {
                        if tx.send(Ok((ready, context, log, watch))).is_err() {
                            return writer.close();
                        }
                        writer.serve(opening)
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        Closed {
                            result: Ok(()),
                            folders: Vec::new(),
                        }
                    }
                }
            })
        })
        .map_err(|e| io_failure("Worker::start", e))?;
        let (ready, context, log, watch) = match rx.await.expect("engine startup") {
            Ok(started) => started,
            Err(e) => {
                tokio::task::spawn_blocking(move || thread.join().expect("engine thread"))
                    .await
                    .expect("failed opener joined");
                return Err(e);
            }
        };
        let opened = tokio::time::Instant::now();
        Ok(Instance {
            key,
            sessions: JoinSet::new(),
            peers: JoinSet::new(),
            opened,
            clear_at: watch.then(|| opened + std::time::Duration::from_secs(3600)),
            context,
            worker: ready(pools, thread),
            trimming: None,
            log,
        })
    }

    #[cfg(feature = "testkit")]
    fn observed_build(
        mut self,
        target: Repository,
    ) -> Result<(Ready, Context, Log, Writer), RunError> {
        let Some(scope) = self.opening_scope.take() else {
            return self.build(target);
        };
        let mut result = None;
        let mut open = Some((self, target));
        scope(&mut || {
            let (open, target) = open.take().unwrap();
            result = Some(open.build(target))
        });
        result.expect("opening scope must open once")
    }

    fn build(self, target: Repository) -> Result<(Ready, Context, Log, Writer), RunError> {
        let config = self.config;
        let hooks = self.hooks;
        let device = self.device;
        let host_key = device.public_key();
        let dir = &*self.dir;
        let store_dir = &target.store;
        // A client sends a real path, never a late-bound link. Check it
        // here so even slow path resolution stays off the I/O thread.
        if store_dir
            .canonicalize()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    RunError::from(super::boot::failure(deve_model::code::Code::StoreMissing))
                } else {
                    io_failure("store canonicalize", e)
                }
            })?
            .as_os_str()
            != store_dir.as_os_str()
        {
            return Err(super::boot::failure(deve_model::code::Code::PinMismatch).into());
        }
        let name = InstanceName::from_instance(target.repo, store_dir);
        hooks.reached(Point::Opening);
        // Only `init` hands the host a descriptor, and only then may it publish a
        // store. `create` checks the descriptor against the pin only when it
        // publishes, and opens an existing store exactly as `open` does, so the
        // binding is checked here first: a descriptor of another repository is
        // refused whether or not a store exists.
        let mut options = self.options;
        // Recovery and limit raises run before the cache joins its pool.
        options.replica_budget = 0;
        options.cache_bytes = config.cache_bytes;
        let store = match &target.descriptor {
            Some(descriptor)
                if deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce) != target.repo =>
            {
                Err(StoreError::Descriptor(
                    deve_ledger::LedgerError::DescriptorMismatch,
                ))
            }
            Some(descriptor) => {
                Store::create(store_dir, descriptor, target.repo, options, &*self.clock)
            }
            None => Store::open(store_dir, target.repo, options, &*self.clock),
        }
        .map_err(store_failure)?;
        hooks.reached(Point::StoreOpened);
        let mut sweep = None;
        // Only a previously enabled host has a directory before 5-5.
        let resources = super::sync::resources::Resources::prepare(
            &store,
            &target,
            dir.path(),
            name.as_str(),
            self.peers,
            |r| sweep = Some(r),
        );
        let context = Context {
            repo: target.repo,
            host_key,
            root_key: store.root_key(),
            instance: Bytes(store_dir.as_os_str().as_bytes().to_vec()),
            challenge: Bytes32([0; 32]),
        };
        let clock = self.clock;
        let command_clock = clock.clone();
        #[cfg(feature = "testkit")]
        let signer: Box<dyn deve_core::DeviceSigner + Send> = match self.wrap_signer {
            Some(wrap) => wrap(device),
            None => Box::new(device),
        };
        #[cfg(not(feature = "testkit"))]
        let signer: Box<dyn deve_core::DeviceSigner + Send> = Box::new(device);
        let mut engine = Engine::new(
            store,
            store_dir,
            0,
            signer,
            Box::new(move || command_clock()),
        )
        .map_err(store_failure)?;
        engine.share_caches(self.budgets.views.share(), self.budgets.replicas.share());
        // The CLI validates this capability before contacting the host.
        debug_assert_eq!(engine.accepts_whole_text(), super::WHOLE_TEXT);
        // For the log's anchor report: two clock reads per check.
        engine.time_anchor_checks(self.anchor_clock);
        #[cfg(feature = "testkit")]
        if let Some(tune) = self.tune_engine {
            tune(&mut engine);
        }
        let session = engine.open_session(host_key).map_err(store_failure)?;
        hooks.reached(Point::EngineBuilt);
        let log = match Log::open(dir, &name) {
            Ok(log) => log,
            Err(e) => {
                let _ = engine.close();
                return Err(StartFailure::from(Refusal::io(
                    &dir.path().join(name.as_str()).with_extension("log"),
                    e,
                ))
                .into());
            }
        };
        if let Some(result) = sweep {
            log.event(Event::SyncScratch(result.map_err(|e| e.kind())))
        }
        let device_dir = config.device_dir.clone();
        let agent_log = log.clone();
        engine.set_agent_keys(move |key| {
            crate::device::agent::find(&device_dir, key, |failure| {
                agent_log.event(Event::AgentKey(failure));
            })
            .map(|device| Box::new(device) as Box<dyn deve_core::DeviceSigner>)
        });
        let reports = Some(log.clone());
        let instance = &context.instance.0;
        let services = Services {
            clock,
            hooks: hooks.clone(),
            log: reports,
            #[cfg(feature = "testkit")]
            scope: self.scope,
        };

        let (ready, writer) = Worker::prepare(
            engine,
            session,
            &self.budgets,
            &config,
            (target.repo, instance),
            services,
            resources,
        )
        .map_err(|e| io_failure("Worker::start", e))?;
        Ok((ready, context, log, writer))
    }
}
