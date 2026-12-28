//! One thread per open window. Neither a working disk in another window
//! nor the connection can make this window wait for a turn.
mod records;
use crate::{
    Address, FileError, Files,
    backup::Backup,
    identity::{Ids, Ticket},
    policy::Pause,
};
use deve_editor::Kept;
use deve_model::{RepoId, SignerKey, wire::Bytes};
pub(crate) use records::Records;
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, OnceLock},
    thread,
};
use tokio::sync::OwnedSemaphorePermit;

/// Tickets may acquire their digests while the backup waits or writes.
/// Keep the last file in the free slot so adding a digest costs no copy.
pub(crate) struct Batch {
    file: Backup,
    tickets: Vec<(usize, Arc<Ticket>)>,
}

impl Batch {
    pub fn new(
        repo: RepoId,
        store: Bytes,
        address: Address,
        key: SignerKey,
        texts: Vec<Kept>,
        ids: &mut Ids,
    ) -> Result<Self, getrandom::Error> {
        let mut tickets = Vec::new();
        for (index, text) in texts.iter().enumerate() {
            if let Some(id) = text.edit {
                tickets.push((index, ids.request(id)?));
            }
        }
        Ok(Self {
            file: Backup {
                repo,
                store,
                address,
                key,
                takes: Default::default(),
                entries: texts.into_iter().map(Into::into).collect(),
            },
            tickets,
        })
    }

    fn prepare(&mut self) -> &Backup {
        for (index, ticket) in &self.tickets {
            let entry = &mut self.file.entries[*index];
            entry.request = match ticket.sent.get() {
                None => Some((ticket.id, None)),
                Some(&(key, digest)) if key == self.file.key => Some((ticket.id, Some(digest))),
                // A file can span a change of key. Never look a ticket
                // up under a different one, even before Unknown is taken.
                Some(_) => {
                    entry.text.perhaps = true;
                    None
                }
            };
        }
        &self.file
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Status {
    pub requested: u64,
    pub durable: u64,
    pub failed: Option<io::ErrorKind>,
    pub attempted: u64,
    pub stopped: bool,
}

#[derive(Default)]
struct State {
    opening: Option<Result<Vec<Backup>, FileError>>,
    latest: Option<Batch>,
    status: Status,
    prompted: bool,
    stopping: bool,
}

impl State {
    fn waiting(&self, fence: u64) -> bool {
        !self.stopping && !self.prompted && self.status.requested == fence
    }
}

#[derive(Default)]
pub(crate) struct Disk {
    pub unreadable: OnceLock<Vec<PathBuf>>,
    state: Mutex<State>,
    ready: Condvar,
    #[cfg(test)]
    pub before_write: Mutex<Option<BeforeWrite>>,
    #[cfg(test)]
    before_retry: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

#[cfg(test)]
type BeforeWrite = Box<dyn FnMut(&Backup) -> io::Result<()> + Send>;

impl Disk {
    pub fn open(
        files: Files,
        repo: RepoId,
        address: Address,
        place: OwnedSemaphorePermit,
        changed: impl Fn() + Send + 'static,
    ) -> io::Result<Arc<Self>> {
        Self::start(
            move |disk| {
                let (mut window, roots) = files.claim(repo, address)?;
                let _ = disk.unreadable.set(std::mem::take(&mut window.unreadable));
                Ok((roots, move |file: &Backup| window.save(file)))
            },
            changed,
            place,
        )
    }

    fn start<W>(
        open: impl FnOnce(&Self) -> Result<(Vec<Backup>, W), FileError> + Send + 'static,
        changed: impl Fn() + Send + 'static,
        place: OwnedSemaphorePermit,
    ) -> io::Result<Arc<Self>>
    where
        W: FnMut(&Backup) -> io::Result<()>,
    {
        let disk = Arc::new(Self::default());
        let worker = disk.clone();
        thread::Builder::new()
            .name("deve-backup".into())
            .spawn(move || {
                match open(&worker) {
                    Ok((roots, write)) => {
                        worker.state.lock().unwrap().opening = Some(Ok(roots));
                        changed();
                        worker.run(write, &changed);
                    }
                    Err(e) => worker.state.lock().unwrap().opening = Some(Err(e)),
                }
                // Close returns only once both the files and the slot are free.
                let last = worker.state.lock().unwrap().latest.take();
                drop(last);
                drop(place);
                worker.state.lock().unwrap().status.stopped = true;
                changed();
            })?;
        Ok(disk)
    }

    pub fn opening(&self) -> Option<Result<Vec<Backup>, FileError>> {
        self.state.lock().unwrap().opening.take()
    }

    pub fn status(&self) -> Status {
        self.state.lock().unwrap().status
    }

    pub fn queue(&self, batch: Batch) -> u64 {
        let mut s = self.state.lock().unwrap();
        let old = s.latest.replace(batch);
        s.status.requested += 1;
        let fence = s.status.requested;
        drop(s);
        self.ready.notify_one();
        drop(old);
        fence
    }

    /// A digest was assigned. Even if the last write was already under
    /// way, it or a newer backup will carry this change immediately.
    pub fn sent(&self) {
        let mut s = self.state.lock().unwrap();
        // A takeover has no numbered edits. In particular it must not
        // cause ongoing disk writes in a session with backups off.
        if s.status.requested != 0
            && !s.stopping
            && s.latest.as_ref().is_none_or(|b| !b.tickets.is_empty())
        {
            s.status.requested += 1;
            self.ready.notify_one();
        }
    }

    // A click can race the notification of the failure, before the
    // worker enters its wait. Remember it for this attempt alone.
    pub fn prompt(&self) {
        let mut s = self.state.lock().unwrap();
        if s.status.failed.is_some() && s.latest.is_some() && !s.stopping {
            s.prompted = true;
            self.ready.notify_one();
        }
    }

    pub fn stop(&self) {
        self.state.lock().unwrap().stopping = true;
        self.ready.notify_one();
    }

    fn run(&self, mut write: impl FnMut(&Backup) -> io::Result<()>, changed: impl Fn()) {
        #[cfg(test)]
        let mut write = |file: &Backup| {
            if let Some(check) = self.before_write.lock().unwrap().as_mut() {
                check(file)?;
            }
            write(file)
        };
        let mut pause = Pause::default();
        loop {
            let mut s = self.state.lock().unwrap();
            while s.status.durable == s.status.requested {
                if s.stopping {
                    return;
                }
                s = self.ready.wait(s).unwrap();
            }
            let n = s.status.requested;
            s.prompted = false;
            let mut batch = s.latest.take().expect("a backup was requested");
            drop(s);

            let result = write(batch.prepare());
            let mut s = self.state.lock().unwrap();
            if s.latest.is_none() {
                s.latest = Some(batch);
            }
            s.status.attempted = n;
            s.status.failed = result.err().map(|e| e.kind());
            let retry = s.status.failed.is_some();
            if !retry {
                s.status.durable = n;
                pause = Pause::default();
            }
            drop(s);
            changed();
            if retry {
                #[cfg(test)]
                if let Some(hook) = self.before_retry.lock().unwrap().take() {
                    hook();
                }
                let s = self.state.lock().unwrap();
                if s.stopping && s.status.requested == n {
                    return;
                }
                // A new backup, a click or shutdown ends the wait.
                drop(
                    self.ready
                        .wait_timeout_while(s, pause.next(), |s| s.waiting(n))
                        .unwrap(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
