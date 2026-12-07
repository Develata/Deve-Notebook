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
