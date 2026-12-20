//! Tags and bounds of the rules-1 byte layout (`docs/work/1b-b5.md` §A.3,
//! §A.6, §B.4, G9), shared by the encoder and the decoder.

/// The rules version this crate decodes and validates.
pub const RULES_V1: u16 = 1;

/// The largest rules-1 body, in bytes (G9). It bounds the body, not the
/// frame: a body of exactly this length is admitted by the decoder.
pub const MAX_BODY_LEN: usize = 1 << 20;

/// The largest tree name, in bytes (G9).
pub use deve_model::request::MAX_NAME_LEN;

/// The largest label (an author entry's, a grant's or a request's), in
/// bytes (G9).
pub const MAX_LABEL_LEN: usize = 128;

/// The largest anchor name, in bytes (G9).
pub use deve_model::request::MAX_ANCHOR_NAME_LEN;

/// The largest anchor message, in bytes (G9: 16 KiB).
pub use deve_model::request::MAX_ANCHOR_MESSAGE_LEN;

/// The minimum wire width of a grant's author entry: `actor` (32), `kind`
/// (1), and the label's length (4). A count is pre-checked against it
/// (§A.1, "Lengths before allocation").
pub(crate) const AUTHOR_ENTRY_MIN_LEN: usize = 32 + 1 + 4;

/// Target tags (§A.3, field 3).
pub(crate) mod target {
    pub(crate) const REPOSITORY: u8 = 0x00;
    pub(crate) const TREE: u8 = 0x01;
    pub(crate) const DOC: u8 = 0x02;
}

/// Payload kind tags (§A.6).
pub(crate) mod kind {
    pub(crate) const INSERT: u8 = 0x01;
    pub(crate) const DELETE: u8 = 0x02;
    pub(crate) const MOVE: u8 = 0x03;
    pub(crate) const UNDO: u8 = 0x04;
    pub(crate) const REVERT: u8 = 0x05;
    pub(crate) const ANCHOR: u8 = 0x10;
    pub(crate) const GRANT: u8 = 0x11;
    pub(crate) const REVOCATION: u8 = 0x12;
    /// `AdoptionReceipt` (D33).
    pub(crate) const ADOPTION_RECEIPT: u8 = 0x13;
    /// `Barrier`, `EpochManifest`, `ArchiveReceipt` (D31).
    pub(crate) const EPOCH_FIRST: u8 = 0x20;
    pub(crate) const EPOCH_LAST: u8 = 0x22;
}

/// A move's `child` tags and node kinds (§A.6, `Move`).
pub(crate) mod child {
    pub(crate) const NEW: u8 = 0x00;
    pub(crate) const EXISTING: u8 = 0x01;
    pub(crate) const DIR: u8 = 0x01;
    pub(crate) const DOC: u8 = 0x02;
}

/// Actor kinds of a grant's author entry (§B.4).
pub(crate) mod actor {
    pub(crate) const PERSON: u8 = 0x01;
    pub(crate) const AGENT: u8 = 0x02;
    pub(crate) const EXTERNAL_EDITOR: u8 = 0x03;
    pub(crate) const PLUGIN: u8 = 0x04;
    pub(crate) const PEER: u8 = 0x05;
}

/// Proposal scope tags (§B.4).
pub(crate) mod proposals {
    pub(crate) const NONE: u8 = 0x00;
    pub(crate) const ANY: u8 = 0x01;
    pub(crate) const LIST: u8 = 0x02;
}

/// Revocation reasons (§A.6).
pub(crate) mod reason {
    pub(crate) const REVOKED: u8 = 0x01;
    pub(crate) const LEASE_EXPIRED: u8 = 0x02;
}
