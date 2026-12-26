//! The Op v1 envelope and payloads, as decoded values (`docs/work/1b-b5.md`
//! r9, signed off as D35). The byte layout, hashing, signing and validation
//! live in `deve-ledger`; these types carry no invariant beyond their shape.

use crate::{
    ActorId, BranchId, DocId, Frontier, IntentId, IntentKey, OpId, RepoId, SignerKey, TreeMove,
};

/// One op as signed: the envelope of §A.3 and its payload.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Op {
    /// The rules version; 1 for this format. Always the first two bytes.
    pub rules: u16,
    /// The repository the op belongs to.
    pub repo: RepoId,
    /// The DAG the op belongs to.
    pub target: Target,
    /// The branch the op is written on.
    pub branch: BranchId,
    /// The key that signed the op.
    pub signer: SignerKey,
    /// The actor the op is attributed to.
    pub author: ActorId,
    /// The grant that authorizes the op; `None` exactly for root-signed kinds.
    pub grant: Option<OpId>,
    /// The user action the op belongs to.
    pub intent: IntentId,
    /// Own-DAG parents (`text_parents` for a document).
    pub parents: Frontier,
    /// Every other dependency; disjoint from `parents`.
    pub auth_deps: Frontier,
    /// What the op does.
    pub payload: Payload,
}

/// The DAG an op belongs to (§A.3, field 3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// The repository's governance DAG: grants, revocations, anchors.
    Repository,
    /// The repository's file tree.
    Tree,
    /// One document's text.
    Doc(DocId),
}

/// The payload kinds of rules 1 (§A.6). `AdoptionReceipt` (`0x13`) and the
/// epoch kinds (`0x20`–`0x22`) are reserved and invalid under rules 1, so
/// they have no variant here.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Payload {
    /// Insert `text` at visible position `pos` of the parent version.
    Insert {
        /// Position, in Unicode scalar values.
        pos: u32,
        /// The inserted text; non-empty.
        text: String,
    },
    /// Delete `len` visible characters from position `pos`.
    Delete {
        /// Position, in Unicode scalar values.
        pos: u32,
        /// Number of characters; at least 1.
        len: u32,
    },
    /// A tree move.
    Move(TreeMove),
    /// Undo an intent (undo spec §1).
    Undo {
        /// The intent undone.
        target: IntentKey,
    },
    /// Cancel control ops (undo spec §1).
    Revert {
        /// The control ops cancelled: non-empty, sorted and distinct.
        targets: Vec<OpId>,
    },
    /// A named version (§B.3).
    Anchor(Anchor),
    /// A capability grant (§B.4).
    Grant(Grant),
    /// The revocation of a grant (§B.4).
    Revocation(Revocation),
}

/// A named version on the anchor op's branch.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Anchor {
    /// The anchor's name, 1–255 bytes.
    pub name: String,
    /// A message, at most 16 KiB.
    pub message: String,
    /// The version named: an antichain, possibly empty.
    pub frontier: Frontier,
}

/// A root-signed capability grant (§B.4).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Grant {
    /// The key the grant authorizes.
    pub grantee: SignerKey,
    /// The actors that key may sign for, strictly increasing by actor.
    pub authors: Vec<AuthorEntry>,
    /// Whether the grant covers the main line.
    pub main: bool,
    /// Which proposal branches it covers.
    pub proposals: ProposalScope,
    /// The capabilities granted.
    pub caps: Caps,
    /// Advisory lease in seconds; 0 means none. No validator reads a clock.
    pub lease_term: u64,
    /// The digest of the enrolment request this grant answers.
    pub enrolment: Option<[u8; 32]>,
    /// Display name of the grantee key (presentation only).
    pub label: String,
}

/// One actor a grant names, with display data (presentation only).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AuthorEntry {
    /// The actor.
    pub actor: ActorId,
    /// What kind of actor it is. One rule of the host reads it: an external
    /// editor is not a session's default author (D121). No check of an op does.
    pub kind: ActorKind,
    /// Display name.
    pub label: String,
}

/// The kinds of actor (§B.4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActorKind {
    /// A person.
    Person,
    /// An agent.
    Agent,
    /// The external editor.
    ExternalEditor,
    /// A plugin.
    Plugin,
    /// A peer.
    Peer,
}

/// The proposal branches a grant covers (§B.4).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ProposalScope {
    /// No proposal branch.
    None,
    /// Every proposal branch.
    Any,
    /// The listed branches: non-empty, strictly increasing, without `MAIN`.
    List(Vec<BranchId>),
}

/// A capability bitset (§B.4). Rules 1 defines five bits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Caps(pub u16);

impl Caps {
    /// Text inserts and deletes.
    pub const TEXT: u16 = 0x0001;
    /// Tree moves.
    pub const TREE: u16 = 0x0002;
    /// Undo and revert of one's own control ops and intents.
    pub const UNDO_OWN: u16 = 0x0004;
    /// Undo and revert of anyone's; requires `UNDO_OWN` too.
    pub const UNDO_ANY: u16 = 0x0008;
    /// Anchors.
    pub const ANCHOR: u16 = 0x0010;
    /// Every bit rules 1 defines.
    pub const ALL_V1: u16 = 0x001f;

    /// Whether every bit of `bits` is set.
    pub const fn contains(self, bits: u16) -> bool {
        self.0 & bits == bits
    }
}

/// The revocation of a grant (§B.4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Revocation {
    /// The grant revoked.
    pub grant: OpId,
    /// Why.
    pub reason: RevocationReason,
}

/// Why a grant was revoked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RevocationReason {
    /// Revoked by the owner.
    Revoked,
    /// Its lease expired.
    LeaseExpired,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_contains() {
        let c = Caps(Caps::TEXT | Caps::UNDO_OWN);
        assert!(c.contains(Caps::TEXT));
        assert!(c.contains(Caps::TEXT | Caps::UNDO_OWN));
        assert!(!c.contains(Caps::UNDO_ANY));
        assert_eq!(
            Caps::ALL_V1,
            Caps::TEXT | Caps::TREE | Caps::UNDO_OWN | Caps::UNDO_ANY | Caps::ANCHOR
        );
    }
}
