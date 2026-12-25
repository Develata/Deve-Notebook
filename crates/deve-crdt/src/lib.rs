//! Pure replication algorithms, with no I/O:
//!
//! - text: Eg-walker-style event-graph replay with FugueMax ordering of
//!   concurrent inserts at the same position;
//! - tree: the Kleppmann et al. (2021) move operation.
//!
//! A reference interpreter and an optimized implementation live side by side;
//! the optimized one must produce the same `(char id, value, author)` sequence
//! (roadmap Phase 1a). See ADR 0017 and `docs/architecture.md` §4–§5.
//!
//! The semantics every implementation follows are pinned in
//! `docs/work/1a-semantics.md`; the work items are in `docs/work/1a.md`.

mod error;
mod graph;
mod listed;
mod replay;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod text;
pub mod tree;
mod undo;

pub use error::ReplayError;
pub use graph::{Event, causal_order};
pub use replay::{LogCorrupt, ReplayPast};
pub use undo::{ControlState, UndoneOp};

/// The per-case watchdog of the trusted replay entry's unit tests
/// (`docs/work/2-p2c.md`, "Acceptance commands"): `case` runs on a spawned
/// thread whose last act is to send its outcome; the test fails at the
/// deadline and never joins the thread.
#[cfg(test)]
pub(crate) fn within(secs: u64, case: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)).map_err(|p| {
            p.downcast_ref::<&str>()
                .map(|m| m.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_default()
        });
        let _ = tx.send(r);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(Ok(())) => {}
        Ok(Err(m)) => panic!("case panicked: {m}"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("case did not finish within {secs} s")
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("case thread ended without a result")
        }
    }
}
