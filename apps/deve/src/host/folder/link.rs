//! The engine owns the sender, never an open directory. One folder
//! thread owns the other end. Replies come back through the engine
//! queue, so an outstanding scan cannot block any other connection.
use super::super::engine::{HostClock, Route, Work};
use super::{
    Request,
    worker::{Mailbox, Worker},
};
use deve_core::{Engine, folder::Progress};
use deve_model::wire::{Error, ErrorCode, Reply};
use deve_protocol::server::Ticket;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use tokio::sync::{oneshot, watch};

pub(in crate::host) type Answer = Result<Reply<'static>, Error<'static>>;
pub(super) struct Task {
    pub conn: u64,
    pub ticket: Ticket,
    pub request: Request,
}

#[derive(Default)]
pub(in crate::host) struct Snapshot {
    pub scanning: bool,
    pub since: Option<u64>,
    pub watcher: bool,
    pub code: Option<ErrorCode>,
    pub deveignore_line: Option<u64>,
    pub system: Option<u32>,
    pub progress: Arc<Progress>,
}

pub(in crate::host) struct Link {
    queue: mpsc::SyncSender<Task>,
    stop: Arc<AtomicBool>,
    report: watch::Receiver<Arc<Snapshot>>,
    tail: Tail,
}

/// Keep the successor out until the actual thread has returned. The
/// notification lets the process wait without tying up an executor thread.
pub(in crate::host) type Tail = tokio::task::JoinHandle<()>;

impl Link {
    pub fn start(
        engine: &mut Engine,
        store: PathBuf,
        clock: HostClock,
        engine_tx: Route,
        #[cfg(feature = "testkit")] hooks: Arc<dyn super::super::Hooks>,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Handle::try_current().map_err(io::Error::other)?;
        let (queue, rx) = mpsc::sync_channel(32);
        let (exit, done) = oneshot::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (state, report) = watch::channel(Arc::new(Snapshot {
            scanning: true,
            since: clock(),
            ..Snapshot::default()
        }));
        let draining = stop.clone();
        let route = engine_tx.clone();
        let writer = engine
            .connect_folder(move |work| {
                !draining.load(Ordering::Acquire) && route.send(Work::Projection(work)).is_ok()
            })
            .ok_or_else(|| io::Error::other("a folder worker is already connected"))?;
        let flag = stop.clone();
        let thread =
            thread::Builder::new()
                .name("deve-folder".into())
                .spawn(super::super::log::inherit(move || {
                    #[cfg(feature = "testkit")]
                    hooks.folder_start();
                    Worker::new(
                        writer,
                        store,
                        clock,
                        flag,
                        Mailbox {
                            state,
                            rx,
                            engine: engine_tx,
                        },
                        #[cfg(feature = "testkit")]
                        hooks,
                    )
                    .run();
                    let _ = exit.send(());
                }))?;
        // A thread-local destructor can block even after the worker
        // returned. Only join proves that the thread is gone.
        let tail = runtime.spawn(async move {
            let _ = done.await;
            tokio::task::spawn_blocking(move || thread.join().expect("folder thread"))
                .await
                .expect("folder join");
        });
        Ok(Self {
            queue,
            stop,
            report,
            tail,
        })
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.report.borrow().clone()
    }

    pub fn submit(&self, conn: u64, ticket: Ticket, request: Request) -> Result<(), Ticket> {
        self.queue
            .try_send(Task {
                conn,
                ticket,
                request,
            })
            .map_err(|err| match err {
                mpsc::TrySendError::Full(task) | mpsc::TrySendError::Disconnected(task) => {
                    task.ticket
                }
            })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub fn finish(self) -> Tail {
        self.stop();
        // Dropping the sender wakes a worker waiting for a command.
        self.tail
    }
}
