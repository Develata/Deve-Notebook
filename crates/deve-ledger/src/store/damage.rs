//! D119 testkit. Observe actual unsynced writes below the comparing disk.
//! The scope is local to the writer thread, including on unwind.
use super::guard::BLOCK;
use redb::{BackendError, StorageBackend, backends::FileBackend};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io,
};

/// A fault on a one-based, nonempty write in this scope.
#[derive(Clone, Copy)]
pub enum Damage {
    /// Flip one bit of the given byte (modulo the write size).
    Flip(usize),
    /// Report success but leave the old bytes in place.
    Lose,
    /// Report a real backend error.
    Full,
}

/// Physical writes observed during this scope.
#[derive(Default)]
pub struct Trace {
    /// Writes touching the header block, including the commit selector.
    pub headers: BTreeSet<usize>,
    /// Writes whose blocks were read before the next sync. A later write
    /// may have overwritten some or all of the original bytes.
    pub reread: BTreeSet<usize>,
    /// Number of injected faults that actually ran.
    pub hits: usize,
}

#[derive(Default)]
struct Probe {
    plan: Vec<(usize, Damage)>,
    writes: usize,
    pending: BTreeMap<u64, Vec<usize>>,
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

// Guard has already checked the end against the current file length.
fn blocks(offset: u64, len: usize) -> std::ops::Range<u64> {
    let first = offset / BLOCK as u64;
    let after = if len == 0 {
        first
    } else {
        (offset + len as u64).div_ceil(BLOCK as u64)
    };
    first..after
}

pub(super) fn read(offset: u64, len: usize) {
    PROBE.with_borrow_mut(|probe| {
        if let Some(probe) = probe {
            for block in blocks(offset, len) {
                if let Some(ordinals) = probe.pending.remove(&block) {
                    probe.trace.reread.extend(ordinals);
                }
            }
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
        if data.is_empty() {
            return None;
        }
        probe.writes += 1;
        if offset < BLOCK as u64 {
            probe.trace.headers.insert(probe.writes);
        }
        for block in blocks(offset, data.len()) {
            probe.pending.entry(block).or_default().push(probe.writes);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(dir: &crate::store::tests::Directory) -> FileBackend {
        let file = std::fs::File::create_new(dir.0.join("disk")).unwrap();
        file.set_len(8192).unwrap();
        FileBackend::new(file)
    }

    #[test]
    fn the_header_is_a_fault_target() {
        let dir = crate::store::tests::Directory::new();
        let file = backend(&dir);
        let ((), seen) = trace(&[(1, Damage::Lose)], || write(&file, 0, &[1]).unwrap());
        assert_eq!(seen.hits, 1);
        assert_eq!(seen.headers, [1].into());
        let mut byte = [1];
        file.read(0, &mut byte).unwrap();
        assert_eq!(byte, [0]);
    }

    #[test]
    fn reread_tracks_overlapping_blocks() {
        let dir = crate::store::tests::Directory::new();
        let file = backend(&dir);
        let ((), seen) = trace(&[], || {
            write(&file, 4095, &[1; 2]).unwrap();
            read(4096, 1);
            write(&file, 4096, &[1]).unwrap();
            write(&file, 4097, &[2]).unwrap();
            read(4095, 2);
            write(&file, 4098, &[3]).unwrap();
            read(0, 4096);
            read(4098, 0);
            synced();
            read(4098, 1);
        });
        assert_eq!(seen.reread, [1, 2, 3].into());
    }
}
