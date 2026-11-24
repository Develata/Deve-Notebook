//! The outcomes of stages 7–12 of `docs/work/1b-b5.md` §A.7 and the
//! per-delivery responses.
//!
//! Every name prints exactly as the spec and the frozen fixtures spell it:
//! `admitted`, `parked`, `held`, and for a recorded rejection its error
//! name, with `Reason:Detail` for [`Rejection::Unauthorized`] and
//! [`Rejection::InvalidAnchor`] (`Unauthorized:RootOnly`,
//! `InvalidAnchor:NotVisible`).

use crate::error::Error;
use core::fmt;

/// Why a stored op was rejected at stages 7–11. Recorded under its `OpId`
/// with the kept signature (§A.4), so later copies get the same answer.
/// Stage 2–4 rejections are [`Error`]s and are never recorded.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Rejection {
    /// Stage 7: a dependency has a recorded rejection.
    DependsOnRejected,
    /// Stage 8: a direct dependency has a higher rules version than the op.
    RulesVersionRegression,
    /// Stage 9, rule 1: a parent is in another DAG (F4).
    WrongParentDag,
    /// Stage 9, rule 2: a parent of a text or tree op is not visible on the
    /// op's branch.
    BranchViolation,
    /// Stage 9, rule 3: the target document's creating move is not in the
    /// ledger past, is not a `New{Doc}` move, or is not visible.
    UnknownDocument,
    /// Stage 9: a `Revert` target that is not a control op of the same DAG
    /// in the replay past (undo spec V1). Its static form is the stage-3
    /// [`Error::InvalidRevert`].
    InvalidRevert,
    /// Stage 9: a `Revocation` whose named op is not a `Grant` in the
    /// ledger past.
    InvalidRevocation,
    /// Stage 9: an anchor's frontier breaks §B.3.
    InvalidAnchor(AnchorFault),
    /// Stage 10: authorization (§B.4).
    Unauthorized(Unauthorized),
    /// Stage 11: a text position or range outside the parent version.
    OutOfRange,
    /// Stage 11: an `Undo` that covers no primary op (undo spec V1).
    EmptyUndo,
    /// Stage 11: a move's child, then its new parent, not created in its
    /// replay past (V4).
    UnknownNode,
    /// Stage 11: a move whose new parent is a `Doc` node (G3).
    NotADirectory,
}

impl Rejection {
    /// The spec's name, as the fixtures spell it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::DependsOnRejected => "DependsOnRejected",
            Self::RulesVersionRegression => "RulesVersionRegression",
            Self::WrongParentDag => "WrongParentDag",
            Self::BranchViolation => "BranchViolation",
            Self::UnknownDocument => "UnknownDocument",
            Self::InvalidRevert => "InvalidRevert",
            Self::InvalidRevocation => "InvalidRevocation",
            Self::InvalidAnchor(AnchorFault::NotInPast) => "InvalidAnchor:NotInPast",
            Self::InvalidAnchor(AnchorFault::NotAntichain) => "InvalidAnchor:NotAntichain",
            Self::InvalidAnchor(AnchorFault::NotVisible) => "InvalidAnchor:NotVisible",
            Self::Unauthorized(u) => u.name(),
            Self::OutOfRange => "OutOfRange",
            Self::EmptyUndo => "EmptyUndo",
            Self::UnknownNode => "UnknownNode",
            Self::NotADirectory => "NotADirectory",
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl std::error::Error for Rejection {}

/// Which anchor rule of §B.3 fails, checked in this order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AnchorFault {
    /// A frontier op is not in the anchor's ledger past.
    NotInPast,
    /// One frontier op is in the ledger past of another.
    NotAntichain,
    /// A text or tree frontier op is not visible on the anchor's branch.
    NotVisible,
}

/// Which authorization check of §B.4 fails. The root checks come first,
/// then steps 1–7 in order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Unauthorized {
    /// A `Grant` or `Revocation` not signed by the root key.
    RootOnly,
    /// Any other kind signed by the root key.
    RootCannotWrite,
    /// Step 1: the named grant is not in the ledger past.
    GrantNotInPast,
    /// Step 2: the named op is not a `Grant`.
    NotAGrant,
    /// Step 3: the grantee is not the signer.
    SignerMismatch,
    /// Step 4: the author is not among the grant's authors.
    AuthorNotGranted,
    /// Step 5: the grant does not cover the op's branch.
    BranchNotGranted,
    /// Step 6: the grant lacks the capability the op requires (§B.1).
    CapabilityNotGranted,
    /// Step 7: a revocation in the ledger past names the grant.
    Revoked,
}

impl Unauthorized {
    /// The spec's name, as `Unauthorized:<reason>`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::RootOnly => "Unauthorized:RootOnly",
            Self::RootCannotWrite => "Unauthorized:RootCannotWrite",
            Self::GrantNotInPast => "Unauthorized:GrantNotInPast",
            Self::NotAGrant => "Unauthorized:NotAGrant",
            Self::SignerMismatch => "Unauthorized:SignerMismatch",
            Self::AuthorNotGranted => "Unauthorized:AuthorNotGranted",
            Self::BranchNotGranted => "Unauthorized:BranchNotGranted",
            Self::CapabilityNotGranted => "Unauthorized:CapabilityNotGranted",
            Self::Revoked => "Unauthorized:Revoked",
        }
    }
}

/// Why an op is held (§A.7): waiting for a replica limit to be raised.
/// Never recorded as a rejection, and never turned into one by dependents.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hold {
    /// Stage 7: a dependency is held. Holds this op only, never its
    /// document.
    DependsOnHeld,
    /// Stage 12: the op passed stages 7–10 in a document that is held, or
    /// it would take the document past the text kernel's limit, which
    /// makes the document hold.
    CapacityExceeded,
}

impl Hold {
    /// The spec's name of the hold.
    pub const fn name(self) -> &'static str {
        match self {
            Self::DependsOnHeld => "DependsOnHeld",
            Self::CapacityExceeded => "CapacityExceeded",
        }
    }
}

/// The recorded state of a stored op: one of the four `OpId`-scoped
/// outcomes of §A.7.
///
/// **Transitions.** `Admitted` and `Rejected` are terminal. `Parked` and
/// `Held` are re-run from stage 7 by the fixpoint rule and may move to any
/// state; within the replica limits nothing is ever held.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum State {
    /// Valid and stored, with its effect applied.
    Admitted,
    /// Waiting for a dependency that is not admitted (stage 7,
    /// `MissingDependency`).
    Parked,
    /// Waiting for a replica limit to be raised.
    Held(Hold),
    /// Invalid at stages 7–11, and recorded.
    Rejected(Rejection),
}

impl State {
    /// Whether the fixpoint rule re-runs the op (`Parked` or `Held`).
    pub const fn is_pending(self) -> bool {
        matches!(self, Self::Parked | Self::Held(_))
    }

    /// The error name behind the state: `MissingDependency` for a parked op,
    /// the hold's name for a held op, the rejection's name for a rejected
    /// one, and `None` for an admitted op.
    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::Admitted => None,
            Self::Parked => Some("MissingDependency"),
            Self::Held(h) => Some(h.name()),
            Self::Rejected(r) => Some(r.name()),
        }
    }
}

impl fmt::Display for State {
    /// `admitted`, `parked`, `held`, or the rejection's name: the strings of
    /// the fixtures' expected column.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Admitted => f.write_str("admitted"),
            Self::Parked => f.write_str("parked"),
            Self::Held(_) => f.write_str("held"),
            Self::Rejected(r) => f.write_str(r.name()),
        }
    }
}

/// The answer to one delivered copy (§A.7, "Five outcomes").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Response {
    /// The first valid copy of an `OpId`: it is stored, and this is its
    /// state once the fixpoint has settled. `new:<state>`.
    New(State),
    /// A valid copy of an `OpId` already stored, with the recorded state.
    /// Its signature is not kept. `duplicate:<state>`.
    Duplicate(State),
    /// The copy is refused: stage 1 framing, an unsupported rules version,
    /// or a bad signature. Nothing is stored. `copy-refused:<error>`.
    CopyRefused(Error),
    /// A stage 2–4 rejection, not recorded (§A.4): every copy is judged
    /// again with the same answer. `rejected:<error>`.
    Rejected(Error),
}

impl fmt::Display for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::New(s) => write!(f, "new:{s}"),
            Self::Duplicate(s) => write!(f, "duplicate:{s}"),
            Self::CopyRefused(e) => write!(f, "copy-refused:{e}"),
            Self::Rejected(e) => write!(f, "rejected:{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Malformed;

    #[test]
    fn names_are_the_fixture_strings() {
        assert_eq!(
            State::Rejected(Rejection::Unauthorized(Unauthorized::RootOnly)).to_string(),
            "Unauthorized:RootOnly"
        );
        assert_eq!(
            State::Rejected(Rejection::InvalidAnchor(AnchorFault::NotAntichain)).to_string(),
            "InvalidAnchor:NotAntichain"
        );
        assert_eq!(State::Held(Hold::DependsOnHeld).to_string(), "held");
        assert_eq!(
            State::Held(Hold::DependsOnHeld).reason(),
            Some("DependsOnHeld")
        );
        assert_eq!(State::Parked.reason(), Some("MissingDependency"));
        assert_eq!(Response::New(State::Admitted).to_string(), "new:admitted");
        assert_eq!(
            Response::Duplicate(State::Rejected(Rejection::EmptyUndo)).to_string(),
            "duplicate:EmptyUndo"
        );
        assert_eq!(
            Response::CopyRefused(Error::BadSignature).to_string(),
            "copy-refused:BadSignature"
        );
        assert_eq!(
            Response::Rejected(Error::Malformed(Malformed::Rules)).to_string(),
            "rejected:Malformed{rules}"
        );
    }
}
