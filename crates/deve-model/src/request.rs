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

fn check_lengths(
    count: usize,
    lengths: impl IntoIterator<Item = usize>,
) -> Result<(), RequestError> {
    if count == 0 {
        return Err(RequestError::Empty);
    }
    u32::try_from(count).map_err(|_| RequestError::Length)?;
    for len in lengths {
        u32::try_from(len).map_err(|_| RequestError::Length)?;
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
        check_lengths(frames.len(), frames.iter().map(|frame| frame.len()))?;
        Ok(Self {
            repo,
            form: RequestForm::SignedEntry(SignedEntry(frames)),
        })
    }

    /// Stream canonical bytes, without a domain tag.
    pub fn emit(&self, mut sink: impl FnMut(&[u8])) {
        sink(&REQUEST_VERSION.to_be_bytes());
        sink(&self.repo.0);
        match &self.form {
            RequestForm::Command(command) => {
                sink(&[COMMAND_FORM]);
                command.emit(sink);
            }
            RequestForm::SignedEntry(SignedEntry(frames)) => {
                sink(&[SIGNED_ENTRY_FORM]);
                sink(&(frames.len() as u32).to_be_bytes());
                for frame in *frames {
                    sink(&(frame.len() as u32).to_be_bytes());
                    sink(frame);
                }
            }
        }
    }

    /// Collect exactly the untagged request.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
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
        let mut hash = Sha256::new();
        hash.update(TAG_REQUEST_DIGEST);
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

    #[test]
    fn lengths_and_duplicate_occurrences() {
        assert!(matches!(
            RequestV1::signed_entry(RepoId([0; 32]), &[]),
            Err(RequestError::Empty)
        ));
        if let Ok(too_large) = usize::try_from(u64::from(u32::MAX) + 1) {
            assert_eq!(check_lengths(1, [too_large]), Err(RequestError::Length));
            assert_eq!(check_lengths(too_large, []), Err(RequestError::Length));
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
}
