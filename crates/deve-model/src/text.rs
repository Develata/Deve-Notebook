//! Text events: one positional edit of one document, interpreted at the
//! version its `text_parents` name (`docs/architecture.md` §4).

use crate::{ActorId, Frontier, OpId};

/// One text edit as the ledger stores it: untransformed, with the version it
/// was made against.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TextEvent {
    /// The op's ID.
    pub id: OpId,
    /// The actor the edit is attributed to.
    pub author: ActorId,
    /// The edit base: positions in `op` are interpreted in this version.
    pub text_parents: Frontier,
    /// Authorization dependencies. Part of the op's identity and causal
    /// past, but never used to interpret positions; replay ignores them.
    pub auth_deps: Frontier,
    /// The edit itself.
    pub op: TextOp,
}

/// A positional edit. Positions and lengths count Unicode scalar values
/// (provisional position unit, see the crate docs).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TextOp {
    /// Insert `text` so that its first character lands at visible position
    /// `pos` of the `text_parents` version. `text` is non-empty.
    Insert {
        /// Visible position, `0..=len` of the parent version.
        pos: u32,
        /// The inserted characters; character `i` gets offset `i`.
        text: String,
    },
    /// Delete the `len` visible characters starting at visible position
    /// `pos` of the `text_parents` version. `len` is non-zero.
    Delete {
        /// Visible position of the first deleted character.
        pos: u32,
        /// Number of deleted characters.
        len: u32,
    },
}
