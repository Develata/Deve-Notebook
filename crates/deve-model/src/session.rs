//! S2 §1.2 local device proof.

use crate::{RepoId, SignerKey};

/// Prepended exactly once by the signing backend or verifier.
pub const TAG_LOCAL_SESSION: &[u8] = b"deve-notebook.local-session\0";

/// Bare v1 bind message. Signing backends add the domain.
pub fn proof_message(repo: RepoId, challenge: &[u8; 32], key: SignerKey) -> [u8; 99] {
    let mut bytes = [0; 99];
    bytes[..3].copy_from_slice(&[0, 1, 1]);
    bytes[3..35].copy_from_slice(&repo.0);
    bytes[35..67].copy_from_slice(challenge);
    bytes[67..].copy_from_slice(&key.0);
    bytes
}
