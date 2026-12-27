//! Present only in tests. Only the calling folder thread can install
//! or reach a barrier, so one test cannot stop a different projection.
use std::{cell::OnceCell, io};
type Probe = Box<dyn Fn(&'static str) -> io::Result<()>>;
thread_local! {static BEFORE:OnceCell<Probe>=const {OnceCell::new()};}

/// Install a callback once at folder worker startup.
pub fn observe(f: impl Fn(&'static str) -> io::Result<()> + 'static) {
    BEFORE.with(|slot| assert!(slot.set(Box::new(f)).is_ok()));
}
pub(crate) fn at(step: &'static str) -> io::Result<()> {
    BEFORE.with(|slot| slot.get().map_or(Ok(()), |callback| callback(step)))
}
