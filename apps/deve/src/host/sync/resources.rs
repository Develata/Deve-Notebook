//! A runtime directory is specific to one locked store. Only an enabled
//! host creates it. An ordinary host can still sweep a previous crash.
use super::{
    comparison::Comparison,
    places::Places,
    scratch::{Files, Mounts},
    session::{Binding, Progress, Retry, Session},
};
use crate::host::{Config, engine::Worker};
use deve_core::sync::MemoryShare;
use deve_ledger::store::{Pending, Reader, Store};
use deve_model::wire::sync::{Abort, EndPoint, ITEMS};
use deve_protocol::server::Admission;
use std::{cell::RefCell, io, path::Path, rc::Rc, sync::Weak};

pub(in crate::host) mod early;
mod gate;
mod rights;
pub(in crate::host) use gate::{Authority, Lease};
use std::sync::Arc;

const FLOOR: u64 = 256_000_000;
/// Constructed under the store lock, on its writer thread.
pub(in crate::host) struct Prepared {
    authority: Option<Arc<Authority>>,
    root: deve_model::SignerKey,
    files: Files,
    reader: Reader,
}

pub(in crate::host) struct Resources {
    pub(in crate::host) authority: Option<Arc<Authority>>,
    files: Files,
    reader: Reader,
    pub(super) places: Places,
    pools: Rc<Pools>,
    writer: RefCell<Weak<deve_core::sync::Reservation>>,
}

/// The process owns the only comparison FIFO, work space and page queue.
/// The per-store handles below have no way to discover another store.
pub(in crate::host) struct Pools {
    pub(in crate::host) admission: Admission,
    memory: MemoryShare,
    disk: usize,
    places: Places,
    comparison: Comparison,
    mounts: RefCell<Mounts>,
}
impl Prepared {
    #[cfg(test)]
    pub(super) fn exhausted(&mut self) -> bool {
        let pool = MemoryShare::new(0).follower(0, self.files.clone());
        matches!(
            deve_core::sync::Frozen::capture(&self.reader, &pool),
            Err(deve_core::sync::Error::Limit)
        )
    }
}
impl Resources {
    pub(in crate::host) fn prepare(
        store: &Store,
        cfg: &crate::host::Repository,
        runtime: &Path,
        token: &str,
        enabled: bool,
        report: impl FnOnce(io::Result<usize>),
    ) -> Option<Prepared> {
        let path = runtime.join(format!("{token}.sync"));
        if !enabled && matches!(path.try_exists(), Ok(false)) {
            return None;
        }
        if !matches!((runtime.canonicalize(),cfg.store.canonicalize()),(Ok(r),Ok(s)) if !r.starts_with(&s) && store.repo()==cfg.repo)
        {
            report(Err(io::ErrorKind::InvalidInput.into()));
            return None;
        }
        let files = Files::prepare(store, &path, FLOOR, report)?;
        Some(Prepared {
            root: store.root_key(),
            authority: None,
            files,
            reader: store.reader(),
        })
    }

    pub(in crate::host) fn attach(
        mut prepared: Prepared,
        pools: Rc<Pools>,
        owner: crate::host::instance::Owner,
    ) -> Self {
        prepared.files.join(&mut pools.mounts.borrow_mut());
        Self {
            authority: prepared.authority,
            files: prepared.files,
            reader: prepared.reader,
            places: pools.places.for_instance(owner),
            pools,
            writer: Default::default(),
        }
    }

    // Only one batch runs on a writer at a time. Hold room until its last
    // follower and the last slice already sent to that writer are gone.
    fn writer(&self) -> Result<Arc<deve_core::sync::Reservation>, Abort> {
        let mut slot = self.writer.borrow_mut();
        if let Some(charge) = slot.upgrade() {
            return Ok(charge);
        }
        let bytes = ITEMS
            * (std::mem::size_of::<deve_ledger::store::PeerFrame>()
                + std::mem::size_of::<Option<deve_ledger::Response>>());
        let charge = Arc::new(self.pools.memory.reserve(bytes).map_err(|_| Abort::Busy)?);
        *slot = Arc::downgrade(&charge);
        Ok(charge)
    }
}
impl Pools {
    pub(in crate::host) fn new(cfg: &Config, admission: Admission) -> Rc<Self> {
        let allowance = cfg
            .memory
            .map_or(512_000_000, |m| m.bytes.clamp(128_000_000, 4_096_000_000));
        let scale = |n: u64| (n * allowance / 512_000_000) as usize;
        let followers = scale(6);
        Rc::new(Self {
            admission,
            disk: scale(384 << 20) / followers,
            memory: MemoryShare::new(scale(4 << 20)),
            places: Places::new(followers),
            comparison: Comparison::start(followers),
            mounts: Default::default(),
        })
    }
}
impl Prepared {
    pub(in crate::host) fn activate(
        &mut self,
        me: deve_model::SignerKey,
        clock: crate::host::engine::HostClock,
    ) -> Arc<Authority> {
        let a = Arc::new(Authority::new(self.reader.clone(), self.root, me, clock));
        self.authority = Some(a.clone());
        a
    }
}
impl Resources {
    pub(super) fn session(
        &self,
        worker: &Worker,
        binding: Binding,
        local: EndPoint,
        retry: Rc<Retry>,
        report: impl Fn(bool, &Progress) + 'static,
        follower: Arc<super::places::Follower>,
    ) -> Result<Session, Abort> {
        Ok(Session {
            #[cfg(test)]
            handoff: Box::new(|_| true),
            #[cfg(test)]
            ignore: Box::new(|_| false),
            #[cfg(test)]
            after_empty: None,
            #[cfg(test)]
            before_slice: None,
            retry,
            comparison: self.pools.comparison.clone(),
            binding,
            local,
            queue: worker.queue.clone(),
            tip: worker.tip.clone(),
            opening: worker.hello.clone(),
            reader: self.reader.clone(),
            follower,
            #[cfg(test)]
            witness_pool: None,
            pool: self
                .pools
                .memory
                .follower(self.pools.disk, self.files.clone()),
            writer: self.writer()?,
            admission: self.pools.admission.clone(),
            caps: Pending::PEER_LIMITS,
            slots: ITEMS,
            report: Box::new(report),
        })
    }
}
