//! The draft v1 root payload and its repository binding (P4 §A.4).

use deve_ledger::{public_key, repo_id};
use deve_model::{RepoId, SignerKey};
use thiserror::Error;
use zeroize::Zeroizing;

const MAGIC: &[u8; 23] = b"deve-notebook.root-key\0";
const VERSION: u16 = 1;
const LEN: usize = 105;

/// The root seed and descriptor nonce, bound to the derived repository ID.
pub struct RootPayload {
    seed: Zeroizing<[u8; 32]>,
    nonce: [u8; 16],
    public_key: SignerKey,
    repo: RepoId,
}

/// Failure to decode or bind a root payload.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PayloadError {
    /// The plaintext did not have the exact v1 size.
    #[error("incorrect root payload length")]
    Length,
    /// The plaintext did not carry the root payload magic.
    #[error("incorrect root payload magic")]
    Magic,
    /// The payload version is unsupported.
    #[error("unsupported root payload version {0}")]
    Version(u16),
    /// The embedded repository ID did not match the seed and nonce.
    #[error("root payload repository ID does not recompute")]
    RepoMismatch,
    /// The recomputed repository ID did not match the trusted pin.
    #[error("root payload does not match the pinned repository ID")]
    PinMismatch,
}

impl RootPayload {
    /// Generate a new Ed25519 seed and descriptor nonce from the OS RNG.
    #[cfg(unix)]
    pub fn generate() -> std::io::Result<Self> {
        let mut seed = Zeroizing::new([0; 32]);
        let mut nonce = [0; 16];
        getrandom::getrandom(seed.as_mut()).map_err(std::io::Error::other)?;
        getrandom::getrandom(&mut nonce).map_err(std::io::Error::other)?;
        Ok(Self::from_seed(&seed, nonce))
    }

    /// Derive the public descriptor and its ID from a seed and descriptor nonce.
    pub fn from_seed(seed: &[u8; 32], nonce: [u8; 16]) -> Self {
        let public_key = public_key(seed);
        Self {
            seed: Zeroizing::new(*seed),
            nonce,
            public_key,
            repo: repo_id(&public_key, &nonce),
        }
    }

    /// The root's Ed25519 public key.
    pub fn public_key(&self) -> SignerKey {
        self.public_key
    }

    /// The descriptor's nonce, preserved across re-encryption and restore.
    pub fn nonce(&self) -> [u8; 16] {
        self.nonce
    }

    /// The repository ID derived from the public descriptor.
    pub fn repo_id(&self) -> RepoId {
        self.repo
    }

    /// Check this self-consistent descriptor against a separately trusted pin.
    pub fn verify_pin(&self, pinned: RepoId) -> Result<(), PayloadError> {
        if self.repo != pinned {
            return Err(PayloadError::PinMismatch);
        }
        Ok(())
    }

    /// Encode the draft v1 layout. The result contains the private seed.
    pub fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut bytes = Zeroizing::new(vec![0; LEN]);
        let (magic, rest) = bytes.split_at_mut(MAGIC.len());
        let (version, rest) = rest.split_at_mut(2);
        let (seed, rest) = rest.split_at_mut(self.seed.len());
        let (nonce, repo) = rest.split_at_mut(self.nonce.len());
        magic.copy_from_slice(MAGIC);
        // Follow B5's byte order for fixed-width integers.
        version.copy_from_slice(&VERSION.to_be_bytes());
        seed.copy_from_slice(self.seed.as_ref());
        nonce.copy_from_slice(&self.nonce);
        repo.copy_from_slice(&self.repo.0);
        bytes
    }

    /// Decode and self-check a draft v1 payload. Check the trusted pin with
    /// [`verify_pin`](Self::verify_pin) before using it for a repository.
    pub fn decode(bytes: &[u8]) -> Result<Self, PayloadError> {
        let bytes: &[u8; LEN] = bytes.try_into().map_err(|_| PayloadError::Length)?;
        let (magic, rest) = bytes.split_first_chunk::<23>().unwrap();
        if magic != MAGIC {
            return Err(PayloadError::Magic);
        }
        let (version, rest) = rest.split_first_chunk::<2>().unwrap();
        let version = u16::from_be_bytes(*version);
        if version != VERSION {
            return Err(PayloadError::Version(version));
        }
        let (seed, rest) = rest.split_first_chunk::<32>().unwrap();
        let (nonce, repo) = rest.split_first_chunk::<16>().unwrap();
        let payload = Self::from_seed(seed, *nonce);
        if repo != payload.repo.0 {
            return Err(PayloadError::RepoMismatch);
        }
        Ok(payload)
    }

    pub(crate) fn seed(&self) -> &[u8; 32] {
        &self.seed
    }
}
