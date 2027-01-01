//! One caller on the folder thread. The writer never waits for a reply,
//! and can discard any notification: a scan rediscovers pending work.

use crate::Engine;
use deve_ledger::store::{CommitInfo, Reader, Result, StoreError, TreeBefore};
use deve_model::{BranchId, DocId, NodeId, Target};
use std::collections::BTreeSet;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

type Work = Box<dyn FnOnce(&mut Engine) -> Result<()> + Send>;

/// One turn of the existing engine queue. Constructed only inside the folder.
pub struct Job(Work);
impl Job {
    /// Run on the engine thread. A store failure belongs to the host.
    pub fn run(self, engine: &mut Engine) -> Result<()> {
        (self.0)(engine)
    }
}

/// Single, non-clonable endpoint owned by the folder thread.
pub struct Connection {
    reader: Reader,
    submit: Box<dyn Fn(Job) -> bool + Send>,
    notices: mpsc::Receiver<Touched>,
    overflow: Arc<AtomicBool>,
}

pub(crate) struct Notify {
    send: mpsc::SyncSender<Touched>,
    overflow: Weak<AtomicBool>,
}

#[derive(Default, Debug)]
pub(super) struct Touched {
    pub all: bool,
    pub grants: bool,
    pub docs: Box<[DocId]>,
    pub tree: Vec<NodeId>,
}

const CHANNEL: usize = 16;
const IDS: usize = 512;

impl Engine {
    /// Supply a non-blocking route into this engine's queue. A false
    /// result means the host has started draining.
    /// Return None while the previous folder thread owns the connection.
    pub fn connect_folder(
        &mut self,
        submit: impl Fn(Job) -> bool + Send + 'static,
    ) -> Option<Connection> {
        if self
            .folder
            .as_ref()
            .is_some_and(|n| n.overflow.upgrade().is_some())
        {
            return None;
        }
        let (send, notices) = mpsc::sync_channel(CHANNEL);
        let overflow = Arc::new(AtomicBool::new(false));
        self.folder = Some(Notify {
            send,
            overflow: Arc::downgrade(&overflow),
        });
        Some(Connection {
            reader: self.reader.clone(),
            submit: Box::new(submit),
            notices,
            overflow,
        })
    }
}

impl Notify {
    /// Stage only the changed IDs. A missing or oversized record on a
    /// MAIN tree commit requires a scan. An empty record is complete.
    pub(crate) fn tree_ids(&self, changes: &TreeBefore) -> Option<Vec<NodeId>> {
        (changes.len() <= IDS && self.overflow.strong_count() != 0)
            .then(|| changes.keys().copied().collect())
    }

    pub(crate) fn send(&self, commit: &CommitInfo, reset: bool, changes: Option<Vec<NodeId>>) {
        let Some(overflow) = self.overflow.upgrade() else {
            return;
        };
        if overflow.load(Ordering::Acquire) {
            return;
        }
        if reset {
            overflow.store(true, Ordering::Release);
            return;
        }
        let mut touched = Touched::default();
        // One document can account for many admissions. Borrow its ID
        // directly until we see a second distinct document. Only the
        // compact, sorted list of IDs outlives this call.
        let mut one = None;
        let mut docs = BTreeSet::new();
        let mut tree = false;
        for entry in &commit.admissions {
            if entry.branch != BranchId::MAIN {
                continue;
            }
            match entry.target {
                Target::Repository => touched.grants = true,
                Target::Tree => tree = true,
                Target::Doc(ref doc) => {
                    let first = *one.get_or_insert(doc);
                    if first == doc {
                        continue;
                    }
                    if docs.is_empty() {
                        docs.insert(first);
                    }
                    docs.insert(doc);
                    if docs.len() > IDS {
                        overflow.store(true, Ordering::Release);
                        return;
                    }
                }
            }
        }
        touched.docs = if docs.is_empty() {
            one.into_iter().copied().collect()
        } else {
            docs.into_iter().copied().collect()
        };
        if tree {
            let Some(ids) = changes else {
                overflow.store(true, Ordering::Release);
                return;
            };
            if touched.docs.len() + ids.len() > IDS {
                overflow.store(true, Ordering::Release);
                return;
            }
            touched.tree = ids;
        }
        if (!touched.docs.is_empty() || !touched.tree.is_empty() || touched.grants)
            && self.send.try_send(touched).is_err()
        {
            overflow.store(true, Ordering::Release);
        }
    }
}

impl Connection {
    /// Take at most one channel's worth even if new commits keep arriving.
    /// Each notice owns one commit's IDs. Check overflow last, so a missed
    /// change always requests a scan here or on the next turn.
    pub(super) fn drain(&self, mut visit: impl FnMut(Touched)) {
        for notice in self.notices.try_iter().take(CHANNEL) {
            visit(notice);
        }
        if self.overflow.swap(false, Ordering::AcqRel) {
            visit(Touched {
                all: true,
                ..Touched::default()
            });
        }
    }
}

pub(super) trait Writer {
    fn reader(&self) -> &Reader;
    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> Result<T> + Send + 'static,
    ) -> Result<T>;
}

impl Writer for Connection {
    fn reader(&self) -> &Reader {
        &self.reader
    }
    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = mpsc::channel();
        let job = Job(Box::new(move |engine| {
            let value = match work(engine) {
                Err(error) if !error.is_folder_error() => return Err(error),
                result => result,
            };
            let _ = tx.send(value);
            Ok(())
        }));
        if !(self.submit)(job) {
            return Err(StoreError::StoreStopped);
        }
        rx.recv().map_err(|_| StoreError::StoreStopped)?
    }
}

impl Writer for Engine {
    fn reader(&self) -> &Reader {
        &self.reader
    }
    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        work(self)
    }
}
