//! Paper recovery-card fields (P4 §A.5).

use bip39::{Language, Mnemonic};
use deve_model::RepoId;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::root_payload::RootPayload;

const VERSION: u16 = 1;
const WORD_COUNT: usize = 24;

/// A paper card's fields. The words contain the private seed.
pub struct PaperCard {
    /// The card format version, currently 1.
    pub version: u16,
    /// The BIP-39 English words, separated by spaces when encoded.
    pub words: Zeroizing<String>,
    /// The descriptor nonce in lowercase hexadecimal.
    pub nonce: String,
    /// The repository ID in lowercase hexadecimal.
    pub repo: String,
}

/// Failure validating the fields of a paper card.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CardError {
    /// The card's format version is unsupported.
    #[error("unsupported paper card version {0}")]
    Version(u16),
    /// There were fewer or more than 24 words.
    #[error("the paper card must contain 24 words")]
    WordCount,
    /// A word was outside the BIP-39 English list.
    #[error("an unknown word appears on the paper card")]
    UnknownWord,
    /// The BIP-39 checksum did not match the entropy.
    #[error("incorrect BIP-39 checksum")]
    Checksum,
    /// The nonce field was not 32 lowercase hex digits.
    #[error("invalid paper card nonce")]
    Nonce,
    /// The repository field was not 64 lowercase hex digits.
    #[error("invalid paper card repository ID")]
    Repo,
    /// The repository ID did not match the derived key and nonce.
    #[error("paper card repository ID does not recompute")]
    RepoMismatch,
}

impl PaperCard {
    /// Encode the seed as raw BIP-39 entropy and the public fields as hex.
    pub fn encode(payload: &RootPayload) -> Self {
        use std::fmt::Write;

        let mnemonic =
            Mnemonic::from_entropy_in(Language::English, payload.seed()).expect("32-byte entropy");
        // The longest English words are eight bytes. Reserve once so earlier
        // copies of the phrase cannot be left in freed allocations.
        let mut words = Zeroizing::new(String::with_capacity(WORD_COUNT * 9 - 1));
        write!(&mut *words, "{mnemonic}").expect("writing into a string");
        Self {
            version: VERSION,
            words,
            nonce: encode_hex(&payload.nonce()),
            repo: encode_hex(&payload.repo_id().0),
        }
    }

    /// Check the checksum and repository binding and recover the root payload.
    /// The caller must still check the separately trusted repository pin.
    pub fn decode(&self) -> Result<RootPayload, CardError> {
        if self.version != VERSION {
            return Err(CardError::Version(self.version));
        }
        if self.words.split_whitespace().take(WORD_COUNT + 1).count() != WORD_COUNT {
            return Err(CardError::WordCount);
        }
        let mnemonic =
            Mnemonic::parse_in_normalized(Language::English, &self.words).map_err(|error| {
                match error {
                    bip39::Error::InvalidChecksum => CardError::Checksum,
                    _ => CardError::UnknownWord,
                }
            })?;
        // The English mnemonic has exactly 24 words, so the entropy is 32 bytes.
        let entropy = Zeroizing::new(mnemonic.to_entropy_array().0);
        let seed = entropy.first_chunk::<32>().unwrap();
        let nonce = hex(&self.nonce).ok_or(CardError::Nonce)?;
        let repo = RepoId(hex(&self.repo).ok_or(CardError::Repo)?);
        let payload = RootPayload::from_seed(seed, nonce);
        if repo != payload.repo_id() {
            return Err(CardError::RepoMismatch);
        }
        Ok(payload)
    }

    /// Recover the root identified by the trusted pin and publish its
    /// encrypted file. An existing file must open to the same root identity
    /// with this passphrase and the supplied unlock options. Restore leaves
    /// pre-existing temporary files in place.
    #[cfg(unix)]
    pub fn restore(
        &self,
        pinned: RepoId,
        path: &std::path::Path,
        passphrase: crate::root_file::Passphrase,
        options: crate::root_file::UnlockOptions,
    ) -> Result<(), RestoreError> {
        let payload = self.decode()?;
        payload.verify_pin(pinned)?;
        crate::root_file::restore_payload(path, &payload, passphrase, options)?;
        Ok(())
    }
}

/// Failure restoring a root file from a paper card.
#[cfg(unix)]
#[derive(Debug, Error)]
pub enum RestoreError {
    /// The supplied card fields were invalid.
    #[error(transparent)]
    Card(#[from] CardError),
    /// The card's repository did not match the trusted pin.
    #[error(transparent)]
    Payload(#[from] crate::root_payload::PayloadError),
    /// The encrypted root file could not be published.
    #[error(transparent)]
    File(#[from] crate::root_file::RootFileError),
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(2 * bytes.len());
    for &byte in bytes {
        result.push(char::from(DIGITS[usize::from(byte >> 4)]));
        result.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    result
}

fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N {
        return None;
    }
    let mut decoded = [0; N];
    for (out, pair) in decoded.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        *out = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(decoded)
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}
