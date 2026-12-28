//! A local order for publication, giving up, recording ends and their
//! display acknowledgements. The worker owns all I/O. No socket future
//! holds the state lock, even during a send.
mod jobs;

use super::{Port, Route, TreeEntry, TreeEvent, TreeState};
use crate::policy::Pause;
use crate::{FileError, Files, identity::Point, submission::Frozen};
use deve_editor::Code;
use deve_model::{
    ActorId, IntentId, NodeId, RepoId, SignerKey,
    wire::{Bytes, RequestId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    sync::{Arc, Mutex, Weak, mpsc},
    thread,
};
use tokio::sync::{Notify, oneshot, watch};
use tokio::time::Instant;

const MAX_OPEN: usize = 64;
type Loaded = oneshot::Receiver<io::Result<Frozen>>;

pub(super) struct New {
    pub row: TreeEntry,
    pub intent: IntentId,
    pub point: Arc<Point>,
}

enum Job {
    Inventory,
    TryNow,
    Give(Box<New>, u64),
    Change(RequestId, TreeState),
    Shown(RequestId),
    Load(RequestId, oneshot::Sender<io::Result<Frozen>>),
    Flush(oneshot::Sender<io::Result<()>>),
}

pub(crate) struct Commands {
    state: Arc<Mutex<Book>>,
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    stopped: watch::Receiver<()>,
}

// The socket owner's generation in which this state was requested.
// None means recovered from disk. A new hello forgets all earlier sends.
struct Slot {
    row: TreeEntry,
    generation: Option<u64>,
    question: Option<Question>,
    changing: Option<Pending>,
    waiting: Option<Code>,
    presented: bool,
    unreadable: Option<PathBuf>,
    // The row is always the last durable one, even if the name on
    // disk has already changed. A late answer may need the new bytes.
    error: Option<io::ErrorKind>,
    applied: Option<Applied>,
}

// A transient status error is not permission to send. Keep its timer
// with this question while other rows get their first turn.
struct Question {
    at: Instant,
    delay: Pause,
    first: bool,
}

// Only an abandon may have a second write queued behind it, the
// matched answer already in flight. Keep the last write until it lands.
enum Pending {
    Abandon,
    Other,
}

enum Applied {
    Change(TreeState),
    Shown,
}

fn failed(id: RequestId, uncertain: bool) -> TreeEvent {
    TreeEvent::Failed {
        id: Some(id),
        code: if uncertain {
            "ClientPublicationUncertain"
        } else {
            "ClientIo"
        }
        .into(),
    }
}

impl Slot {
    fn completed(&mut self, state: &TreeState) {
        if *state != TreeState::Abandoned || matches!(self.changing, Some(Pending::Abandon)) {
            self.changing = None;
        }
    }

    fn blocked(&self) -> bool {
        self.error.is_some() || self.unreadable.is_some()
    }

    fn on_disk(&self) -> TreeEntry {
        let mut row = self.row.clone();
        if let Some(Applied::Change(state)) = &self.applied {
            row.state = state.clone();
        }
        row
    }

    fn event(&self) -> TreeEvent {
        let entry = Box::new(self.row.clone());
        match self.row.state {
            TreeState::Abandoned => TreeEvent::Abandoned(entry),
            TreeState::Open | TreeState::Held(_) => TreeEvent::Given(entry),
            _ => TreeEvent::Ended(entry),
        }
    }

    fn open(&self) -> bool {
        matches!(self.row.state, TreeState::Open | TreeState::Held(_))
    }
}

#[derive(Default)]
struct Book {
    port: Weak<Port>,
    generation: u64,
    loaded: bool,
    unbound: BTreeSet<ActorId>,
    reconnect: bool,
    prompting_disk: bool,
    last: u64,
    pending: BTreeMap<RequestId, (Option<NodeId>, u64)>,
    slots: BTreeMap<RequestId, Slot>,
    // Old unseen ends have no cost on the socket's hot path.
    active: BTreeSet<(u64, RequestId)>,
    unreadable: Vec<PathBuf>,
    inventory_error: Option<io::ErrorKind>,
    publication_error: Option<io::ErrorKind>,
}

// Queue in publication order under the lock, but never invoke a shell
// waker under it. A synchronous waker may immediately act on the event.
fn wake_notices(state: &Mutex<Book>) {
    let port = state.lock().unwrap().port.upgrade();
    if let Some(port) = port {
        port.wake_notices();
    }
}

impl Book {
    fn recovering_publications(&self) -> bool {
        !self.loaded
            || self
                .pending
                .values()
                .any(|(_, generation)| *generation != self.generation)
            || self.active.iter().any(|(_, id)| {
                let s = &self.slots[id];
                matches!(s.changing, Some(Pending::Abandon))
                    && s.generation != Some(self.generation)
            })
    }

    fn flush_error(&mut self) -> Option<io::ErrorKind> {
        // A refused first publication has no slot to retry. Report it
        // at the next fence unless a new publication already succeeded.
        self.publication_error
            .take()
            .or(self.inventory_error)
            .or_else(|| self.slots.values().find_map(|s| s.error))
    }

    fn tell(&self, event: TreeEvent) {
        if let Some(port) = self.port.upgrade() {
            port.notice(event);
        }
    }

    fn insert(&mut self, row: TreeEntry, generation: Option<u64>) {
        self.last = self.last.max(row.seq);
        if row.state == TreeState::ShownUnknown {
            return;
        }
        if !row.state.is_end() {
            self.active.insert((row.seq, row.id));
        }
        let id = row.id;
        let waiting = (row.state == TreeState::Open && self.unbound.contains(&row.author))
            .then(|| Code::from("AuthorNotBound"));
        let slot = Slot {
            row,
            generation,
            question: None,
            changing: None,
            waiting,
            presented: false,
            unreadable: None,
            error: None,
            applied: None,
        };
        self.tell(slot.event());
        if let Some(code) = slot.waiting.clone() {
            self.tell(TreeEvent::Waiting { id, code });
        }
        self.slots.insert(id, slot);
    }
}

pub(crate) enum Due {
    Loading,
    Paused(Instant),
    Ready(Box<TreeEntry>, Route),
    Idle,
}

impl Commands {
    pub fn start(files: &Files, repo: RepoId, wake: Arc<Notify>) -> Result<Self, FileError> {
        let store = files.claim_commands(repo)?;
        let state = Arc::new(Mutex::new(Book::default()));
        let shared = state.clone();
        let (send, jobs) = mpsc::channel();
        let (done, stopped) = watch::channel(());
        thread::Builder::new()
            .name("deve-tree".into())
            .spawn(move || {
                jobs::run(store, shared, wake, jobs);
                drop(done);
            })?;
        Ok(Self {
            state,
            jobs: Mutex::new(Some(send)),
            stopped,
        })
    }

    pub fn attach(&self, port: &Arc<Port>) {
        let mut book = self.state.lock().unwrap();
        book.port = Arc::downgrade(port);
        let mut rows: Vec<_> = book.slots.values_mut().collect();
        rows.sort_by_key(|s| s.row.seq);
        for s in rows {
            s.presented = false;
            port.notice(s.event());
            if s.blocked() {
                port.notice(failed(s.row.id, s.applied.is_some()));
            }
            if let Some(path) = &s.unreadable {
                port.notice(TreeEvent::Unreadable(path.clone()));
            }
            if let Some(code) = s.waiting.clone() {
                port.notice(TreeEvent::Waiting { id: s.row.id, code });
            }
        }
        for path in &book.unreadable {
            port.notice(TreeEvent::Unreadable(path.clone()));
        }
        if book.inventory_error.is_some() {
            port.notice(TreeEvent::Failed {
                id: None,
                code: "ClientIo".into(),
            });
        }
    }

    fn post(&self, job: Job) -> Result<(), Code> {
        self.jobs
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(|| Code::from("ClientClosed"))?
            .send(job)
            .map_err(|_| "ClientIo".into())
    }

    pub(super) fn give(&self, mut new: New) -> Result<RequestId, Code> {
        let mut book = self.state.lock().unwrap();
        if !book.loaded {
            return Err("ClientIo".into());
        }
        let mut count = book.pending.len();
        let target = new.row.command.target();
        let mut duplicate = target.is_some() && book.pending.values().any(|(n, _)| *n == target);
        for (_, id) in &book.active {
            let slot = &book.slots[id];
            if slot.open() {
                count += 1;
                duplicate |= target.is_some() && slot.row.command.target() == target;
            }
        }
        if duplicate {
            return Err("ClientCommandPending".into());
        }
        if count >= MAX_OPEN {
            return Err("ClientCommandLimit".into());
        }
        let id = new.row.id;
        if book.pending.contains_key(&id) || book.slots.contains_key(&id) {
            return Err("ClientRandom".into());
        }
        new.row.seq = book
            .last
            .checked_add(1)
            .ok_or_else(|| Code::from("ClientCommandLimit"))?;
        let generation = book.generation;
        self.post(Job::Give(Box::new(new), generation))?;
        book.last += 1;
        book.pending.insert(id, (target, generation));
        Ok(id)
    }

    pub(super) fn abandon(&self, id: RequestId) -> Result<(), Code> {
        let mut book = self.state.lock().unwrap();
        let generation = book.generation;
        let Some(slot) = book.slots.get_mut(&id) else {
            return Err("ClientRequestOrder".into());
        };
        if !slot.open() || slot.changing.is_some() {
            return Err("ClientRequestOrder".into());
        }
        // Block new sends immediately. Release the row only after the
        // worker has made the new state durable.
        self.post(Job::Change(id, TreeState::Abandoned))?;
        slot.changing = Some(Pending::Abandon);
        slot.generation = Some(generation);
        slot.question = None;
        Ok(())
    }

    pub(super) fn presented(&self, id: RequestId) {
        if let Some(slot) = self.state.lock().unwrap().slots.get_mut(&id) {
            slot.presented = true;
        }
    }

    pub(super) fn shown(&self, id: RequestId) -> Result<(), Code> {
        let mut book = self.state.lock().unwrap();
        let Some(slot) = book.slots.get_mut(&id) else {
            return Err("ClientRequestOrder".into());
        };
        if !slot.presented || !slot.row.state.is_end() || slot.changing.is_some() {
            return Err("ClientRequestOrder".into());
        }
        self.post(Job::Shown(id))?;
        slot.changing = Some(Pending::Other);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn unlocked(&self) -> bool {
        self.state.try_lock().is_ok()
    }

    pub fn connected(&self) {
        let mut book = self.state.lock().unwrap();
        book.generation += 1;
        book.unbound.clear();
        book.reconnect = false;
        let Book { active, slots, .. } = &mut *book;
        for (_, id) in active.iter() {
            let slot = slots.get_mut(id).unwrap();
            slot.waiting = None;
            slot.question = None;
        }
    }

    // A session keeps its author. Let other authors and status
    // questions keep their turns, including after an explicit refusal.
    pub fn unbound(&self, author: ActorId) {
        let mut book = self.state.lock().unwrap();
        if !book.unbound.insert(author) {
            return;
        }
        let Book {
            slots,
            active,
            port,
            ..
        } = &mut *book;
        let port = port.upgrade();
        for &(_, id) in active.iter() {
            let s = slots.get_mut(&id).unwrap();
            if s.row.author == author
                && s.row.state == TreeState::Open
                && !s.blocked()
                && s.changing.is_none()
            {
                let code = Code::from("AuthorNotBound");
                s.waiting = Some(code.clone());
                if let Some(p) = &port {
                    p.notice(TreeEvent::Waiting { id, code });
                }
            }
        }
        drop(book);
        if let Some(p) = port {
            p.wake_notices();
        }
    }

    // Wake local work and an idle driver even with no stream. The
    // author restriction itself lasts until a new hello.
    pub fn try_now(&self) {
        let mut book = self.state.lock().unwrap();
        book.reconnect = !book.unbound.is_empty();
        if !book.prompting_disk {
            book.prompting_disk = self.post(Job::TryNow).is_ok();
        }
    }

    pub fn prompt_questions(&self) {
        let mut book = self.state.lock().unwrap();
        let Book { active, slots, .. } = &mut *book;
        let now = Instant::now();
        for (_, id) in active.iter() {
            if let Some(q) = &mut slots.get_mut(id).unwrap().question {
                q.at = now;
                q.first = false;
            }
        }
    }

    pub fn needs_author(&self) -> bool {
        let book = self.state.lock().unwrap();
        book.active.iter().any(|(_, id)| {
            let s = &book.slots[id];
            s.row.state == TreeState::Open
                && !s.blocked()
                && s.changing.is_none()
                && book.unbound.contains(&s.row.author)
        })
    }

    pub fn busy(&self) -> bool {
        let book = self.state.lock().unwrap();
        !book.pending.is_empty()
            || !book.loaded
            || book.active.iter().any(|(_, id)| {
                let s = &book.slots[id];
                !s.blocked()
                    && (s.changing.is_some()
                        || s.row.state == TreeState::Abandoned
                            && s.generation != Some(book.generation)
                        || s.row.state == TreeState::Open
                            && (book.reconnect || !book.unbound.contains(&s.row.author)))
            })
    }

    pub fn first(&self, peer: SignerKey, store: &Bytes) -> Due {
        let book = self.state.lock().unwrap();
        if book.recovering_publications() {
            return Due::Loading;
        }
        let mut send = None;
        let mut next = None;
        for (_, id) in &book.active {
            let slot = &book.slots[id];
            if slot.blocked() || slot.changing.is_some() {
                continue;
            }
            let Some(route) = slot
                .row
                .route(peer, store, slot.generation != Some(book.generation))
            else {
                continue;
            };
            match route {
                Route::Send => {
                    if !book.unbound.contains(&slot.row.author) {
                        send.get_or_insert(&slot.row);
                    }
                }
                Route::Status if let Some(retry) = &slot.question => {
                    if next.is_none_or(|(at, _)| retry.at < at) {
                        next = Some((retry.at, &slot.row));
                    }
                }
                _ => return Due::Ready(Box::new(slot.row.clone()), route),
            }
        }
        if let Some((at, row)) = next {
            return if at > Instant::now() {
                Due::Paused(at)
            } else {
                Due::Ready(Box::new(row.clone()), Route::Status)
            };
        }
        match send {
            Some(row) => Due::Ready(Box::new(row.clone()), Route::Send),
            None => Due::Idle,
        }
    }

    /// Only startup questions hold the stream, and then for at most the
    /// first pause on an error. A retry of the send itself never does.
    pub fn checking(&self) -> bool {
        let book = self.state.lock().unwrap();
        book.recovering_publications()
            || book.active.iter().any(|(_, id)| {
                let s = &book.slots[id];
                !s.blocked()
                    && s.changing.is_none()
                    && matches!(s.row.state, TreeState::Open | TreeState::Abandoned)
                    && s.generation != Some(book.generation)
                    && s.question
                        .as_ref()
                        .is_none_or(|q| q.first && q.at > Instant::now())
            })
    }

    pub fn retry_question(&self, row: &TreeEntry, code: Code) {
        let mut book = self.state.lock().unwrap();
        let Some(s) = book.slots.get_mut(&row.id) else {
            return;
        };
        if s.row.state != row.state || s.changing.is_some() {
            return;
        }
        let first = s.question.is_none();
        let mut delay = s.question.take().map(|q| q.delay).unwrap_or_default();
        let at = Instant::now() + delay.next();
        s.question = Some(Question { at, delay, first });
        drop(book);
        self.waiting(row.id, code);
    }

    pub fn answered(&self, id: RequestId) {
        let mut book = self.state.lock().unwrap();
        let generation = book.generation;
        if let Some(s) = book.slots.get_mut(&id) {
            s.generation = Some(generation);
            s.question = None;
        }
    }

    /// Last check before starting a call. Giving up can be underway
    /// while the socket waits for an older answer.
    pub fn current(&self, row: &TreeEntry) -> bool {
        let book = self.state.lock().unwrap();
        book.slots
            .get(&row.id)
            .is_some_and(|s| !s.blocked() && s.changing.is_none() && s.row.state == row.state)
    }

    pub fn finish(&self, id: RequestId, state: TreeState) {
        let mut book = self.state.lock().unwrap();
        let Some(s) = book.slots.get_mut(&id) else {
            return;
        };
        if s.row.state.is_end() || matches!(s.changing, Some(Pending::Other)) {
            return;
        }
        // A matched answer can follow an abandon already on its way to
        // disk. A hold cannot undo that abandon.
        if !state.is_end() && (s.changing.is_some() || !s.open()) {
            return;
        }
        if self.post(Job::Change(id, state)).is_ok() {
            s.changing = Some(Pending::Other);
        }
    }

    /// An unusable answer after giving up does not undo it or count
    /// as the qualified negative. Ask once more after another hello.
    pub fn defer(&self, id: RequestId, code: Code) {
        self.answered(id);
        self.waiting(id, code);
    }

    pub fn waiting(&self, id: RequestId, code: Code) {
        let mut book = self.state.lock().unwrap();
        if let Some(slot) = book.slots.get_mut(&id)
            && slot.changing.is_none()
            && slot.waiting.as_ref() != Some(&code)
        {
            slot.waiting = Some(code.clone());
            book.tell(TreeEvent::Waiting { id, code });
            drop(book);
            wake_notices(&self.state);
        }
    }

    // The decoder also checks identity against the summary. A missing
    // path or other I/O failure, in contrast, may clear on a later read.
    pub fn retry_read(error: &io::Error) -> bool {
        !matches!(
            error.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::Unsupported
        )
    }

    pub fn load(&self, id: RequestId) -> Result<Loaded, Code> {
        let (send, receive) = oneshot::channel();
        self.post(Job::Load(id, send))?;
        Ok(receive)
    }

    pub(super) async fn flush(&self) -> Result<(), FileError> {
        let (send, receive) = oneshot::channel();
        if self.post(Job::Flush(send)).is_ok() {
            receive.await.map_err(io::Error::other)??;
        } else {
            // A terminal connector failure can stop the worker before
            // the user closes the handle. Its last writes still count.
            self.join().await;
            if let Some(kind) = self.state.lock().unwrap().flush_error() {
                return Err(io::Error::from(kind).into());
            }
        }
        Ok(())
    }

    pub async fn stop(&self) {
        self.jobs.lock().unwrap().take();
        self.join().await;
    }

    async fn join(&self) {
        let _ = self.stopped.clone().changed().await;
    }
}

#[test]
fn a_reconnect_waits_for_a_publication_in_progress() {
    let mut book = Book {
        loaded: true,
        ..Book::default()
    };
    book.pending.insert([1; 16], (None, 0));
    let commands = Commands {
        state: Arc::new(Mutex::new(book)),
        jobs: Mutex::new(None),
        stopped: watch::channel(()).1,
    };
    assert!(!commands.checking());
    commands.connected();
    assert!(commands.checking());
    let b = crate::backup::example();
    assert!(matches!(commands.first(b.key, &b.store), Due::Loading));
}

#[test]
fn status_blocks_only_for_one_pause_and_never_permits_a_send() {
    use std::time::Duration;
    crate::tree::with_given(|hub, row| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let ledger = hub.commands.get().unwrap();
                let next = || ledger.first(row.key, &row.store);
                assert!(matches!(next(), Due::Ready(_, Route::Send)));
                ledger.connected();
                assert!(ledger.checking());
                for ms in [100, 200, 400] {
                    assert!(matches!(next(), Due::Ready(_, Route::Status)));
                    ledger.retry_question(&row, "ResourceExhausted:Versions".into());
                    let Due::Paused(at) = next() else {
                        panic!("sent without an answer")
                    };
                    assert_eq!(at - Instant::now(), Duration::from_millis(ms));
                    assert_eq!(ledger.checking(), ms == 100);
                    tokio::time::advance(Duration::from_millis(ms)).await;
                    assert!(!ledger.checking());
                }
                assert!(matches!(next(), Due::Ready(_, Route::Status)));
                ledger.answered(row.id);
                assert!(matches!(next(), Due::Ready(_, Route::Send)));
            });
    });
}

#[test]
fn an_abandon_in_flight_at_hello_still_needs_its_question() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        // Stop at the same state as a posted abandon whose disk job
        // has yet to return. Only the old connection may skip it.
        let book = &commands.state;
        book.lock()
            .unwrap()
            .slots
            .get_mut(&row.id)
            .unwrap()
            .changing = Some(Pending::Abandon);
        assert!(!commands.checking());
        commands.connected();
        assert!(commands.checking());
        {
            let mut book = book.lock().unwrap();
            let slot = book.slots.get_mut(&row.id).unwrap();
            slot.row.state = TreeState::Abandoned;
            slot.completed(&TreeState::Abandoned);
        }
        assert!(matches!(
            commands.first(row.key, &row.store),
            Due::Ready(_, Route::Status)
        ));
        commands.answered(row.id);
        assert!(!commands.checking());
    });
}
