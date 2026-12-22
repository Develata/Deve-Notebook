//! Ed25519 acceptance (`docs/work/1b-b5.md` §A.5), signing, and key checks.
//!
//! A signature `σ = R ‖ S` on message `M` by key `A` is valid iff:
//!
//! 1. `A` decodes to a point, its canonical encoding equals the 32 given
//!    bytes, and the point is not of small order;
//! 2. `S < ℓ`;
//! 3. `R` decodes to a point not of small order;
//! 4. `encode([S]B − [k]A) = R` byte for byte, `k = SHA-512(R ‖ A ‖ M) mod ℓ`.
//!
//! Check 1 is [`key_is_valid`]. Checks 2–4 are ed25519-dalek 2.2's
//! `verify_strict` with `legacy_compatibility` off: it rejects `S ≥ ℓ`
//! (`check_scalar`), small-order `R` and `A`, and compares the recomputed
//! `R` with the signature's `R` bytes, which also rejects a non-canonical `R`.
//!
//! **Memory.** Nothing is allocated at rest: curve25519-dalek's precomputed
//! tables are static, and a first verification allocates nothing (no lazy
//! initialisation). Verification and signing run on the stack, except for
//! one transient buffer holding `tag ‖ message` (dalek takes the message as
//! one slice) and, when verification fails, the small boxed error source
//! that ed25519-dalek's default `std` feature attaches to its error; both
//! are freed before the function returns. Measured for L2 in a scratch
//! crate with a counting allocator.

use crate::error::Error;
use crate::hash::{TAG_ENROL_SIG, TAG_OP_SIG};
use deve_model::SignerKey;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

/// The length of an Ed25519 signature.
pub const SIGNATURE_LEN: usize = 64;

/// §A.5 check 1: `key` decodes to a point whose canonical encoding is `key`
/// itself, and which is not of small order.
///
/// `VerifyingKey::from_bytes` accepts non-canonical encodings (it reduces
/// the `y` coordinate mod `p`), and `VerifyingKey::to_bytes` returns the
/// input bytes, so canonicity is checked by re-compressing the decoded point.
pub fn key_is_valid(key: &SignerKey) -> bool {
    verifying_key(key).is_some()
}

/// The last distinct keys that passed check 1, for one replay of one log.
///
/// Check 1 decodes a curve point, over half of a replay's time when every
/// row pays for it, and a document has few signers. Its answer depends on
/// the 32 bytes alone, so an equal key need not be checked again. Only
/// accepted keys are kept. The size is fixed: a log with more signers than
/// this checks some keys more than once.
#[cfg(feature = "store")]
#[derive(Default)]
pub(crate) struct AcceptedKeys {
    keys: [Option<SignerKey>; 16],
    /// The slot of the oldest key, which the next one replaces.
    next: usize,
}

#[cfg(feature = "store")]
impl AcceptedKeys {
    /// Whether `key` passes check 1.
    pub(crate) fn accept(&mut self, key: &SignerKey) -> bool {
        if self.keys.iter().flatten().any(|known| known == key) {
            return true;
        }
        let valid = key_is_valid(key);
        if valid {
            self.keys[self.next] = Some(*key);
            self.next = (self.next + 1) % self.keys.len();
        }
        valid
    }
}

/// The verifying key of `key`, if it passes check 1.
fn verifying_key(key: &SignerKey) -> Option<VerifyingKey> {
    #[cfg(all(feature = "store", feature = "testkit"))]
    crate::store::HookCounts::record_key_check();
    let vk = VerifyingKey::from_bytes(&key.0).ok()?;
    let canonical = vk.to_edwards().compress().to_bytes() == key.0;
    (canonical && !vk.is_weak()).then_some(vk)
}

/// §A.5 on a raw message: checks 1–4 of `signature` on `message` by `key`.
///
/// This is the one acceptance function. [`verify_op`] and
/// [`verify_request`] call it on their tagged messages; calling it directly
/// is for test vectors over untagged messages, such as "Taming the many
/// EdDSAs".
///
/// # Errors
///
/// [`Error::BadSignature`] if any of the four checks fails.
pub fn verify_ed25519(
    message: &[u8],
    key: &SignerKey,
    signature: &[u8; SIGNATURE_LEN],
) -> Result<(), Error> {
    let vk = verifying_key(key).ok_or(Error::BadSignature)?;
    vk.verify_strict(message, &Signature::from_bytes(signature))
        .map_err(|_| Error::BadSignature)
}

fn tagged(tag: &[u8], message: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(tag.len() + message.len());
    m.extend_from_slice(tag);
    m.extend_from_slice(message);
    m
}

/// Stage 6: whether `signature` is a valid signature of `body` by `signer`
/// under §A.5, over the message `TAG_OP_SIG ‖ body`.
///
/// It runs check 1 itself, so it is safe on a key that was never decoded.
/// It allocates one transient buffer of `21 + body.len()` bytes for the
/// tagged message.
///
/// # Errors
///
/// [`Error::BadSignature`] if any of the four checks fails.
pub fn verify_op(
    body: &[u8],
    signer: &SignerKey,
    signature: &[u8; SIGNATURE_LEN],
) -> Result<(), Error> {
    #[cfg(all(feature = "testkit", feature = "store"))]
    crate::store::HookCounts::record_verification();
    verify_ed25519(&tagged(TAG_OP_SIG, body), signer, signature)
}

/// Whether `signature` is a valid signature of the enrolment request bytes
/// `request` by `device_key`, over `TAG_ENROL_SIG ‖ request` (§B.5).
///
/// # Errors
///
/// [`Error::BadSignature`] if any of §A.5's four checks fails.
pub fn verify_request(
    request: &[u8],
    device_key: &SignerKey,
    signature: &[u8; SIGNATURE_LEN],
) -> Result<(), Error> {
    verify_ed25519(&tagged(TAG_ENROL_SIG, request), device_key, signature)
}

/// The public key of the Ed25519 secret seed `seed` (RFC 8032 §5.1.5).
pub fn public_key(seed: &[u8; 32]) -> SignerKey {
    SignerKey(SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

/// Signs `body` with the secret seed `seed`: the RFC 8032 deterministic
/// signature of `TAG_OP_SIG ‖ body`. For tests and tools; a replica never
/// signs.
pub fn sign_op(seed: &[u8; 32], body: &[u8]) -> [u8; SIGNATURE_LEN] {
    sign_tagged(seed, TAG_OP_SIG, body)
}

/// Signs the enrolment request bytes `request` with the device's secret
/// seed: the RFC 8032 signature of `TAG_ENROL_SIG ‖ request` (§B.5).
pub fn sign_request(seed: &[u8; 32], request: &[u8]) -> [u8; SIGNATURE_LEN] {
    sign_tagged(seed, TAG_ENROL_SIG, request)
}

fn sign_tagged(seed: &[u8; 32], tag: &[u8], message: &[u8]) -> [u8; SIGNATURE_LEN] {
    SigningKey::from_bytes(seed)
        .sign(&tagged(tag, message))
        .to_bytes()
}

#[cfg(all(test, feature = "store"))]
mod tests {
    use super::*;

    fn good(n: u8) -> SignerKey {
        public_key(&[n; 32])
    }

    /// `key` with byte `i` changed so that check 1 refuses it.
    fn damaged(key: SignerKey, i: usize) -> SignerKey {
        (1..=u8::MAX)
            .map(|x| {
                let mut key = key;
                key.0[i] ^= x;
                key
            })
            .find(|key| !key_is_valid(key))
            .expect("a refused neighbour")
    }

    #[test]
    fn accepted_keys_compare_every_byte_and_forget_failures() {
        for i in 0..32 {
            let mut keys = AcceptedKeys::default();
            assert!(keys.accept(&good(1)));
            let bad = damaged(good(1), i);
            for _ in 0..2 {
                assert!(!keys.accept(&bad), "byte {i}");
            }
            assert!(keys.accept(&good(1)));
        }
    }

    /// The 32 bytes `first`, `rest` 30 times and `last`.
    fn encoding(first: u8, rest: u8, last: u8) -> SignerKey {
        let mut key = [rest; 32];
        key[0] = first;
        key[31] = last;
        SignerKey(key)
    }

    /// `y = 3` is a valid key; `y = 3 + p` decodes to the same point and is
    /// refused, also right after the key it stands for.
    #[test]
    fn accepted_keys_refuse_a_second_encoding() {
        let canonical = encoding(3, 0, 0);
        let second = encoding(0xf0, 0xff, 0x7f);
        let point = |key: &SignerKey| {
            VerifyingKey::from_bytes(&key.0)
                .unwrap()
                .to_edwards()
                .compress()
        };
        assert_eq!(point(&canonical), point(&second));
        let mut keys = AcceptedKeys::default();
        for _ in 0..2 {
            assert!(!keys.accept(&second));
            assert!(keys.accept(&canonical));
        }
        assert!(!keys.accept(&second));
    }

    /// Small-order points `y = 0` and `y = 1`, each canonical and as `y + p`.
    #[test]
    fn accepted_keys_refuse_small_order() {
        let mut keys = AcceptedKeys::default();
        for bad in [
            encoding(0, 0, 0),
            encoding(1, 0, 0),
            encoding(0xed, 0xff, 0x7f),
            encoding(0xee, 0xff, 0x7f),
        ] {
            assert!(VerifyingKey::from_bytes(&bad.0).unwrap().is_weak());
            assert!(!keys.accept(&bad));
            assert!(keys.accept(&good(1)));
            assert!(!keys.accept(&bad));
        }
    }

    proptest::proptest! {
        /// The memory changes no answer, whatever the order: good keys, more
        /// of them than it holds, among their one-byte neighbours.
        #[test]
        fn accepted_keys_answer_as_check_1(
            picks in proptest::collection::vec((0u8..24, proptest::option::of((0usize..32, 1u8..))), 0..200),
        ) {
            let mut keys = AcceptedKeys::default();
            for (n, change) in picks {
                let mut key = good(n);
                if let Some((i, x)) = change {
                    key.0[i] ^= x;
                }
                assert_eq!(keys.accept(&key), key_is_valid(&key));
            }
        }
    }

    #[test]
    fn accepted_keys_keep_a_fixed_number() {
        let mut keys = AcceptedKeys::default();
        let size = keys.keys.len();
        for n in 0..=size {
            assert!(keys.accept(&good(n as u8)));
        }
        // The first key left, the last ones stay.
        assert!(!keys.keys.contains(&Some(good(0))));
        assert!((1..=size).all(|n| keys.keys.contains(&Some(good(n as u8)))));
        assert!(keys.accept(&good(0)));
    }
}
