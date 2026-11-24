//! The universe of one history: every op a generator built, as the `Op`
//! value it built, its body bytes and its copies' signatures.
//!
//! Bodies and signatures come from L2's builders (`encode`, `op_id`,
//! `sign_op`, `encode_frame`); a second valid signature is made here with
//! ed25519-dalek's `hazmat` (a dev feature of this crate), and every
//! signature's validity is checked here with ed25519-dalek's own strict
//! verifier, not with the ledger's.

use super::judge::{Caches, static_fault};
use deve_ledger::{Error, TAG_OP_SIG, encode, encode_frame, op_id, public_key, sign_op};
use deve_model::{Op, OpId, Payload, RepoId, SignerKey};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Which signature a delivered copy carries.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Sig {
    /// RFC 8032's deterministic signature by the signer's seed.
    First,
    /// Another valid signature of the same body (a different nonce).
    Second,
    /// The first signature with one bit of `R` flipped: invalid.
    Forged,
    /// The first signature's frame with its last byte cut: an incomplete
    /// frame (stage 1).
    Truncated,
}

/// One delivered copy: an entry of the universe and its signature.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Copy {
    /// Index into [`Universe::entries`].
    pub entry: usize,
    /// The copy's signature.
    pub sig: Sig,
}

/// One op of a history.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The op as the generator built it. For a reserved payload kind it is
    /// the envelope with a placeholder payload; [`Entry::reserved`] holds
    /// the tag that replaces it.
    pub op: Op,
    /// A reserved payload tag written instead of `op.payload`.
    pub reserved: Option<u8>,
    /// The body bytes.
    pub body: Vec<u8>,
    /// `OpId` of the body.
    pub id: OpId,
    /// The deterministic signature.
    pub first: [u8; 64],
    /// A second valid signature, or the first again when no seed signs for
    /// the signer field (a small-order key: stage 3 rejects the body first).
    pub second: [u8; 64],
    /// The generator's class name, for coverage.
    pub class: &'static str,
    /// The stage 3–4 error of the body, derived from its fields by the
    /// oracle (`judge::static_fault`) when it enters the universe.
    pub static_fault: Option<Error>,
}

impl Entry {
    /// The signature bytes of a copy.
    pub fn signature(&self, sig: Sig) -> [u8; 64] {
        match sig {
            Sig::First | Sig::Truncated => self.first,
            Sig::Second => self.second,
            Sig::Forged => forge(&self.first),
        }
    }

    /// Whether a copy's signature is valid (§A.5). Only `First` and
    /// `Second` are, and only for a signer with a seed; a small-order
    /// signer is caught at stage 3 before this matters.
    pub fn valid(sig: Sig) -> bool {
        matches!(sig, Sig::First | Sig::Second)
    }
}

/// The ops of one history and the repository they are judged against.
pub struct Universe {
    /// Every op, in generation order: an op's dependencies come before it.
    pub entries: Vec<Entry>,
    /// `OpId` to index.
    pub index: HashMap<OpId, usize>,
    /// The pinned `RepoId`.
    pub pinned: RepoId,
    /// The root key of the pinned descriptor.
    pub root_key: SignerKey,
    /// Keys that pass §A.5 check 1: every key derived from a seed. Any
    /// other key in a generated op is one of the eight small-order points.
    pub valid_keys: HashSet<SignerKey>,
    pub(super) caches: RefCell<Caches>,
}

impl Universe {
    /// An empty universe for the repository `pinned` with root `root_key`.
    pub fn new(pinned: RepoId, root_key: SignerKey, valid_keys: HashSet<SignerKey>) -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
            pinned,
            root_key,
            valid_keys,
            caches: RefCell::new(Caches::default()),
        }
    }

    /// Adds an op signed by `seed` (`None` for a signer no seed signs for),
    /// and returns its index. A reserved `tag` replaces the payload bytes.
    pub fn push(
        &mut self,
        op: Op,
        reserved: Option<u8>,
        seed: Option<&[u8; 32]>,
        class: &'static str,
    ) -> usize {
        let body = match reserved {
            Some(tag) => with_raw_payload(&op, &[tag]),
            None => encode(&op),
        };
        let id = op_id(&body);
        if let Some(&i) = self.index.get(&id) {
            // The same op built twice (same fields, same intent): one entry.
            return i;
        }
        let (first, second) = match seed {
            Some(seed) => {
                assert_eq!(public_key(seed), op.signer, "the seed signs for the signer");
                let first = sign_op(seed, &body);
                let second = second_signature(seed, &body);
                assert!(strict_verify(&op.signer, &body, &first));
                assert!(strict_verify(&op.signer, &body, &second));
                assert_ne!(first, second);
                assert!(!strict_verify(&op.signer, &body, &forge(&first)));
                (first, second)
            }
            None => {
                let s = sign_op(&[0xee; 32], &body);
                (s, s)
            }
        };
        self.push_signed(op, reserved, body, id, first, second, class)
    }

    /// Adds an op with given bytes and signatures (the fixture rows).
    #[allow(clippy::too_many_arguments)]
    pub fn push_signed(
        &mut self,
        op: Op,
        reserved: Option<u8>,
        body: Vec<u8>,
        id: OpId,
        first: [u8; 64],
        second: [u8; 64],
        class: &'static str,
    ) -> usize {
        assert!(!self.index.contains_key(&id), "two entries with one OpId");
        let mut entry = Entry {
            op,
            reserved,
            body,
            id,
            first,
            second,
            class,
            static_fault: None,
        };
        entry.static_fault = static_fault(&entry, &self.pinned, &self.root_key, &self.valid_keys);
        let i = self.entries.len();
        self.index.insert(id, i);
        self.entries.push(entry);
        i
    }

    /// The entry of `id`, if the universe has it.
    pub fn get(&self, id: &OpId) -> Option<&Entry> {
        self.index.get(id).map(|&i| &self.entries[i])
    }

    /// The op of `id`. **Precondition:** the universe has it.
    pub fn op(&self, id: &OpId) -> &Op {
        &self
            .get(id)
            .unwrap_or_else(|| panic!("oracle: {id:?} not in the universe"))
            .op
    }

    /// The frame of a copy.
    pub fn frame(&self, c: Copy) -> Vec<u8> {
        let e = &self.entries[c.entry];
        let mut f = encode_frame(&e.body, &e.signature(c.sig));
        if c.sig == Sig::Truncated {
            f.pop();
        }
        f
    }
}

/// The envelope of `op` followed by `payload` as raw bytes. A `Delete`
/// payload is exactly 9 bytes (tag, `pos`, `len`), so the envelope is the
/// encoding of `op` with such a payload, minus those 9 bytes.
pub fn with_raw_payload(op: &Op, payload: &[u8]) -> Vec<u8> {
    let mut placeholder = op.clone();
    placeholder.payload = Payload::Delete { pos: 0, len: 1 };
    let mut body = encode(&placeholder);
    body.truncate(body.len() - 9);
    body.extend_from_slice(payload);
    body
}

/// A signature with bit 0 of `R` flipped.
pub fn forge(sig: &[u8; 64]) -> [u8; 64] {
    let mut s = *sig;
    s[0] ^= 0x01;
    s
}

/// A second valid signature of `body`: RFC 8032's equation with a nonce
/// derived from a changed hash prefix, so `R` and `S` differ from the
/// deterministic signature. `hazmat::raw_sign` is ed25519-dalek's own
/// signing core; the result is checked with its strict verifier.
pub fn second_signature(seed: &[u8; 32], body: &[u8]) -> [u8; 64] {
    use ed25519_dalek::SigningKey;
    use ed25519_dalek::hazmat::{ExpandedSecretKey, raw_sign};
    let mut esk = ExpandedSecretKey::from(seed);
    for b in esk.hash_prefix.iter_mut() {
        *b = b.wrapping_add(0x5a);
    }
    let vk = SigningKey::from_bytes(seed).verifying_key();
    let mut message = TAG_OP_SIG.to_vec();
    message.extend_from_slice(body);
    raw_sign::<sha2::Sha512>(&esk, &message, &vk).to_bytes()
}

/// ed25519-dalek's `verify_strict` over `TAG_OP_SIG ‖ body`, used only to
/// check the generator's own signatures.
pub fn strict_verify(key: &SignerKey, body: &[u8], sig: &[u8; 64]) -> bool {
    use ed25519_dalek::{Signature, VerifyingKey};
    let Ok(vk) = VerifyingKey::from_bytes(&key.0) else {
        return false;
    };
    let mut message = TAG_OP_SIG.to_vec();
    message.extend_from_slice(body);
    vk.verify_strict(&message, &Signature::from_bytes(sig))
        .is_ok()
}
