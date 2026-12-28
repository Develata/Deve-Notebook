//! A bounded reader thread shared by a host's active attempts. Unsent
//! results drop on this thread. Store errors must survive cancellation.
use super::places::Follower;
use crate::host::engine::{Job, Queue};
use deve_core::sync::Error;
use deve_model::wire::sync::Abort;
use std::{
    sync::{Arc, mpsc},
    thread,
};
use tokio::sync::oneshot;

type Work = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub(super) struct Comparison(Arc<Thread>);
struct Thread {
    tx: Option<mpsc::SyncSender<Work>>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Drop for Thread {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            handle.join().expect("comparison thread");
        }
    }
}
impl Comparison {
    pub fn start(limit: usize) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Work>(2 * limit);
        let handle = thread::Builder::new()
            .name("deve-compare".into())
            .spawn(move || {
                for job in rx {
                    job()
                }
            })?;
        Ok(Self(Arc::new(Thread {
            tx: Some(tx),
            handle: Some(handle),
        })))
    }
    pub async fn run<T: Send + 'static>(
        &self,
        queue: &Queue,
        owner: &Arc<Follower>,
        work: impl FnOnce() -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Abort> {
        let (tx, rx) = oneshot::channel();
        let lease = owner.clone();
        let fatal = queue.failure_sender();
        self.0
            .tx
            .as_ref()
            .unwrap()
            .try_send(Box::new(move || {
                if lease.attempt.cancelled() {
                    return;
                }
                let result = work().map_err(|e| match e {
                    Error::Store(e) => {
                        let _ = fatal.send(Job::StoreFailed(e));
                        Abort::Store
                    }
                    Error::Limit => Abort::Limit,
                    Error::Invalid => Abort::Protocol,
                    Error::Reset | Error::Io(_) => Abort::Reset,
                });
                if !lease.attempt.cancelled() {
                    let _ = tx.send(result);
                }
            }))
            .map_err(|_| Abort::Busy)?;
        rx.await.map_err(|_| Abort::Reset)?
    }
}
#[test]
fn one_reader_thread() {
    let worker = Comparison::start(1).unwrap();
    let (tx, rx) = mpsc::channel();
    let thread = thread::current().id();
    worker
        .0
        .tx
        .as_ref()
        .unwrap()
        .try_send(Box::new(move || tx.send(thread::current().id()).unwrap()))
        .ok()
        .unwrap();
    assert_ne!(
        thread,
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap()
    );
}
