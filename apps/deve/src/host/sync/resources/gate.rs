//! One published answer shared by socket handoffs and the engine thread.
use super::rights::{RESERVE, Rights};
use crate::host::engine::{HostClock, turns::Attempt};
use deve_ledger::store::{Reader, StoreError};
use deve_model::{
    SignerKey,
    wire::sync::{Abort, Verdict},
};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Notify, watch};

pub(in crate::host) struct Authority {
    pub(super) root: SignerKey,
    pub(super) me: SignerKey,
    pub(super) reader: Reader,
    clock: HostClock,
    state: Mutex<Published>,
    dirty: AtomicBool,
    changes: watch::Sender<()>,
    /// The same, for peers that have no session.
    moved: Arc<Notify>,
}
struct Published {
    rights: Rights,
    tried: std::collections::BTreeSet<deve_model::OpId>,
    awaiting_grant: bool,
    sessions: Vec<(SignerKey, Weak<Attempt>)>,
}
pub(in crate::host) struct Lease {
    authority: Arc<Authority>,
    peer: SignerKey,
}
impl Authority {
    pub(super) fn new(
        reader: Reader,
        root: SignerKey,
        me: SignerKey,
        clock: HostClock,
        moved: Arc<Notify>,
    ) -> Self {
        Self {
            moved,
            root,
            me,
            reader,
            clock,
            dirty: AtomicBool::new(true),
            changes: watch::channel(()).0,
            state: Mutex::new(Published {
                rights: Rights::default(),
                tried: Default::default(),
                awaiting_grant: false,
                sessions: Vec::new(),
            }),
        }
    }
    /// The engine thread also takes this lock, for a moment. Only a lock that this thread itself
    /// holds is never given up while it waits here.
    #[cfg(test)]
    pub(in crate::host::sync) fn check_callback(&self) {
        let begun = std::time::Instant::now();
        while self.state.try_lock().is_err() {
            assert!(
                begun.elapsed() < std::time::Duration::from_secs(10),
                "transport called under the rights lock"
            );
            std::thread::yield_now();
        }
    }
    pub(in crate::host) fn changed(&self) {
        self.dirty.store(true, Ordering::Release)
    }
    pub(in crate::host) fn publish(&self) -> Result<(), StoreError> {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let result = Rights::read(&self.reader, self.root);
        let mut state = self.state.lock().unwrap();
        let error = match result {
            Ok(mut r) => {
                r.blocked_at = state.rights.blocked_at.filter(|&n| r.pending.bytes >= n);
                state.rights = r;
                None
            }
            Err(e) => {
                state.rights.unavailable = true;
                Some(e)
            }
        };
        self.retire(&mut state);
        error.map_or(Ok(()), Err)
    }
    fn retire(&self, state: &mut Published) {
        let now = (self.clock)();
        if !state.tried.is_empty() && state.rights.live_ids(self.me, now).next().is_none() {
            state.awaiting_grant = true;
        }
        state.sessions.retain(|(key, attempt)| {
            let Some(a) = attempt.upgrade() else {
                return false;
            };
            if state.rights.verdict(self.me, *key, now) != Verdict::Yes {
                a.cancel()
            }
            !a.cancelled()
        });
        self.changes.send_replace(());
        self.moved.notify_one();
    }
    /// When the right of this peer ends (0: never), if it has one now.
    pub(in crate::host) fn until(&self, peer: SignerKey) -> Option<u64> {
        self.inspect(|r, now| r.until(self.me, peer, now))
    }
    // Keep attempt history only. A dial still needs a fresh ledger verdict.
    pub(in crate::host) fn begin_dial(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        let now = (self.clock)();
        let grants: Vec<_> = state.rights.live_ids(self.me, now).collect();
        if grants.is_empty() && !state.tried.is_empty() {
            state.awaiting_grant = true
        }
        if state.rights.unavailable
            || state.rights.pending.bytes >= RESERVE
            || (state.awaiting_grant && grants.iter().all(|id| state.tried.contains(id)))
        {
            return false;
        }
        state.awaiting_grant = false;
        state.tried.extend(grants);
        true
    }
    pub(super) fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }
    pub(super) fn inspect<T>(&self, f: impl FnOnce(&Rights, Option<u64>) -> T) -> T {
        let state = self.state.lock().unwrap();
        f(&state.rights, (self.clock)())
    }
    // Reserve the worst case before the transaction. Only the single
    // writer calls this. Duplicate IDs have already been removed.
    pub(in crate::host::sync) fn room(&self, bytes: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        let used = s.rights.pending.bytes;
        if used.saturating_add(bytes) <= RESERVE {
            return true;
        }
        s.rights.blocked_at = Some(used);
        self.retire(&mut s);
        false
    }
    pub(in crate::host) fn attach(
        self: &Arc<Self>,
        a: &Arc<Attempt>,
        peer: SignerKey,
    ) -> Result<(), Abort> {
        let mut s = self.state.lock().unwrap();
        if s.rights.verdict(self.me, peer, (self.clock)()) != Verdict::Yes {
            return Err(Abort::Authority);
        }
        a.lease
            .set(Lease {
                authority: self.clone(),
                peer,
            })
            .map_err(|_| Abort::Reset)?;
        s.sessions.retain(|(_, old)| old.strong_count() != 0);
        s.sessions.push((peer, Arc::downgrade(a)));
        Ok(())
    }
}

impl Attempt {
    pub(in crate::host) fn allowed(&self) -> Result<(), Abort> {
        let Some(lease) = self.lease.get() else {
            return Ok(());
        };
        let auth = &lease.authority;
        let mut state = auth.state.lock().unwrap();
        let verdict = state.rights.verdict(auth.me, lease.peer, (auth.clock)());
        if verdict == Verdict::NoLocalGrant {
            state.awaiting_grant = true
        }
        if self.cancelled() || verdict != Verdict::Yes {
            self.cancel();
            Err(Abort::Authority)
        } else {
            Ok(())
        }
    }
    // Split an Open page at a root original. The reserve can never
    // be used by the next ordinary slot in this visit.
    pub(in crate::host) fn intake_limits(
        &self,
        input: &[deve_ledger::store::PeerFrame<'_>],
        mut caps: deve_ledger::store::Pending,
    ) -> Result<(deve_ledger::store::Pending, usize), Abort> {
        let Some(l) = self.lease.get() else {
            return Ok((caps, input.len()));
        };
        let auth = &l.authority;
        let root = input.iter().position(|f| {
            let Ok((d, _)) = deve_ledger::decode_frame(f.wire) else {
                return false;
            };
            d.op.signer == auth.root && super::rights::Kind::of(&d.op.payload).is_some()
        });
        if root == Some(0) {
            let wire = input[0].wire;
            let (d, sig) = deve_ledger::decode_frame(wire).map_err(|_| Abort::Copy)?;
            deve_ledger::check_binding(&d.op, &auth.reader.repo(), &auth.root)
                .map_err(|_| Abort::Copy)?;
            deve_ledger::verify_op(&wire[4..wire.len() - 64], &auth.root, sig)
                .map_err(|_| Abort::Copy)?;
            if !auth.inspect(|r, _| r.is_revocation(d.id).is_some())
                && !auth.room(wire.len() as u64)
            {
                return Err(Abort::Limit);
            }
            return Ok((
                deve_ledger::store::Pending {
                    rows: u64::MAX,
                    bytes: u64::MAX,
                },
                1,
            ));
        }
        let extra = auth.inspect(|r, _| r.pending);
        caps.bytes = caps.bytes.saturating_add(extra.bytes);
        caps.rows = caps.rows.saturating_add(extra.rows);
        Ok((caps, root.unwrap_or(input.len())))
    }
    pub(in crate::host) fn changes(&self) -> Option<watch::Receiver<()>> {
        self.lease.get().map(|l| l.authority.changes())
    }
}
