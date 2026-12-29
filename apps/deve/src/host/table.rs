//! Admission to stores. Only the process advances this machine. A closing
//! store still costs a place. A leftover folder bars just its own successor.
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum State {
    Opening,
    Open {
        leases: usize,
        since: Instant,
        /// Its peers have been asked to go, and each goes at its next step.
        /// True until one lease more, or none.
        leaving: bool,
    },
    Closing,
    Stuck,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Wait<K, W> {
    key: K,
    request: W,
    until: Instant,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(super) struct Table<K, W> {
    limit: usize,
    grace: Duration,
    rows: BTreeMap<K, State>,
    line: VecDeque<Wait<K, W>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Order<K, W> {
    Open(K),
    Attach(K, W),
    /// The store has no lease. The caller looks for a peer to wake one last
    /// time, then either calls [`Table::closing`] or issues a lease.
    Close(K),
    /// Only peers that have everything still hold leases. They can go.
    Park(K),
    Busy(W),
    Stuck(W),
}

impl<K: Ord + Clone, W> Table<K, W> {
    pub fn new(limit: usize, grace: Duration) -> Self {
        assert_ne!(limit, 0);
        Self {
            limit,
            grace,
            rows: BTreeMap::new(),
            line: VecDeque::new(),
        }
    }

    pub fn wait(&mut self, key: K, request: W, until: Instant) {
        self.line.push_back(Wait {
            key,
            request,
            until,
        });
    }

    /// A named start, before there can be any waiters.
    pub fn first(&mut self, key: K) {
        assert!(self.is_empty());
        self.rows.insert(key, State::Opening);
    }

    /// The opening itself and background work also have a lease.
    pub fn acquire(&mut self, key: &K) {
        let Some(State::Open {
            leases, leaving, ..
        }) = self.rows.get_mut(key)
        else {
            unreachable!("issuing a lease outside an open instance")
        };
        *leases += 1;
        *leaving = false;
    }

    /// The store is on its way out: an order to close it, or a fatal error
    /// that has stopped it already. Its clients must drain before the writer
    /// can finish. They cannot delay a later opening by sending a return for
    /// the old instance.
    pub fn closing(&mut self, key: &K) {
        let state = self.rows.get_mut(key).expect("running instance");
        assert!(matches!(state, State::Open { .. }));
        *state = State::Closing;
    }

    pub fn waiting(&self, key: &K) -> impl Iterator<Item = &W> {
        self.line
            .iter()
            .filter(move |w| &w.key == key)
            .map(|w| &w.request)
    }

    pub fn requests(&self) -> impl Iterator<Item = &W> {
        self.line.iter().map(|w| &w.request)
    }

    /// The shared attempt answered some of its callers. A different
    /// attempt (e.g. create after open) rejoins in original FIFO order,
    /// without charging the time spent opening to its capacity deadline.
    pub fn refused(
        &mut self,
        key: &K,
        until: Instant,
        mut matches: impl FnMut(&W) -> bool,
    ) -> Vec<W> {
        self.ended(key);
        let (mut taken, mut left) = (Vec::new(), VecDeque::new());
        for mut w in self.line.drain(..) {
            if &w.key == key {
                if matches(&w.request) {
                    taken.push(w.request);
                    continue;
                }
                w.until = until;
            }
            left.push_back(w);
        }
        self.line = left;
        taken
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K, &mut W) -> bool) {
        self.line.retain_mut(|w| keep(&w.key, &mut w.request));
    }

    pub fn opened(&mut self, key: &K, now: Instant) {
        let state = self.rows.get_mut(key).expect("opening");
        assert_eq!(*state, State::Opening);
        *state = State::Open {
            leases: 0,
            since: now,
            leaving: false,
        };
    }

    pub fn release(&mut self, key: &K, now: Instant) -> bool {
        let Some(State::Open {
            leases,
            since,
            leaving,
        }) = self.rows.get_mut(key)
        else {
            unreachable!("a lease bars closing")
        };
        *leases = leases.checked_sub(1).expect("lease returned once");
        if *leases == 0 {
            *since = now;
            *leaving = false;
        }
        *leases == 0
    }

    pub fn stuck(&mut self, key: &K) {
        let state = self.rows.get_mut(key).expect("closing");
        assert_eq!(*state, State::Closing);
        *state = State::Stuck;
    }

    /// A failed open or the end of the last thread.
    pub fn ended(&mut self, key: &K) {
        assert!(matches!(
            self.rows.remove(key),
            Some(State::Opening | State::Closing | State::Stuck)
        ));
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.line.is_empty()
    }

    fn occupied(&self) -> usize {
        self.rows.values().filter(|s| **s != State::Stuck).count()
    }

    fn oldest(&self) -> Option<(&K, Instant)> {
        self.rows
            .iter()
            .filter_map(|(k, s)| match s {
                State::Open {
                    leases: 0, since, ..
                } => Some((k, *since)),
                _ => None,
            })
            .min_by_key(|(_, t)| *t)
    }

    /// The capacity clock stops when the opening begins. A repair runs to
    /// completion. The client may still leave at its own deadline.
    pub fn deadline(&self) -> Option<Instant> {
        self.line
            .iter()
            .filter(|w| !matches!(self.rows.get(&w.key), Some(State::Opening)))
            .map(|w| w.until)
            .chain(self.oldest().map(|(_, t)| t + self.grace))
            .min()
    }

    /// Drain orders before accepting another event. Existing openings share
    /// one result. Only new openings compete for K and they do so in FIFO order.
    /// `at_tip` ranks a store whose leases, given in number, all belong to
    /// peers that have everything: the lower, the longer.
    pub fn next(
        &mut self,
        now: Instant,
        at_tip: impl Fn(&K, usize) -> Option<u64>,
    ) -> Option<Order<K, W>> {
        let mut head = None;
        for (i, w) in self.line.iter().enumerate() {
            match self.rows.get_mut(&w.key) {
                Some(State::Opening) => continue,
                Some(State::Stuck) => return Some(Order::Stuck(self.line.remove(i)?.request)),
                Some(State::Open { .. }) => {
                    let w = self.line.remove(i)?;
                    self.acquire(&w.key);
                    return Some(Order::Attach(w.key, w.request));
                }
                _ if now >= w.until => return Some(Order::Busy(self.line.remove(i)?.request)),
                None if head.is_none() => head = Some(&w.key),
                _ => {}
            }
        }
        if let Some(key) = head
            && self.occupied() < self.limit
        {
            self.rows.insert(key.clone(), State::Opening);
            return Some(Order::Open(key.clone()));
        }
        let pressure = head.is_some() && !self.rows.values().any(|s| *s == State::Closing);
        if let Some((key, since)) = self.oldest() {
            let due = pressure || now >= since + self.grace;
            return due.then(|| Order::Close(key.clone()));
        }
        let asked = |s: &State| matches!(s, State::Open { leaving: true, .. });
        if !pressure || self.rows.values().any(asked) {
            return None;
        }
        let idle = self.rows.iter().filter_map(|(key, s)| match s {
            State::Open { leases, .. } => Some((at_tip(key, *leases)?, key)),
            _ => None,
        });
        let key = idle.min()?.1.clone();
        let Some(State::Open { leaving, .. }) = self.rows.get_mut(&key) else {
            unreachable!("just seen open")
        };
        *leaving = true;
        Some(Order::Park(key))
    }
}

#[cfg(test)]
mod tests;
