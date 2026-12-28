//! A run grows geometrically in RAM, then moves once to a private tape.
//! Binary carries keep at most one sorted run per size, even with one
//! record of memory. A lookup never trusts a partial merge.
use super::{Error, Result};
use deve_model::OpId;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

/// Fixed-width sortable sync metadata. No original payloads.
pub type Block = [u8; 72];

/// Host implementation must bind each checked block to its tape and offset.
/// A failed operation invalidates the entire job. Drop deletes the tape.
pub trait Tape: Send + Sync {
    /// Append exactly one block.
    fn append(&mut self, block: &Block) -> Result<()>;
    /// Read one verified block, or fail.
    fn read(&self, index: usize) -> Result<Block>;
}

/// Private temporary storage, without ledger or path knowledge in core.
pub trait Spill: Send + Sync {
    /// Open an empty disposable tape.
    fn open(&self) -> Result<Box<dyn Tape>>;
}

/// A host's single budget for run storage and concurrent writer work.
#[derive(Clone)]
pub struct MemoryShare(Arc<MemoryBudget>);
struct MemoryBudget {
    limit: usize,
    ram: AtomicUsize,
    peak: AtomicUsize,
}

/// Keeps a writer allocation charged until dropped.
pub struct Reservation(MemoryShare, usize);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.0.ram.fetch_sub(self.1, Relaxed);
    }
}

impl MemoryShare {
    /// Set the host allowance once, in bytes.
    pub fn new(limit: usize) -> Self {
        Self(Arc::new(MemoryBudget {
            limit,
            ram: 0.into(),
            peak: 0.into(),
        }))
    }
    /// Reserve before growth. Keep the guard until the allocation is freed.
    pub fn reserve(&self, amount: usize) -> Result<Reservation> {
        let old = self
            .0
            .ram
            .fetch_update(Relaxed, Relaxed, |n| {
                n.checked_add(amount).filter(|&v| v <= self.0.limit)
            })
            .map_err(|_| Error::Limit)?;
        self.0.peak.fetch_max(old + amount, Relaxed);
        Ok(Reservation(self.clone(), amount))
    }
    /// One independent disk quota and cancellation flag per follower.
    pub fn follower(&self, disk: usize, spill: impl Spill + 'static) -> Scratch {
        Scratch(Arc::new(Pool {
            memory: self.clone(),
            disk,
            spill: Box::new(spill),
            used: 0.into(),
            cancelled: false.into(),
        }))
    }
}

struct Pool {
    spill: Box<dyn Spill>,
    memory: MemoryShare,
    disk: usize,
    used: AtomicUsize,
    cancelled: AtomicBool,
}

/// Shared across both directions and protocol witnesses of one follower.
#[derive(Clone)]
pub struct Scratch(Arc<Pool>);

impl Scratch {
    /// Interrupt local work on both halves of this follower.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Relaxed);
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.0.cancelled.load(Relaxed) {
            Err(Error::Reset)
        } else {
            Ok(())
        }
    }

    pub(super) fn walk_limit(&self) -> usize {
        self.0.memory.0.limit / 512
    }
    #[cfg(test)]
    pub(super) fn new(memory: usize, disk: usize, spill: impl Spill + 'static) -> Self {
        MemoryShare::new(memory).follower(disk, spill)
    }
    /// Live host RAM, follower disk, high-water host RAM, in bytes.
    pub fn usage(&self) -> (usize, usize, usize) {
        (
            self.0.memory.0.ram.load(Relaxed),
            self.0.used.load(Relaxed),
            self.0.memory.0.peak.load(Relaxed),
        )
    }

    pub(super) fn run(&self) -> Run {
        Run {
            end: Default::default(),
            ram: Vec::new(),
            charge: None,
            file: None,
            len: 0,
            disk: 0,
            pool: self.clone(),
        }
    }
}

pub(super) struct Run {
    pub(super) end: super::Terminal,
    ram: Vec<Block>,
    charge: Option<Reservation>,
    file: Option<Box<dyn Tape>>,
    pub len: usize,
    disk: usize,
    pub(super) pool: Scratch,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.free_ram();
        drop(self.file.take());
        self.pool.0.used.fetch_sub(self.disk, Relaxed);
    }
}

// A spill implementation cannot signal a failure of the ledger.
fn spill_error(e: Error) -> Error {
    match e {
        Error::Limit => Error::Limit,
        _ => Error::Reset,
    }
}

impl Run {
    fn free_ram(&mut self) {
        self.ram = Vec::new();
        self.charge = None;
    }

    pub fn push(&mut self, block: Block) -> Result<()> {
        self.end.check()?;
        let result = self.try_push(block);
        self.end.record(result)
    }
    fn try_push(&mut self, block: Block) -> Result<()> {
        self.pool.check()?;
        let next = self.len.checked_add(1).ok_or(Error::Limit)?;
        if self.file.is_none() && self.len == self.ram.capacity() {
            let capacity = next.checked_next_power_of_two().ok_or(Error::Limit)?;
            let bytes = capacity
                .checked_mul(size_of::<Block>())
                .ok_or(Error::Limit)?;
            if let Ok(charge) = self.pool.0.memory.reserve(bytes) {
                let mut copy = Vec::new();
                copy.try_reserve_exact(capacity).map_err(|_| Error::Limit)?;
                copy.extend_from_slice(&self.ram);
                self.free_ram();
                self.ram = copy;
                self.charge = Some(charge);
            } else {
                self.reserve_disk(next)?;
                self.file = Some(self.pool.0.spill.open().map_err(spill_error)?);
                for b in &self.ram {
                    self.pool.check()?;
                    self.file.as_mut().unwrap().append(b).map_err(spill_error)?;
                }
                self.free_ram();
            }
        }
        if self.file.is_some() {
            self.reserve_disk(next)?;
            self.file
                .as_mut()
                .unwrap()
                .append(&block)
                .map_err(spill_error)?;
        } else {
            self.ram.push(block);
        }
        self.len = next;
        Ok(())
    }

    // One SHA-256 per block. Round up including the file marker.
    fn reserve_disk(&mut self, n: usize) -> Result<()> {
        let total = n
            .checked_mul(size_of::<Block>() + 32)
            .and_then(|n| n.checked_add(32))
            .and_then(|n| n.checked_next_multiple_of(4096))
            .ok_or(Error::Limit)?;
        let pool = &self.pool.0;
        pool.used
            .fetch_update(Relaxed, Relaxed, |n| {
                n.checked_add(total - self.disk).filter(|&v| v <= pool.disk)
            })
            .map_err(|_| Error::Limit)?;
        self.disk = total;
        Ok(())
    }

    pub fn get(&self, i: usize) -> Result<Block> {
        self.end.check()?;
        let result = self.try_get(i);
        self.end.record(result)
    }
    fn try_get(&self, i: usize) -> Result<Block> {
        self.pool.check()?;
        if i >= self.len {
            return Err(Error::Invalid);
        }
        match &self.file {
            Some(f) => f.read(i).map_err(spill_error),
            None => Ok(self.ram[i]),
        }
    }

    pub fn lower(&self, key: &[u8]) -> Result<usize> {
        self.end.check()?;
        let (mut lo, mut hi) = (0, self.len);
        for _ in 0..usize::BITS {
            if lo == hi {
                break;
            }
            let mid = lo + (hi - lo) / 2;
            if &self.get(mid)?[..key.len()] < key {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        Ok(lo)
    }

    pub(super) fn merge(self, other: Self) -> Result<Self> {
        self.end.check()?;
        other.end.check()?;
        if self.len == 0 {
            return Ok(other);
        }
        if other.len == 0 {
            return Ok(self);
        }
        let mut out = self.pool.run();
        let mut left = (0..self.len).map(|i| self.get(i));
        let mut right = (0..other.len).map(|i| other.get(i));
        let mut x = left.next().transpose()?;
        let mut y = right.next().transpose()?;
        for _ in 0..self.len.checked_add(other.len).ok_or(Error::Limit)? {
            match (x, y) {
                (Some(a), b) if b.is_none_or(|b| a <= b) => {
                    out.push(a)?;
                    x = left.next().transpose()?;
                }
                (_, Some(b)) => {
                    out.push(b)?;
                    y = right.next().transpose()?;
                }
                _ => return Err(Error::Invalid),
            }
        }
        Ok(out)
    }
}

pub(super) fn named(id: OpId) -> Block {
    let mut block = [0; 72];
    block[..32].copy_from_slice(&id.0);
    block
}
pub(super) fn id_at(b: Block) -> OpId {
    OpId(b[..32].try_into().unwrap())
}

/// Distinct comparison or plan IDs, also used by Lane.
pub struct IdSet {
    pub(super) end: super::Terminal,
    pool: Scratch,
    levels: Vec<Option<Run>>,
}

impl IdSet {
    pub(super) fn levels_empty(&self) -> bool {
        self.levels.is_empty()
    }
    /// An empty witness set.
    pub fn new(pool: &Scratch) -> Self {
        Self {
            pool: pool.clone(),
            end: Default::default(),
            levels: Vec::new(),
        }
    }
    /// True on the first appearance.
    pub fn insert(&mut self, id: OpId) -> Result<bool> {
        let b = named(id);
        if self.has(b)? {
            return Ok(false);
        }
        self.add(b)?;
        Ok(true)
    }
    pub(super) fn has(&self, b: Block) -> Result<bool> {
        self.end.check()?;
        let result = self.try_has(b);
        self.end.record(result)
    }
    fn try_has(&self, b: Block) -> Result<bool> {
        for run in self.levels.iter().flatten() {
            let i = run.lower(&b)?;
            if i < run.len && run.get(i)? == b {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn add(&mut self, b: Block) -> Result<()> {
        self.end.check()?;
        let result = self.try_add(b);
        self.end.record(result)
    }
    fn try_add(&mut self, b: Block) -> Result<()> {
        let mut r = self.pool.run();
        r.push(b)?;
        for slot in &mut self.levels {
            match slot.take() {
                Some(old) => r = old.merge(r)?,
                None => {
                    *slot = Some(r);
                    return Ok(());
                }
            }
        }
        self.levels.push(Some(r));
        Ok(())
    }
    pub(super) fn sorted(self) -> Result<Run> {
        self.end.check()?;
        let mut out = self.pool.run();
        for r in self.levels.into_iter().flatten() {
            out = if out.len == 0 { r } else { out.merge(r)? };
        }
        Ok(out)
    }
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub struct Memory;
    impl Spill for Memory {
        fn open(&self) -> Result<Box<dyn Tape>> {
            Ok(Box::new(Vec::<Block>::new()))
        }
    }
    impl Tape for Vec<Block> {
        fn append(&mut self, b: &Block) -> Result<()> {
            self.push(*b);
            Ok(())
        }
        fn read(&self, i: usize) -> Result<Block> {
            Ok(self[i])
        }
    }
    #[test]
    fn merge_and_cancel() {
        let s = Scratch::new(72, 1 << 20, Memory);
        let mut set = IdSet::new(&s);
        for i in (0..=255).rev() {
            assert!(set.insert(OpId([i; 32])).unwrap())
        }
        assert!(!set.insert(OpId([1; 32])).unwrap());
        let sorted = set.sorted().unwrap();
        assert_eq!(sorted.len, 256);
        for i in 0..256 {
            assert_eq!(id_at(sorted.get(i).unwrap()), OpId([i as u8; 32]))
        }
        drop(sorted);
        assert_eq!(s.usage(), (0, 0, 72));
    }

    #[test]
    fn host_ram_and_independent_disk() {
        let memory = MemoryShare::new(144);
        let writer = memory.reserve(72).unwrap();
        let a = memory.follower(4096, Memory);
        let b = memory.follower(4096, Memory);
        let mut x = a.run();
        let mut y = b.run();
        x.push([1; 72]).unwrap();
        y.push([2; 72]).unwrap();
        assert_eq!(a.usage(), (144, 0, 144));
        assert_eq!(b.usage(), (144, 4096, 144));
        assert!(matches!(memory.reserve(1), Err(Error::Limit)));
        drop(writer);
        for _ in 1..39 {
            y.push([2; 72]).unwrap();
        }
        assert!(matches!(y.push([2; 72]), Err(Error::Limit)));
        x.push([3; 72]).unwrap();
        assert_eq!(a.usage(), (0, 4096, 144));
        drop(y);
        assert_eq!(b.usage(), (0, 0, 144));
        assert_eq!(x.get(0).unwrap(), [1; 72]);
    }

    #[test]
    fn growth_counts_both_allocations() {
        let s = Scratch::new(4096, 4096, Memory);
        let mut run = s.run();
        for i in 0..9 {
            run.push([i; 72]).unwrap();
        }
        assert_eq!(s.usage(), (16 * 72, 0, (8 + 16) * 72));
    }

    #[test]
    fn spill_releases_the_actual_allocation() {
        let s = Scratch::new(72, 4096, Memory);
        let mut run = s.run();
        let layout = std::alloc::Layout::new::<Block>();
        let (_, counts) = crate::allocations::with_layouts([layout; 2], || {
            run.push([1; 72]).unwrap();
            run.push([2; 72]).unwrap();
        });
        assert_eq!(counts.allocations, 1);
        assert_eq!(counts.frees, 1);
        assert_eq!(run.ram.capacity(), 0);
    }

    #[test]
    fn disk_charged_through_drop() {
        use std::sync::Weak;
        struct Inspect(Arc<std::sync::OnceLock<Weak<Pool>>>);
        struct File(Arc<Pool>, usize);
        impl Spill for Inspect {
            fn open(&self) -> Result<Box<dyn Tape>> {
                Ok(Box::new(File(self.0.get().unwrap().upgrade().unwrap(), 0)))
            }
        }
        impl Tape for File {
            fn append(&mut self, _: &Block) -> Result<()> {
                self.1 += 1;
                assert_eq!(
                    self.0.used.load(Relaxed),
                    (32 + 104 * self.1).next_multiple_of(4096)
                );
                Ok(())
            }
            fn read(&self, _: usize) -> Result<Block> {
                unreachable!()
            }
        }
        impl Drop for File {
            fn drop(&mut self) {
                if !std::thread::panicking() {
                    assert_eq!(self.0.used.load(Relaxed), 8192);
                }
            }
        }
        let holder = Arc::new(std::sync::OnceLock::new());
        let s = Scratch::new(0, 8192, Inspect(holder.clone()));
        holder.set(Arc::downgrade(&s.0)).unwrap();
        let mut run = s.run();
        for _ in 0..40 {
            run.push([1; 72]).unwrap();
        }
        drop(run);
        assert_eq!(s.usage(), (0, 0, 0));
    }
    #[test]
    fn simultaneous_copies() {
        let s = Scratch::new(0, 8192, Memory);
        let mut set = IdSet::new(&s);
        set.insert(OpId([0; 32])).unwrap();
        assert!(matches!(set.insert(OpId([1; 32])), Err(Error::Limit)));
        drop(set);
        assert_eq!(s.usage(), (0, 0, 0));
    }

    #[test]
    fn failed_run_and_set_stay_closed() {
        let s = Scratch::new(0, 8192, Memory);
        let mut run = s.run();
        run.push([0; 72]).unwrap();
        assert!(matches!(run.get(1), Err(Error::Invalid)));
        assert!(matches!(run.get(0), Err(Error::Invalid)));
        assert!(matches!(run.push([1; 72]), Err(Error::Invalid)));
        drop(run);
        let mut set = IdSet::new(&s);
        set.insert(OpId([0; 32])).unwrap();
        assert!(matches!(set.insert(OpId([1; 32])), Err(Error::Limit)));
        assert!(matches!(set.insert(OpId([0; 32])), Err(Error::Limit)));
        assert!(matches!(set.sorted(), Err(Error::Limit)));
    }
}
