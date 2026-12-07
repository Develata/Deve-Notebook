//! Independent paper-card re-entry (P4b).
use crate::{
    paper_card::{CardError, PaperCard},
    root_payload::PayloadError,
};
use deve_ledger::Descriptor;
use deve_model::RepoId;
use zeroize::Zeroizing;

/// A separately transcribed card, including its printed public fields.
pub struct CardInput {
    /// Transcribed version.
    pub version: u16,
    /// Independently re-entered words.
    pub words: Zeroizing<String>,
    /// Transcribed nonce.
    pub nonce: String,
    /// Transcribed printed repository ID.
    pub repo: String,
}

/// Evidence of this successful in-memory re-entry, bound to the checked identity.
#[derive(Debug)]
pub struct Verified(pub(crate) RepoId);

/// The card failed a field, the trusted pin or the descriptor.
#[derive(Debug, thiserror::Error)]
pub enum DrillError {
    /// A card field or its internal binding failed.
    #[error(transparent)]
    Card(#[from] CardError),
    /// The recovered root did not match the independent pin.
    #[error(transparent)]
    Pin(#[from] PayloadError),
    /// The descriptor disagrees with the re-entered card.
    #[error("IdentityConflict")]
    IdentityConflict,
}

/// Validate a full independent transcription before issuing a one-use result.
pub fn drill(
    input: CardInput,
    pin: RepoId,
    descriptor: Descriptor,
) -> Result<Verified, DrillError> {
    let payload = PaperCard {
        version: input.version,
        words: input.words,
        nonce: input.nonce,
        repo: input.repo,
    }
    .decode()?;
    payload.verify_pin(pin)?;
    if payload.public_key() != descriptor.root_key || payload.nonce() != descriptor.nonce {
        return Err(DrillError::IdentityConflict);
    }
    Ok(Verified(pin))
}
