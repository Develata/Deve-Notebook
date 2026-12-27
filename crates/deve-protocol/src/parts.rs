//! The bytes and identity transferred to the host at finish.
use crate::{limits::REQUEST_BYTES, server::admission::Charge};
use deve_model::{
    Frontier, OpId, SignerKey,
    request::{RequestForm, RequestV1, record_checksum},
    wire::*,
};

/// Immutable description carried through settlement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    /// The durable wrapper of a write.
    Write {
        /// Session key at begin.
        creating_key: SignerKey,
        /// Durable request identifier.
        request_id: RequestId,
        /// Claimed digest.
        digest: Digest,
    },
    /// Claimed digest of a Frontier.
    Frontier(Digest),
}

// Common staging arithmetic. No part refreshes the assembly deadline.
pub(crate) fn deadline(now: u64, ms: u32) -> u64 {
    now.saturating_add(ms.into())
}
pub(crate) fn place(index: usize, width: usize, len: usize) -> std::ops::Range<usize> {
    let start = index * width;
    start..(start + width).min(len)
}
pub(crate) fn count(size: u64, width: u32) -> u64 {
    size.div_ceil(width.into())
}

/// The payload and its charge cannot be moved apart. Drop after settlement.
pub struct Payload {
    pub(crate) identity: Identity,
    pub(crate) bytes: Vec<u8>,
    pub(crate) _charge: Charge,
}
impl Payload {
    /// Kind and declared identity.
    pub fn identity(&self) -> Identity {
        self.identity
    }
    /// Canonical bytes claimed by the client, still unchecked.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

pub(crate) fn frontier_bytes<'a>(count: u32, ids: impl Iterator<Item = &'a OpId>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(4 + 32 * count as usize);
    bytes.extend(count.to_be_bytes());
    for id in ids {
        bytes.extend(id.0);
    }
    bytes
}

/// Canonical client payload. Keep the command kind through write.finish
/// because it determines whether a committed receipt needs a next base.
pub struct UploadPlan {
    pub(crate) identity: Identity,
    pub(crate) bytes: Vec<u8>,
    pub(crate) method: Method,
}
impl UploadPlan {
    /// The identity checked on every turn, including a resumed upload.
    pub fn identity(&self) -> Identity {
        self.identity
    }

    /// The exact bytes to retain through settlement and record on refusal.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Prepare a multipart command or signed entry with its S2 digest.
    pub fn write(
        creating_key: SignerKey,
        request_id: RequestId,
        request: &RequestV1<'_>,
    ) -> Option<Self> {
        if request.encoded_len() > u64::from(REQUEST_BYTES) {
            return None;
        }
        let method = match &request.form {
            RequestForm::Command(c) => Method::Command(c.command().command_method()),
            RequestForm::SignedEntry(_) => Method::EntrySubmit,
        };
        Some(Self {
            identity: Identity::Write {
                creating_key,
                request_id,
                digest: request.digest(),
            },
            bytes: request.encode(),
            method,
        })
    }
    /// Serialize sorted heads with a big-endian count. The model's
    /// record_checksum is the same untagged SHA-256 over the supplied bytes.
    pub fn frontier(heads: &Frontier) -> Option<Self> {
        if heads.len() > (REQUEST_BYTES as usize - 4) / 32 {
            return None;
        }
        let bytes = frontier_bytes(heads.len() as u32, heads.iter());
        Some(Self {
            identity: Identity::Frontier(record_checksum(&bytes)),
            bytes,
            method: Method::FrontierFinish,
        })
    }
    pub(crate) fn begin(&self, part_count: u32) -> Call<'static> {
        let total_bytes = self.bytes.len() as u64;
        match self.identity {
            Identity::Write {
                creating_key,
                request_id,
                digest,
            } => Call::WriteBegin(WriteBegin {
                creating_key,
                request_id,
                digest,
                total_bytes,
                part_count,
            }),
            Identity::Frontier(digest) => Call::FrontierBegin(FrontierBegin {
                digest,
                total_bytes,
                part_count,
            }),
        }
    }
    pub(crate) fn part<'a>(&self, upload_id: u32, index: u32, data: PartData<'a>) -> Call<'a> {
        match self.identity {
            Identity::Write {
                creating_key,
                request_id,
                digest,
            } => Call::WritePart(WritePart {
                creating_key,
                request_id,
                digest,
                upload_id,
                index,
                data,
            }),
            Identity::Frontier(_) => Call::FrontierPart(FrontierPart {
                upload_id,
                index,
                data,
            }),
        }
    }
    pub(crate) fn finish(&self, upload_id: u32) -> Call<'static> {
        match self.identity {
            Identity::Write {
                creating_key,
                request_id,
                digest,
            } => Call::WriteFinish(WriteFinish {
                creating_key,
                request_id,
                digest,
                upload_id,
            }),
            Identity::Frontier(_) => Call::FrontierFinish(FrontierFinish { upload_id }),
        }
    }
}
