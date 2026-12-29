//! A runtime directory is specific to one locked store. Only an enabled
//! host creates it. An ordinary host can still sweep a previous crash.
use super::{
    comparison::Comparison,
    places::Places,
    scratch::Files,
    session::{Binding, Progress, Retry, Session},
};
use crate::host::{Config, engine::Worker};
use deve_core::sync::MemoryShare;
use deve_ledger::store::{Pending, Reader, Store};
use deve_model::wire::sync::{Abort, EndPoint, ITEMS};
use deve_protocol::server::Admission;
use std::{io, path::Path, rc::Rc};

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
    memory: MemoryShare,
    writer: std::sync::Arc<deve_core::sync::Reservation>,
    disk: usize,
    places: Places,
    comparison: Comparison,
    admission: Admission,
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
        cfg: &Config,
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

    pub(in crate::host) fn attach(prepared: Prepared, cfg: &Config) -> Option<Self> {
        let allowance = cfg
            .memory
            .map_or(512_000_000, |m| m.bytes.clamp(128_000_000, 4_096_000_000));
        let scale = |n: u64| (n * allowance / 512_000_000) as usize;
        let followers = scale(6);
        // The writer is serial. Reserve its largest input vector and
        // outcomes before scratch runs can fill the entire allowance.
        let memory = MemoryShare::new(scale(4 << 20));
        let allowance = ITEMS
            * (std::mem::size_of::<deve_ledger::store::PeerFrame>()
                + std::mem::size_of::<Option<deve_ledger::Response>>());
        let writer = std::sync::Arc::new(memory.reserve(allowance).ok()?);
        Some(Self {
            authority: prepared.authority,
            files: prepared.files,
            reader: prepared.reader,
            memory,
            writer,
            disk: scale(384 << 20) / followers,
            places: Places::new(followers),
            comparison: Comparison::start(followers),
            admission: Admission::new(cfg.limits.clone()).ok()?,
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
    #[cfg(test)]
    pub(super) fn open(
        &self,
        worker: &Worker,
        binding: Binding,
        local: EndPoint,
        retry: Rc<Retry>,
        report: impl Fn(bool, &Progress) + 'static,
    ) -> Result<Session, Abort> {
        let follower = self.places.enter().ok_or(Abort::Busy)?;
        self.session(worker, binding, local, retry, report, follower)
    }
    fn session(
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
            comparison: self.comparison.clone(),
            binding,
            local,
            queue: worker.queue.clone(),
            tip: worker.tip.clone(),
            opening: worker.hello.clone(),
            reader: self.reader.clone(),
            follower,
            #[cfg(test)]
            witness_pool: None,
            pool: self.memory.follower(self.disk, self.files.clone()),
            writer: self.writer.clone(),
            permit: self.admission.reserve().ok_or(Abort::Busy)?,
            caps: Pending::PEER_LIMITS,
            slots: ITEMS,
            report: Box::new(report),
        })
    }
}
