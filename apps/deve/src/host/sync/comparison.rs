//! One FIFO. Keep enough stacks for two independent lanes per follower.
//! It refuses nothing: a lane has at most one step and one check in it. Both
//! keep the follower's place, so the places bound its length.
//! Unsent results drop on the worker. Store errors must survive cancellation.
use super::places::Follower;
use crate::host::engine::{Queue, Route, Work as Task};
use deve_core::sync::Error;
use deve_model::wire::sync::Abort;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use tokio::sync::oneshot;

type Work = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub(super) struct Comparison(Rc<Pool>);
struct Pool {
    limit: usize,
    tx: Option<mpsc::Sender<Work>>,
    rx: Arc<Mutex<mpsc::Receiver<Work>>>,
    active: Arc<AtomicUsize>,
    threads: RefCell<Vec<thread::JoinHandle<()>>>,
}
impl Drop for Pool {
    fn drop(&mut self) {
        self.tx.take();
        for handle in self.threads.get_mut().drain(..) {
            let _ = handle.join();
        }
    }
}
struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}
impl Comparison {
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.0.active.load(Ordering::Acquire) == 0
    }
    pub fn start(limit: usize) -> Self {
        let (tx, rx) = mpsc::channel();
        Self(Rc::new(Pool {
            limit: 2 * limit,
            tx: Some(tx),
            rx: Arc::new(Mutex::new(rx)),
            active: Default::default(),
            threads: Default::default(),
        }))
    }
    fn submit(&self, work: Work) -> Result<(), Abort> {
        let pool = &self.0;
        let count = pool.active.fetch_add(1, Ordering::Acquire);
        let active = Active(pool.active.clone());
        let mut threads = pool.threads.borrow_mut();
        if count >= threads.len() && threads.len() < pool.limit {
            let rx = pool.rx.clone();
            threads.push(
                thread::Builder::new()
                    .name("deve-compare".into())
                    .spawn(move || {
                        loop {
                            let next = rx.lock().unwrap().recv();
                            let Ok(job) = next else { break };
                            crate::host::log::comparison_job(job);
                        }
                    })
                    .map_err(|_| Abort::Limit)?,
            );
        }
        let job = crate::host::log::inherit(move || {
            let _active = active;
            work()
        });
        let sent = pool.tx.as_ref().unwrap().send(Box::new(job));
        sent.expect("the pool keeps the other end");
        Ok(())
    }
    /// The only way in. The work keeps the place and, by its route, the store
    /// until it returns, also when nobody waits for the answer any more.
    pub fn dispatch<T: Send + 'static>(
        &self,
        queue: &Queue,
        owner: &Arc<Follower>,
        work: impl FnOnce(&Route) -> Result<T, Abort> + Send + 'static,
    ) -> Result<oneshot::Receiver<Result<T, Abort>>, Abort> {
        let (tx, rx) = oneshot::channel();
        let (route, place) = (queue.route(), owner.clone());
        self.submit(Box::new(move || {
            if !place.attempt.cancelled() {
                let result = work(&route);
                if !place.attempt.cancelled() {
                    let _ = tx.send(result);
                }
            }
        }))?;
        Ok(rx)
    }
    pub async fn run<T: Send + 'static>(
        &self,
        queue: &Queue,
        owner: &Arc<Follower>,
        work: impl FnOnce() -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Abort> {
        let rx = self.dispatch(queue, owner, move |route| {
            work().map_err(|e| match e {
                Error::Store(e) => {
                    let _ = route.send(Task::StoreFailed(e));
                    Abort::Store
                }
                Error::Limit => Abort::Limit,
                Error::Invalid => Abort::Protocol,
                Error::Reset | Error::Io(_) => Abort::Reset,
            })
        })?;
        rx.await.map_err(|_| Abort::Reset)?
    }
}
#[test]
fn one_reader_thread() {
    let worker = Comparison::start(1);
    let (tx, rx) = mpsc::channel();
    let thread = thread::current().id();
    worker
        .submit(Box::new(move || tx.send(thread::current().id()).unwrap()))
        .ok()
        .unwrap();
    assert_ne!(
        thread,
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap()
    );
}

/// A thread that has started may get its first turn late.
#[test]
fn every_step_and_check_of_a_follower_can_wait_for_a_thread() {
    let worker = Comparison::start(1);
    let (tx, rx) = mpsc::channel();
    let no_turn = worker.0.rx.lock().unwrap();
    for job in 0..4 {
        let tx = tx.clone();
        let work = Box::new(move || tx.send(job).unwrap());
        assert_eq!(worker.submit(work), Ok(()));
    }
    drop(no_turn);
    let wait = std::time::Duration::from_secs(10);
    let mut done = [(); 4].map(|()| rx.recv_timeout(wait).unwrap());
    done.sort();
    assert_eq!(done, [0, 1, 2, 3]);
}
