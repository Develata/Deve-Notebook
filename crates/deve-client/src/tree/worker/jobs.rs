//! Each job sees the state published by the preceding job. Never
//! occupy the shell or socket while encoding heads or forcing a file.
use super::*;
use crate::{files::CommandStore, policy::Pause};
use deve_model::{
    Frontier,
    request::{CommandBase, RequestForm, RequestV1, request_digest},
};
use deve_protocol::parts::UploadPlan;
use std::time::Instant;

impl New {
    fn publish(mut self, store: &CommandStore) -> io::Result<TreeEntry> {
        let base = CommandBase {
            branch: self.row.branch,
            intent: self.intent,
            base: self.point.heads.iter().copied().collect(),
        };
        let request =
            RequestV1::command(self.row.repo, self.row.author, self.row.command.wire(base))
                .expect("field bounds were checked at submission");
        let bytes = request.encode();
        self.row.digest = request_digest(&bytes);
        store.give(&self.row, &bytes)?;
        Ok(self.row)
    }
}

fn frozen(row: &TreeEntry, bytes: &[u8]) -> io::Result<Frozen> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let req = RequestV1::decode_command(bytes).map_err(|_| invalid())?;
    let RequestForm::Command(cmd) = &req.form else {
        return Err(invalid());
    };
    use deve_model::request::Command::*;
    let heads: &Frontier = match cmd.command() {
        DocCreate { base, .. }
        | DirCreate { base, .. }
        | TreeRename { base, .. }
        | TreeMove { base, .. }
        | TreeDelete { base, .. }
        | TreeRestore { base, .. } => &base.base,
        _ => return Err(invalid()),
    };
    let plan = UploadPlan::write(row.key, row.id, &req).ok_or_else(invalid)?;
    if plan.bytes() != bytes {
        return Err(invalid());
    }
    Ok(Frozen {
        wide: heads.len() > 64,
        plan: Arc::new(plan),
    })
}

// Failed ends have no socket work left. The disk thread owns their
// pauses, so they can finish with no open handle or live connection.
type Retries = BTreeMap<(Instant, Option<RequestId>), (Job, Pause)>;

struct Worker {
    store: CommandStore,
    state: Arc<Mutex<Book>>,
    wake: Arc<Notify>,
    retries: Retries,
}

pub(super) fn run(
    store: CommandStore,
    state: Arc<Mutex<Book>>,
    wake: Arc<Notify>,
    jobs: mpsc::Receiver<Job>,
) {
    let mut worker = Worker {
        store,
        state,
        wake,
        retries: BTreeMap::new(),
    };
    worker.handle(Job::Inventory, Pause::default(), false);
    loop {
        let next = match worker.retries.first_key_value() {
            None => jobs
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            Some(((at, _), _)) => jobs.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        match next {
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Ok(job) => worker.handle(job, Pause::default(), false),
        }
        // One due retry beside a queued operation. Neither a busy queue
        // nor a run of failed writes can keep the other from its turn.
        if worker
            .retries
            .first_key_value()
            .is_some_and(|((at, _), _)| *at <= Instant::now())
        {
            let (_, (job, pause)) = worker.retries.pop_first().unwrap();
            worker.handle(job, pause, true);
        }
    }
}

impl Worker {
    fn handle(&mut self, job: Job, mut pause: Pause, retry: bool) {
        let store = &self.store;
        let state = &self.state;
        match job {
            Job::Inventory => {
                let first = store.list();
                let mut book = state.lock().unwrap();
                match first {
                    Ok(list) => {
                        for row in list.entries {
                            book.insert(row, None);
                        }
                        book.unreadable = list.unreadable;
                        for path in &book.unreadable {
                            book.tell(TreeEvent::Unreadable(path.clone()));
                        }
                        book.inventory_error = None;
                        book.loaded = true;
                    }
                    Err(e) => {
                        book.inventory_error = Some(match e {
                            FileError::Io(error) => error.kind(),
                            _ => io::ErrorKind::InvalidData,
                        });
                        if !retry {
                            book.tell(TreeEvent::Failed {
                                id: None,
                                code: "ClientIo".into(),
                            });
                        }
                        self.retries.insert(
                            (Instant::now() + pause.next(), None),
                            (Job::Inventory, pause),
                        );
                    }
                }
            }
            Job::TryNow => {
                // One job per known end and one inventory. Preserve
                // their backoffs if the next attempt still fails.
                let now = Instant::now();
                self.retries = std::mem::take(&mut self.retries)
                    .into_iter()
                    .map(|((_, id), retry)| ((now, id), retry))
                    .collect();
                state.lock().unwrap().prompting_disk = false;
            }
            Job::Give(new, generation) => {
                let id = new.row.id;
                let result = new.publish(store);
                let mut book = state.lock().unwrap();
                book.pending.remove(&id);
                book.publication_error = result.as_ref().err().map(io::Error::kind);
                match result {
                    Ok(row) => book.insert(row, Some(generation)),
                    Err(e) => book.tell(failed(id, CommandStore::uncertain(&e))),
                }
            }
            Job::Change(id, next) => self.change(id, next, pause, retry),
            Job::Shown(id) => {
                let (row, applied) = {
                    let book = state.lock().unwrap();
                    let slot = &book.slots[&id];
                    (
                        slot.row.clone(),
                        matches!(slot.applied, Some(Applied::Shown)),
                    )
                };
                let result = if applied {
                    store.confirm_shown(&row)
                } else {
                    store.shown(&row)
                };
                let mut book = state.lock().unwrap();
                match result {
                    Ok(()) => {
                        book.slots.remove(&id);
                    }
                    Err(e) => {
                        let slot = book.slots.get_mut(&id).unwrap();
                        slot.changing = None;
                        slot.error = Some(e.kind());
                        let uncertain = applied || CommandStore::uncertain(&e);
                        if uncertain {
                            slot.applied = Some(Applied::Shown);
                        }
                        book.tell(failed(id, uncertain));
                    }
                }
            }
            Job::Load(id, sender) => {
                // Even a late receipt may need the original bytes after
                // the abandon ahead of this read has changed the file.
                let row = state.lock().unwrap().slots[&id].on_disk();
                let result = store.read(&row, |bytes| frozen(&row, bytes));
                if let Err(e) = &result
                    && !Commands::retry_read(e)
                {
                    let mut book = state.lock().unwrap();
                    let path = store.path(id);
                    let slot = book.slots.get_mut(&id).unwrap();
                    slot.unreadable = Some(path.clone());
                    slot.waiting = None;
                    book.tell(failed(id, false));
                    book.tell(TreeEvent::Unreadable(path));
                }
                let _ = sender.send(result);
            }
            Job::Flush(done) => {
                let err = state.lock().unwrap().flush_error();
                let _ = done.send(err.map_or(Ok(()), |kind| Err(kind.into())));
                return;
            }
        }
        wake_notices(&self.state);
        self.wake.notify_one();
    }

    fn change(&mut self, id: RequestId, next: TreeState, mut pause: Pause, retry: bool) {
        let row = self.state.lock().unwrap().slots[&id].on_disk();
        let result = self.store.change(&row, next.clone());
        let mut book = self.state.lock().unwrap();
        let slot = book.slots.get_mut(&id).unwrap();
        match result {
            Ok(row) => {
                slot.completed(&next);
                slot.row = row;
                slot.waiting = None;
                slot.error = None;
                slot.applied = None;
                slot.unreadable = None;
                let seq = slot.row.seq;
                let event = slot.event();
                if slot.row.state.is_end() {
                    book.active.remove(&(seq, id));
                }
                book.tell(event);
            }
            Err(e) => {
                let was_uncertain = slot.applied.is_some();
                if CommandStore::uncertain(&e) {
                    slot.applied = Some(Applied::Change(next.clone()));
                }
                let uncertain = slot.applied.is_some();
                slot.error = Some(e.kind());
                if next.is_end() {
                    self.retries.insert(
                        (Instant::now() + pause.next(), Some(id)),
                        (Job::Change(id, next), pause),
                    );
                } else {
                    slot.completed(&next);
                }
                if !retry || uncertain != was_uncertain {
                    book.tell(failed(id, uncertain));
                }
            }
        }
    }
}

#[test]
fn clicks_prompt_both_disk_retries_without_a_socket() {
    use crate::{backup::example, client, files::tests::Scratch, shell::tests::complete};
    let dir = Scratch::new();
    let files = Files::open(&dir.0).unwrap();
    let b = example();
    let (app, d) = client(b.repo, b.store, files.clone()).unwrap();
    let (send, jobs) = mpsc::channel();
    let state = Arc::new(Mutex::new(Book::default()));
    assert!(
        d.hub
            .commands
            .set(Commands {
                state: state.clone(),
                jobs: Mutex::new(Some(send)),
                stopped: watch::channel(()).1,
            })
            .is_ok()
    );
    let id = [3; 16];
    let later = Instant::now() + crate::policy::SLOW;
    let mut worker = Worker {
        store: files.claim_commands(b.repo).unwrap(),
        state,
        wake: Arc::new(Notify::new()),
        retries: BTreeMap::from([
            ((later, None), (Job::Inventory, Pause::default())),
            (
                (later, Some(id)),
                (Job::Change(id, TreeState::Unknown), Pause::default()),
            ),
        ]),
    };
    app.try_now();
    worker.handle(
        jobs.try_recv().expect("no disk wake"),
        Pause::default(),
        false,
    );
    assert_eq!(worker.retries.len(), 2);
    assert!(worker.retries.keys().all(|(at, _)| *at <= Instant::now()));
    complete(d.records.stop()).unwrap();
}
