//! The application owns the editor. Only its requests and complete host
//! events cross this boundary. Never hold a mailbox lock through a call,
//! a disk operation or the encoding of a command.
mod events;

use crate::{
    Address, ClientError, FileError, Files, Tree,
    disk::{Batch, Disk, Records},
    identity::{Ids, Point},
    submission::{Binding, Item, Orders, Submission},
    tree,
};
use deve_editor::{Access, Code, EditId, HostEvent, Kept, Request, Start};
use deve_model::{ActorId, BranchId, RepoId, SignerKey, wire::Bytes};
pub(crate) use events::{Activity, Inbox, Message, Queue, Queued, Waiter};
use std::{
    collections::BTreeSet,
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll, Waker},
};
use tokio::{
    sync::{Notify, Semaphore},
    time::Duration,
};

pub(crate) const WINDOWS: usize = 4;

/// Application handle for this repository. The driver can run on another
/// thread. Open the same address twice for two independent windows.
#[derive(Clone)]
pub struct Client(Arc<Hub>);

/// The single owner of a repository connection. Run once, on a runtime
/// with a clock, using the application's host connector.
pub struct Driver {
    pub(crate) hub: Arc<Hub>,
    pub(crate) records: Records,
}

/// Open a repository connection and its driver. The private directory
/// can also be used for offline recovery through [Files].
pub fn client(repo: RepoId, store: Bytes, files: Files) -> Result<(Client, Driver), FileError> {
    let records = Records::open(files.clone())?;
    let hub = Arc::new(Hub {
        repo,
        store,
        files,
        lobby: Mutex::default(),
        commands: OnceLock::new(),
        orders: Mutex::default(),
        places: Arc::new(Semaphore::new(WINDOWS)),
        wake: Arc::new(Notify::new()),
        interrupt: Notify::new(),
        clicks: AtomicU64::new(0),
        shutdown: AtomicBool::new(false),
    });
    Ok((Client(hub.clone()), Driver { hub, records }))
}

pub(crate) struct Hub {
    pub repo: RepoId,
    pub store: Bytes,
    files: Files,
    lobby: Mutex<Lobby>,
    pub commands: OnceLock<tree::Commands>,
    pub orders: Mutex<Orders>,
    places: Arc<Semaphore>,
    pub wake: Arc<Notify>,
    pub interrupt: Notify,
    clicks: AtomicU64,
    shutdown: AtomicBool,
}

#[derive(Default)]
struct Lobby {
    next: u64,
    live: Vec<Arc<Port>>,
    tree: Option<Arc<tree::Port>>,
    ended: Option<Code>,
}

impl Hub {
    pub fn tree(&self) -> Option<Arc<tree::Port>> {
        self.lobby.lock().unwrap().tree.clone()
    }

    pub fn retire_tree(&self, id: u64) {
        self.lobby
            .lock()
            .unwrap()
            .tree
            .take_if(|tree| tree.id == id);
    }

    pub fn live(&self) -> Vec<Arc<Port>> {
        self.lobby.lock().unwrap().live.clone()
    }

    pub fn ending(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }

    pub fn clicks(&self) -> u64 {
        self.clicks.load(Ordering::Acquire)
    }

    pub fn end(&self, why: Code) {
        let mut lobby = self.lobby.lock().unwrap();
        lobby.ended.get_or_insert_with(|| why.clone());
        if let Some(tree) = &lobby.tree {
            tree.end(why.clone());
        }
        for p in &lobby.live {
            p.end(why.clone());
        }
    }

    pub async fn drained(&self) {
        let _all = self.places.acquire_many(WINDOWS as u32).await;
    }
}

impl Client {
    fn reserve(&self, lobby: &Lobby) -> Result<tokio::sync::OwnedSemaphorePermit, ClientError> {
        let hub = &self.0;
        if let Some(code) = &lobby.ended {
            return Err(ClientError::Closed(code.clone()));
        }
        if hub.ending() || lobby.live.len() + usize::from(lobby.tree.is_some()) >= WINDOWS {
            return Err(ClientError::Limit);
        }
        let place = hub
            .places
            .clone()
            .try_acquire_owned()
            .map_err(|_| ClientError::Limit)?;
        Ok(place)
    }

    /// Open the one repository tree. It spends one of the four stream
    /// places until close or drop. Take events starting with opening.
    pub fn tree(&self, branch: BranchId) -> Result<Tree, ClientError> {
        let hub = &self.0;
        let mut lobby = hub.lobby.lock().unwrap();
        let place = self.reserve(&lobby)?;
        if lobby.tree.is_some() {
            return Err(ClientError::Limit);
        }
        // Creation is serialized by the lobby, with no file I/O here.
        if hub.commands.get().is_none() {
            let commands = tree::Commands::start(&hub.files, hub.repo, hub.wake.clone())?;
            let _ = hub.commands.set(commands);
        }
        let port = tree::Port::new(lobby.next, branch);
        hub.commands.get().unwrap().attach(&port);
        lobby.next += 1;
        lobby.tree = Some(port.clone());
        drop(lobby);
        hub.wake.notify_one();
        Ok(Tree::new(hub.clone(), port, place))
    }

    /// Reserve a window. The disk claim and the first connection proceed
    /// independently. Use [Document::start] to receive the first version.
    /// Turning backups off keeps new text out of backups. Old files are still
    /// taken over. They cannot track what this editor puts back or discards,
    /// so a later opening offers those texts with a warning.
    pub fn open(&self, address: Address, backups: bool) -> Result<Document, ClientError> {
        let hub = &self.0;
        let mut lobby = hub.lobby.lock().unwrap();
        let place = self.reserve(&lobby)?;
        let ready = Arc::new(Notify::new());
        let shell = ready.clone();
        let driver = hub.wake.clone();
        let disk = Disk::open(hub.files.clone(), hub.repo, address, place, move || {
            shell.notify_one();
            driver.notify_one();
        })
        .map_err(FileError::Io)?;
        let id = lobby.next;
        lobby.next += 1;
        let port = Arc::new(Port {
            id,
            address,
            backups,
            disk,
            ready,
            inner: Mutex::new(Mail {
                opening: Some(Waiting::Host("Connecting".into())),
                starter: None,
                start: None,
                file_error: None,
                queue: Queue::default(),
                access: Access::Paused("Connecting".into()),
                peer: None,
                slow: false,
                activity: Activity::default(),
                current: None,
                resync: None,
                waiting: None,
                ended: None,
            }),
        });
        lobby.live.push(port.clone());
        drop(lobby);
        hub.wake.notify_one();
        Ok(Document {
            hub: hub.clone(),
            port,
            ids: Ids::default(),
            point: None,
            peer: None,
            access: None,
            committed: None,
            awaiting_snapshot: false,
            waiter: None,
            retired: false,
            ended: false,
        })
    }

    /// End a retry pause, or drop an overdue call. Repeated clicks cannot
    /// shorten the ten seconds after a user-initiated drop.
    pub fn try_now(&self) {
        for port in self.0.live() {
            port.disk.prompt();
        }
        if let Some(commands) = self.0.commands.get() {
            commands.try_now();
        }
        self.0.clicks.fetch_add(1, Ordering::Release);
        self.0.interrupt.notify_one();
        self.0.wake.notify_one();
    }

    /// End socket work. Windows still accept backups. Close or drop them
    /// before awaiting the driver, which drains their workers on shutdown.
    pub fn shutdown(&self) {
        self.0.shutdown.store(true, Ordering::Release);
        self.0.end("ClientShutdown".into());
        self.0.interrupt.notify_one();
        self.0.wake.notify_one();
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Peer {
    pub key: SignerKey,
    pub author: Option<ActorId>,
}

pub(crate) struct Port {
    pub id: u64,
    pub address: Address,
    pub backups: bool,
    pub disk: Arc<Disk>,
    ready: Arc<Notify>,
    inner: Mutex<Mail>,
}

/// The obstacle to delivering an opening's first snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Waiting {
    /// Connecting, retrying, or resolving an earlier request.
    Host(Code),
    /// Reading or taking durable ownership of earlier texts.
    Disk,
    /// Receiving the first document snapshot.
    Text,
}

struct Mail {
    opening: Option<Waiting>,
    starter: Option<Waker>,
    start: Option<(Start, Arc<Point>)>,
    file_error: Option<FileError>,
    queue: Queue<Message>,
    peer: Option<Peer>,
    access: Access,
    slow: bool,
    activity: Activity,
    current: Option<EditId>,
    resync: Option<Option<EditId>>,
    waiting: Option<Code>,
    ended: Option<Code>,
}

impl Port {
    fn update(&self, change: impl FnOnce(&mut Mail)) {
        let mut m = self.inner.lock().unwrap();
        if m.ended.is_none() {
            change(&mut m);
            let wake = if m.start.is_some() || m.file_error.is_some() || m.ended.is_some() {
                m.opening = None;
                m.starter.take()
            } else {
                None
            };
            drop(m);
            self.ready.notify_one();
            if let Some(w) = wake {
                w.wake();
            }
        }
    }

    // Disk notifications and queue activity are not changes of the
    // opening. Register and compare under the same lock as start.
    pub fn waiting(&self, reason: Waiting) {
        let mut m = self.inner.lock().unwrap();
        if m.opening.as_ref().is_some_and(|old| old != &reason) {
            m.opening = Some(reason);
            let wake = m.starter.take();
            drop(m);
            if let Some(w) = wake {
                w.wake();
            }
        }
    }

    pub fn access(&self, peer: Option<Peer>, access: Access) {
        let mut m = self.inner.lock().unwrap();
        let offline = peer.is_none();
        let peer = peer.or(m.peer);
        if m.access != access || m.peer != peer {
            m.access = access;
            m.peer = peer;
            self.ready.notify_one();
        }
        self.tick(&mut m);
        if offline
            && m.opening.is_some()
            && let Access::Paused(code) = &m.access
        {
            let code = code.clone();
            drop(m);
            self.waiting(Waiting::Host(code));
        }
    }

    pub fn slow(&self, slow: bool) {
        self.update(|m| {
            m.slow = slow;
            self.tick(m);
        });
    }

    /// Only the socket task reads the runtime clock. A slow call for
    /// another window also suspends this window's snapshot deadline.
    fn tick(&self, m: &mut Mail) {
        let paused = matches!(self.effective(m), Access::Paused(_));
        m.activity.tick(paused);
    }

    pub fn active(&self) -> (Duration, bool) {
        let mut m = self.inner.lock().unwrap();
        self.tick(&mut m);
        m.activity.elapsed()
    }

    pub fn ended(&self) -> bool {
        let m = self.inner.lock().unwrap();
        m.ended.is_some() || m.file_error.is_some()
    }

    pub fn start(&self, start: Start, point: Arc<Point>) {
        self.update(|m| m.start = Some((start, point)));
    }

    pub fn failed(&self, error: FileError) {
        self.update(|m| m.file_error = Some(error));
    }

    pub fn end(&self, code: Code) {
        self.update(|m| m.ended = Some(code));
    }

    pub fn full(&self) -> bool {
        self.inner.lock().unwrap().queue.full()
    }

    pub fn push(&self, msg: Message) {
        self.update(|m| m.queue.push(msg));
    }

    pub fn request(&self) -> Option<EditId> {
        self.inner.lock().unwrap().current
    }

    /// The shell can submit, then give up, before it sees a queued
    /// Closed. Remember its order even when no new command may leave.
    fn track(&self, edit: Option<EditId>) -> bool {
        let mut m = self.inner.lock().unwrap();
        m.current = edit;
        m.waiting = edit.map(|_| "ClientRequestsFull".into());
        m.ended.is_none()
    }

    pub fn resync(&self) -> Option<Option<EditId>> {
        self.inner.lock().unwrap().resync.take()
    }

    pub fn admitted(&self, edit: EditId) {
        self.update(|m| {
            if m.current == Some(edit) {
                m.waiting = None;
            }
        });
    }

    fn effective(&self, m: &Mail) -> Access {
        if m.slow {
            Access::Paused("SlowAnswer".into())
        } else if self.disk.status().failed.is_some() {
            Access::Paused("ClientIo".into())
        } else if let Some(code) = &m.waiting {
            Access::Paused(code.clone())
        } else {
            m.access.clone()
        }
    }
}

/// The shell's end of one opening. Hand over every request returned by
/// the editor before taking another event. Close with the editor's current
/// backup, even when its next timer is still in the future.
pub struct Document {
    hub: Arc<Hub>,
    port: Arc<Port>,
    ids: Ids,
    point: Option<Arc<Point>>,
    peer: Option<Peer>,
    access: Option<Access>,
    committed: Option<EditId>,
    awaiting_snapshot: bool,
    waiter: Waiter,
    retired: bool,
    ended: bool,
}

struct WakeOnDrop(Option<Waker>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        if let Some(waker) = self.0.take() {
            waker.wake();
        }
    }
}

impl Inbox for Document {
    type Event = HostEvent;
    fn take_event(&mut self) -> Option<HostEvent> {
        self.try_next()
    }
    fn waiter(&mut self) -> (&Arc<Notify>, &mut Waiter) {
        (&self.port.ready, &mut self.waiter)
    }
}

impl Document {
    /// After start, show these files to the user. Their contents could
    /// not be recovered. All inherited texts then carry a warning.
    pub fn unreadable_backups(&self) -> &[std::path::PathBuf] {
        self.port.disk.unreadable.get().map_or(&[], Vec::as_slice)
    }

    /// Wait for the first complete snapshot and durable takeover. A
    /// failed opening leaves the files available through [Files::saved].
    pub async fn start(&mut self) -> Result<Start, ClientError> {
        std::future::poll_fn(|cx| self.poll_start(cx)).await
    }

    /// None if start can return immediately, including an error.
    pub fn waiting(&self) -> Option<Waiting> {
        self.port.inner.lock().unwrap().opening.clone()
    }

    /// Like start, keeping only the latest waiter between calls.
    pub fn poll_start(&mut self, cx: &mut Context<'_>) -> Poll<Result<Start, ClientError>> {
        if self.point.is_some() || self.retired {
            return Poll::Ready(Err(ClientError::Order));
        }
        let mut m = self.port.inner.lock().unwrap();
        if let Some(e) = m.file_error.take() {
            m.ended = Some("ClientIo".into());
            return Poll::Ready(Err(e.into()));
        }
        if let Some(code) = &m.ended {
            return Poll::Ready(Err(ClientError::Closed(code.clone())));
        }
        if let Some((mut start, point)) = m.start.take() {
            start.access = self.port.effective(&m);
            start.backups = self.port.backups;
            self.point = Some(point);
            self.access = Some(start.access.clone());
            self.peer = m.peer;
            return Poll::Ready(Ok(start));
        }
        m.starter = Some(cx.waker().clone());
        Poll::Pending
    }

    /// Take one event without waiting. Access has only one slot. The
    /// editor's base changes here, never when the driver queues an event.
    pub fn try_next(&mut self) -> Option<HostEvent> {
        if self.retired || self.ended || self.point.is_none() {
            return None;
        }
        let mut m = self.port.inner.lock().unwrap();
        let access = self.port.effective(&m);
        if m.ended.is_none() && (self.access.as_ref() != Some(&access) || self.peer != m.peer) {
            self.peer = m.peer;
            self.access = Some(access.clone());
            return Some(HostEvent::Access(access));
        }
        while let Some(msg) = m.queue.pop() {
            self.hub.wake.notify_one();
            // Resync can race an answer already in the queue. The editor
            // ignores changes in the gap, so taking one cannot retire the
            // edit that the replacement snapshot still has to answer.
            if matches!(msg.event, HostEvent::Snapshot { .. }) {
                self.awaiting_snapshot = false;
            }
            let ignored = self.awaiting_snapshot && matches!(msg.event, HostEvent::Changed { .. });
            let Some(msg) = msg.for_edit(m.current.filter(|_| !ignored)) else {
                continue;
            };
            let answered = msg.answered();
            if let Some(point) = msg.point {
                self.point = Some(point);
            }
            if let Some((step, op)) = msg.undo {
                self.ids.answered(step, op);
            }
            if answered
                && matches!(
                    msg.event,
                    HostEvent::Snapshot { .. } | HostEvent::Changed { .. }
                )
            {
                self.committed = m.current;
            }
            if answered {
                m.current = None;
                m.waiting = None;
            }
            return Some(msg.event);
        }
        let code = m.ended.clone()?;
        self.ended = true;
        Some(HostEvent::Closed { code })
    }

    /// Poll without borrowing the document between calls. Pending keeps
    /// only the latest waker. A wake can also mean disk or access state
    /// changed, so poll again even when try_next found no queued message.
    pub fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<HostEvent>> {
        if self.point.is_none() || self.retired || self.ended {
            return Poll::Ready(None);
        }
        self.poll_event(cx)
    }

    /// Wait for the next event after start. None after the terminal event.
    pub async fn next(&mut self) -> Option<HostEvent> {
        std::future::poll_fn(|cx| self.poll_next(cx)).await
    }

    fn backup(&mut self, texts: Vec<Kept>) -> Result<u64, ClientError> {
        let key = self.peer.ok_or(ClientError::Order)?.key;
        let current = self.port.request();
        let keep: BTreeSet<_> = texts.iter().filter_map(|t| t.edit).collect();
        self.ids
            .retain(|id| current == Some(id) || keep.contains(&id));
        let batch = Batch::new(
            self.hub.repo,
            self.hub.store.clone(),
            self.port.address,
            key,
            texts,
            &mut self.ids,
        )
        .map_err(|_| ClientError::Random)?;
        Ok(self.port.disk.queue(batch))
    }

    /// Hand over one request in editor order, without waiting for the
    /// disk or socket. After [Client::shutdown] only enabled backups are
    /// accepted. Other requests return [ClientError::Order].
    ///
    /// If the host ended but the shell has not taken `Closed` yet, a valid
    /// submit can still return `Ok`. It is tracked for abandon but cannot
    /// leave. After taking `Closed`, submit returns [ClientError::Order].
    /// Enabled backups continue until retirement in either case.
    pub fn send(&mut self, request: Request) -> Result<(), ClientError> {
        if self.retired
            || self.point.is_none()
            || (self.hub.ending() && !matches!(request, Request::Backup(_)))
        {
            return Err(ClientError::Order);
        }
        match request {
            Request::Backup(texts) if self.port.backups => {
                self.backup(texts)?;
            }
            Request::Backup(_) => return Err(ClientError::Order),
            Request::Submit { edit, .. } => {
                if self.ended || self.port.request().is_some() {
                    return Err(ClientError::Order);
                }
                let Peer {
                    key,
                    author: Some(author),
                } = self.peer.ok_or(ClientError::Order)?
                else {
                    return Err(ClientError::Order);
                };
                // A gap can still ask about the last answer until the next submit.
                if let Some(old) = self.committed.take() {
                    self.ids.forget(old);
                }
                let work = Submission::new(
                    Binding { key, author },
                    self.hub.repo,
                    self.port.address,
                    self.point.as_ref().unwrap(),
                    request,
                    &mut self.ids,
                )?;
                // Only a later backup can ask for this ticket again.
                // The command itself keeps it through settlement.
                if !self.port.backups {
                    self.ids.forget(edit);
                }
                let disk = &self.port.disk;
                let item = Item {
                    owner: self.port.id,
                    disk: disk.clone(),
                    fence: disk.status().requested,
                    work,
                };
                if !self.port.track(Some(edit)) {
                    return Ok(());
                }
                let admitted = self.hub.orders.lock().unwrap().admit(item);
                match admitted {
                    Err(code) => self.port.update(|m| m.waiting = Some(code.name().into())),
                    Ok(false) => self.port.ready.notify_one(),
                    Ok(true) => self.port.admitted(edit),
                }
            }
            Request::Abandon { edit } => {
                if self.port.request() != Some(edit) {
                    return Err(ClientError::Order);
                }
                self.hub.orders.lock().unwrap().withdraw(self.port.id);
                self.port.track(None);
                self.port.ready.notify_one();
            }
            Request::Resync { edit } => {
                self.awaiting_snapshot = true;
                let mut m = self.port.inner.lock().unwrap();
                m.current = edit;
                m.resync = Some(edit);
            }
        }
        self.hub.wake.notify_one();
        Ok(())
    }

    /// Flush the last text, release its file and return the window slot.
    /// Pass an empty list when backups are disabled or before start.
    /// If the final text fails to reach disk, keep the editor open and retry
    /// after repair. A later digest rewrite is optional for recovery.
    pub async fn close(&mut self, texts: Vec<Kept>) -> Result<(), ClientError> {
        // Only close may wait on ready now. On error or cancellation
        // the shell must poll again, even if close consumed its wake.
        let mut shell = WakeOnDrop(
            self.waiter
                .take()
                .map(|(_, waker)| waker)
                .or_else(|| self.port.inner.lock().unwrap().starter.take()),
        );
        let writable = self.point.is_some() && self.port.backups && !self.retired;
        if !writable && !texts.is_empty() {
            return Err(ClientError::Order);
        }
        if !self.retired {
            if writable {
                let fence = self.backup(texts)?;
                loop {
                    let status = self.port.disk.status();
                    if status.durable >= fence {
                        break;
                    }
                    if status.attempted >= fence
                        && let Some(kind) = status.failed
                    {
                        return Err(FileError::Io(kind.into()).into());
                    }
                    if status.stopped {
                        return Err(FileError::Io(io::ErrorKind::BrokenPipe.into()).into());
                    }
                    self.port.ready.notified().await;
                }
            }
            self.retire();
        }
        shell.0 = None;
        loop {
            let status = self.port.disk.status();
            if status.stopped {
                // After the close fence only a digest can change. A failed
                // takeover before start has no durable generation at all.
                if status.durable == 0
                    && let Some(kind) = status.failed
                {
                    return Err(FileError::Io(kind.into()).into());
                }
                return Ok(());
            }
            self.port.ready.notified().await;
        }
    }

    fn retire(&mut self) {
        if !self.retired {
            self.retired = true;
            self.hub
                .lobby
                .lock()
                .unwrap()
                .live
                .retain(|p| p.id != self.port.id);
            self.hub.orders.lock().unwrap().withdraw(self.port.id);
            self.port.end("ClientClosed".into());
            self.port.disk.stop();
            self.hub.wake.notify_one();
        }
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        self.retire();
    }
}

#[cfg(test)]
pub(crate) mod tests;
