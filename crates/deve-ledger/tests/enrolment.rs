//! The enrolment request of `docs/work/1b-b5.md` §B.5: its 64 KiB bound,
//! the version prefix, the device key under §A.5 check 1, and the grant's
//! scope and caps predicates, reused. G-1's bytes, digest and signature are
//! in `vectors.rs`.

mod common;
mod support;

use deve_ledger::{
    Error, MAX_REQUEST_LEN, Malformed, decode_request, encode_request, request_digest,
    sign_request, verify_request,
};
use deve_model::{BranchId, Caps, ProposalScope, SignerKey};
use support::{SMALL_ORDER, g1_request, key, seed, unhex_array};

fn malformed<T>(detail: Malformed) -> Result<T, Error> {
    Err(Error::Malformed(detail))
}

/// A request whose proposal list has `branches` entries and whose label has
/// `label` bytes. With empty `server` and `account` its length is
/// `118 + label + 16 × branches`.
fn sized(branches: u64, label: usize) -> deve_ledger::EnrolmentRequest {
    let mut r = g1_request();
    r.server.clear();
    r.account.clear();
    r.label = "l".repeat(label);
    r.requested.proposals = ProposalScope::List(
        (1..=branches)
            .map(|i| {
                let mut b = [0u8; 16];
                b[8..].copy_from_slice(&i.to_be_bytes());
                BranchId(b)
            })
            .collect(),
    );
    r
}

#[test]
fn size_bound_is_64_kib() {
    let at_bound = sized(4088, 10);
    let bytes = encode_request(&at_bound);
    assert_eq!(bytes.len(), MAX_REQUEST_LEN);
    assert_eq!(decode_request(&bytes), Ok(at_bound));
    let over = encode_request(&sized(4088, 11));
    assert_eq!(over.len(), MAX_REQUEST_LEN + 1);
    assert_eq!(decode_request(&over), malformed(Malformed::Size));
}

#[test]
fn version_prefix() {
    let mut bytes = encode_request(&g1_request());
    for v in [0u16, 2, 0xffff] {
        bytes[..2].copy_from_slice(&v.to_be_bytes());
        assert_eq!(decode_request(&bytes), malformed(Malformed::Version), "{v}");
    }
    assert_eq!(decode_request(&[0]), malformed(Malformed::Version));
    assert_eq!(decode_request(&[]), malformed(Malformed::Version));
    // The version is read before the size.
    let mut big = encode_request(&sized(4088, 11));
    big[..2].copy_from_slice(&2u16.to_be_bytes());
    assert_eq!(decode_request(&big), malformed(Malformed::Version));
}

#[test]
fn fields_and_predicates() {
    // Trailing bytes.
    let mut bytes = encode_request(&g1_request());
    bytes.push(0);
    assert_eq!(decode_request(&bytes), malformed(Malformed::Trailing));
    // String bounds.
    let mut r = g1_request();
    r.server = "s".repeat(256);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Server)
    );
    r.server = "s".repeat(255);
    assert!(decode_request(&encode_request(&r)).is_ok());
    let mut r = g1_request();
    r.account = "a".repeat(256);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Account)
    );
    let mut r = g1_request();
    r.label = "l".repeat(129);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Label)
    );
    // The device key under check 1.
    for small in SMALL_ORDER {
        let mut r = g1_request();
        r.device_key = SignerKey(unhex_array(small));
        assert_eq!(
            decode_request(&encode_request(&r)),
            malformed(Malformed::DeviceKey)
        );
    }
    // The grant's scope and caps predicates, in field order.
    let mut r = g1_request();
    r.requested.main = false;
    r.requested.caps = Caps(0);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Scope)
    );
    let mut r = g1_request();
    r.requested.proposals = ProposalScope::List(vec![BranchId::MAIN]);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Scope)
    );
    let mut r = g1_request();
    r.requested.caps = Caps(Caps::TEXT | Caps::UNDO_ANY);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Caps)
    );
    let mut r = g1_request();
    r.requested.caps = Caps(0x0020);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Caps)
    );
    // A proposal list out of order is a decode error.
    let (b, c) = (BranchId([0x42; 16]), BranchId([0x43; 16]));
    let mut r = g1_request();
    r.requested.proposals = ProposalScope::List(vec![c, b]);
    assert_eq!(
        decode_request(&encode_request(&r)),
        malformed(Malformed::Proposals)
    );
}

/// The digest and the signature cover every request byte, and exclude the
/// signature (§B.5).
#[test]
fn digest_and_signature_cover_the_bytes() {
    let bytes = encode_request(&g1_request());
    let signature = sign_request(&seed("D2"), &bytes);
    verify_request(&bytes, &key("D2"), &signature).unwrap();
    assert_eq!(
        verify_request(&bytes, &key("D1"), &signature),
        Err(Error::BadSignature)
    );
    let mut other = g1_request();
    other.challenge = [0x08; 32];
    let other = encode_request(&other);
    assert_ne!(request_digest(&other), request_digest(&bytes));
    assert_eq!(
        verify_request(&other, &key("D2"), &signature),
        Err(Error::BadSignature)
    );
}
