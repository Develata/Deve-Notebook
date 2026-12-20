//! The bytes and identity transferred to the host at finish.
use crate::server::admission::Charge;
use deve_model::{
    SignerKey,
    wire::{Digest, RequestId},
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
