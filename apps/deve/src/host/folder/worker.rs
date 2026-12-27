use super::{
    super::engine::{HostClock, Job},
    Request,
    link::{Answer, Snapshot, Task},
    review,
    watcher::Watch,
};
use deve_core::folder::{self, Clock, Connection, Directory, Progress, Run};
use deve_model::{
    code::Code,
    wire::{Empty, Error, ErrorCode, Reply},
};
use deve_protocol::server::Ticket;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

pub(super) struct Mailbox {
    pub state: watch::Sender<Arc<Snapshot>>,
    pub rx: mpsc::Receiver<Task>,
    pub engine: mpsc::Sender<Job>,
}

pub(super) struct Worker {
    writer: Connection,
    store: PathBuf,
    clock: HostClock,
    stop: Arc<AtomicBool>,
    mailbox: Mailbox,
    started: Instant,
    review: review::Review,
    scans: Vec<(u64, Ticket)>,
    #[cfg(feature = "testkit")]
    hooks: Arc<dyn super::super::Hooks>,
}

type Done<T> = Result<T, folder::Error>;

impl Worker {
    pub fn new(
        writer: Connection,
        store: PathBuf,
        clock: HostClock,
        stop: Arc<AtomicBool>,
        mailbox: Mailbox,
        #[cfg(feature = "testkit")] hooks: Arc<dyn super::super::Hooks>,
    ) -> Self {
        Self {
            writer,
            store,
            clock,
            stop,
            mailbox,
            started: Instant::now(),
            review: Default::default(),
            scans: Vec::new(),
            #[cfg(feature = "testkit")]
            hooks,
        }
    }

    fn now(&self) -> Clock {
        let now = self.started.elapsed().as_millis() as u64;
        #[cfg(feature = "testkit")]
        let now = self.hooks.folder_clock(now);
        Clock {
            now,
            wall: (self.clock)(),
        }
    }

    fn send(&self, conn: u64, ticket: Ticket, answer: Answer) {
        let _ = self
            .mailbox
            .engine
            .send(Job::FolderReply(conn, ticket, Box::new(answer)));
    }

    fn reply(&self, conn: u64, ticket: Ticket, result: Done<Reply<'static>>) {
        match result {
            Err(folder::Error::Store(e)) if !e.is_folder_error() => {
                let _ = self.mailbox.engine.send(Job::FolderFailed(e));
            }
            result => self.send(conn, ticket, result.map_err(|e| super::refusal(e.code()))),
        }
    }

    fn ready(&mut self, fault: Option<Code>) {
        for (id, ticket) in std::mem::take(&mut self.scans) {
            let answer = match fault {
                Some(code) => Err(super::refusal(code)),
                None => Ok(Reply::FolderScan(Empty {})),
            };
            self.send(id, ticket, answer);
        }
    }

    fn update(
        &self,
        code: Option<Code>,
        watcher: bool,
        scanning: bool,
        progress: Option<Progress>,
    ) {
        let previous = self.mailbox.state.borrow().clone();
        let code = code.and_then(|c| ErrorCode::from_name(c.name()));
        let since = if previous.code == code && previous.scanning == scanning {
            previous.since
        } else {
            (self.clock)()
        };
        self.mailbox.state.send_replace(Arc::new(Snapshot {
            scanning,
            since,
            watcher,
            code,
            progress: progress.map_or_else(|| previous.progress.clone(), Arc::new),
        }));
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn run(&mut self) {
        while !self.stopped() {
            let fault = match self.open() {
                Ok(Some(Task {
                    conn,
                    ticket,
                    request: Request::Move(request),
                })) => {
                    let result =
                        Directory::moved(&mut self.writer, request.path.0, std::thread::sleep)
                            .map(|()| Reply::FolderMove(Empty {}));
                    self.reply(conn, ticket, result);
                    continue;
                }
                Ok(_) => return,
                Err(folder::Error::Store(e)) if !e.is_folder_error() => {
                    let _ = self.mailbox.engine.send(Job::FolderFailed(e));
                    return;
                }
                Err(error) => error.code(),
            };
            self.update(Some(fault), false, false, None);
            self.ready(Some(fault));
            // Library commands still work while detached or waiting for
            // another process to release the folder.
            let task = if fault == Code::NoFolder {
                self.mailbox.rx.recv_timeout(Duration::from_millis(500))
            } else {
                self.mailbox.rx.recv_timeout(Duration::from_secs(1))
            };
            match task {
                Ok(Task {
                    conn,
                    ticket,
                    request,
                }) => {
                    let result = match request {
                        Request::Move(request) => {
                            Directory::moved(&mut self.writer, request.path.0, std::thread::sleep)
                                .map(|()| Reply::FolderMove(Empty {}))
                        }
                        Request::Scan(_) | Request::Resume(_) | Request::Restore(_) => {
                            Err(folder::Error::Code(fault))
                        }
                        request => self.review.run(conn, &mut self.writer, None, request),
                    };
                    self.reply(conn, ticket, result);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn open(&mut self) -> Done<Option<Task>> {
        let dir = Directory::current(&mut self.writer, self.stop.clone())?;
        let mut run = dir.start(&mut self.writer, std::thread::sleep)?;
        let mut watch = None;
        let mut retry = 0;
        #[cfg(feature = "testkit")]
        let events = self.hooks.folder_events();
        #[cfg(not(feature = "testkit"))]
        let events = Ok::<bool, std::io::Error>(true);
        while !self.stopped() {
            if matches!(events, Ok(true))
                && watch.as_ref().is_some_and(|w: &Watch| !w.drain(&mut run))
            {
                watch = None;
                retry = self.now().now.saturating_add(30_000);
            }
            let time = self.now();
            if run.due(&self.writer, time) {
                if watch.is_none() && time.now >= retry && matches!(events, Ok(true)) {
                    watch = Watch::start(run.root()).ok();
                    retry = time.now.saturating_add(30_000);
                }
                let watching = watch.is_some() || matches!(events, Ok(false));
                self.update(None, watching, true, None);
                let outcome = run.scan(&mut self.writer, &self.store, time, watching);
                let fault = match outcome {
                    Err(folder::Error::Store(e)) if !e.is_folder_error() => return Err(e.into()),
                    Err(e) => Some(e.code()),
                    Ok(()) => None,
                };
                let progress = run.progress();
                self.update(
                    fault.or_else(|| (!watching).then_some(Code::WatcherFailed)),
                    watching,
                    false,
                    Some(progress),
                );
                if fault.is_some() || !run.pending() {
                    self.ready(fault);
                }
                #[cfg(feature = "testkit")]
                self.hooks.folder_scan(time.now);
            }
            match self.mailbox.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(task) if matches!(&task.request, Request::Move(_)) => return Ok(Some(task)),
                Ok(task) => self.command(&mut run, task),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(None)
    }

    fn command(
        &mut self,
        run: &mut Run<'_>,
        Task {
            conn,
            ticket,
            request,
        }: Task,
    ) {
        let result = match request {
            Request::Scan(scan) => {
                if self.scans.len() >= 32 {
                    self.send(conn, ticket, Err(Error::FolderIo(Empty {})));
                } else {
                    self.scans.push((conn, ticket));
                    run.request(scan.full);
                }
                return;
            }
            Request::Resume(item) => run
                .answer(&mut self.writer, item.doc, false)
                .map(|()| Reply::FolderResume(Empty {})),
            Request::Restore(item) => run
                .answer(&mut self.writer, item.doc, true)
                .map(|()| Reply::FolderRestore(Empty {})),
            request => self.review.run(conn, &mut self.writer, Some(run), request),
        };
        self.reply(conn, ticket, result);
    }
}
