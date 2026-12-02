//! The binary age wrapper for opaque root payloads (P4 §A.4).

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use age::secrecy::ExposeSecret;
use age::{DecryptError, Decryptor, Encryptor, scrypt};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::key_file::{Publication, open_directory, open_input, parent_directory, publish};
use crate::unlock::UnlockLock;

/// An owned passphrase that age clears when dropped.
pub use age::secrecy::SecretString as Passphrase;

/// The maximum plaintext size of a root file.
pub const MAX_PAYLOAD_BYTES: usize = 4096;
const MAX_CIPHERTEXT_BYTES: usize = 8192;
const WRITE_LOG_N: u8 = 17;

/// The work factor an unlock is allowed to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnlockOptions {
    /// Permit work factors up to 17.
    #[default]
    Standard,
    /// Explicitly permit work factors up to 18.
    AllowLogN18,
}

impl UnlockOptions {
    fn cap(self) -> u8 {
        match self {
            Self::Standard => 17,
            Self::AllowLogN18 => 18,
        }
    }
}

/// Failure opening or publishing a binary scrypt age root file.
#[derive(Debug, Error)]
pub enum RootFileError {
    /// The passphrase did not unwrap the scrypt stanza.
    #[error("wrong passphrase or damaged scrypt stanza")]
    WrongPassphraseOrDamagedStanza,
    /// Authentication failed after the file key was unwrapped.
    #[error("root file authentication failed after scrypt unwrap")]
    DamagedAfterUnwrap,
    /// The file did not have the expected binary age header.
    #[error("malformed binary scrypt age header")]
    MalformedHeader,
    /// The file requests more scrypt work than this unlock permits.
    #[error("scrypt logN {log_n} exceeds the cap {cap}{}", work_factor_hint(*.log_n, *.cap))]
    WorkFactorAboveCap {
        /// The file's requested work factor.
        log_n: u8,
        /// The configured limit.
        cap: u8,
    },
    /// No root file exists at the supplied path.
    #[error("root file is missing")]
    MissingFile,
    /// The destination contains an existing root file.
    #[error("root file already exists")]
    AlreadyExists,
    /// The plaintext exceeds the format's size limit.
    #[error("root file payload exceeds 4096 bytes")]
    PayloadTooLarge,
    /// A new root file requires a nonempty passphrase for Go age recovery.
    #[error("a root file requires a nonempty passphrase")]
    EmptyPassphrase,
    /// The age writer could not initialize encryption.
    #[error("could not initialize age encryption")]
    Encrypt,
    /// The caller's unlock lock could not be opened or acquired.
    #[error("could not acquire the root unlock lock: {0}")]
    Lock(#[source] io::Error),
    /// A root file filesystem operation failed.
    #[error("root file I/O failed: {0}")]
    Io(#[from] io::Error),
}

fn work_factor_hint(log_n: u8, cap: u8) -> &'static str {
    if log_n == 18 && cap == 17 {
        " (enable with UnlockOptions::AllowLogN18)"
    } else {
        ""
    }
}

/// Seal opaque bytes at logN 17 and publish the root file in a
/// caller-controlled directory. An existing file is opened and reported as
/// [`RootFileError::AlreadyExists`], with its bytes left intact.
pub fn seal(path: &Path, payload: &[u8], passphrase: Passphrase) -> Result<(), RootFileError> {
    seal_at::<WRITE_LOG_N>(path, payload, passphrase)
}

fn seal_at<const LOG_N: u8>(
    path: &Path,
    payload: &[u8],
    passphrase: Passphrase,
) -> Result<(), RootFileError> {
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(RootFileError::PayloadTooLarge);
    }
    if passphrase.expose_secret().is_empty() {
        return Err(RootFileError::EmptyPassphrase);
    }
    let directory = open_directory(parent_directory(path))?;
    match publish(&directory, path, |file| {
        encrypt::<LOG_N>(file, payload, passphrase)
    })? {
        Publication::Created => Ok(()),
        Publication::Existing => {
            open_regular(path)?;
            Err(RootFileError::AlreadyExists)
        }
    }
}

fn encrypt<const LOG_N: u8>(
    output: impl Write,
    payload: &[u8],
    passphrase: Passphrase,
) -> Result<(), RootFileError> {
    let mut recipient = scrypt::Recipient::new(passphrase);
    recipient.set_work_factor(LOG_N);
    let encryptor = Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
        .map_err(|_| RootFileError::Encrypt)?;
    let mut writer = encryptor.wrap_output(output)?;
    writer.write_all(payload)?;
    writer.finish()?;
    Ok(())
}

/// Open opaque bytes with the supplied cap. The machine's unlock lock is
/// held from before age creates its scrypt identity through authentication.
pub fn open(
    path: &Path,
    passphrase: Passphrase,
    lock_path: &Path,
    options: UnlockOptions,
) -> Result<Zeroizing<Vec<u8>>, RootFileError> {
    let file = open_regular(path)?;
    // Bound input to the upstream parser. A valid one-stanza file for
    // 4 KiB of plaintext fits comfortably inside this limit.
    let mut ciphertext = Vec::new();
    file.take((MAX_CIPHERTEXT_BYTES + 1) as u64)
        .read_to_end(&mut ciphertext)?;
    if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
        return Err(RootFileError::PayloadTooLarge);
    }
    let decryptor = Decryptor::new_buffered(ciphertext.as_slice())
        .map_err(|_| RootFileError::MalformedHeader)?;
    if !decryptor.is_scrypt() {
        return Err(RootFileError::MalformedHeader);
    }
    let _lock = UnlockLock::acquire(lock_path).map_err(RootFileError::Lock)?;
    decrypt(decryptor, passphrase, options.cap())
}

fn open_regular(path: &Path) -> Result<File, RootFileError> {
    let file = open_input(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            RootFileError::MissingFile
        } else {
            error.into()
        }
    })?;
    if !file.metadata()?.is_file() {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "expected a regular root file").into(),
        );
    }
    Ok(file)
}

fn decrypt(
    decryptor: Decryptor<&[u8]>,
    passphrase: Passphrase,
    cap: u8,
) -> Result<Zeroizing<Vec<u8>>, RootFileError> {
    let mut identity = scrypt::Identity::new(passphrase);
    // In age 0.12.1, scrypt::Identity::unwrap_stanza validates the stanza
    // and returns ExcessiveWork here before dispatching the selected KDF.
    identity.set_max_work_factor(cap);
    let mut reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|error| match error {
            DecryptError::DecryptionFailed => RootFileError::WrongPassphraseOrDamagedStanza,
            DecryptError::InvalidMac => RootFileError::DamagedAfterUnwrap,
            DecryptError::ExcessiveWork { required, .. } => RootFileError::WorkFactorAboveCap {
                log_n: required,
                cap,
            },
            _ => RootFileError::MalformedHeader,
        })?;

    let mut bytes = Zeroizing::new(vec![0; MAX_PAYLOAD_BYTES + 1]);
    let mut size = 0;
    while size <= MAX_PAYLOAD_BYTES {
        let read = reader
            .read(&mut bytes[size..])
            .map_err(|_| RootFileError::DamagedAfterUnwrap)?;
        if read == 0 {
            bytes.truncate(size);
            return Ok(bytes);
        }
        size += read;
    }
    Err(RootFileError::PayloadTooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    const SAMPLE: &[u8] = b"opaque wrapper test";

    fn passphrase() -> Passphrase {
        Passphrase::from("public-wrapper-test-passphrase")
    }

    fn ciphertext(payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        encrypt::<4>(&mut bytes, payload, passphrase()).unwrap();
        bytes
    }

    fn open_bytes(
        scratch: &TempDir,
        bytes: &[u8],
        passphrase: Passphrase,
        options: UnlockOptions,
    ) -> Result<Zeroizing<Vec<u8>>, RootFileError> {
        let root = scratch.path().join("test.age");
        fs::write(&root, bytes).unwrap();
        open(&root, passphrase, &scratch.path().join("unlock"), options)
    }

    fn flip_base64(byte: &mut u8) {
        *byte = if *byte == b'A' { b'B' } else { b'A' };
    }

    #[test]
    fn wrong_passphrase_and_damaged_stanza_share_a_failure_class() {
        let scratch = tempfile::tempdir().unwrap();
        let mut bytes = ciphertext(SAMPLE);
        assert!(matches!(
            open_bytes(
                &scratch,
                &bytes,
                Passphrase::from("wrong"),
                UnlockOptions::Standard
            ),
            Err(RootFileError::WrongPassphraseOrDamagedStanza)
        ));

        let stanza_body = line_start(&bytes, 2);
        flip_base64(&mut bytes[stanza_body]);
        assert!(matches!(
            open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::Standard),
            Err(RootFileError::WrongPassphraseOrDamagedStanza)
        ));
    }

    #[test]
    fn damaged_header_mac_and_payload_fail_after_scrypt_unwrap() {
        let scratch = tempfile::tempdir().unwrap();
        let original = ciphertext(SAMPLE);
        let mut bad_mac = original.clone();
        let first_mac_char = line_start(&bad_mac, 3) + b"--- ".len();
        flip_base64(&mut bad_mac[first_mac_char]);
        let mut bad_payload = original.clone();
        *bad_payload.last_mut().unwrap() ^= 1;
        let truncated = &original[..original.len() - 1];
        for bytes in [&bad_mac, &bad_payload, truncated] {
            assert!(matches!(
                open_bytes(&scratch, bytes, passphrase(), UnlockOptions::Standard),
                Err(RootFileError::DamagedAfterUnwrap)
            ));
        }
    }

    #[test]
    fn missing_and_malformed_header_classes() {
        let scratch = tempfile::tempdir().unwrap();
        assert!(matches!(
            open(
                &scratch.path().join("missing"),
                passphrase(),
                &scratch.path().join("unlock"),
                UnlockOptions::Standard,
            ),
            Err(RootFileError::MissingFile)
        ));

        let original = ciphertext(SAMPLE);
        let stanza = line_start(&original, 1);
        let mac = line_start(&original, 3);
        let mut other_stanza = original.clone();
        other_stanza[stanza + 3..stanza + 9].copy_from_slice(b"X25519");
        let mut second_stanza = original.clone();
        second_stanza.splice(mac..mac, original[stanza..mac].iter().copied());
        for bytes in [
            b"not an age file".as_slice(),
            &original[..mac],
            &other_stanza,
            &second_stanza,
        ] {
            assert!(matches!(
                open_bytes(&scratch, bytes, passphrase(), UnlockOptions::Standard),
                Err(RootFileError::MalformedHeader)
            ));
        }
    }

    #[test]
    fn work_factor_above_opt_in_cap_precedes_unwrap() {
        let scratch = tempfile::tempdir().unwrap();
        let mut bytes = ciphertext(SAMPLE);
        let stanza_end = line_start(&bytes, 2) - 1;
        assert!(bytes[..stanza_end].ends_with(b" 4"));
        // The body and MAC still correspond to logN 4. The requested
        // factor must be refused before any attempt to unwrap that body.
        bytes.splice(stanza_end - 1..stanza_end, *b"19");
        assert!(matches!(
            open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::AllowLogN18),
            Err(RootFileError::WorkFactorAboveCap { log_n: 19, cap: 18 })
        ));
    }

    #[test]
    fn payload_bound_and_fresh_encryption() {
        let scratch = tempfile::tempdir().unwrap();
        let payload = [7; MAX_PAYLOAD_BYTES];
        let first = ciphertext(&payload);
        let second = ciphertext(&payload);
        let salt_start = b"age-encryption.org/v1\n-> scrypt ".len();
        let nonce_start = line_start(&first, 4);
        assert_ne!(
            first[salt_start..salt_start + 22],
            second[salt_start..salt_start + 22]
        );
        assert_ne!(
            first[nonce_start..nonce_start + 16],
            second[nonce_start..nonce_start + 16]
        );
        for bytes in [first, second] {
            let decoded =
                open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::Standard).unwrap();
            assert!(decoded.as_slice() == payload);
        }
        let empty = ciphertext(&[]);
        assert!(
            open_bytes(&scratch, &empty, passphrase(), UnlockOptions::Standard)
                .unwrap()
                .is_empty()
        );
        let oversized = [7; MAX_PAYLOAD_BYTES + 1];
        assert!(matches!(
            open_bytes(
                &scratch,
                &ciphertext(&oversized),
                passphrase(),
                UnlockOptions::Standard
            ),
            Err(RootFileError::PayloadTooLarge)
        ));
        assert!(matches!(
            seal(
                &scratch.path().join("oversized.age"),
                &oversized,
                passphrase()
            ),
            Err(RootFileError::PayloadTooLarge)
        ));
    }

    #[test]
    fn publication_never_replaces_existing_root_file() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("root.age");
        seal_at::<4>(&path, SAMPLE, passphrase()).unwrap();
        let original = fs::read(&path).unwrap();
        assert!(matches!(
            seal_at::<4>(&path, b"different payload", passphrase()),
            Err(RootFileError::AlreadyExists)
        ));
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
    }

    #[test]
    fn publication_uses_the_caller_controlled_target_directory() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().join("dir");
        fs::create_dir(&dir).unwrap();
        let alias = scratch.path().join("alias");
        std::os::unix::fs::symlink(&dir, &alias).unwrap();
        seal_at::<4>(&alias.join("root.age"), SAMPLE, passphrase()).unwrap();
        assert!(dir.join("root.age").is_file());
    }

    #[test]
    fn empty_passphrase_cannot_publish_a_root_file() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("root.age");
        assert!(matches!(
            seal(&path, SAMPLE, Passphrase::from("")),
            Err(RootFileError::EmptyPassphrase)
        ));
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    }

    fn line_start(bytes: &[u8], line: usize) -> usize {
        bytes
            .iter()
            .enumerate()
            .filter(|&(_, byte)| *byte == b'\n')
            .nth(line - 1)
            .unwrap()
            .0
            + 1
    }
}
