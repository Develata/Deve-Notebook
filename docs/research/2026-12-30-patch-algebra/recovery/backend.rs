//! Block the writer at each observed call. The driver may kill the process
//! or preserve the file image after a completed data barrier.
use redb::{BackendError, StorageBackend, backends::FileBackend};
use std::{
    io::{self, Read, Write},
    ops::Bound,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

pub static WATCH: AtomicBool = AtomicBool::new(false);
pub static TRACE: AtomicBool = AtomicBool::new(false);

pub fn gate(label: &str) {
    if WATCH.load(Relaxed) {
        println!("at {label}");
        io::stdout().flush().unwrap();
        io::stdin().read_exact(&mut [0]).unwrap();
    }
}

fn around(action: &str, f: impl FnOnce() -> Result<(), BackendError>) -> Result<(), BackendError> {
    let enabled = TRACE.load(Relaxed);
    if enabled {
        gate(&format!("before-{action}"));
    }
    f()?;
    if enabled {
        gate(&format!("after-{action}"));
    }
    Ok(())
}

#[derive(Debug)]
pub struct Traced(pub FileBackend);

impl StorageBackend for Traced {
    fn len(&self) -> Result<u64, BackendError> {
        self.0.len()
    }
    fn read(&self, off: u64, buf: &mut [u8]) -> Result<(), BackendError> {
        self.0.read(off, buf)
    }
    fn set_len(&self, n: u64) -> Result<(), BackendError> {
        around("resize", || self.0.set_len(n))
    }
    fn write(&self, off: u64, data: &[u8]) -> Result<(), BackendError> {
        around("write", || self.0.write(off, data))
    }
    fn sync_data(&self) -> Result<(), BackendError> {
        around("sync", || self.0.sync_data())
    }
    fn try_lock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<bool, BackendError> {
        self.0.try_lock_range(a, b)
    }
    fn unlock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<(), BackendError> {
        self.0.unlock_range(a, b)
    }
    fn close(&self) -> Result<(), BackendError> {
        self.0.close()
    }
}
