//! Shared vocabulary of Deve-Notebook: identifiers, operations, frontiers and
//! the command/event types every other crate speaks.
//!
//! This crate performs no I/O and must stay compilable to `wasm32`.
//! See `docs/architecture.md` §3 (concepts) and §4 (op format).
//!
//! **Status.** The Op v1 envelope and payloads ([`Op`]) follow the signed-off
//! spec `docs/work/1b-b5.md` r9 (D35); the op format is frozen at the Phase 1b
//! freeze (B7), after which it changes only through a new rules version. The
//! semantics the algorithms implement are pinned in
//! `docs/work/1a-semantics.md` and `docs/work/1b-undo.md`.

mod alias;
pub mod code;
mod frontier;
mod id;
pub mod json;
mod op;
pub mod places;
pub mod request;
pub mod session;
#[cfg(feature = "testkit")]
pub mod testkit;
mod text;
mod tree;
pub mod wire;

pub use alias::alias_fingerprint;
pub use frontier::Frontier;
pub use id::{
    ActorId, BranchId, CharId, DocId, IntentId, IntentKey, NodeId, OpId, RepoId, SignerKey,
};
pub use op::{
    ActorKind, Anchor, AuthorEntry, Caps, Grant, Op, Payload, ProposalScope, Revocation,
    RevocationReason, Target,
};
pub use text::{TextEvent, TextOp};
pub use tree::{NodeKind, NodeRef, TreeEvent, TreeMove, TreeOp};
