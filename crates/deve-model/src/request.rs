//! S2 §1.4 canonical requests, shared by native and wasm clients.

use crate::RepoId;
use sha2::{Digest, Sha256};
use std::fmt;

pub(crate) mod bounds;
mod command;
pub use bounds::{FieldError, MAX_ANCHOR_MESSAGE_LEN, MAX_ANCHOR_NAME_LEN, MAX_NAME_LEN};
pub use command::{Command, CommandBase, CommandMethod, CommandV1, DecodeError, EditInput, Splice};
pub(crate) use command::{METHOD_VERSION, Reader};

const REQUEST_VERSION: u16 = 1;
pub(crate) const COMMAND_FORM: u8 = 0x01;
pub(crate) const SIGNED_ENTRY_FORM: u8 = 0x02;

/// Domain of the SHA-256 request digest, including its terminator.
pub const TAG_REQUEST_DIGEST: &[u8] = b"deve-notebook.request-digest\0";

fn request_hasher() -> Sha256 {
    Sha256::new().chain_update(TAG_REQUEST_DIGEST)
}

/// The request digest of already canonical (untagged) request bytes.
pub fn request_digest(encoded: &[u8]) -> [u8; 32] {
    request_hasher().chain_update(encoded).finalize().into()
}

/// Structural errors constructing a request.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum RequestError {
    /// A signed entry needs at least one occurrence.
    Empty,
    /// A count or length exceeded u32.
    Length,
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "empty signed entry",
            Self::Length => "request length exceeds u32",
        })
    }
}
impl std::error::Error for RequestError {}

/// A validated form of a v1 request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestForm<'a> {
    /// A durable method from the v1 command catalog.
    Command(CommandV1<'a>),
    /// Ordered, unmodified, complete frame occurrences.
    SignedEntry(SignedEntry<'a>),
}

/// Checked frame lengths borrow the original list and frame bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignedEntry<'a>(&'a [&'a [u8]]);

/// The fields covered by the digest. Request ID and creating key are external.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestV1<'a> {
    /// The expected repository.
    pub repo: RepoId,
    /// The request's wire form.
    pub form: RequestForm<'a>,
}

fn emit_header(repo: RepoId, form: u8, mut sink: impl FnMut(&[u8])) {
    sink(&REQUEST_VERSION.to_be_bytes());
    sink(&repo.0);
    sink(&[form]);
}

fn length_prefix(len: usize) -> Result<[u8; 4], RequestError> {
    u32::try_from(len)
        .map(u32::to_be_bytes)
        .map_err(|_| RequestError::Length)
}

fn emit_signed_entry<'a>(
    repo: RepoId,
    frames: impl ExactSizeIterator<Item = &'a [u8]>,
    mut sink: impl FnMut(&[u8]),
) -> Result<(), RequestError> {
    let count = frames.len();
    if count == 0 {
        return Err(RequestError::Empty);
    }
    emit_header(repo, SIGNED_ENTRY_FORM, &mut sink);
    sink(&length_prefix(count)?);
    for frame in frames {
        sink(&length_prefix(frame.len())?);
        sink(frame);
    }
    Ok(())
}

impl<'a> RequestV1<'a> {
    /// Build a command request whose lengths fit the canonical encoding.
    pub fn command(
        repo: RepoId,
        author: crate::ActorId,
        command: Command<'a>,
    ) -> Result<Self, RequestError> {
        Ok(Self {
            repo,
            form: RequestForm::Command(CommandV1::new(author, command)?),
        })
    }

    /// Decode a complete canonical command request, borrowing UTF-8 from `bytes`.
    pub fn decode_command(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        let (repo, command) = CommandV1::decode(bytes)?;
        Ok(Self {
            repo,
            form: RequestForm::Command(command),
        })
    }

    /// Borrow the occurrences without interpreting or deduplicating their frames.
    pub fn signed_entry(repo: RepoId, frames: &'a [&'a [u8]]) -> Result<Self, RequestError> {
        emit_signed_entry(repo, frames.iter().copied(), |_| {})?;
        Ok(Self {
            repo,
            form: RequestForm::SignedEntry(SignedEntry(frames)),
        })
    }

    /// Encode ordered occurrences without collecting frame references. A clone
    /// must replay the same frames for the validation and sizing pass.
    pub fn encode_signed_entry(
        repo: RepoId,
        frames: impl ExactSizeIterator<Item = &'a [u8]> + Clone,
    ) -> Result<Vec<u8>, RequestError> {
        let mut len = 0usize;
        emit_signed_entry(repo, frames.clone(), |part| {
            len = len.saturating_add(part.len())
        })?;
        // Repeated slices can exceed the platform's Vec limit even with u32 fields.
        if len > isize::MAX as usize {
            return Err(RequestError::Length);
        }
        let mut bytes = Vec::with_capacity(len);
        emit_signed_entry(repo, frames, |part| bytes.extend_from_slice(part))?;
        Ok(bytes)
    }

    /// Stream canonical bytes, without a domain tag.
    pub fn emit(&self, mut sink: impl FnMut(&[u8])) {
        match &self.form {
            RequestForm::Command(command) => {
                emit_header(self.repo, COMMAND_FORM, &mut sink);
                command.emit(sink);
            }
            RequestForm::SignedEntry(SignedEntry(frames)) => {
                emit_signed_entry(self.repo, frames.iter().copied(), sink)
                    .expect("validated signed entry");
            }
        }
    }

    /// Collect exactly the untagged request.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes =
            Vec::with_capacity(self.encoded_len().try_into().expect("request fits usize"));
        self.emit(|part| bytes.extend_from_slice(part));
        bytes
    }

    /// Length of the untagged request in bytes.
    pub fn encoded_len(&self) -> u64 {
        let mut n = 0;
        self.emit(|part| n += part.len() as u64);
        n
    }

    /// Hash the domain followed by the same slices as encode.
    pub fn digest(&self) -> [u8; 32] {
        let mut hash = request_hasher();
        self.emit(|part| hash.update(part));
        hash.finalize().into()
    }
}

/// Untagged checksum over the public fields preceding an init record's checksum.
pub fn record_checksum(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use data_encoding::HEXLOWER;
    use serde_json::Value;
    use std::collections::HashSet;

    #[test]
    fn lengths_and_duplicate_occurrences() {
        assert!(matches!(
            RequestV1::signed_entry(RepoId([0; 32]), &[]),
            Err(RequestError::Empty)
        ));
        assert_eq!(
            RequestV1::encode_signed_entry(RepoId([0; 32]), std::iter::empty()),
            Err(RequestError::Empty)
        );
        if let Ok(too_large) = usize::try_from(u64::from(u32::MAX) + 1) {
            // Exercise the frame length check without allocating a 4 GiB slice.
            assert_eq!(length_prefix(too_large), Err(RequestError::Length));
            assert_eq!(
                RequestV1::encode_signed_entry(
                    RepoId([0; 32]),
                    std::iter::repeat_n(&[][..], too_large)
                ),
                Err(RequestError::Length)
            );
        }
        let request = RequestV1::signed_entry(RepoId([7; 32]), &[b"bad", b"", b"bad"]).unwrap();
        let bytes = request.encode();
        assert_eq!(bytes.len() as u64, request.encoded_len());
        assert_eq!(
            &bytes[35..],
            b"\x00\x00\x00\x03\x00\x00\x00\x03bad\x00\x00\x00\x00\x00\x00\x00\x03bad"
        );
        assert_eq!(
            request.digest(),
            record_checksum(&[TAG_REQUEST_DIGEST, &bytes].concat())
        );
    }

    fn check_entry(repo: RepoId, frames: &[&[u8]]) -> Vec<u8> {
        let request = RequestV1::signed_entry(repo, frames).unwrap();
        let original = request.encode();
        let bytes = RequestV1::encode_signed_entry(repo, frames.iter().copied()).unwrap();
        assert_eq!(original.len(), original.capacity());
        assert_eq!(bytes.len(), bytes.capacity());
        assert_eq!(bytes, original);
        assert_eq!(request_digest(&bytes), request.digest());
        bytes
    }

    #[test]
    fn iterator_preserves_occurrences() {
        let repo = RepoId([7; 32]);
        let frames: [&[u8]; 4] = [b"abc", b"", b"abc", b"\x00\xff"];
        check_entry(repo, &frames[..1]);
        check_entry(repo, &frames[..3]);
        check_entry(repo, &frames.repeat(250));
        check_entry(repo, &vec![&[][..]; 699_050]);
    }

    fn request_bytes(vector: &Value) -> Vec<u8> {
        HEXLOWER
            .decode(vector["request"].as_str().unwrap().as_bytes())
            .unwrap()
    }

    fn assert_digest(vector: &Value, request: &RequestV1<'_>) {
        let digest = request.digest();
        assert_eq!(request_digest(&request.encode()), digest);
        assert_eq!(HEXLOWER.encode(&digest), vector["digest"]);
    }

    #[test]
    fn s2_signed_entries() {
        let s2: Value = serde_json::from_str(include_str!(
            "../../../docs/research/2026-12-02-s2-vectors/vectors.json"
        ))
        .unwrap();
        let entries = s2["signed_entries"].as_object().unwrap();
        assert_eq!(entries.len(), 4);
        for vector in entries.values() {
            let raw = request_bytes(vector);
            let mut frames = Vec::new();
            let request = crate::wire::decode_assembled(&raw, false, &mut frames).unwrap();
            assert_digest(vector, &request);
            let repo = request.repo;
            assert_eq!(check_entry(repo, &frames), raw);
        }
    }

    #[test]
    fn p5_command_capacity() {
        let p5: Value = serde_json::from_str(include_str!(
            "../../../docs/research/2026-12-15-p5-vectors/vectors.json"
        ))
        .unwrap();
        let mut methods = HashSet::new();
        for vector in p5["commands"].as_object().unwrap().values() {
            let raw = request_bytes(vector);
            let request = RequestV1::decode_command(&raw).unwrap();
            assert_digest(vector, &request);
            let RequestForm::Command(command) = &request.form else {
                unreachable!()
            };
            methods.insert(command.command().command_method());
            let bytes = request.encode();
            assert_eq!(bytes.len(), bytes.capacity());
            assert_eq!(bytes, raw);
        }
        assert_eq!(methods.len(), 12);
    }
}
