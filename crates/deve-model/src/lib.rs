//! Shared vocabulary of Deve-Notebook: identifiers, operations, frontiers and
//! the command/event types every other crate speaks.
//!
//! This crate performs no I/O and must stay compilable to `wasm32`.
//! See `docs/architecture.md` §3 (concepts) and §4 (op format).
//!
//! **Provisional.** Every type here is a Phase 1a shape. The op format, the
//! position unit and the character-ID rule are frozen only after roadmap
//! Phase 1b passes; until then any of them may change, and nothing written
//! with them needs to stay readable. The semantics the algorithms implement
//! are pinned in `docs/work/1a-semantics.md`.

mod frontier;
mod id;
mod text;
mod tree;

pub use frontier::Frontier;
pub use id::{ActorId, CharId, IntentId, IntentKey, NodeId, OpId};
pub use text::{TextEvent, TextOp};
pub use tree::{NodeRef, TreeEvent, TreeMove, TreeOp};
