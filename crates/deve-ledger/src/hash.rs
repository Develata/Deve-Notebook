//! Hashing and the domain tags (`docs/work/1b-b5.md` §A.4, §B.2, §B.5).
//!
//! Every hash and signature message starts with one of five ASCII tags,
//! NUL-terminated so that the set is prefix-free. The tags are fixed across
//! rules versions; the body carries its own version.

use deve_model::{OpId, RepoId, SignerKey};
use sha2::{Digest, Sha256};

/// `OpId = SHA-256(TAG_OP_ID ‖ body)` (F8).
pub const TAG_OP_ID: &[u8] = b"deve-notebook.op-id\0";
/// The Ed25519 message of an op is `TAG_OP_SIG ‖ body` (F10).
pub const TAG_OP_SIG: &[u8] = b"deve-notebook.op-sig\0";
/// The Ed25519 message of an enrolment request is `TAG_ENROL_SIG ‖ request`.
pub const TAG_ENROL_SIG: &[u8] = b"deve-notebook.enrol-sig\0";
/// An enrolment request's digest is `SHA-256(TAG_ENROL_DIGEST ‖ request)`.
pub const TAG_ENROL_DIGEST: &[u8] = b"deve-notebook.enrol-digest\0";
/// `RepoId = SHA-256(TAG_REPO ‖ root_key ‖ nonce)` (G1).
pub const TAG_REPO: &[u8] = b"deve-notebook.repo-id\0";

/// The five domain tags, in the order of §A.4's table.
pub const TAGS: [&[u8]; 5] = [
    TAG_OP_ID,
    TAG_OP_SIG,
    TAG_ENROL_SIG,
    TAG_ENROL_DIGEST,
    TAG_REPO,
];

/// SHA-256 over the concatenation of `parts`, without building it.
pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for part in parts {
        h.update(part);
    }
    h.finalize().into()
}

/// The `OpId` of a body: `SHA-256(TAG_OP_ID ‖ body)`. The signature and the
/// framing are not hashed (§A.4), so every valid signature of one body gives
/// one `OpId`.
pub fn op_id(body: &[u8]) -> OpId {
    let id = OpId(sha256(&[TAG_OP_ID, body]));
    #[cfg(all(feature = "testkit", feature = "store"))]
    crate::store::HookCounts::record_hash(id);
    id
}

/// The `RepoId` of the repository descriptor `(root_key, nonce)` (§B.2).
/// A replica pins a `RepoId` from a trusted channel and accepts only a
/// descriptor that hashes to it.
pub fn repo_id(root_key: &SignerKey, nonce: &[u8; 16]) -> RepoId {
    RepoId(sha256(&[TAG_REPO, &root_key.0, nonce]))
}
