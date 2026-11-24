//! The enrolment request (`docs/work/1b-b5.md` §B.5), outside the DAG.
//!
//! A device asks to be enrolled with a request it signs under
//! `TAG_ENROL_SIG`. The approving host checks it and has the root sign a
//! grant whose `enrolment` field is the request's digest. Peers check only
//! the grant. This module fixes the request's bytes, digest and signature;
//! the approval procedure is ADR 0024 r5's.

use crate::check::{check_caps, check_scope};
use crate::decode::{parse_key, parse_scope};
use crate::encode::scope;
use crate::error::{Error, Malformed};
use crate::hash::{TAG_ENROL_DIGEST, sha256};
use crate::layout::MAX_LABEL_LEN;
use crate::wire::{Reader, Writer};
use deve_model::{Caps, ProposalScope, RepoId, SignerKey};

/// The only request version, and the request's first two bytes.
pub const REQUEST_VERSION: u16 = 1;

/// The largest request, in bytes (G9: 64 KiB).
pub const MAX_REQUEST_LEN: usize = 64 * 1024;

/// The largest `server` string, in bytes.
pub const MAX_SERVER_LEN: usize = 255;

/// The largest `account` string, in bytes.
pub const MAX_ACCOUNT_LEN: usize = 255;

/// An enrolment request (§B.5). Its version is always
/// [`REQUEST_VERSION`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EnrolmentRequest {
    /// The repository the device asks to join.
    pub repo: RepoId,
    /// The server origin as the device presents it. Opaque here: it enters
    /// the request bytes and the digest, and peers never parse it.
    pub server: String,
    /// The account the device enrols under.
    pub account: String,
    /// The device's key, the future grantee.
    pub device_key: SignerKey,
    /// The scope and capabilities asked for.
    pub requested: RequestedScope,
    /// The one-time challenge issued by the enrolment service.
    pub challenge: [u8; 32],
    /// The device's display name.
    pub label: String,
}

/// The `requested` field: `main`, `proposals` and `caps`, encoded and
/// checked as in a grant (§B.4).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RequestedScope {
    /// Whether the main line is asked for.
    pub main: bool,
    /// Which proposal branches are asked for.
    pub proposals: ProposalScope,
    /// The capabilities asked for.
    pub caps: Caps,
}

/// The canonical bytes of `request`, which are signed and digested.
///
/// Like [`encode`](crate::encode), it is faithful, not validating.
///
/// # Panics
///
/// If a string or list is longer than `u32::MAX`.
pub fn encode_request(request: &EnrolmentRequest) -> Vec<u8> {
    let mut w = Writer::with_capacity(160);
    w.u16(REQUEST_VERSION);
    w.bytes(&request.repo.0);
    w.str(&request.server);
    w.str(&request.account);
    w.bytes(&request.device_key.0);
    let RequestedScope {
        main,
        proposals,
        caps,
    } = &request.requested;
    scope(&mut w, *main, proposals, *caps);
    w.bytes(&request.challenge);
    w.str(&request.label);
    w.finish()
}

/// Decodes and checks a request, in this order: the version prefix
/// (`Malformed{version}` unless 1), the size bound (`Malformed{size}` over
/// 64 KiB), every field in byte order with §A.1's obligations (the device
/// key under §A.5 check 1), no leftover bytes (`Malformed{trailing}`), then
/// the grant's scope and caps predicates (`Malformed{scope}`,
/// `Malformed{caps}`).
///
/// The version is read before the size, as an op's rules version is, so a
/// later version may set its own bound.
///
/// **Postcondition:** on `Ok(r)`, `encode_request(&r) == bytes`.
///
/// # Errors
///
/// The first failing check, in the order above.
pub fn decode_request(bytes: &[u8]) -> Result<EnrolmentRequest, Error> {
    let mut r = Reader::new(bytes);
    if r.u16(Malformed::Version)? != REQUEST_VERSION {
        return Err(Malformed::Version.into());
    }
    if bytes.len() > MAX_REQUEST_LEN {
        return Err(Malformed::Size.into());
    }
    let repo = RepoId(r.array(Malformed::Repo)?);
    let server = r.str(MAX_SERVER_LEN, Malformed::Server)?;
    let account = r.str(MAX_ACCOUNT_LEN, Malformed::Account)?;
    let device_key = parse_key(&mut r, Malformed::DeviceKey)?;
    let (main, proposals, caps) = parse_scope(&mut r)?;
    let challenge = r.array(Malformed::Challenge)?;
    let label = r.str(MAX_LABEL_LEN, Malformed::Label)?;
    r.finish()?;
    check_scope(main, &proposals)?;
    check_caps(caps)?;
    Ok(EnrolmentRequest {
        repo,
        server,
        account,
        device_key,
        requested: RequestedScope {
            main,
            proposals,
            caps,
        },
        challenge,
        label,
    })
}

/// The request digest, `SHA-256(TAG_ENROL_DIGEST ‖ request)`. It excludes
/// the signature, as the `OpId` does. A grant answering the request carries
/// it in `enrolment`.
pub fn request_digest(request: &[u8]) -> [u8; 32] {
    sha256(&[TAG_ENROL_DIGEST, request])
}
