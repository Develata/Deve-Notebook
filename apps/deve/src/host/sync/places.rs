//! A ticket stays charged through the last writer reference. Waiting is
//! cancellation-safe: dropping the ticket removes it from the same FIFO.
use super::super::{engine::turns::Attempt, instance::Owner};
use deve_ledger::store::DeliveryPosition;
use deve_model::SignerKey;
use std::{
    collections::VecDeque,
    future::poll_fn,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use tokio::sync::{Notify, watch};

#[derive(Clone)]
pub(super) struct Places(Arc<Mutex<State>>, Owner);
struct State {
    limit: usize,
    next: u64,
    followers: Vec<Entry>,
    available: usize,
    queue: VecDeque<Request>,
    /// Rung for each follower that comes to have everything.
    moved: Arc<Notify>,
}
/// Peer, preferred direction and the proof that it began with.
type Connection = (SignerKey, bool, u64);
/// The proof of a peer that was at rest: older than any other.
const WOKEN: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Here,
    /// The place of this follower, as soon as it has gone.
    After(u64),
    /// Any place, in the order of the ids. Nobody passes this line.
    Next,
}
struct Entry {
    owner: Owner,
    id: u64,
    proof: bool,
    connection: Option<Connection>,
    turn: Turn,
    attempt: Arc<Attempt>,
    idle: Option<(u64, watch::Receiver<DeliveryPosition>)>,
    /// Its place is needed. The follower comes to rest at its next step.
    asked: bool,
    wake: Option<Waker>,
    ticket: bool,
}
impl Entry {
    fn holds(&self) -> bool {
        !self.proof && self.turn == Turn::Here
    }
    /// Since when it has had everything, if it can be asked to go.
    fn rests(&self) -> Option<u64> {
        let (since, tip) = self.idle.as_ref()?;
        let still = !self.asked && !self.ticket && matches!(tip.has_changed(), Ok(false));
        still.then_some(*since)
    }
    /// The place has a claim now. A second one, by the same peer, cannot follow.
    fn give_way(&mut self) {
        self.asked = true;
        self.connection = None;
    }
}
struct Request {
    id: u64,
    count: usize,
    wake: Option<Waker>,
}
impl State {
    /// The first in the line gets this place, once it is free.
    fn promise(&mut self, id: u64) -> Option<()> {
        let line = self.followers.iter_mut().filter(|e| e.turn == Turn::Next);
        line.min_by_key(|e| e.id)?.turn = Turn::After(id);
        Some(())
    }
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
    pub fn new(limit: usize, moved: Arc<Notify>) -> Self {
        Self(
            Arc::new(Mutex::new(State {
                moved,
                limit,
                next: 0,
                followers: Vec::new(),
                available: 2,
                queue: VecDeque::new(),
            })),
            Owner::default(),
        )
    }
    pub fn for_instance(&self, owner: Owner) -> Self {
        Self(self.0.clone(), owner)
    }
    #[cfg(test)]
    pub fn enter(&self) -> Option<Arc<Follower>> {
        self.allocate(false, None)
    }
    pub fn proof(&self) -> Option<Arc<Follower>> {
        self.allocate(true, None)
    }
    // The proof keeps its own place until the local handoff completes.
    // A pending successor has no buffers, no page and no socket of its
    // predecessor. Dropping this future withdraws its claim.
    pub async fn replace(
        &self,
        proof: &Follower,
        peer: SignerKey,
        preferred: bool,
    ) -> Option<Arc<Follower>> {
        self.claim((peer, preferred, proof.id)).await
    }
    /// A place for a peer that was at rest. It waits in the line, but not for
    /// another connection of the same peer: that one is newer.
    pub async fn rejoin(&self, peer: SignerKey) -> Option<Arc<Follower>> {
        self.claim((peer, false, WOKEN)).await
    }
    async fn claim(&self, connection: Connection) -> Option<Arc<Follower>> {
        let next = self.allocate(false, Some(connection))?;
        poll_fn(|cx| {
            let mut s = self.0.lock().unwrap();
            let Some(e) = s.followers.iter_mut().find(|e| e.id == next.id) else {
                return Poll::Ready(None);
            };
            if e.attempt.cancelled() {
                return Poll::Ready(None);
            }
            if e.turn != Turn::Here {
                e.wake = Some(cx.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(Some(next.clone()))
        })
        .await
    }
    /// How long the followers of this store have all had everything, if it
    /// has just that many: the lower, the longer.
    pub fn at_tip(&self, count: usize) -> Option<u64> {
        let state = self.0.lock().unwrap();
        let own = state.followers.iter().filter(|e| e.owner == self.1);
        let (n, last) = own
            .filter_map(Entry::rests)
            .fold((0, 0), |(n, last), since| (n + 1, since.max(last)));
        (n == count).then_some(last)
    }
    /// Ask those of this store that have everything to rest.
    pub fn ask(&self) {
        let mut state = self.0.lock().unwrap();
        let own = state.followers.iter_mut().filter(|e| e.owner == self.1);
        let wakes: Vec<_> = own
            .filter(|e| e.rests().is_some())
            .filter_map(|e| {
                e.asked = true;
                e.wake.take()
            })
            .collect();
        drop(state);
        wakes.into_iter().for_each(Waker::wake);
    }
    fn allocate(&self, proof: bool, connection: Option<Connection>) -> Option<Arc<Follower>> {
        let mut state = self.0.lock().unwrap();
        let proofs = state.followers.iter().filter(|e| e.proof).count();
        let occupied = state.followers.iter().filter(|e| e.holds()).count();
        // The release and its unique destination are decided by the same
        // lock. A competing proof can replace a claim, never take a second
        // place while the first is being retired.
        let mut turn = Turn::Here;
        let mut wake = None;
        if proof {
            if proofs >= 4 {
                return None;
            }
        } else if let Some((peer, preferred, start)) = connection
            && let Some(i) = state.followers.iter().position(|e| {
                e.owner == self.1 && matches!(e.connection, Some((key,..)) if key == peer)
            })
        {
            let e = &state.followers[i];
            let (_, winner, first) = e.connection?;
            // Opposite dials overlap only if both proofs started before
            // the handoff. For the same direction the newest proof wins.
            // A claim in the line has no place yet that it could give away.
            if start == WOKEN
                || e.turn == Turn::Next
                || (e.turn != Turn::Here || start < e.id) && (winner, first) > (preferred, start)
            {
                return None;
            }
            let e = &mut state.followers[i];
            wake = e.wake.take();
            if e.turn == Turn::Here {
                e.connection = None;
                e.idle = None;
                e.attempt.cancel();
                turn = Turn::After(e.id);
            } else {
                turn = e.turn;
                state.followers.swap_remove(i);
            }
        } else if occupied >= state.limit {
            let (_, _, start) = connection?;
            let idle = state
                .followers
                .iter_mut()
                .filter_map(|e| Some((e.rests()?, e)))
                .min_by_key(|(since, _)| *since);
            if let Some((_, e)) = idle {
                e.give_way();
                wake = e.wake.take();
                turn = Turn::After(e.id);
            } else if start == WOKEN {
                turn = Turn::Next;
            } else {
                return None;
            }
        }
        state.next = state.next.checked_add(1)?;
        let id = state.next;
        let attempt = Arc::new(Attempt::default());
        state.followers.push(Entry {
            owner: self.1.clone(),
            proof,
            connection,
            turn,
            id,
            attempt: attempt.clone(),
            idle: None,
            asked: false,
            wake: None,
            ticket: false,
        });
        drop(state);
        if let Some(w) = wake {
            w.wake()
        }
        Some(Arc::new(Follower {
            places: self.clone(),
            id,
            attempt,
        }))
    }
}
impl Follower {
    /// Its place is needed. Only a follower that has everything is asked.
    pub fn asked(&self) -> bool {
        self.entry(|e| e.asked)
    }
    fn entry(&self, f: impl Fn(&Entry) -> bool) -> bool {
        let state = self.places.0.lock().unwrap();
        state.followers.iter().any(|e| e.id == self.id && f(e))
    }
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.entry(|e| e.rests().is_some())
    }
    #[cfg(test)]
    pub fn has_page(&self) -> bool {
        self.entry(|e| e.ticket)
    }
    /// Every step of the session passes here. `idle` holds the position at
    /// which it has everything.
    pub fn observe(&self, idle: Option<&watch::Receiver<DeliveryPosition>>, wake: &Waker) {
        let mut state = self.places.0.lock().unwrap();
        let since = state.next;
        let Some(i) = state.followers.iter().position(|e| e.id == self.id) else {
            return;
        };
        let entry = &mut state.followers[i];
        entry.wake = Some(wake.clone());
        let Some(tip) = idle.filter(|_| !entry.ticket && !entry.attempt.cancelled()) else {
            entry.idle = None;
            return;
        };
        if entry.idle.is_some() {
            return;
        }
        entry.idle = Some((since, tip.clone()));
        state.next = since.saturating_add(1);
        if state.promise(self.id).is_some() {
            state.followers[i].give_way();
            wake.wake_by_ref();
        }
        state.moved.notify_one();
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
        let mut state = self.places.0.lock().unwrap();
        let i = state.followers.iter().position(|e| e.id == self.id);
        if !i.is_some_and(|i| state.followers.swap_remove(i).holds()) {
            return;
        }
        let heir = Turn::After(self.id);
        if !state.followers.iter().any(|e| e.turn == heir) {
            state.promise(self.id);
        }
        if let Some(next) = state.followers.iter_mut().find(|e| e.turn == heir) {
            next.turn = Turn::Here;
            let wake = next.wake.take();
            drop(state);
            if let Some(w) = wake {
                w.wake()
            }
        }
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
#[cfg(test)]
impl Places {
    fn alone(limit: usize) -> Self {
        Self::new(limit, Default::default())
    }
}
#[cfg(test)]
fn at(number: u64) -> DeliveryPosition {
    DeliveryPosition {
        generation: [0; 16],
        number,
        fingerprint: [0; 32],
    }
}
#[test]
fn same_peer_in_two_repositories_shares_capacity_only() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let a = Places::alone(2);
            let b = a.for_instance(Owner::default());
            let peer = SignerKey([1; 32]);
            let proofs = [
                a.proof().unwrap(),
                b.proof().unwrap(),
                a.proof().unwrap(),
                b.proof().unwrap(),
            ];
            assert!(a.proof().is_none() && b.proof().is_none());
            let x = a.replace(&proofs[0], peer, false).await.unwrap();
            // A wrong retirement would wait forever on x.
            let mut claim = std::pin::pin!(b.replace(&proofs[1], peer, false));
            let y = poll_fn(|cx| match claim.as_mut().poll(cx) {
                Poll::Ready(result) => Poll::Ready(result.unwrap()),
                Poll::Pending => panic!("unrelated peer displaced"),
            })
            .await;
            assert!(!x.attempt.cancelled());
            assert!(a.enter().is_none() && b.enter().is_none());
            let rights = x.ticket(65537, true).unwrap();
            let page = y.ticket(65537, false).unwrap();
            assert!(page.queued());
            drop(rights);
            assert!(!page.queued());
        })
}
#[test]
fn replacement_and_proof_limit() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let p = Places::alone(1);
            let proofs: Vec<_> = (0..4).map(|_| p.proof().unwrap()).collect();
            assert!(p.proof().is_none());
            let peer = SignerKey([1; 32]);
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
    let p = Places::alone(6);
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
    let places = Places::alone(6);
    let mut f: Vec<_> = (0..6).map(|_| places.enter().unwrap()).collect();
    assert!(places.enter().is_none());
    let (tx, rx) = watch::channel(at(0));
    let (_other, quiet) = watch::channel(at(0));
    struct Count(std::sync::atomic::AtomicUsize);
    impl std::task::Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let count = Arc::new(Count(0.into()));
    let wake = Waker::from(count.clone());
    f[0].observe(Some(&rx), Waker::noop());
    for i in [3, 2, 3] {
        f[i].observe(Some(&quiet), &wake)
    }
    tx.send_replace(at(1));
    let proof = places.proof().unwrap();
    let mut cx = std::task::Context::from_waker(Waker::noop());
    let mut next = std::pin::pin!(places.replace(&proof, SignerKey([7; 32]), false));
    assert!(next.as_mut().poll(&mut cx).is_pending());
    assert!(f[3].asked() && !f[3].attempt.cancelled());
    assert_eq!(count.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    drop(f.remove(3));
    assert!(
        places.enter().is_none(),
        "a newcomer stole the reserved place"
    );
    let Poll::Ready(Some(seventh)) = next.poll(&mut cx) else {
        panic!("the seventh peer did not get the release");
    };
    assert!(!seventh.attempt.cancelled());
    assert_eq!(
        places
            .0
            .lock()
            .unwrap()
            .followers
            .iter()
            .filter(|e| !e.proof)
            .count(),
        6
    );
}

#[test]
fn only_the_winning_successor_gets_the_release() {
    let p = Places::alone(1);
    let key = SignerKey([1; 32]);
    let other = SignerKey([2; 32]);
    let mut cx = std::task::Context::from_waker(Waker::noop());
    let proof = p.proof().unwrap();
    let Poll::Ready(Some(old)) = std::pin::pin!(p.replace(&proof, key, false)).poll(&mut cx) else {
        panic!("first connection");
    };
    let (_tx, quiet) = watch::channel(at(0));
    old.observe(Some(&quiet), cx.waker());
    let a = p.proof().unwrap();
    let b = p.proof().unwrap();
    let c = p.proof().unwrap();
    let mut first = std::pin::pin!(p.replace(&a, key, false));
    let mut last = std::pin::pin!(p.replace(&b, key, false));
    assert!(first.as_mut().poll(&mut cx).is_pending());
    assert!(last.as_mut().poll(&mut cx).is_pending());
    assert!(matches!(
        std::pin::pin!(p.replace(&c, other, false)).poll(&mut cx),
        Poll::Ready(None)
    ));
    drop(old);
    assert!(matches!(first.as_mut().poll(&mut cx), Poll::Ready(None)));
    assert!(matches!(last.poll(&mut cx), Poll::Ready(Some(_))));
}

#[test]
fn cancelled_replacement_does_not_leak_a_place() {
    let p = Places::alone(1);
    let key = SignerKey([1; 32]);
    let mut cx = std::task::Context::from_waker(Waker::noop());
    let proof = p.proof().unwrap();
    let Poll::Ready(Some(old)) = std::pin::pin!(p.replace(&proof, key, false)).poll(&mut cx) else {
        panic!("first connection");
    };
    let next = p.proof().unwrap();
    {
        let wait = std::pin::pin!(p.replace(&next, key, false));
        assert!(wait.poll(&mut cx).is_pending());
    }
    assert!(p.enter().is_none());
    drop(old);
    assert!(p.enter().is_some());
}

#[cfg(test)]
struct Line {
    places: Places,
    cx: std::task::Context<'static>,
}
#[cfg(test)]
impl Line {
    fn new(limit: usize) -> Self {
        Self {
            places: Places::alone(limit),
            cx: std::task::Context::from_waker(Waker::noop()),
        }
    }
    /// A connection that is new, and finds a place or none.
    fn meet(&mut self, peer: u8) -> Poll<Option<Arc<Follower>>> {
        let proof = self.places.proof().unwrap();
        std::pin::pin!(self.places.replace(&proof, SignerKey([peer; 32]), false)).poll(&mut self.cx)
    }
    fn wake(
        &self,
        peer: u8,
    ) -> std::pin::Pin<Box<impl Future<Output = Option<Arc<Follower>>> + use<>>> {
        let places = self.places.clone();
        Box::pin(async move { places.rejoin(SignerKey([peer; 32])).await })
    }
}
#[cfg(test)]
fn got(place: Poll<Option<Arc<Follower>>>) -> Arc<Follower> {
    let Poll::Ready(Some(place)) = place else {
        panic!("no place")
    };
    place
}

/// Peers that wake wait for a place in their order. Whoever comes later finds
/// none, also in the moment between the release and the next one's turn.
#[test]
fn nobody_passes_the_line_of_the_woken() {
    let mut line = Line::new(1);
    let held = got(line.meet(1));
    let (mut a, mut b) = (line.wake(2), line.wake(3));
    assert!(a.as_mut().poll(&mut line.cx).is_pending());
    assert!(b.as_mut().poll(&mut line.cx).is_pending());
    assert!(matches!(line.meet(4), Poll::Ready(None)));
    assert!(!held.asked(), "it still works");
    let (_tx, tip) = watch::channel(at(0));
    held.observe(Some(&tip), Waker::noop());
    assert!(held.asked(), "somebody has waited for this");
    assert!(matches!(line.meet(4), Poll::Ready(None)));
    drop(held);
    assert!(b.as_mut().poll(&mut line.cx).is_pending());
    let held = got(a.as_mut().poll(&mut line.cx));
    assert!(matches!(line.meet(4), Poll::Ready(None)));
    // One that ends without ever having been idle also gives to the line.
    drop((a, held));
    assert!(matches!(line.meet(4), Poll::Ready(None)));
    drop(got(b.as_mut().poll(&mut line.cx)));
    drop(b);
    got(line.meet(4));
}

/// The heir leaves before its turn. Its place goes to the line, once.
#[test]
fn a_place_without_its_heir_goes_to_the_line() {
    let mut line = Line::new(1);
    let held = got(line.meet(1));
    let (_tx, tip) = watch::channel(at(0));
    held.observe(Some(&tip), Waker::noop());
    let (mut a, mut b) = (line.wake(2), line.wake(3));
    assert!(a.as_mut().poll(&mut line.cx).is_pending());
    assert!(held.asked());
    assert!(b.as_mut().poll(&mut line.cx).is_pending());
    drop(a);
    drop(held);
    let held = got(b.as_mut().poll(&mut line.cx));
    assert!(matches!(line.meet(4), Poll::Ready(None)));
    drop((b, held));
    got(line.meet(4));
}

#[test]
fn a_woken_peer_loses_to_its_newer_connection() {
    let mut line = Line::new(2);
    let newer = got(line.meet(1));
    let woken = line.wake(1).as_mut().poll(&mut line.cx);
    assert!(matches!(woken, Poll::Ready(None)));
    assert!(!newer.attempt.cancelled());
    let _other = got(line.meet(2));
    // It waits already. The newer one has to come again.
    let mut woken = line.wake(3);
    assert!(woken.as_mut().poll(&mut line.cx).is_pending());
    assert!(matches!(line.meet(3), Poll::Ready(None)));
    drop(newer);
    got(woken.as_mut().poll(&mut line.cx));
}

#[test]
fn a_store_is_at_its_tip_with_every_lease() {
    let places = Places::alone(6);
    let other = places.for_instance(Owner::default());
    let own = [(); 2].map(|()| places.enter().unwrap());
    let far = other.enter().unwrap();
    let (tx, tip) = watch::channel(at(0));
    let (_still, quiet) = watch::channel(at(0));
    far.observe(Some(&quiet), Waker::noop());
    assert_eq!((places.at_tip(2), places.at_tip(1)), (None, None));
    let since = other.at_tip(1).unwrap();
    assert_eq!(other.at_tip(2), None, "somebody else has the other lease");
    own[0].observe(Some(&quiet), Waker::noop());
    own[1].observe(Some(&tip), Waker::noop());
    assert!(
        places.at_tip(2).unwrap() > since,
        "the other is idle for longer"
    );
    let page = own[0].ticket(65537, false).unwrap();
    assert_eq!(places.at_tip(2), None, "a page is on its way");
    drop(page);
    own[0].observe(Some(&quiet), Waker::noop());
    assert!(places.at_tip(2).is_some());
    tx.send_replace(at(1));
    assert_eq!(places.at_tip(2), None, "a commit for one of them");
    places.ask();
    assert!(own[0].asked() && !own[1].asked() && !far.asked());
}
