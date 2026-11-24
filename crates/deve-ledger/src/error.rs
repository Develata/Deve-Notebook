//! The static errors of the Op v1 pipeline: stages 1–4 and the strict
//! signature check of stage 6 (`docs/work/1b-b5.md` §A.7).
//!
//! Each variant carries the spec's error name, and `Display` prints exactly
//! that name (`Malformed{undo-target}`, `ReservedKind`, …), so a caller can
//! compare it with the frozen fixtures' expected strings.

use core::fmt;

/// An error of stages 1–4 or 6. None of them is recorded under an `OpId`
/// (§A.4): a copy-refused error is scoped to the delivered copy, and a static
/// rejection follows from the body bytes alone, so every copy is judged
/// again with the same answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
pub enum Error {
    /// `Malformed{detail}`. Stage 1 (`framing`, copy-refused), stage 2
    /// (`rules`), stage 3 (every decode error, the combinations, the
    /// dependency sets and the named predicates), or stage 4 (`grantee`).
    #[error("Malformed{{{0}}}")]
    Malformed(Malformed),
    /// Stage 2: a nonzero rules version this replica does not support.
    /// Copy-refused. The value is the body's version.
    #[error("UnsupportedRules")]
    UnsupportedRules(u16),
    /// Stage 3: a reserved payload kind, `0x13` (D33) or `0x20`–`0x22`
    /// (D31). The value is the tag.
    #[error("ReservedKind")]
    ReservedKind(u8),
    /// Stage 3: a `Revert` whose targets are empty, out of order or
    /// repeated (undo spec V1).
    #[error("InvalidRevert")]
    InvalidRevert,
    /// Stage 3: an empty insert or a delete of no characters.
    #[error("EmptyOperation")]
    EmptyOperation,
    /// Stage 3: a tree name that breaks G9's character rules or is empty.
    #[error("InvalidName")]
    InvalidName,
    /// Stage 3: a move whose resolved child is `ROOT` or `TRASH`.
    #[error("ReservedNode")]
    ReservedNode,
    /// Stage 4: the op's `repo` is not the pinned `RepoId`.
    #[error("WrongRepository")]
    WrongRepository,
    /// Stage 6: the signature fails §A.5. Copy-refused.
    #[error("BadSignature")]
    BadSignature,
}

impl Error {
    /// Whether the error refuses only the delivered copy (`copy-refused`
    /// in §A.7): stage 1 framing, an unsupported rules version, or a bad
    /// signature. Every other error rejects the body, unrecorded.
    pub fn is_copy_refused(&self) -> bool {
        matches!(
            self,
            Self::Malformed(Malformed::Framing) | Self::UnsupportedRules(_) | Self::BadSignature
        )
    }
}

impl From<Malformed> for Error {
    fn from(detail: Malformed) -> Self {
        Self::Malformed(detail)
    }
}

/// The detail of a `Malformed` error. Its `Display` is the spec's name.
///
/// Decode errors are named after the field that fails (§A.7 stage 3, "Decode
/// errors are `Malformed{field}`"), using the field names of §A.3, §A.6,
/// §B.4 and §B.5. Where the spec gives a predicate its own name
/// (`authors`, `scope`, `caps`, `grantee`), a decode error in the same field
/// shares that name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Malformed {
    /// Stage 1: an incomplete or over-long frame, or `body_len < 2`.
    Framing,
    /// Stage 2: rules version 0, or a body too short to hold its version.
    Rules,
    /// Stage 3: a rules-1 body over 1 MiB, or a request over 64 KiB.
    Size,
    /// Bytes left over after a complete decode.
    Trailing,
    /// The target, `grant`, `author` or `branch` does not fit the kind
    /// (§A.6, "Combinations").
    Combination,
    /// `parents` and `auth_deps` intersect (G10).
    Deps,
    /// An `Undo` whose target author is `ActorId::ROOT`.
    UndoTarget,
    /// An anchor with an empty name.
    AnchorName,
    /// A grant's `authors`: out of `actor` order, a count or entry that does
    /// not fit, empty, or naming `ActorId::ROOT`.
    Authors,
    /// A grant's or request's scope: a proposal list that is empty or holds
    /// `MAIN`, or neither `main` nor a proposal scope.
    Scope,
    /// A grant's or request's `caps`: unknown bits, empty, or UNDO_ANY
    /// without UNDO_OWN.
    Caps,
    /// A grant's `grantee`: not a valid key (stage 3), or the root key
    /// (stage 4).
    Grantee,
    /// Envelope field `repo` (truncated).
    Repo,
    /// Envelope field `target`: unknown tag or truncated.
    Target,
    /// Envelope field `branch` (truncated).
    Branch,
    /// Envelope field `signer`: not a valid key (§A.5 check 1) or truncated.
    Signer,
    /// Envelope field `author` (truncated).
    Author,
    /// Envelope field `grant`, or a revocation's `grant`: a bad option byte
    /// or truncated.
    Grant,
    /// Envelope field `intent` (truncated).
    Intent,
    /// Envelope field `parents`: a count that does not fit, or not strictly
    /// increasing.
    Parents,
    /// Envelope field `auth_deps`: as `parents`.
    AuthDeps,
    /// The payload tag: unknown or missing.
    Payload,
    /// `Insert.pos` or `Delete.pos` (truncated).
    Pos,
    /// `Insert.text`: a length that does not fit, or invalid UTF-8.
    Text,
    /// `Delete.len` (truncated).
    Len,
    /// A move's `child`: unknown tag or truncated.
    Child,
    /// A `New` child's node kind: unknown or missing.
    NodeKind,
    /// A move's `new_parent` (truncated).
    NewParent,
    /// A move's or an anchor's `name`: over 255 bytes, a length that does
    /// not fit, or invalid UTF-8.
    Name,
    /// An undo's `target_author` (truncated).
    TargetAuthor,
    /// An undo's `target_intent` (truncated).
    TargetIntent,
    /// A revert's `targets`: a count that does not fit. Order errors are
    /// `InvalidRevert`.
    Targets,
    /// An anchor's `message`: over 16 KiB, a length that does not fit, or
    /// invalid UTF-8.
    Message,
    /// An anchor's `frontier`: as `parents`.
    Frontier,
    /// An author entry's kind: unknown or missing.
    ActorKind,
    /// A label (an author entry's, a grant's or a request's): over 128
    /// bytes, a length that does not fit, or invalid UTF-8.
    Label,
    /// A `main` flag other than 0 or 1, or missing.
    Main,
    /// A proposal scope: unknown tag, a list count that does not fit, or a
    /// list not strictly increasing.
    Proposals,
    /// A grant's `lease_term` (truncated).
    LeaseTerm,
    /// A grant's `enrolment`: a bad option byte or truncated.
    Enrolment,
    /// A revocation's `reason`: unknown or missing.
    Reason,
    /// An enrolment request's `version`: not 1, or missing.
    Version,
    /// An enrolment request's `server`: over 255 bytes, a length that does
    /// not fit, or invalid UTF-8.
    Server,
    /// An enrolment request's `account`: as `server`.
    Account,
    /// An enrolment request's `device_key`: not a valid key or truncated.
    DeviceKey,
    /// An enrolment request's `challenge` (truncated).
    Challenge,
}

impl Malformed {
    /// The spec's name for this detail, as printed inside `Malformed{…}`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Framing => "framing",
            Self::Rules => "rules",
            Self::Size => "size",
            Self::Trailing => "trailing",
            Self::Combination => "combination",
            Self::Deps => "deps",
            Self::UndoTarget => "undo-target",
            Self::AnchorName => "anchor-name",
            Self::Authors => "authors",
            Self::Scope => "scope",
            Self::Caps => "caps",
            Self::Grantee => "grantee",
            Self::Repo => "repo",
            Self::Target => "target",
            Self::Branch => "branch",
            Self::Signer => "signer",
            Self::Author => "author",
            Self::Grant => "grant",
            Self::Intent => "intent",
            Self::Parents => "parents",
            Self::AuthDeps => "auth_deps",
            Self::Payload => "payload",
            Self::Pos => "pos",
            Self::Text => "text",
            Self::Len => "len",
            Self::Child => "child",
            Self::NodeKind => "node-kind",
            Self::NewParent => "new_parent",
            Self::Name => "name",
            Self::TargetAuthor => "target_author",
            Self::TargetIntent => "target_intent",
            Self::Targets => "targets",
            Self::Message => "message",
            Self::Frontier => "frontier",
            Self::ActorKind => "actor-kind",
            Self::Label => "label",
            Self::Main => "main",
            Self::Proposals => "proposals",
            Self::LeaseTerm => "lease_term",
            Self::Enrolment => "enrolment",
            Self::Reason => "reason",
            Self::Version => "version",
            Self::Server => "server",
            Self::Account => "account",
            Self::DeviceKey => "device_key",
            Self::Challenge => "challenge",
        }
    }
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_the_spec_name() {
        assert_eq!(
            Error::Malformed(Malformed::UndoTarget).to_string(),
            "Malformed{undo-target}"
        );
        assert_eq!(Error::ReservedKind(0x13).to_string(), "ReservedKind");
        assert_eq!(Error::UnsupportedRules(2).to_string(), "UnsupportedRules");
        assert_eq!(Error::InvalidRevert.to_string(), "InvalidRevert");
    }

    #[test]
    fn copy_refused_errors() {
        assert!(Error::Malformed(Malformed::Framing).is_copy_refused());
        assert!(Error::UnsupportedRules(2).is_copy_refused());
        assert!(Error::BadSignature.is_copy_refused());
        assert!(!Error::Malformed(Malformed::Rules).is_copy_refused());
        assert!(!Error::WrongRepository.is_copy_refused());
    }
}
