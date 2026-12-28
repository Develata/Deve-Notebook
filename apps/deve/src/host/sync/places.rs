//! A ticket stays charged through the last writer reference. Waiting is
//! cancellation-safe: dropping the ticket removes it from the same FIFO.
use super::super::engine::turns::Attempt;
use std::{
    collections::VecDeque,
    future::poll_fn,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use tokio::sync::watch;

#[derive(Clone)]
pub(super) struct Places(Arc<Mutex<State>>);
struct State {
    limit: usize,
    next: u64,
    followers: Vec<Entry>,
    available: usize,
    queue: VecDeque<Request>,
}
struct Entry {
    id: u64,
    proof: bool,
    connection: Option<(deve_model::SignerKey, bool, u64)>,
    released: watch::Sender<()>,
    attempt: Arc<Attempt>,
    idle: Option<(u64, watch::Receiver<u64>)>,
    wake: Option<Waker>,
    ticket: bool,
}
struct Request {
    id: u64,
    count: usize,
    wake: Option<Waker>,
}
impl State {
    fn grant(&mut self) {
        while let Some(r) = self.queue.front() {
            if r.count > self.available {
                break;
            }
            let r = self.queue.pop_front().unwrap();
            self.available -= r.count;
            if let Some(w) = r.wake {
                w.wake()
            }
        }
    }
}
pub(super) struct Follower {
    places: Places,
    id: u64,
    pub attempt: Arc<Attempt>,
}
pub(super) struct Ticket {
    owner: Arc<Follower>,
    count: usize,
}

impl Places {
    pub fn new(limit: usize) -> Self {
        Self(Arc::new(Mutex::new(State {
            limit,
            next: 0,
            followers: Vec::new(),
            available: 2,
            queue: VecDeque::new(),
        })))
    }
    pub fn enter(&self) -> Option<Arc<Follower>> {
        self.allocate(false, None)
    }
    pub fn proof(&self) -> Option<Arc<Follower>> {
        self.allocate(true, None)
    }
    // Only overlapping opposite dials compete by key. A later reconnect
    // from either direction supersedes an established attempt.
    pub async fn replace(
        &self,
        proof: &Follower,
        peer: deve_model::SignerKey,
        preferred: bool,
    ) -> Option<Arc<Follower>> {
        let old = {
            let state = self.0.lock().unwrap();
            let old = state
                .followers
                .iter()
                .find(|e| matches!(e.connection,Some((key,..)) if key==peer));
            if let Some(e) = old {
                let (_, winner, start) = e.connection?;
                if proof.id < e.id
                    && (winner && !preferred || winner == preferred && start > proof.id)
                {
                    return None;
                }
                e.attempt.cancel();
                if let Some(w) = &e.wake {
                    w.wake_by_ref()
                }
                Some(e.released.subscribe())
            } else {
                None
            }
        };
        if let Some(mut done) = old {
            let _ = done.changed().await;
        }
        self.allocate(false, Some((peer, preferred, proof.id)))
    }
    fn allocate(
        &self,
        proof: bool,
        connection: Option<(deve_model::SignerKey, bool, u64)>,
    ) -> Option<Arc<Follower>> {
        let mut state = self.0.lock().unwrap();
        state.next = state.next.checked_add(1)?;
        let id = state.next;
        if let Some((peer, ..)) = connection
            && state
                .followers
                .iter()
                .any(|e| matches!(e.connection,Some((key,..)) if key==peer))
        {
            return None;
        }
        let proofs = state.followers.iter().filter(|e| e.proof).count();
        if proof && proofs >= 4 {
            return None;
        }
        if !proof && state.followers.len() - proofs >= state.limit {
            let (i, _) = state
                .followers
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let (since, tip) = e.idle.as_ref()?;
                    (!e.ticket && matches!(tip.has_changed(), Ok(false))).then_some((i, *since))
                })
                .min_by_key(|(_, since)| *since)?;
            let old = state.followers.swap_remove(i);
            old.attempt.cancel();
            if let Some(w) = old.wake {
                w.wake()
            }
        }
        let attempt = Arc::new(Attempt::default());
        state.followers.push(Entry {
            proof,
            connection,
            released: watch::channel(()).0,
            id,
            attempt: attempt.clone(),
            idle: None,
            wake: None,
            ticket: false,
        });
        Some(Arc::new(Follower {
            places: self.clone(),
            id,
            attempt,
        }))
    }
}
impl Follower {
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.places.0.lock().unwrap().followers.iter().any(|e| {
            e.id == self.id
                && e.idle
                    .as_ref()
                    .is_some_and(|(_, tip)| matches!(tip.has_changed(), Ok(false)))
        })
    }
    #[cfg(test)]
    pub fn has_page(&self) -> bool {
        self.places
            .0
            .lock()
            .unwrap()
            .followers
            .iter()
            .any(|e| e.id == self.id && e.ticket)
    }
    pub fn observe(&self, idle: bool, tip: &watch::Receiver<u64>, wake: &Waker) {
        let mut state = self.places.0.lock().unwrap();
        let since = state.next;
        if let Some(entry) = state.followers.iter_mut().find(|e| e.id == self.id) {
            entry.wake = Some(wake.clone());
            if idle && !entry.ticket {
                if entry.idle.is_none() {
                    entry.idle = Some((since, tip.clone()));
                    state.next = since.saturating_add(1);
                }
            } else {
                entry.idle = None
            }
        }
    }
    pub fn ticket(self: &Arc<Self>, bytes: u64, rights: bool) -> Option<Ticket> {
        let count = if bytes <= 65536 {
            0
        } else if rights {
            2
        } else {
            1
        };
        let mut state = self.places.0.lock().unwrap();
        let e = state.followers.iter_mut().find(|e| e.id == self.id)?;
        if count > 0 {
            if e.ticket {
                return None;
            }
            e.ticket = true;
            e.idle = None;
            state.queue.push_back(Request {
                id: self.id,
                count,
                wake: None,
            });
            state.grant();
        }
        Some(Ticket {
            owner: self.clone(),
            count,
        })
    }
}
impl Drop for Follower {
    fn drop(&mut self) {
        self.places
            .0
            .lock()
            .unwrap()
            .followers
            .retain(|e| e.id != self.id)
    }
}
impl Ticket {
    fn waiting(&self, wake: Option<Waker>) -> bool {
        if self.count == 0 {
            return false;
        }
        let mut state = self.owner.places.0.lock().unwrap();
        if let Some(r) = state.queue.iter_mut().find(|r| r.id == self.owner.id) {
            r.wake = wake;
            return true;
        }
        false
    }
    pub fn queued(&self) -> bool {
        self.waiting(None)
    }
    pub async fn ready(&self) {
        poll_fn(|cx| {
            if self.waiting(Some(cx.waker().clone())) {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if self.count == 0 {
            return;
        }
        let mut state = self.owner.places.0.lock().unwrap();
        let id = self.owner.id;
        if let Some(i) = state.queue.iter().position(|r| r.id == id) {
            state.queue.remove(i);
        } else {
            state.available += self.count
        }
        state
            .followers
            .iter_mut()
            .find(|e| e.id == id)
            .unwrap()
            .ticket = false;
        state.grant();
    }
}
#[test]
fn replacement_and_proof_limit() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let p = Places::new(1);
            let proofs: Vec<_> = (0..4).map(|_| p.proof().unwrap()).collect();
            assert!(p.proof().is_none());
            let peer = deve_model::SignerKey([1; 32]);
            let old = p.replace(&proofs[0], peer, false).await.unwrap();
            let held = old.ticket(65537, false).unwrap();
            let mut next = std::pin::pin!(p.replace(&proofs[1], peer, true));
            poll_fn(|cx| {
                assert!(next.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            assert!(old.attempt.cancelled());
            drop(old);
            poll_fn(|cx| {
                assert!(next.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            drop(held);
            let winner = next.await.unwrap();
            assert!(p.replace(&proofs[2], peer, false).await.is_none());
            assert!(!winner.attempt.cancelled());
        })
}
#[test]
fn fifo_rights_and_last_owner() {
    let p = Places::new(6);
    let f: Vec<_> = (0..6).map(|_| p.enter().unwrap()).collect();
    let page = |i: usize| f[i].ticket(65537, false).unwrap();
    let a = Arc::new(page(0));
    let writer = a.clone();
    let b = page(1);
    assert!(f[0].ticket(65537, false).is_none());
    let cancelled = page(2);
    let large = f[3].ticket(65537, true).unwrap();
    let next = page(4);
    assert!(!f[5].ticket(65536, true).unwrap().queued());
    drop(cancelled);
    drop(a);
    drop(b);
    assert!(large.queued() && next.queued());
    drop(writer);
    assert!(!large.queued() && next.queued());
    drop(large);
    assert!(!next.queued());
    drop(next);
    assert_eq!(p.0.lock().unwrap().available, 2);
}
#[test]
fn late_close_and_idle_order() {
    let places = Places::new(6);
    let mut f: Vec<_> = (0..6).map(|_| places.enter().unwrap()).collect();
    assert!(places.enter().is_none());
    let (tx, rx) = watch::channel(0);
    let (_other, quiet) = watch::channel(0);
    struct Count(std::sync::atomic::AtomicUsize);
    impl std::task::Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let count = Arc::new(Count(0.into()));
    let wake = Waker::from(count.clone());
    f[0].observe(true, &rx, Waker::noop());
    for i in [3, 2, 3] {
        f[i].observe(true, &quiet, &wake)
    }
    tx.send_replace(1);
    let seventh = places.enter().unwrap();
    assert!(f[3].attempt.cancelled());
    assert_eq!(count.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    drop(f.remove(3));
    assert!(!seventh.attempt.cancelled());
    assert_eq!(places.0.lock().unwrap().followers.len(), 6);
}
