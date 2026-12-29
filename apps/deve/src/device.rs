//! The device's private Ed25519 key and its domain-tagged signing interface.

pub(crate) mod agent;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod sync;

use crate::key_file::Publish;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Instant;

use deve_ledger::TAG_OP_SIG;
use deve_model::SignerKey;
use ed25519::pkcs8::{
    DecodePrivateKey, EncodePrivateKey, KeypairBytes, spki::der::pem::LineEnding,
};
use ed25519_dalek::{Signer, SigningKey};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::key_file::LeftoverTemps;
use deve_local::key_file::{Directory, Refused, parent_directory, uid};

const MAX_PEM_BYTES: usize = 64 * 1024;

/// The closed set of signing domains available to the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    /// An op body signed with B5's frozen op-signature tag.
    OpSig,
    /// S2's local proof of device-key possession.
    LocalSession,
}

/// A device key backend. Implementations prepend the domain tag to the message.
pub trait KeyStore {
    /// The device's Ed25519 public key.
    fn public_key(&self) -> SignerKey;

    /// Sign the tagged message with pure Ed25519.
    fn sign(&self, domain: Domain, message: &[u8]) -> Result<[u8; 64], SignError>;
}

/// Failure to sign with a device key backend.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SignError {
    /// The backend refused the signing operation.
    #[error("the device key backend refused to sign")]
    Refused,
    /// The backend or key is unavailable.
    #[error("the device key is unavailable")]
    Unavailable,
}

/// A device key backed by an owner-only PKCS#8 PEM file.
#[derive(Clone)]
pub struct DeviceKey(std::sync::Arc<SigningKey>);

/// Failure opening or creating a device key file.
#[derive(Debug, Error)]
pub enum DeviceKeyError {
    /// The state directory did not pass the type, UID or permissions checks.
    #[error("the device key directory must be a private directory owned by the current UID")]
    InsecureDirectory,
    /// The key file did not pass the type, UID or permissions checks.
    #[error("the device key must be a regular file with mode 0600 owned by the current UID")]
    InsecureFile,
    /// The device key file is not a supported Ed25519 PKCS#8 PEM.
    #[error("invalid Ed25519 PKCS#8 device key")]
    InvalidKey,
    /// Encoding the device key failed.
    #[error("could not encode the Ed25519 device key")]
    Encode,
    /// The operating system did not supply random key bytes.
    #[error("could not generate a random device key")]
    Random,
    /// P4 §A.3 refuses the path.
    #[error("{0}")]
    PathRefused(&'static str),
    /// The time of [`DeviceKey::open_or_create_until`] has passed.
    #[error("the time ran out")]
    Deadline,
    /// A filesystem operation failed.
    #[error("device key I/O failed: {0}")]
    Io(#[source] io::Error),
}

impl DeviceKeyError {
    /// A stable diagnostic without file contents, paths or OS error text.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::InsecureDirectory => "DeviceKeyInsecureDirectory",
            Self::InsecureFile => "DeviceKeyInsecureFile",
            Self::InvalidKey => "DeviceKeyInvalid",
            Self::Encode => "DeviceKeyEncodeFailed",
            Self::Random => "RandomUnavailable",
            Self::PathRefused(_) => "KeyPathRefused",
            Self::Deadline => "DeadlineExceeded",
            Self::Io(_) => "KeyFileIo",
        }
    }
}

impl From<io::Error> for DeviceKeyError {
    fn from(error: io::Error) -> Self {
        match Refused::of(&error) {
            Some(Refused::Path(why)) => Self::PathRefused(why),
            Some(Refused::Time) => Self::Deadline,
            None => Self::Io(error),
        }
    }
}

impl DeviceKey {
    /// Open an existing key without creating a directory, lock or key.
    pub fn open(path: &Path) -> Result<Self, DeviceKeyError> {
        let directory = Directory::open_private(path).map_err(directory_error)?;
        Self::open_in(&directory)
    }

    pub(crate) fn open_in(directory: &Directory) -> Result<Self, DeviceKeyError> {
        let mut file = directory
            .open_input(c"device.key")
            .map_err(|error| key_file_error(error.into()))?;
        read_key(&mut file)
    }

    /// Open the device's key, creating it in the caller's private directory
    /// if needed. The caller controls the directory's ancestors. The path
    /// must not end in `/` or `/.` or contain a `..` component.
    pub fn open_or_create(directory: &Path) -> Result<Self, DeviceKeyError> {
        Self::open_or_create_until(directory, None)
    }

    /// [`DeviceKey::open_or_create`], which waits for no other process and publishes no key
    /// once the time is over.
    pub fn open_or_create_until(
        directory: &Path,
        until: Option<Instant>,
    ) -> Result<Self, DeviceKeyError> {
        let parent = parent_directory(directory);
        let directory = Directory::open_or_create_private(directory).map_err(directory_error)?;
        Self::publish(&directory, until, || File::open(parent)?.sync_all())
    }

    fn publish(
        directory: &Directory,
        until: Option<Instant>,
        persist_parent: impl FnOnce() -> io::Result<()>,
    ) -> Result<Self, DeviceKeyError> {
        directory
            .publish(
                until,
                c"device.key",
                LeftoverTemps::Remove,
                |mut file| read_key(&mut file),
                Ok(|file: &mut File| {
                    check_key_file(file)?;
                    // Even a contender that found a just-created directory must
                    // persist its parent entry before publishing a key inside it.
                    persist_parent()?;
                    let mut seed = Zeroizing::new([0; 32]);
                    fill_device_seed(&mut seed)?;
                    let pem = encode(&SigningKey::from_bytes(&seed))?;
                    file.write_all(pem.as_bytes())?;
                    Ok(())
                }),
                |file, ()| read_key(file),
            )
            .map_err(key_file_error)
    }
}

pub(crate) fn directory_error(error: io::Error) -> DeviceKeyError {
    if error.kind() == io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
    {
        DeviceKeyError::InsecureDirectory
    } else {
        error.into()
    }
}

fn key_file_error(error: DeviceKeyError) -> DeviceKeyError {
    match error {
        DeviceKeyError::Io(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            DeviceKeyError::InsecureFile
        }
        error => error,
    }
}

fn fill_device_seed(seed: &mut [u8; 32]) -> Result<(), DeviceKeyError> {
    #[cfg(all(test, feature = "owner"))]
    if let Some(public_seed) = crate::identity_tests::DEVICE_SEED.get() {
        seed.fill(public_seed);
        return Ok(());
    }
    getrandom::getrandom(seed).map_err(|_| DeviceKeyError::Random)
}

impl KeyStore for DeviceKey {
    fn public_key(&self) -> SignerKey {
        SignerKey(self.0.verifying_key().to_bytes())
    }

    fn sign(&self, domain: Domain, message: &[u8]) -> Result<[u8; 64], SignError> {
        let tag = match domain {
            Domain::OpSig => TAG_OP_SIG,
            Domain::LocalSession => deve_model::session::TAG_LOCAL_SESSION,
        };
        let tagged = [tag, message].concat();
        Ok(self.0.sign(&tagged).to_bytes())
    }
}

impl deve_core::DeviceSigner for DeviceKey {
    fn public_key(&self) -> SignerKey {
        KeyStore::public_key(self)
    }

    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], deve_core::DeviceSignError> {
        self.sign(Domain::OpSig, body).map_err(|error| match error {
            SignError::Refused => deve_core::DeviceSignError::SignRefused,
            SignError::Unavailable => deve_core::DeviceSignError::DeviceKeyUnavailable,
        })
    }
}

fn encode(key: &SigningKey) -> Result<Zeroizing<String>, DeviceKeyError> {
    // Dalek's SigningKey encoder includes the public key. KeypairBytes
    // lets the same PKCS#8 encoder emit the required v1 form.
    let bytes = KeypairBytes {
        secret_key: *key.as_bytes(),
        public_key: None,
    };
    bytes
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|_| DeviceKeyError::Encode)
}

fn check_key_file(file: &File) -> Result<u64, DeviceKeyError> {
    // Check the very descriptor we read. No PEM bytes are read before this.
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.uid() != uid()
        || metadata.mode() & 0o7777 != 0o600
        || deve_local::acl::allows_others(file)?
    {
        return Err(DeviceKeyError::InsecureFile);
    }
    Ok(metadata.len())
}

fn read_key(file: &mut File) -> Result<DeviceKey, DeviceKeyError> {
    let size = usize::try_from(check_key_file(file)?)
        .ok()
        .filter(|&size| size <= MAX_PEM_BYTES)
        .ok_or(DeviceKeyError::InvalidKey)?;
    let mut pem = Zeroizing::new(vec![0; size]);
    file.read_exact(&mut pem)?;
    let mut extra = Zeroizing::new([0]);
    if file.read(&mut *extra)? != 0 {
        return Err(DeviceKeyError::InvalidKey);
    }
    let pem = std::str::from_utf8(&pem).map_err(|_| DeviceKeyError::InvalidKey)?;
    let key = SigningKey::from_pkcs8_pem(pem).map_err(|_| DeviceKeyError::InvalidKey)?;
    Ok(DeviceKey(key.into()))
}
