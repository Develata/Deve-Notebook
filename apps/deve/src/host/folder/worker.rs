use super::{
    super::engine::{HostClock, Route, Work},
    Request,
    link::{Answer, Snapshot, Task},
    review,
    watcher::Watch,
};
use deve_core::folder::{self, Clock, Connection, Directory, Progress, Run};
use deve_model::{
    code::Code,
    wire::{Empty, Error, ErrorCode, FolderAttachment, FolderDetached, FolderScanResult, Reply},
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
    pub engine: Route,
}

impl Mailbox {
    // Hand back the single connection before retiring. Pending work
    // (including unread blocks of a review) keeps this worker alive.
    fn idle(
        &self,
        writer: Connection,
        reader: Option<u64>,
        stop: &AtomicBool,
    ) -> Option<Connection> {
        let (resume, decision) = mpsc::channel();
        self.engine
            .send(Work::FolderIdle {
                writer: Box::new(writer),
                resume,
                reader,
            })
            .ok()?;
        while !stop.load(Ordering::Acquire) {
            match decision.recv_timeout(Duration::from_millis(100)) {
                Ok(writer) => return Some(writer),
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        None
    }
}

pub(super) struct Worker {
    writer: Connection,
    store: PathBuf,
    clock: HostClock,
    stop: Arc<AtomicBool>,
    mailbox: Mailbox,
    started: Instant,
    review: review::Review,
    scans: Vec<(u64, Ticket, u64)>,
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
            .send(Work::FolderReply(conn, ticket, Box::new(answer)));
    }

    fn reply(&self, conn: u64, ticket: Ticket, result: Done<Reply<'static>>) {
        match result {
            Err(folder::Error::Store(e)) if !e.is_folder_error() => {
                let _ = self.mailbox.engine.send(Work::FolderFailed(e));
            }
            result => self.send(conn, ticket, result.map_err(super::describe)),
        }
    }

    fn ready(&mut self, fault: Option<&Error<'static>>) {
        for (id, ticket, candidates) in std::mem::take(&mut self.scans) {
            let answer = match fault {
                Some(error) => Err(error.clone()),
                None => Ok(Reply::FolderScan(FolderScanResult { candidates })),
            };
            self.send(id, ticket, answer);
        }
    }

    fn update(
        &self,
        fault: Option<&folder::Error>,
        watcher: bool,
        scanning: bool,
        progress: Option<Progress>,
    ) {
        let previous = self.mailbox.state.borrow().clone();
        let code = fault.and_then(|e| ErrorCode::from_name(e.code().name()));
        let deveignore_line = match fault {
            Some(folder::Error::Ignore { line, .. }) => Some(*line),
            _ => None,
        };
        let system = match fault {
            Some(folder::Error::Io(e)) => e.raw_os_error().map(|n| n as u32),
            _ => None,
        };
        let since = if previous.code == code
            && previous.system == system
            && previous.deveignore_line == deveignore_line
            && previous.scanning == scanning
        {
            previous.since
        } else {
            (self.clock)()
        };
        self.mailbox.state.send_replace(Arc::new(Snapshot {
            scanning,
            since,
            watcher,
            code,
            deveignore_line,
            system,
            progress: progress.map_or_else(|| previous.progress.clone(), Arc::new),
        }));
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn run(mut self) {
        let mut attach = None;
        while !self.stopped() {
            let open = match attach.take() {
                Some(task) => self.attach(task),
                None => self.open(),
            };
            let (task, fault) = match open {
                Ok(Some(task)) => (task, None),
                Ok(None) => return,
                Err(folder::Error::Store(e)) if !e.is_folder_error() => {
                    let _ = self.mailbox.engine.send(Work::FolderFailed(e));
                    return;
                }
                Err(error) => {
                    let fault = error.code();
                    self.update(Some(&error), false, false, None);
                    self.ready(Some(&super::describe(error)));
                    if fault == Code::NoFolder {
                        let Some(writer) =
                            self.mailbox
                                .idle(self.writer, self.review.reader(), &self.stop)
                        else {
                            return;
                        };
                        self.writer = writer;
                    }
                    // A busy lock can be released. A reader partway
                    // through a detached export can disconnect.
                    match self.mailbox.rx.recv_timeout(Duration::from_secs(1)) {
                        Ok(task) => (task, Some(fault)),
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    }
                }
            };
            let Task {
                conn,
                ticket,
                request,
            } = task;
            let result = match request {
                Request::Attach(_) if fault == Some(Code::NoFolder) => {
                    attach = Some(Task {
                        conn,
                        ticket,
                        request,
                    });
                    continue;
                }
                Request::Attach(_) => Err(folder::Error::Code(
                    fault.unwrap_or(Code::FolderAlreadyAttached),
                )),
                Request::Detach => {
                    let id = Directory::detach(&mut self.writer);
                    if id.is_ok() {
                        let stopped = folder::Error::Code(Code::NoFolder);
                        self.ready(Some(&super::refusal(Code::NoFolder)));
                        self.update(Some(&stopped), false, false, Some(Progress::default()));
                    }
                    id.map(|id| Reply::FolderDetach(FolderDetached { id }))
                }
                Request::Move(request) => {
                    Directory::moved(&mut self.writer, request.path.0, std::thread::sleep)
                        .map(|()| Reply::FolderMove(Empty {}))
                }
                Request::Scan(_) | Request::Resume(_) | Request::Restore(_) => {
                    Err(folder::Error::Code(fault.unwrap_or(Code::NoFolder)))
                }
                request => self.review.run(conn, &mut self.writer, None, request),
            };
            self.reply(conn, ticket, result);
        }
    }

    fn attach(&mut self, task: Task) -> Done<Option<Task>> {
        let Task {
            conn,
            ticket,
            request: Request::Attach(request),
        } = task
        else {
            unreachable!("only a new binding opens a different directory")
        };
        self.update(None, false, true, Some(Progress::default()));
        let disk = match Directory::open(&request.path.0, self.stop.clone()) {
            Ok(dir) => dir,
            Err(e) => {
                self.reply(conn, ticket, Err(e));
                return self.open();
            }
        };
        let attempt = disk.attach(
            &mut self.writer,
            request.yes,
            request.expected,
            std::thread::sleep,
        );
        let (preview, run) = match attempt {
            Ok(binding) => binding,
            Err(e) => {
                self.reply(conn, ticket, Err(e));
                return self.open();
            }
        };
        self.reply(
            conn,
            ticket,
            Ok(Reply::FolderAttach(FolderAttachment {
                id: run.as_ref().map(Run::id),
                incoming: preview.incoming,
                outgoing: preview.outgoing,
                equal: preview.equal,
                blocked: preview.blocked,
                missing: preview.missing,
                identity: preview.identity,
                stamp: preview.stamp,
            })),
        );
        match run {
            Some(run) => self.work(run),
            None => self.open(),
        }
    }

    fn open(&mut self) -> Done<Option<Task>> {
        let dir = Directory::current(&mut self.writer, self.stop.clone())?;
        let run = dir.start(&mut self.writer, std::thread::sleep)?;
        self.work(run)
    }

    fn work(&mut self, mut run: Run<'_>) -> Done<Option<Task>> {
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
            #[cfg(feature = "testkit")]
            if self.hooks.folder_overflow() {
                Watch::lost_batch(&mut run);
            }
            if run.due(&self.writer, time) {
                if watch.is_none() && time.now >= retry && matches!(events, Ok(true)) {
                    watch = Watch::start(run.root()).ok();
                    retry = time.now.saturating_add(30_000);
                }
                let watching = watch.is_some() || matches!(events, Ok(false));
                self.update(run.warning(), watching, true, None);
                let outcome = run.scan(&mut self.writer, &self.store, time, watching);
                // Requests can join on different passes and survive a folder move.
                for (_, _, count) in &mut self.scans {
                    *count += run.candidates_created();
                }
                let fault = match outcome {
                    Err(folder::Error::Store(e)) if !e.is_folder_error() => return Err(e.into()),
                    Err(e) => Some(e),
                    Ok(()) => None,
                };
                let progress = run.progress();
                let warning = folder::Error::Code(Code::WatcherFailed);
                self.update(
                    fault
                        .as_ref()
                        .or(run.warning())
                        .or_else(|| (!watching).then_some(&warning)),
                    watching,
                    false,
                    Some(progress),
                );
                // Before the answer: whoever has it has also heard of the scan.
                #[cfg(feature = "testkit")]
                self.hooks.folder_scan(time.now);
                if fault.is_some() || !run.pending() {
                    self.ready(fault.map(super::describe).as_ref());
                }
            }
            match self.mailbox.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(task) if matches!(&task.request, Request::Move(_) | Request::Detach) => {
                    return Ok(Some(task));
                }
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
            Request::Attach(_) => Err(folder::Error::Code(Code::FolderAlreadyAttached)),
            Request::Scan(scan) => {
                if self.scans.len() >= 32 {
                    self.send(conn, ticket, Err(super::refusal(Code::FolderIo)));
                } else {
                    self.scans.push((conn, ticket, 0));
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
