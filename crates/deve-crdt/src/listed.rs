//! The longest cover of an `Undo` that a kernel keeps as a list (D114). A
//! longer one is known by its newest op and its length.

/// In the tree: 8 IDs of 32 bytes.
pub(crate) const TREE: usize = 8;
/// In a text: 64 indices of 4 bytes.
pub(crate) const TEXT: usize = 64;

/// The limit in force, given a kernel's own.
#[cfg(not(feature = "testkit"))]
pub(crate) const fn listed(own: usize) -> usize {
    own
}

// The tests run with `testkit`, so they cannot see what a product build uses.
#[cfg(not(feature = "testkit"))]
const _: () = assert!(listed(TREE) == 8 && listed(TEXT) == 64);

#[cfg(feature = "testkit")]
pub(crate) use limit::{listed, with_listed};

#[cfg(feature = "testkit")]
mod limit {
    use std::cell::Cell;

    thread_local! {
        static LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(crate) fn listed(own: usize) -> usize {
        LIMIT.get().unwrap_or(own)
    }

    /// Runs `f` with another limit for both kernels on this thread.
    pub(crate) fn with_listed<T>(limit: usize, f: impl FnOnce() -> T) -> T {
        struct Restore(Option<usize>);
        impl Drop for Restore {
            fn drop(&mut self) {
                LIMIT.set(self.0);
            }
        }
        let _restore = Restore(LIMIT.replace(Some(limit)));
        f()
    }
}
