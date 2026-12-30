//! One marker in the local rotation. Nothing here waits for a peer.
use super::{Arc, AtomicBool, Engine, Ordering, Queue, StoreError, VecDeque, Work, oneshot};

#[derive(Default)]
pub(in crate::host) struct Attempt {
    pub(in crate::host) lease: std::sync::OnceLock<crate::host::sync::resources::Lease>,
    cancelled: AtomicBool,
    reverse: AtomicBool,
}
impl Attempt {
    pub(in crate::host) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release)
    }
    pub(in crate::host) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

type Answer = Box<dyn FnOnce() + Send>;
type Action = Box<dyn FnOnce(&mut Engine) -> Result<Answer, StoreError> + Send>;
pub(in crate::host) struct Visit {
    _lease: super::Lease,
    pub peer: Arc<Attempt>,
    reverse: bool,
    pub work: Action,
}

impl Queue {
    pub(in crate::host) fn visit<T: Send + 'static>(
        &self,
        peer: &Arc<Attempt>,
        reverse: bool,
        work: impl FnOnce(&mut Engine) -> Result<T, StoreError> + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tx, rx) = oneshot::channel();
        self.send(Work::Sync(Visit {
            _lease: self.lease.clone(),
            peer: peer.clone(),
            reverse,
            work: Box::new(move |engine| {
                let result = work(engine)?;
                Ok(Box::new(move || {
                    let _ = tx.send(result);
                }))
            }),
        }));
        rx
    }
}

#[derive(Default)]
pub(super) struct Turns {
    jobs: VecDeque<Visit>,
    ahead: Option<VecDeque<u64>>,
    last: usize,
}
impl Turns {
    pub fn push(&mut self, v: Visit) {
        self.jobs.push_back(v)
    }
    pub fn next(&mut self, locals: impl Iterator<Item = u64> + Clone) -> Option<Visit> {
        self.jobs.retain(|v| !v.peer.cancelled());
        if self.jobs.is_empty() {
            self.ahead = None;
            return None;
        }
        let ahead = self.ahead.get_or_insert_with(|| locals.clone().collect());
        // A previously blocked client may regain reply space ahead of
        // another front. Preserve ring order without skipping that front.
        ahead.retain(|id| locals.clone().any(|n| n == *id));
        if !ahead.is_empty() {
            if let Some(i) = ahead
                .iter()
                .position(|id| Some(*id) == locals.clone().next())
            {
                ahead.remove(i);
            }
            return None;
        }
        self.ahead = None;
        let key = |v: &Visit| Arc::as_ptr(&v.peer) as usize;
        let (i, _) = self.jobs.iter().enumerate().min_by_key(|(_, v)| {
            let id = key(v);
            (
                id <= self.last,
                id,
                v.reverse != v.peer.reverse.load(Ordering::Relaxed),
            )
        })?;
        let visit = self.jobs.remove(i)?;
        self.last = key(&visit);
        visit.peer.reverse.store(!visit.reverse, Ordering::Relaxed);
        Some(visit)
    }
}

#[test]
fn one_marker_for_ready_peers() {
    for count in [1, 2, 6] {
        let mut turns = Turns::default();
        let peers: Vec<_> = (0..count).map(|_| Arc::new(Attempt::default())).collect();
        let enqueue = |peer: &Arc<Attempt>, reverse| Visit {
            _lease: super::Lease::isolated(),
            peer: peer.clone(),
            reverse,
            work: Box::new(|_| unreachable!()),
        };
        for p in &peers {
            for lane in [true, false] {
                turns.push(enqueue(p, lane))
            }
        }
        let mut order = Vec::new();
        for _ in 0..2 * count {
            let v = turns.next(std::iter::empty()).unwrap();
            order.push((Arc::as_ptr(&v.peer), v.reverse));
            turns.push(v);
        }
        for i in 0..count {
            assert_eq!(order[i + count], (order[i].0, true));
            assert!(!order[i].1);
        }
        // Client 2 recovers reply space between two already ready fronts.
        assert!(turns.next([1, 3].into_iter()).is_none());
        assert!(turns.next([2, 3, 1].into_iter()).is_none());
        assert!(turns.next([3, 1, 2].into_iter()).is_none());
        let v = turns.next([1, 2, 3].into_iter()).unwrap();
        turns.push(v);
        for q in 0..8 {
            let mut visits = 1; // arrival during the preceding visit
            let mut served = 0;
            for _ in 0..2 * (q + 1) {
                if let Some(v) = turns.next([7].into_iter()) {
                    visits += 1;
                    turns.push(v)
                } else {
                    served += 1;
                    assert!(visits <= served);
                }
            }
            assert_eq!(served, q + 1);
        }
        for peer in peers {
            peer.cancel()
        }
        assert!(turns.next(std::iter::empty()).is_none());
    }
}
