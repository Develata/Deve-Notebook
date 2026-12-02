//! The device's private Ed25519 key and its domain-tagged signing interface.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use deve_model::SignerKey;
use ed25519::pkcs8::{
    DecodePrivateKey, EncodePrivateKey, KeypairBytes, spki::der::pem::LineEnding,
};
use ed25519_dalek::SigningKey;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::key_file::{open_directory, open_input, parent_directory, publish, uid};

const DEVICE_KEY: &str = "device.key";
const MAX_PEM_BYTES: usize = 64 * 1024;

/// The closed set of signing domains available to the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    /// An op body signed with B5's frozen op-signature tag.
    OpSig,
}

/// A device key backend. Implementations prepend the domain tag to the message.
pub trait KeyStore {
    /// The device's Ed25519 public key.
    fn public_key(&self) -> SignerKey;

    /// Sign the tagged message with pure Ed25519.
    fn sign(&self, domain: Domain, message: &[u8]) -> [u8; 64];
}

/// A device key backed by an owner-only PKCS#8 PEM file.
pub struct DeviceKey(SigningKey);

/// Failure opening or creating a device key file.
#[derive(Debug, Error)]
pub enum DeviceKeyError {
    /// The state directory did not pass the type, mode or UID checks.
    #[error("the device key directory must be a private directory owned by the current UID")]
    InsecureDirectory,
    /// The key file did not pass the type, mode or UID checks.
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
    /// A filesystem operation failed.
    #[error("device key I/O failed: {0}")]
    Io(#[from] io::Error),
}

impl DeviceKey {
    /// Open the device's key, creating it in the caller's private directory
    /// if needed. The caller controls the directory's ancestors.
    pub fn open_or_create(directory: &Path) -> Result<Self, DeviceKeyError> {
        // A terminal slash or '/.' would otherwise make the device directory
        // an intermediate path component and evade O_NOFOLLOW on that entry.
        let directory: PathBuf = directory.components().collect();
        let directory_handle = private_directory(&directory)?;
        let path = directory.join(DEVICE_KEY);

        match read_key(&path) {
            Ok(key) => {
                // Another process may have linked the key and still be
                // waiting to fsync this directory.
                directory_handle.sync_all()?;
                return Ok(key);
            }
            Err(DeviceKeyError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let mut seed = Zeroizing::new([0; 32]);
        getrandom::getrandom(seed.as_mut()).map_err(|_| DeviceKeyError::Random)?;
        let pem = encode(&SigningKey::from_bytes(&seed))?;
        // Any contender may publish first, including one that found a
        // just-created directory. Persist its parent entry before publishing.
        open_directory(parent_directory(&directory))?.sync_all()?;
        publish(
            &directory_handle,
            &path,
            |file| -> Result<(), DeviceKeyError> {
                file.write_all(pem.as_bytes())?;
                Ok(())
            },
        )?;
        read_key(&path)
    }
}

impl KeyStore for DeviceKey {
    fn public_key(&self) -> SignerKey {
        SignerKey(self.0.verifying_key().to_bytes())
    }

    fn sign(&self, domain: Domain, message: &[u8]) -> [u8; 64] {
        match domain {
            Domain::OpSig => deve_ledger::sign_op(self.0.as_bytes(), message),
        }
    }
}

fn private_directory(path: &Path) -> Result<File, DeviceKeyError> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => fs::set_permissions(path, Permissions::from_mode(0o700))?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR) => DeviceKeyError::InsecureDirectory,
            _ => error.into(),
        })?;
    let metadata = directory.metadata()?;
    if metadata.uid() != uid() || metadata.mode() & 0o077 != 0 {
        return Err(DeviceKeyError::InsecureDirectory);
    }
    Ok(directory)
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

fn read_key(path: &Path) -> Result<DeviceKey, DeviceKeyError> {
    let file = open_input(path).map_err(|error| match error.raw_os_error() {
        Some(libc::ELOOP) => DeviceKeyError::InsecureFile,
        _ => error.into(),
    })?;
    // Check the very descriptor we read. No PEM bytes are read before this.
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.uid() != uid() || metadata.mode() & 0o7777 != 0o600 {
        return Err(DeviceKeyError::InsecureFile);
    }
    let size = usize::try_from(metadata.len())
        .ok()
        .filter(|&size| size <= MAX_PEM_BYTES)
        .ok_or(DeviceKeyError::InvalidKey)?;
    let mut file = file;
    let mut pem = Zeroizing::new(vec![0; size]);
    file.read_exact(&mut pem)?;
    let mut extra = Zeroizing::new([0]);
    if file.read(&mut *extra)? != 0 {
        return Err(DeviceKeyError::InvalidKey);
    }
    let pem = std::str::from_utf8(&pem).map_err(|_| DeviceKeyError::InvalidKey)?;
    let key = SigningKey::from_pkcs8_pem(pem).map_err(|_| DeviceKeyError::InvalidKey)?;
    Ok(DeviceKey(key))
}
