//! D119 testkit. Observe actual unsynced writes below the comparing disk.
//! The scope is local to the writer thread, including on unwind.
use redb::{BackendError, StorageBackend, backends::FileBackend};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io,
};

/// A fault on a one-based, non-header write in this scope.
#[derive(Clone, Copy)]
pub enum Damage {
    /// Flip one bit of the given byte (modulo the write size).
    Flip(usize),
    /// Report success but leave the old bytes in place.
    Lose,
    /// Report a real backend error.
    Full,
}

/// The non-header writes read back before the next sync.
#[derive(Default)]
pub struct Trace {
    /// One-based write ordinals, in sorted order.
    pub reread: BTreeSet<usize>,
    /// Number of injected faults that actually ran.
    pub hits: usize,
}

#[derive(Default)]
struct Probe {
    plan: Vec<(usize, Damage)>,
    writes: usize,
    pending: BTreeMap<u64, usize>,
    trace: Trace,
}

thread_local! {
    static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
}

/// Run under a physical fault plan. Stores opened inside the scope use
/// a zero-byte redb cache to exercise transaction spills and cold reads.
/// Use an empty plan for the discovery pass.
pub fn trace<T>(plan: &[(usize, Damage)], run: impl FnOnce() -> T) -> (T, Trace) {
    struct Reset(Option<Probe>);
    impl Drop for Reset {
        fn drop(&mut self) {
            PROBE.replace(self.0.take());
        }
    }
    let _reset = Reset(PROBE.replace(Some(Probe {
        plan: plan.to_vec(),
        ..Probe::default()
    })));
    let out = run();
    (out, PROBE.take().unwrap().trace)
}

pub(super) fn configure(builder: &mut redb::Builder) {
    if PROBE.with_borrow(Option::is_some) {
        builder.set_cache_size(0);
    }
}

pub(super) fn read(offset: u64) {
    PROBE.with_borrow_mut(|probe| {
        if let Some(probe) = probe
            && let Some(n) = probe.pending.get(&offset)
        {
            probe.trace.reread.insert(*n);
        }
    });
}

pub(super) fn synced() {
    PROBE.with_borrow_mut(|probe| {
        if let Some(probe) = probe {
            probe.pending.clear();
        }
    });
}

pub(super) fn write(file: &FileBackend, offset: u64, data: &[u8]) -> Result<(), BackendError> {
    let fault = PROBE.with_borrow_mut(|probe| {
        let probe = probe.as_mut()?;
        if offset == 0 || data.is_empty() {
            return None;
        }
        probe.writes += 1;
        probe.pending.insert(offset, probe.writes);
        let (_, fault) = probe.plan.iter().find(|(i, _)| *i == probe.writes)?;
        probe.trace.hits += 1;
        Some(*fault)
    });
    match fault {
        None => file.write(offset, data),
        Some(Damage::Flip(byte)) => {
            let mut changed = data.to_vec();
            changed[byte % data.len()] ^= 1;
            file.write(offset, &changed)
        }
        Some(Damage::Lose) => Ok(()),
        Some(Damage::Full) => Err(io::Error::from(io::ErrorKind::StorageFull).into()),
    }
}
