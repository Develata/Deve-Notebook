//! Peers that have everything. Each keeps its connection and one row here,
//! and nothing of its store, which can close. A row leaves when its store
//! says something else than the peer has confirmed, and takes a lease with
//! it: what was seen once is served, whatever the store says next.
use super::{peer::Peer, resources::rights::live};
use crate::host::{
    Config,
    engine::{HostClock, Queue},
    lease::Key,
    log::OWNER,
};
use deve_ledger::store::DeliveryPosition;
use deve_model::{SignerKey, wire::sync::Abort};
use std::task::{Context, Poll};
use tokio::{
    sync::oneshot,
    task::{Id, JoinSet},
};

/// An idle lane is not enough: the peer must have everything, and we too.
pub(super) fn can_park(quiet: bool, complete: bool, gap: bool) -> bool {
    quiet && complete && !gap
}

/// What a store says to one peer: how far it has come, the whole position and
/// not only its number, and when the right to hear more ends (0: never).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::host) struct Standing {
    pub at: DeliveryPosition,
    pub until: u64,
}

struct Row {
    /// Its task, which may have ended already.
    id: Id,
    key: Key,
    peer: SignerKey,
    standing: Standing,
    /// A lease to go on with. `None`: somebody else needs the row. Dropped:
    /// the connection ends without a word.
    wake: oneshot::Sender<Option<Queue>>,
}

/// How a peer comes back to the process.
pub(in crate::host) enum Back {
    /// Its store has something for it.
    Woken(Box<Peer>, Queue),
    /// It has something to say. Its store may be closed.
    Spoke(Key, Box<Peer>),
    Ended,
}

pub(in crate::host) struct Parking {
    pub limit: usize,
    clock: HostClock,
    /// The oldest first.
    rows: Vec<Row>,
    tasks: JoinSet<Back>,
}

impl Parking {
    pub fn new(config: &Config, clock: HostClock) -> Self {
        Self {
            limit: config.parked(),
            clock,
            rows: Vec::new(),
            tasks: JoinSet::new(),
        }
    }

    #[cfg(test)]
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
    #[cfg(test)]
    pub fn tasks(&self) -> usize {
        self.tasks.len()
    }

    /// No connection is left here.
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Take a peer whose session has nothing left to do. `others` have no
    /// store either, and count.
    pub fn admit(&mut self, key: Key, mut peer: Box<Peer>, until: u64, others: usize) {
        self.rows.retain(|r| r.key != key || r.peer != peer.key);
        while self.rows.len() + others >= self.limit {
            if self.rows.is_empty() {
                return self.leave(peer);
            }
            let _ = self.rows.remove(0).wake.send(None);
        }
        let (wake, woken) = oneshot::channel();
        let standing = Standing {
            at: peer.at(),
            until,
        };
        let (name, own) = (peer.key, key.clone());
        let clock = self.clock.clone();
        let task = self.tasks.spawn_local(OWNER.scope(key.clone(), async move {
            let allowed = || live(Some(until), clock());
            match peer.rest(allowed, woken).await {
                Ok(Some(Ok(Some(queue)))) => Back::Woken(peer, queue),
                Ok(Some(Ok(None))) => {
                    peer.wire.leave(Abort::Busy).await;
                    Back::Ended
                }
                Ok(None) => Back::Spoke(own, peer),
                Ok(Some(Err(_))) | Err(_) => Back::Ended,
            }
        }));
        self.rows.push(Row {
            id: task.id(),
            key,
            peer: name,
            standing,
            wake,
        });
    }

    /// Wake whom the open store at `key` has something for, each with a lease
    /// of its own. A peer without a right hears no more.
    pub fn compare(
        &mut self,
        key: &Key,
        now: impl Fn(SignerKey) -> Option<Standing>,
        mut lease: impl FnMut() -> Queue,
    ) {
        let moved = |r: &mut Row| r.key == *key && now(r.peer) != Some(r.standing);
        for row in self.rows.extract_if(.., moved) {
            if now(row.peer).is_some() {
                let _ = row.wake.send(Some(lease()));
            }
        }
    }

    /// The store at `key` has failed.
    pub fn fail(&mut self, key: &Key) {
        self.rows.retain(|r| r.key != *key);
    }

    /// Nobody can serve this peer now.
    pub fn leave(&mut self, mut peer: Box<Peer>) {
        self.tasks.spawn_local(async move {
            peer.wire.leave(Abort::Busy).await;
            Back::Ended
        });
    }

    pub fn poll_back(&mut self, cx: &mut Context<'_>) -> Poll<Option<Back>> {
        self.tasks.poll_join_next_with_id(cx).map(|done| {
            let (id, back) = done?.expect("peer at rest");
            self.rows.retain(|r| r.id != id);
            Some(back)
        })
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.tasks.abort_all();
    }
}

#[test]
fn quiet_is_not_enough() {
    for bits in 0..8 {
        assert_eq!(
            can_park(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0),
            bits == 3
        );
    }
}
