//! Identifiers. All of them are plain byte values with a total order, so they
//! are `Copy` and can serve directly as deterministic tie-break keys.

use core::fmt;

/// Identity of one operation: in the ledger, the hash of its canonical
/// encoding (`docs/architecture.md` §4). Phase 1a tests build them directly.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpId(pub [u8; 32]);

/// Identity of an actor (a person's device, an agent, the external editor).
/// In the ledger this is a public key; Phase 1a tests build them directly.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActorId(pub [u8; 32]);

/// Identity of one inserted character: the inserting op and the character's
/// offset inside that op's text, counted in Unicode scalar values.
///
/// The derived order (op first, then offset) is the order used wherever the
/// semantics need a total order on characters.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CharId {
    /// The insert op that created the character.
    pub op: OpId,
    /// Offset of the character within that op's inserted text.
    pub offset: u32,
}

/// Identity of a node in the file tree. Apart from the two reserved nodes,
/// a node's ID is the ID of the move op that first placed it in the tree.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub [u8; 32]);

impl NodeId {
    /// The root of the repository's file tree. It never moves.
    pub const ROOT: Self = Self([0x00; 32]);
    /// The trash node. Moving a node here deletes it. It never moves.
    pub const TRASH: Self = Self([0xff; 32]);

    /// Whether this is one of the two reserved nodes.
    pub fn is_reserved(self) -> bool {
        self == Self::ROOT || self == Self::TRASH
    }
}

macro_rules! byte_id {
    ($ty:ident, $tag:literal) => {
        impl $ty {
            /// Builds an ID whose last eight bytes are `n` in big-endian order
            /// and whose other bytes are zero. Intended for tests: the
            /// derived order of such IDs equals the order of `n`.
            pub const fn from_u64(n: u64) -> Self {
                let b = n.to_be_bytes();
                let mut out = [0u8; 32];
                let mut i = 0;
                while i < 8 {
                    out[24 + i] = b[i];
                    i += 1;
                }
                Self(out)
            }
        }

        impl fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                // Short form: tag plus the last four bytes, enough to tell
                // test IDs apart without printing 64 hex digits.
                write!(f, "{}:", $tag)?;
                for byte in &self.0[28..] {
                    write!(f, "{byte:02x}")?;
                }
                Ok(())
            }
        }
    };
}

byte_id!(OpId, "op");
byte_id!(ActorId, "actor");
byte_id!(NodeId, "node");

/// One user action, chosen by its author: a typing burst, a paste, an agent
/// transaction (`docs/work/1b-undo.md` §1). A client draws a fresh random
/// value per action. It is meaningful only together with the author, as an
/// [`IntentKey`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IntentId(pub [u8; 16]);

impl IntentId {
    /// Builds an ID whose last eight bytes are `n` in big-endian order and
    /// whose other bytes are zero. Intended for tests.
    pub const fn from_u64(n: u64) -> Self {
        let b = n.to_be_bytes();
        let mut out = [0u8; 16];
        let mut i = 0;
        while i < 8 {
            out[8 + i] = b[i];
            i += 1;
        }
        Self(out)
    }
}

impl fmt::Debug for IntentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "intent:")?;
        for byte in &self.0[12..] {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// An intent scoped by its author: the target of an `Undo`. Two authors who
/// pick the same [`IntentId`] have different intents.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct IntentKey {
    /// The author of the ops in the intent.
    pub author: ActorId,
    /// The author's intent ID.
    pub intent: IntentId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_u64_preserves_order() {
        assert!(OpId::from_u64(1) < OpId::from_u64(2));
        assert!(OpId::from_u64(255) < OpId::from_u64(256));
        assert!(ActorId::from_u64(7) < ActorId::from_u64(70));
    }

    #[test]
    fn reserved_nodes_are_distinct_from_test_ids() {
        assert!(NodeId::ROOT.is_reserved());
        assert!(NodeId::TRASH.is_reserved());
        assert!(!NodeId::from_u64(1).is_reserved());
        assert_eq!(NodeId::from_u64(0), NodeId::ROOT);
    }

    #[test]
    fn char_ids_order_by_op_then_offset() {
        let a = CharId {
            op: OpId::from_u64(1),
            offset: 9,
        };
        let b = CharId {
            op: OpId::from_u64(2),
            offset: 0,
        };
        let c = CharId {
            op: OpId::from_u64(2),
            offset: 1,
        };
        assert!(a < b && b < c);
    }
}
