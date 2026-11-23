//! The signature vectors of `docs/work/1b-b5.md` §F and §A.5's acceptance
//! set.
//!
//! **Vendored vectors.** `tests/data/ed25519-speccheck/cases.json` is the
//! unmodified `cases.json` of <https://github.com/novifinancial/ed25519-speccheck>
//! at commit `65519336fda78a3d016e947df6d82848aca0c9da`: the 12 vectors of
//! K. Chalkias, F. Garillot and V. Nikolaenko, "Taming the many EdDSAs"
//! (SSR 2020, <https://eprint.iacr.org/2020/1244>). That repository is
//! Apache-2.0 licensed at that commit; the licence is copied beside the file
//! as `LICENSE`. Both files are byte-identical to the upstream blobs
//! (`git hash-object` `8686dcb7…` and `261eeb9e…`).
//!
//! **Expected outcomes** are derived from §A.5's four checks, not from any
//! library's output. They were computed check by check with plain big-integer
//! Edwards arithmetic (RFC 8032 §5.1 formulas, no crypto library), and agree
//! with the conditions the upstream README tabulates for each vector:
//!
//! | # | `A` | `R` | `S` | Cofactorless | First failing check |
//! |---|---|---|---|---|---|
//! | 0 | small order | small order | 0 | holds | 1 |
//! | 1 | small order | mixed order | < ℓ | holds | 1 |
//! | 2 | mixed order | small order | < ℓ | holds | 3 |
//! | 3 | mixed order | mixed order | < ℓ | holds | none: **accepted** |
//! | 4 | mixed order | mixed order | < ℓ | fails | 4 |
//! | 5 | mixed order | full order | < ℓ | fails | 4 |
//! | 6 | full order | full order | > ℓ | holds | 2 |
//! | 7 | full order | full order | ≫ ℓ | holds | 2 |
//! | 8 | mixed order | non-canonical, small order | < ℓ | fails | 3 |
//! | 9 | mixed order | non-canonical, small order | < ℓ | fails | 3 |
//! | 10 | non-canonical, small order | mixed order | < ℓ | fails | 1 |
//! | 11 | non-canonical, small order | mixed order | < ℓ | holds | 1 |
//!
//! Only vector 3 is accepted, as the r1–r9 reviewers found.

mod common;
mod support;

use deve_ledger::{
    Error, TAG_ENROL_SIG, decode_body, encode, encode_frame, key_is_valid, op_id, parse_frame,
    sign_op, verify_ed25519, verify_op, verify_request,
};
use deve_model::SignerKey;
use ed25519_dalek::Signer;
use support::{SMALL_ORDER, World, hex, key, seed, unhex, unhex_array};

const CASES_JSON: &str = include_str!("data/ed25519-speccheck/cases.json");

/// §A.5's verdict on one vector: the first check that fails, or `None`.
const EXPECTED_FIRST_FAILING_CHECK: [Option<u8>; 12] = [
    Some(1),
    Some(1),
    Some(3),
    None,
    Some(4),
    Some(4),
    Some(2),
    Some(2),
    Some(3),
    Some(3),
    Some(1),
    Some(1),
];

/// ℓ, the order of the prime-order subgroup, little-endian.
const ELL: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

/// A second valid signature of `t0`'s body by `D1`, made outside Rust with a
/// nonce other than RFC 8032's deterministic one (`r = SHA-512("second
/// nonce" ‖ TAG_OP_SIG ‖ body) mod ℓ`, then `S = r + k·a mod ℓ`). Any valid
/// signature other than the deterministic one serves; the test checks that
/// it verifies and differs.
const T0_SECOND_SIGNATURE: &str = "4f3d36be6b2c0dc3e24e197940ff5da16863e693db894da3ad4ef2cd8bb42818360347423d2854ca02efe1a074bbb62a16118f610bd8158a960a61314611fc01";

/// Little-endian 256-bit addition, the carry out discarded.
fn add_le(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut carry = 0u16;
    for i in 0..32 {
        let s = u16::from(a[i]) + u16::from(b[i]) + carry;
        out[i] = s as u8;
        carry = s >> 8;
    }
    out
}

fn with_r(signature: &[u8; 64], r: &[u8; 32]) -> [u8; 64] {
    let mut out = *signature;
    out[..32].copy_from_slice(r);
    out
}

fn with_s(signature: &[u8; 64], s: &[u8; 32]) -> [u8; 64] {
    let mut out = *signature;
    out[32..].copy_from_slice(s);
    out
}

#[test]
fn taming_the_many_eddsas() {
    let cases: serde_json::Value = serde_json::from_str(CASES_JSON).unwrap();
    let cases = cases.as_array().unwrap();
    assert_eq!(cases.len(), 12);
    let mut accepted = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let message = unhex(case["message"].as_str().unwrap());
        let key = SignerKey(unhex_array(case["pub_key"].as_str().unwrap()));
        let signature: [u8; 64] = unhex_array(case["signature"].as_str().unwrap());
        let got = verify_ed25519(&message, &key, &signature);
        let expected = EXPECTED_FIRST_FAILING_CHECK[i];
        assert_eq!(got.is_ok(), expected.is_none(), "vector {i}");
        // Check 1 is the key check of stage 3; the vectors it rejects are
        // exactly those whose key `key_is_valid` refuses.
        assert_eq!(
            key_is_valid(&key),
            expected != Some(1),
            "vector {i} check 1"
        );
        if got.is_ok() {
            accepted.push(i);
        } else {
            assert_eq!(got, Err(Error::BadSignature));
        }
    }
    assert_eq!(accepted, [3]);
}

#[test]
fn valid_signatures_verify() {
    let world = World::build();
    for id in ["g1", "c0", "t0", "k1", "e1", "uA", "v1", "AN3", "r3"] {
        let s = world.get(id);
        verify_op(&s.body, &s.op.signer, &s.signature).unwrap_or_else(|e| panic!("{id}: {e}"));
        // One flipped body bit, signature byte, or another key: refused.
        let mut body = s.body.clone();
        body[40] ^= 1;
        assert_eq!(
            verify_op(&body, &s.op.signer, &s.signature),
            Err(Error::BadSignature)
        );
        let mut sig = s.signature;
        sig[5] ^= 1;
        assert_eq!(
            verify_op(&s.body, &s.op.signer, &sig),
            Err(Error::BadSignature)
        );
        assert_eq!(
            verify_op(&s.body, &key("D2"), &s.signature),
            Err(Error::BadSignature)
        );
    }
}

/// `S + ℓ` names the same scalar but is not canonical: check 2.
#[test]
fn s_plus_ell_is_refused() {
    let t0 = World::build().get("t0").clone();
    let s: [u8; 32] = t0.signature[32..].try_into().unwrap();
    let s_plus_ell = add_le(&s, &ELL);
    assert_eq!(s_plus_ell[31] & 0xe0, 0, "S + ℓ < 2^253 fits the encoding");
    let sig = with_s(&t0.signature, &s_plus_ell);
    assert_eq!(
        verify_op(&t0.body, &t0.op.signer, &sig),
        Err(Error::BadSignature)
    );
    // `S = ℓ` exactly, and the largest 32-byte values.
    for s in [ELL, [0xff; 32]] {
        let sig = with_s(&t0.signature, &s);
        assert_eq!(
            verify_op(&t0.body, &t0.op.signer, &sig),
            Err(Error::BadSignature)
        );
    }
}

/// `R` of small order, for each of the eight small-order points: check 3.
#[test]
fn small_order_r_is_refused() {
    let t0 = World::build().get("t0").clone();
    for small in SMALL_ORDER {
        let sig = with_r(&t0.signature, &unhex_array(small));
        assert_eq!(
            verify_op(&t0.body, &t0.op.signer, &sig),
            Err(Error::BadSignature),
            "{small}"
        );
    }
}

/// A non-canonical `R`: the recomputed `R` is compared as canonical bytes
/// (check 4), so no non-canonical encoding is accepted. `y = p + 3`, which
/// decodes to a point not of small order; `y = p + 1`, the identity; and
/// `(0, −1)` with the sign bit set. Vectors 8 and 9 of the Taming set are
/// two more.
#[test]
fn noncanonical_r_is_refused() {
    let t0 = World::build().get("t0").clone();
    let mut y_p3 = [0xff; 32];
    y_p3[0] = 0xf0;
    y_p3[31] = 0x7f;
    let mut identity_p1 = [0xff; 32];
    identity_p1[0] = 0xee;
    identity_p1[31] = 0x7f;
    let mut minus_one_signed = [0xff; 32];
    minus_one_signed[0] = 0xec;
    for r in [y_p3, identity_p1, minus_one_signed] {
        let sig = with_r(&t0.signature, &r);
        assert_eq!(
            verify_op(&t0.body, &t0.op.signer, &sig),
            Err(Error::BadSignature),
            "{}",
            hex(&r)
        );
    }
}

/// A non-canonical key and a small-order key are refused at decode (stage
/// 3, `encoding_vectors.rs`) and by verification itself.
#[test]
fn bad_keys_are_refused_by_verification() {
    let t0 = World::build().get("t0").clone();
    let mut noncanonical = [0xff; 32];
    noncanonical[0] = 0xf0;
    noncanonical[31] = 0x7f;
    for k in [noncanonical, [0; 32], unhex_array(SMALL_ORDER[0])] {
        assert_eq!(
            verify_op(&t0.body, &SignerKey(k), &t0.signature),
            Err(Error::BadSignature)
        );
    }
}

/// A signature over the body without `TAG_OP_SIG`, or under another tag,
/// is refused.
#[test]
fn signature_without_the_op_tag_is_refused() {
    let t0 = World::build().get("t0").clone();
    let sk = ed25519_dalek::SigningKey::from_bytes(&seed("D1"));
    let untagged = sk.sign(&t0.body).to_bytes();
    assert_eq!(verify_ed25519(&t0.body, &t0.op.signer, &untagged), Ok(()));
    assert_eq!(
        verify_op(&t0.body, &t0.op.signer, &untagged),
        Err(Error::BadSignature)
    );
    let enrol_tagged = sk.sign(&[TAG_ENROL_SIG, &t0.body[..]].concat()).to_bytes();
    assert_eq!(
        verify_request(&t0.body, &t0.op.signer, &enrol_tagged),
        Ok(())
    );
    assert_eq!(
        verify_op(&t0.body, &t0.op.signer, &enrol_tagged),
        Err(Error::BadSignature)
    );
    assert_eq!(sign_op(&seed("D1"), &t0.body), t0.signature);
}

/// Two distinct valid signatures of one body give one `OpId`: the
/// signature is not hashed (§A.4). Which one a replica keeps is L3's.
#[test]
fn two_valid_signatures_one_op_id() {
    let t0 = World::build().get("t0").clone();
    let second: [u8; 64] = unhex_array(T0_SECOND_SIGNATURE);
    assert_ne!(second, t0.signature);
    verify_op(&t0.body, &t0.op.signer, &t0.signature).unwrap();
    verify_op(&t0.body, &t0.op.signer, &second).unwrap();
    let a = encode_frame(&t0.body, &t0.signature);
    let b = encode_frame(&t0.body, &second);
    assert_ne!(a, b);
    let (fa, fb) = (parse_frame(&a).unwrap(), parse_frame(&b).unwrap());
    assert_eq!(op_id(fa.body), op_id(fb.body));
    assert_eq!(decode_body(fa.body).unwrap().id, t0.id);
    assert_eq!(encode(&decode_body(fb.body).unwrap().op), t0.body);
}
