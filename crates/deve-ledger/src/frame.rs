//! Stages 1 and 2 of `docs/work/1b-b5.md` §A.7: the transport frame and
//! the rules prefix.
//!
//! A signed op is framed as `u32 body_len ‖ body ‖ signature`, the
//! signature being 64 bytes. The framing is not part of the `OpId` (§A.3).

use crate::crypto::SIGNATURE_LEN;
use crate::decode::{Decoded, decode_body, rules_prefix};
use crate::error::{Error, Malformed};
use crate::layout::RULES_V1;

/// A complete frame, split into its body and signature. Nothing about the
/// body is known yet beyond `body.len() >= 2`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame<'a> {
    /// The body: the bytes that are hashed and signed.
    pub body: &'a [u8],
    /// The 64-byte signature.
    pub signature: &'a [u8; SIGNATURE_LEN],
}

/// Stage 1: splits `frame` into its body and signature.
///
/// The frame must hold exactly `body_len + 64` bytes after its 4-byte
/// length, computed in 64-bit arithmetic so that a reader of any word size
/// gives the same answer (§A.3), and `body_len` must be at least 2, so that
/// stage 2 has a version to read.
///
/// # Errors
///
/// `Malformed{framing}` (copy-refused) for a frame that is shorter or
/// longer than its length says, or whose `body_len < 2`.
pub fn parse_frame(frame: &[u8]) -> Result<Frame<'_>, Error> {
    let (len, rest) = frame.split_first_chunk::<4>().ok_or(Malformed::Framing)?;
    let body_len = u32::from_be_bytes(*len);
    // `u64::from(u32::MAX) + 64` cannot overflow, and no slice length
    // exceeds `u64::MAX` on any supported target.
    let expected = u64::from(body_len) + SIGNATURE_LEN as u64;
    let actual = u64::try_from(rest.len()).unwrap_or(u64::MAX);
    if actual != expected || body_len < 2 {
        return Err(Malformed::Framing.into());
    }
    let (body, signature) = rest
        .split_last_chunk::<SIGNATURE_LEN>()
        .ok_or(Malformed::Framing)?;
    Ok(Frame { body, signature })
}

/// The frame of a signed op: `u32 body_len ‖ body ‖ signature`.
///
/// # Panics
///
/// If `body` is longer than `u32::MAX` bytes.
pub fn encode_frame(body: &[u8], signature: &[u8; SIGNATURE_LEN]) -> Vec<u8> {
    frame_reusing(body, signature, Vec::new())
}

pub(crate) fn frame_reusing(body: &[u8], signature: &[u8; SIGNATURE_LEN], buf: Vec<u8>) -> Vec<u8> {
    let len = u32::try_from(body.len()).expect("a body over u32::MAX bytes cannot be framed");
    let mut frame = crate::wire::Writer::reuse(buf, 4 + body.len() + SIGNATURE_LEN);
    frame.u32(len);
    frame.bytes(body);
    frame.bytes(signature);
    frame.finish()
}

/// Stage 2: the body's rules version, checked against the versions this
/// replica supports. A supported version dispatches the rest of the body to
/// that version's decoder; for rules 1 that is
/// [`decode_body`](crate::decode_body).
///
/// # Errors
///
/// - `Malformed{rules}` (rejected, not recorded) for version 0, whatever
///   `supported` holds, or for a body shorter than 2 bytes;
/// - `UnsupportedRules` (copy-refused) for any other version not in
///   `supported`. The rest of the body is not read.
pub fn rules_version(body: &[u8], supported: &[u16]) -> Result<u16, Error> {
    let version = rules_prefix(body)?;
    if supported.contains(&version) {
        Ok(version)
    } else {
        Err(Error::UnsupportedRules(version))
    }
}

/// Stages 1–3 on a replica that supports rules 1 only: [`parse_frame`],
/// [`rules_version`] with `{1}`, then [`decode_body`]. Returns the decoded
/// op and the frame's signature, which stage 6 verifies.
///
/// # Errors
///
/// The first failing check of stages 1–3.
pub fn decode_frame(frame: &[u8]) -> Result<(Decoded, &[u8; SIGNATURE_LEN]), Error> {
    let Frame { body, signature } = parse_frame(frame)?;
    rules_version(body, &[RULES_V1])?;
    Ok((decode_body(body)?, signature))
}
