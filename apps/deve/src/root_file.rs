//! The binary age wrapper for opaque root payloads (P4 §A.4).

use crate::key_file::Publish;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use age::secrecy::ExposeSecret;
use age::{DecryptError, Decryptor, Encryptor, scrypt};
use deve_ledger::{Descriptor, repo_id};
use deve_model::RepoId;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::key_file::LeftoverTemps;
use crate::root_payload::{PayloadError, RootPayload};
use crate::unlock::UnlockLock;
use deve_local::key_file::{Directory, Refused, check_path, filename, parent_directory};

/// An owned passphrase that age clears when dropped.
pub use age::secrecy::SecretString as Passphrase;

/// The maximum plaintext size of a root file.
pub const MAX_PAYLOAD_BYTES: usize = 4096;
const MAX_CIPHERTEXT_BYTES: usize = 8192;
const WRITE_LOG_N: u8 = 17;

#[cfg(test)]
thread_local! {
    // Substitute the encrypted bytes while leaving the read-back expectation intact.
    static SEAL_PAYLOAD_OVERRIDE: std::cell::Cell<Option<&'static [u8]>> =
        const { std::cell::Cell::new(None) };
}

/// The work factor an unlock is allowed to use, and how long it waits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnlockOptions {
    /// Explicitly permit work factors up to 18, and not only up to 17.
    pub allow_log_n_18: bool,
    /// Until when it waits for the locks of the root file and of the unlock. After that no
    /// new root file gets its name. `None` waits for them however long it takes.
    pub until: Option<Instant>,
}

impl UnlockOptions {
    /// Permit work factors up to 17, and wait for the locks.
    pub const STANDARD: Self = Self {
        allow_log_n_18: false,
        until: None,
    };
    /// The same with work factors up to 18.
    pub const ALLOW_LOG_N_18: Self = Self {
        allow_log_n_18: true,
        until: None,
    };

    fn cap(self) -> u8 {
        match self.allow_log_n_18 {
            false => 17,
            true => 18,
        }
    }
}

/// Gives the passphrase of a root file once it is needed, or `None`. It is told whether it
/// seals a new file: nothing but this passphrase or the card opens that one later, so a
/// person is asked twice.
pub type Ask<'a> = dyn FnMut(bool) -> Option<Passphrase> + 'a;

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
    /// The parent path contains a symlink loop or cannot be opened as a
    /// directory without following its final component.
    #[error("unsafe or unsupported root file parent path: {0}")]
    UnsafePath(#[source] io::Error),
    /// An existing destination opens to a different payload.
    #[error("existing root file contains a different payload")]
    AlreadyExists,
    /// The ciphertext exceeds the input limit.
    #[error("root file ciphertext exceeds 8192 bytes")]
    CiphertextTooLarge,
    /// The plaintext exceeds the format's size limit.
    #[error("root file payload exceeds 4096 bytes")]
    PayloadTooLarge,
    /// A new root file requires a nonempty passphrase for Go age recovery.
    #[error("a root file requires a nonempty passphrase")]
    EmptyPassphrase,
    /// The age writer could not initialize encryption.
    #[error("could not initialize age encryption")]
    Encrypt,
    /// The new file decrypted to a different payload before publication.
    #[error("new root file did not verify against its payload")]
    VerificationMismatch,
    /// The per-user unlock lock could not be opened or acquired.
    #[error("could not acquire the root unlock lock: {0}")]
    Lock(#[source] io::Error),
    /// P4 §A.3 refuses the path, or the source of a restore.
    #[error("{0}")]
    PathRefused(&'static str),
    /// [`UnlockOptions::until`] has passed.
    #[error("the time ran out")]
    Deadline,
    /// The directory of the root file could not be made durable where it lies.
    #[error("cannot make sure that the directory {} survives a power loss: {source}", path.display())]
    Volatile {
        /// The directory.
        path: PathBuf,
        /// The system's error.
        source: io::Error,
    },
    /// The system has no random bytes for a new root.
    #[error("the system has no random bytes: {0}")]
    Random(#[source] io::Error),
    /// A root file filesystem operation failed.
    #[error("root file I/O failed: {0}")]
    Io(#[source] io::Error),
}

impl From<io::Error> for RootFileError {
    fn from(error: io::Error) -> Self {
        match (Refused::of(&error), error.raw_os_error()) {
            (Some(Refused::Path(why)), _) => Self::PathRefused(why),
            (Some(Refused::Time), _) => Self::Deadline,
            // A link in the parent's place is told apart before (`open_parent`).
            (None, Some(libc::ELOOP)) => Self::PathRefused("a root file must not be a symlink"),
            _ => Self::Io(error),
        }
    }
}

/// Failure restoring a root file from an encrypted backup.
#[derive(Debug, Error)]
pub enum FileRestoreError {
    /// The backup could not be opened, or the restored file could not be published.
    #[error(transparent)]
    File(#[from] RootFileError),
    /// The backup payload was invalid or did not match the trusted pin.
    #[error(transparent)]
    Payload(#[from] PayloadError),
}

/// The persisted descriptor does not derive the persisted pin.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("persisted repository descriptor does not match the pinned repository ID")]
pub struct IdentityConflict;

/// Failure creating or adopting the root file at init's own location.
#[derive(Debug, Error)]
pub enum InitRootError {
    /// The root file could not be opened or published.
    #[error(transparent)]
    File(#[from] RootFileError),
    /// The existing payload was invalid or did not match the trusted pin.
    #[error(transparent)]
    Payload(#[from] PayloadError),
    /// The persisted pin and descriptor identify different repositories.
    #[error(transparent)]
    IdentityConflict(#[from] IdentityConflict),
    /// The expected root identity needs to be restored before init can proceed.
    #[error("root file is missing for the expected identity; restore it before retrying init")]
    IdentityNeedsRestore,
    /// Nobody gave the passphrase.
    #[error("no passphrase was given")]
    NoPassphrase,
}

impl From<io::Error> for InitRootError {
    fn from(error: io::Error) -> Self {
        Self::File(error.into())
    }
}

fn work_factor_hint(log_n: u8, cap: u8) -> &'static str {
    if log_n == 18 && cap == 17 {
        " (--allow-logn-18 permits it)"
    } else {
        ""
    }
}

/// Seal opaque bytes at logN 17 in a caller-controlled directory.
/// If the destination exists, it must open with this passphrase and contain
/// the same bytes. Use a restore entry point to check a repository pin.
pub fn seal(path: &Path, payload: &[u8], passphrase: Passphrase) -> Result<(), RootFileError> {
    seal_at::<WRITE_LOG_N>(path, payload, passphrase, UnlockOptions::STANDARD)
}

/// Resolve the expected repository ID from persisted, trusted local state.
/// The descriptor derives its ID according to B5 §B.2.
fn resolve_expected_identity(
    pinned: Option<RepoId>,
    descriptor: Option<Descriptor>,
) -> Result<Option<RepoId>, IdentityConflict> {
    let derived = descriptor.map(|descriptor| repo_id(&descriptor.root_key, &descriptor.nonce));
    match (pinned, derived) {
        (Some(pinned), Some(derived)) if pinned != derived => Err(IdentityConflict),
        (pinned, derived) => Ok(pinned.or(derived)),
    }
}

/// Open the root file at init's own local path and return its identity.
/// The caller controls the parent directory and its ancestors, reads and parses
/// the trusted pin and descriptor before calling, and propagates read or parse
/// errors. Pass `None` only for a genuinely absent input. Either existing input
/// makes the identity expected. Init may adopt or create an identity only when
/// both inputs are absent.
/// Use [`restore`] with a trusted pin for a backup from another location.
///
/// Identity resolution is part of this entry point.
///
/// ```compile_fail,E0603
/// use deve_app::root_file::resolve_expected_identity;
/// ```
pub fn open_or_create_for_init(
    path: &Path,
    pinned: Option<RepoId>,
    descriptor: Option<Descriptor>,
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<RootPayload, InitRootError> {
    let mut ask = |_| Some(passphrase.clone());
    open_or_create_asking(path, pinned, descriptor, &mut ask, options)
}

/// The same for a caller that is asked for the passphrase, before any lock is taken. A file
/// that is there then, and gone after that, is not made again: its passphrase was given once
/// only, and a slip in it would seal the only copy of a new root.
pub(crate) fn open_or_create_asking(
    path: &Path,
    pinned: Option<RepoId>,
    descriptor: Option<Descriptor>,
    ask: &mut Ask<'_>,
    options: UnlockOptions,
) -> Result<RootPayload, InitRootError> {
    let expected = resolve_expected_identity(pinned, descriptor)?;
    let (directory, there) = find(path, expected)?;
    let name = filename(path)?;
    let passphrase = ask(!there).ok_or(InitRootError::NoPassphrase)?;
    let write = |file: &mut File| {
        if passphrase.expose_secret().is_empty() {
            return Err(RootFileError::EmptyPassphrase.into());
        }
        #[cfg(test)]
        crate::test_support::checkpoint("generating");
        let payload = RootPayload::generate().map_err(RootFileError::Random)?;
        let bytes = payload.encode();
        let lock = write_temporary::<WRITE_LOG_N>(file, &bytes, passphrase.clone(), options)?;
        Ok((payload, bytes, lock))
    };
    // Also for a file that is there: whoever made it may have died before this.
    survives(path, &directory)?;
    directory.publish(
        options.until,
        &name,
        LeftoverTemps::Remove,
        |file| expected_payload(file, expected, passphrase.clone(), options),
        match (expected, there) {
            (Some(_), _) => Err(InitRootError::IdentityNeedsRestore),
            (None, true) => Err(RootFileError::MissingFile.into()),
            (None, false) => Ok(write),
        },
        |file, (payload, bytes, lock)| {
            verify_temporary(file, &bytes, passphrase.clone(), &lock)?;
            Ok(payload)
        },
    )
}

/// The directory of a root file at `init`'s own location, and whether the file is there. One
/// that is missing for an expected identity is not to be made.
fn find(path: &Path, expected: Option<RepoId>) -> Result<(Directory, bool), InitRootError> {
    let missing = |error: &RootFileError| match error {
        RootFileError::Io(error) => error.kind() == io::ErrorKind::NotFound,
        _ => false,
    };
    let directory = match open_parent(path) {
        Err(error) if expected.is_some() && missing(&error) => {
            return Err(InitRootError::IdentityNeedsRestore);
        }
        opened => opened?,
    };
    match directory.open_input(&filename(path)?).map_err(Into::into) {
        Ok(_) => Ok((directory, true)),
        Err(error) if missing(&error) && expected.is_some() => {
            Err(InitRootError::IdentityNeedsRestore)
        }
        Err(error) if missing(&error) => Ok((directory, false)),
        Err(error) => Err(error.into()),
    }
}

/// The only root must not be lost with its directory, which may be new (D107).
fn survives(path: &Path, directory: &Directory) -> Result<(), RootFileError> {
    directory
        .sync_name()
        .map_err(|source| RootFileError::Volatile {
            path: parent_directory(path).to_owned(),
            source,
        })
}

fn expected_payload(
    file: File,
    expected: Option<RepoId>,
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<RootPayload, InitRootError> {
    let payload = RootPayload::decode(&read(file, passphrase, options)?)?;
    if let Some(expected) = expected {
        payload.verify_pin(expected)?;
    }
    Ok(payload)
}

/// Open the root file of a repository that is known, as [`open_or_create_for_init`] does, and
/// publish nothing.
pub(crate) fn open_known(
    path: &Path,
    pinned: RepoId,
    descriptor: Option<Descriptor>,
    ask: &mut Ask<'_>,
    options: UnlockOptions,
) -> Result<RootPayload, InitRootError> {
    let expected = resolve_expected_identity(Some(pinned), descriptor)?;
    let (directory, _) = find(path, expected)?;
    let file = directory.open_input(&filename(path)?)?;
    let passphrase = ask(false).ok_or(InitRootError::NoPassphrase)?;
    expected_payload(file, expected, passphrase, options)
}

/// Refuse a root file whose directory is one of `data`, or below one: a copy or a loss of the
/// data must not take the root along. A directory that is not there has nothing in it yet.
pub fn check_outside(path: &Path, data: &[&Path]) -> Result<(), RootFileError> {
    match open_parent(path) {
        Ok(directory) if directory.inside(data)? => Err(RootFileError::PathRefused(
            "the root file must lie outside the store and the state root",
        )),
        Ok(_) => Ok(()),
        Err(RootFileError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Restore a backup to a new root file, binding it to a separately trusted
/// repository ID. The destination may use a new passphrase.
/// The backup must be in a different directory and its filename must avoid
/// the destination's reserved lock and temporary forms. Restore leaves
/// pre-existing temporary files in place.
pub fn restore(
    source: &Path,
    destination: &Path,
    pinned: RepoId,
    source_passphrase: Passphrase,
    destination_passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<(), FileRestoreError> {
    check_path(source).map_err(RootFileError::from)?;
    let source_dir = open_parent(source).map_err(missing_file)?;
    let source_name = filename(source).map_err(RootFileError::from)?;
    let file = source_dir
        .open_read(&source_name)
        .map_err(|error| missing_file(error.into()))?;
    let destination_dir = open_parent(destination)?;
    let destination_name = filename(destination).map_err(RootFileError::from)?;
    destination_dir
        .check_restore_source(&destination_name, &source_dir, &source_name)
        .map_err(RootFileError::from)?;

    let bytes = read(file, source_passphrase, options)?;
    let payload = RootPayload::decode(&bytes)?;
    payload.verify_pin(pinned)?;

    let payload = payload.encode();
    check_seal_input(&payload, &destination_passphrase)?;
    seal_in::<WRITE_LOG_N>(
        &destination_dir,
        destination,
        LeftoverTemps::Preserve,
        &payload,
        destination_passphrase,
        options,
    )?;
    Ok(())
}

pub(crate) fn restore_payload(
    path: &Path,
    payload: &RootPayload,
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<(), RootFileError> {
    let payload = payload.encode();
    check_seal_input(&payload, &passphrase)?;
    let directory = open_parent(path)?;
    seal_in::<WRITE_LOG_N>(
        &directory,
        path,
        LeftoverTemps::Preserve,
        &payload,
        passphrase,
        options,
    )
}

fn seal_at<const LOG_N: u8>(
    path: &Path,
    payload: &[u8],
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<(), RootFileError> {
    check_seal_input(payload, &passphrase)?;
    let directory = open_parent(path)?;
    seal_in::<LOG_N>(
        &directory,
        path,
        LeftoverTemps::Remove,
        payload,
        passphrase,
        options,
    )
}

fn check_seal_input(payload: &[u8], passphrase: &Passphrase) -> Result<(), RootFileError> {
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(RootFileError::PayloadTooLarge);
    }
    if passphrase.expose_secret().is_empty() {
        return Err(RootFileError::EmptyPassphrase);
    }
    Ok(())
}

/// Seal the file at `path`, whose open directory is `directory`.
fn seal_in<const LOG_N: u8>(
    directory: &Directory,
    path: &Path,
    leftovers: LeftoverTemps,
    payload: &[u8],
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<(), RootFileError> {
    let name = filename(path)?;
    survives(path, directory)?;
    directory.publish(
        options.until,
        &name,
        leftovers,
        |file| {
            let existing = read(file, passphrase.clone(), options)?;
            if existing.as_slice() != payload {
                return Err(RootFileError::AlreadyExists);
            }
            Ok(())
        },
        Ok(|file: &mut File| write_temporary::<LOG_N>(file, payload, passphrase.clone(), options)),
        |file, lock| verify_temporary(file, payload, passphrase.clone(), &lock),
    )
}

fn write_temporary<const LOG_N: u8>(
    file: &mut File,
    payload: &[u8],
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<UnlockLock, RootFileError> {
    // Serialize the write KDF and the read-back KDF under one guard.
    let lock = unlock_lock(options)?;
    #[cfg(test)]
    let payload = SEAL_PAYLOAD_OVERRIDE
        .with(|override_payload| override_payload.take())
        .unwrap_or(payload);
    encrypt::<LOG_N>(file, payload, passphrase)?;
    Ok(lock)
}

fn verify_temporary(
    file: &mut File,
    payload: &[u8],
    passphrase: Passphrase,
    lock: &UnlockLock,
) -> Result<(), RootFileError> {
    let ciphertext = read_ciphertext(file)?;
    let plaintext = decrypt(parse(&ciphertext)?, passphrase, WRITE_LOG_N, lock)?;
    if plaintext.as_slice() != payload {
        return Err(RootFileError::VerificationMismatch);
    }
    Ok(())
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

/// Open opaque bytes with the supplied cap. The OS user's unlock lock is
/// held from before age creates its scrypt identity through authentication.
pub fn open(
    path: &Path,
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<Zeroizing<Vec<u8>>, RootFileError> {
    let file = open_parent(path)
        .and_then(|directory| directory.open_input(&filename(path)?).map_err(Into::into))
        .map_err(missing_file)?;
    read(file, passphrase, options)
}

fn missing_file(error: RootFileError) -> RootFileError {
    match error {
        RootFileError::Io(error) if error.kind() == io::ErrorKind::NotFound => {
            RootFileError::MissingFile
        }
        error => error,
    }
}

fn open_parent(path: &Path) -> Result<Directory, RootFileError> {
    Directory::open(parent_directory(path)).map_err(|error| match error.raw_os_error() {
        // O_DIRECTORY | O_NOFOLLOW can reject a symlink with either errno.
        Some(libc::ELOOP | libc::ENOTDIR) => RootFileError::UnsafePath(error),
        _ => error.into(),
    })
}

fn read(
    file: File,
    passphrase: Passphrase,
    options: UnlockOptions,
) -> Result<Zeroizing<Vec<u8>>, RootFileError> {
    if !file.metadata()?.is_file() {
        return Err(RootFileError::PathRefused("expected a regular root file"));
    }
    let ciphertext = read_ciphertext(file)?;
    let decryptor = parse(&ciphertext)?;
    let lock = unlock_lock(options)?;
    decrypt(decryptor, passphrase, options.cap(), &lock)
}

fn unlock_lock(options: UnlockOptions) -> Result<UnlockLock, RootFileError> {
    UnlockLock::acquire(options.until).map_err(|error| match Refused::of(&error) {
        Some(Refused::Time) => RootFileError::Deadline,
        _ => RootFileError::Lock(error),
    })
}

fn read_ciphertext(input: impl Read) -> Result<Vec<u8>, RootFileError> {
    // Bound input to the upstream parser. A valid one-stanza file for
    // 4 KiB of plaintext fits comfortably inside this limit.
    let mut ciphertext = Vec::new();
    input
        .take((MAX_CIPHERTEXT_BYTES + 1) as u64)
        .read_to_end(&mut ciphertext)?;
    if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
        return Err(RootFileError::CiphertextTooLarge);
    }
    Ok(ciphertext)
}

fn parse(ciphertext: &[u8]) -> Result<Decryptor<&[u8]>, RootFileError> {
    let decryptor = Decryptor::new_buffered(ciphertext).map_err(|error| match error {
        DecryptError::Io(error) if error.kind() != io::ErrorKind::UnexpectedEof => error.into(),
        _ => RootFileError::MalformedHeader,
    })?;
    if !decryptor.is_scrypt() {
        return Err(RootFileError::MalformedHeader);
    }
    // The parsed v1 header has one stanza. age 0.12.1 accepts a numeric
    // prefix for logN, so also check that its entire token is decimal.
    let log_n = ciphertext
        .split(|&byte| byte == b'\n')
        .nth(1)
        .and_then(|line| line.rsplit(|&byte| byte == b' ').next());
    if !log_n.is_some_and(|token| token.iter().all(u8::is_ascii_digit)) {
        return Err(RootFileError::MalformedHeader);
    }
    Ok(decryptor)
}

fn decrypt(
    decryptor: Decryptor<&[u8]>,
    passphrase: Passphrase,
    cap: u8,
    _lock: &UnlockLock,
) -> Result<Zeroizing<Vec<u8>>, RootFileError> {
    #[cfg(test)]
    crate::test_support::checkpoint("deriving");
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
            DecryptError::Io(error) => error.into(),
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
        open(&root, passphrase, options)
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
                UnlockOptions::STANDARD
            ),
            Err(RootFileError::WrongPassphraseOrDamagedStanza)
        ));

        let stanza_body = line_start(&bytes, 2);
        flip_base64(&mut bytes[stanza_body]);
        assert!(matches!(
            open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::STANDARD),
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
        let mut trailing = original.clone();
        trailing.push(0);
        let truncated = &original[..original.len() - 1];
        let no_chunks = &original[..line_start(&original, 4) + 16];
        for bytes in [&bad_mac, &bad_payload, &trailing, truncated, no_chunks] {
            assert!(matches!(
                open_bytes(&scratch, bytes, passphrase(), UnlockOptions::STANDARD),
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
                UnlockOptions::STANDARD,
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
        let mut bad_scrypt_arg = original.clone();
        bad_scrypt_arg[stanza + b"-> scrypt ".len()] = b'!';
        for bytes in [
            b"not an age file".as_slice(),
            &original[..mac],
            &original[..line_start(&original, 4) + 15],
            &other_stanza,
            &second_stanza,
            &bad_scrypt_arg,
        ] {
            assert!(matches!(
                open_bytes(&scratch, bytes, passphrase(), UnlockOptions::STANDARD),
                Err(RootFileError::MalformedHeader)
            ));
        }
    }

    #[test]
    fn malformed_scrypt_salt_length_and_logn_are_header_errors() {
        let scratch = tempfile::tempdir().unwrap();
        let original = ciphertext(SAMPLE);
        let args_start = line_start(&original, 1) + b"-> scrypt ".len();
        let args_end = line_start(&original, 2) - 1;
        let salt_end = args_end - b" 4".len();
        assert_eq!(&original[salt_end..args_end], b" 4");

        let mut short_salt = original.clone();
        // Canonical unpadded base64, but for 15 bytes instead of 16.
        short_salt.splice(args_start..salt_end, [b'A'; 20]);
        let error =
            open_bytes(&scratch, &short_salt, passphrase(), UnlockOptions::STANDARD).unwrap_err();
        assert!(matches!(error, RootFileError::MalformedHeader), "{error:?}");

        for invalid in [b"018".as_slice(), b"+4", b"4x", b"0"] {
            let mut bytes = original.clone();
            bytes.splice(salt_end + 1..args_end, invalid.iter().copied());
            let error =
                open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::STANDARD).unwrap_err();
            assert!(
                matches!(error, RootFileError::MalformedHeader),
                "logN bytes {invalid:?}: {error:?}"
            );
        }
    }

    #[test]
    fn work_factor_outside_u8_is_a_malformed_header() {
        let scratch = tempfile::tempdir().unwrap();
        let mut bytes = ciphertext(SAMPLE);
        let stanza_end = line_start(&bytes, 2) - 1;
        assert!(bytes[..stanza_end].ends_with(b" 4"));
        bytes.splice(stanza_end - 1..stanza_end, *b"256");
        for options in [UnlockOptions::STANDARD, UnlockOptions::ALLOW_LOG_N_18] {
            let error = open_bytes(&scratch, &bytes, passphrase(), options).unwrap_err();
            assert!(matches!(error, RootFileError::MalformedHeader), "{error:?}");
        }
    }

    #[test]
    fn short_scrypt_body_is_malformed_even_when_work_factor_exceeds_cap() {
        let scratch = tempfile::tempdir().unwrap();
        let mut bytes = ciphertext(SAMPLE);
        let body_start = line_start(&bytes, 2);
        let body_end = line_start(&bytes, 3) - 1;
        assert!(bytes[..body_start].ends_with(b" 4\n"));
        // A canonical unpadded base64 body for 31 bytes rather than 32.
        bytes.splice(body_start..body_end, [b'A'; 42]);
        bytes.splice(body_start - 2..body_start - 1, *b"19");
        for options in [UnlockOptions::STANDARD, UnlockOptions::ALLOW_LOG_N_18] {
            let error = open_bytes(&scratch, &bytes, passphrase(), options).unwrap_err();
            assert!(matches!(error, RootFileError::MalformedHeader), "{error:?}");
        }
    }

    #[test]
    fn bounds_ciphertext_before_parsing_and_propagates_io() {
        let scratch = tempfile::tempdir().unwrap();
        let bytes = vec![b'X'; MAX_CIPHERTEXT_BYTES + 1];
        assert!(matches!(
            open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::STANDARD),
            Err(RootFileError::CiphertextTooLarge)
        ));
        assert!(matches!(
            open_bytes(
                &scratch,
                &bytes[..MAX_CIPHERTEXT_BYTES],
                passphrase(),
                UnlockOptions::STANDARD
            ),
            Err(RootFileError::MalformedHeader)
        ));
        let mut input = io::repeat(b'X');
        let mut count = 0;
        let counting = |buffer: &mut [u8]| {
            let len = input.read(buffer)?;
            count += len;
            Ok(len)
        };
        struct Reader<F>(F);
        impl<F: FnMut(&mut [u8]) -> io::Result<usize>> Read for Reader<F> {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                (self.0)(buffer)
            }
        }
        assert!(matches!(
            read_ciphertext(Reader(counting)),
            Err(RootFileError::CiphertextTooLarge)
        ));
        assert_eq!(count, MAX_CIPHERTEXT_BYTES + 1);
        let error = |_: &mut [u8]| Err(io::Error::other("read failure"));
        assert!(matches!(
            read_ciphertext(Reader(error)),
            Err(RootFileError::Io(_))
        ));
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
        for options in [UnlockOptions::STANDARD, UnlockOptions::ALLOW_LOG_N_18] {
            let error = open_bytes(&scratch, &bytes, passphrase(), options).unwrap_err();
            assert!(matches!(
                error,
                RootFileError::WorkFactorAboveCap { log_n: 19, cap } if cap == options.cap()
            ));
            assert!(!error.to_string().contains("--allow-logn-18"), "{error}");
        }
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
                open_bytes(&scratch, &bytes, passphrase(), UnlockOptions::STANDARD).unwrap();
            assert!(decoded.as_slice() == payload);
        }
        let empty = ciphertext(&[]);
        assert!(
            open_bytes(&scratch, &empty, passphrase(), UnlockOptions::STANDARD)
                .unwrap()
                .is_empty()
        );
        let oversized = [7; MAX_PAYLOAD_BYTES + 1];
        assert!(matches!(
            open_bytes(
                &scratch,
                &ciphertext(&oversized),
                passphrase(),
                UnlockOptions::STANDARD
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
        seal_at::<4>(&path, SAMPLE, passphrase(), UnlockOptions::STANDARD).unwrap();
        let original = fs::read(&path).unwrap();
        seal_at::<4>(&path, SAMPLE, passphrase(), UnlockOptions::STANDARD).unwrap();
        assert!(matches!(
            seal_at::<4>(
                &path,
                b"different payload",
                passphrase(),
                UnlockOptions::STANDARD
            ),
            Err(RootFileError::AlreadyExists)
        ));
        assert!(matches!(
            seal_at::<4>(
                &path,
                SAMPLE,
                Passphrase::from("wrong"),
                UnlockOptions::STANDARD
            ),
            Err(RootFileError::WrongPassphraseOrDamagedStanza)
        ));
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 2);
    }

    #[test]
    fn root_file_refuses_a_symlink_parent_as_an_unsafe_path() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().join("dir");
        fs::create_dir(&dir).unwrap();
        let alias = scratch.path().join("alias");
        std::os::unix::fs::symlink(&dir, &alias).unwrap();
        let path = alias.join("root.age");
        let sealed = seal_at::<4>(&path, SAMPLE, passphrase(), UnlockOptions::STANDARD);
        let opened = open(&path, passphrase(), UnlockOptions::STANDARD);
        assert!(
            matches!(sealed, Err(RootFileError::UnsafePath(_)))
                && matches!(opened, Err(RootFileError::UnsafePath(_))),
            "seal: {sealed:?}, open: {opened:?}"
        );
        assert!(!dir.join("root.age").exists());
    }

    #[test]
    fn finish_failure_prevents_publication() {
        struct FailAfterHeader<'a> {
            file: &'a mut File,
            remaining: usize,
        }
        impl Write for FailAfterHeader<'_> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.remaining == 0 {
                    return Err(io::Error::other("injected failure writing final chunk"));
                }
                let len = self.file.write(&bytes[..bytes.len().min(self.remaining)])?;
                self.remaining -= len;
                Ok(len)
            }

            fn flush(&mut self) -> io::Result<()> {
                self.file.flush()
            }
        }
        let scratch = tempfile::tempdir().unwrap();
        let directory = Directory::open(scratch.path()).unwrap();
        let header_and_nonce = line_start(&ciphertext(SAMPLE), 4) + 16;
        let name = c"finish.age";
        let failed: Result<(), RootFileError> = directory.publish(
            None,
            name,
            LeftoverTemps::Remove,
            |_| panic!("no existing file"),
            Ok(|file: &mut File| {
                encrypt::<4>(
                    FailAfterHeader {
                        file,
                        remaining: header_and_nonce,
                    },
                    SAMPLE,
                    passphrase(),
                )
            }),
            |_, ()| panic!("failed finish cannot reach verification"),
        );
        assert!(
            matches!(failed, Err(RootFileError::Io(error)) if error.to_string() == "injected failure writing final chunk")
        );
        assert!(!scratch.path().join("finish.age").exists());
    }

    #[test]
    fn seal_at_refuses_to_publish_after_a_readback_mismatch() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("mismatch.age");
        SEAL_PAYLOAD_OVERRIDE.with(|payload| payload.set(Some(b"wrong payload")));
        let result = seal_at::<4>(&path, SAMPLE, passphrase(), UnlockOptions::STANDARD);

        assert!(
            matches!(result, Err(RootFileError::VerificationMismatch)),
            "{result:?}, final exists: {}",
            path.exists()
        );
        assert!(!path.exists());
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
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

#[cfg(test)]
#[path = "root_file_acceptance.rs"]
mod acceptance;
