//! Go age fixture, the production writer, and file/card restore.
use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt;

use crate::paper_card::{CardError, PaperCard, RestoreError};
use crate::root_payload::{PayloadError, RootPayload};
use crate::test_support::{Process, wait_until, worker};
use deve_model::RepoId;
use tempfile::tempdir;

use super::{
    self as root_file, FileRestoreError, Passphrase, RootFileError, UnlockOptions, encrypt,
};

const R1: &[u8] = include_bytes!("../tests/fixtures/root-payload-v1.bin");
const GO18: &[u8] = include_bytes!("../tests/fixtures/go-logn18.age");

fn passphrase() -> Passphrase {
    Passphrase::from(include_str!("../tests/fixtures/go-logn18.passphrase").trim_end())
}

#[test]
fn go_age_logn18_requires_explicit_opt_in() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("go.age");
    assert!(
        GO18.split(|&byte| byte == b'\n')
            .nth(1)
            .unwrap()
            .ends_with(b" 18")
    );
    fs::write(&root, GO18).unwrap();
    let default_error = root_file::open(&root, passphrase(), UnlockOptions::default())
        .err()
        .unwrap();
    assert!(matches!(
        default_error,
        RootFileError::WorkFactorAboveCap { log_n: 18, cap: 17 }
    ));
    assert!(default_error.to_string().contains("AllowLogN18"));
    let plaintext = root_file::open(&root, passphrase(), UnlockOptions::AllowLogN18).unwrap();
    assert!(plaintext.as_slice() == R1, "Go fixture plaintext mismatch");
}

#[test]
fn production_card_restore_writes_logn17_and_preserves_identity() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    let payload = RootPayload::decode(R1).unwrap();
    let pin = payload.repo_id();
    let card = PaperCard::encode(&payload);
    assert!(matches!(
        card.restore(
            RepoId([0; 32]),
            &root,
            passphrase(),
            UnlockOptions::Standard
        ),
        Err(RestoreError::Payload(PayloadError::PinMismatch))
    ));
    assert!(!root.exists());
    card.restore(pin, &root, passphrase(), UnlockOptions::Standard)
        .unwrap();

    // Optional copy of public-vector ciphertext for the manual Go CLI check.
    if let Some(path) = std::env::var_os("DEVE_P4A_EVIDENCE_CIPHERTEXT") {
        let mut destination = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .unwrap();
        io::copy(&mut fs::File::open(&root).unwrap(), &mut destination).unwrap();
    }

    let ciphertext = fs::read(&root).unwrap();
    assert!(ciphertext.starts_with(b"age-encryption.org/v1\n-> scrypt "));
    assert!(
        ciphertext
            .split(|&byte| byte == b'\n')
            .nth(1)
            .unwrap()
            .ends_with(b" 17")
    );
    assert!(
        ciphertext
            .split(|&byte| byte == b'\n')
            .nth(3)
            .unwrap()
            .starts_with(b"--- ")
    );
    let bytes = root_file::open(&root, passphrase(), UnlockOptions::default()).unwrap();
    let restored = RootPayload::decode(&bytes).unwrap();
    restored.verify_pin(pin).unwrap();
    assert_eq!(restored.repo_id(), card.decode().unwrap().repo_id());
    assert_eq!(restored.nonce(), payload.nonce());
}

#[test]
fn file_and_card_restore_share_a_pin_and_check_existing_targets() {
    let scratch = tempdir().unwrap();
    let backup = scratch.path().join("backup.age");
    let restored = scratch.path().join("restored.age");
    let target = scratch.path().join("other.age");
    let payload = RootPayload::decode(R1).unwrap();
    let other = RootPayload::from_seed(&[2; 32], [5; 16]);
    let pin = payload.repo_id();
    let card = PaperCard::encode(&payload);
    let mut wrong_nonce = PaperCard::encode(&payload);
    wrong_nonce.nonce.replace_range(..2, "01");
    let wrong_card = PaperCard::encode(&other);
    let options = UnlockOptions::Standard;
    assert!(matches!(
        wrong_nonce.restore(pin, &restored, passphrase(), options),
        Err(RestoreError::Card(CardError::RepoMismatch))
    ));
    assert!(wrong_card.decode().is_ok());
    assert!(matches!(
        wrong_card.restore(pin, &restored, passphrase(), options),
        Err(RestoreError::Payload(PayloadError::PinMismatch))
    ));

    // Compact KDF fixtures for restore/error cases. The production writer
    // and Go logN 18 reader are exercised separately.
    let mut encrypted = Vec::new();
    encrypt::<4>(&mut encrypted, R1, passphrase()).unwrap();
    fs::write(&backup, encrypted).unwrap();
    let new_passphrase = || Passphrase::from("public-new-restore-passphrase");
    assert!(matches!(
        root_file::restore(
            &backup,
            &restored,
            other.repo_id(),
            passphrase(),
            new_passphrase(),
            options
        ),
        Err(FileRestoreError::Payload(PayloadError::PinMismatch))
    ));
    assert!(!restored.exists());
    assert!(!scratch.path().join(".restored.age.lock").exists());

    let mut wrong_target = Vec::new();
    encrypt::<4>(&mut wrong_target, &other.encode(), new_passphrase()).unwrap();
    fs::write(&target, &wrong_target).unwrap();
    assert!(matches!(
        card.restore(pin, &target, new_passphrase(), options),
        Err(RestoreError::File(RootFileError::AlreadyExists))
    ));
    assert!(matches!(
        root_file::restore(
            &backup,
            &target,
            pin,
            passphrase(),
            new_passphrase(),
            options
        ),
        Err(FileRestoreError::File(RootFileError::AlreadyExists))
    ));
    assert_eq!(fs::read(&target).unwrap(), wrong_target);

    root_file::restore(
        &backup,
        &restored,
        pin,
        passphrase(),
        new_passphrase(),
        options,
    )
    .unwrap();
    let original = fs::read(&restored).unwrap();
    card.restore(pin, &restored, new_passphrase(), options)
        .unwrap();
    root_file::restore(
        &backup,
        &restored,
        pin,
        passphrase(),
        new_passphrase(),
        options,
    )
    .unwrap();
    assert_eq!(fs::read(&restored).unwrap(), original);
    let bytes = root_file::open(&restored, new_passphrase(), options).unwrap();
    assert!(bytes.as_slice() == card.decode().unwrap().encode().as_slice());
}

#[test]
fn two_repositories_serialize_root_derivations() {
    let unlock = |slot: &str| {
        if slot == "first" {
            RootPayload::decode(R1).unwrap()
        } else {
            RootPayload::from_seed(&[2; 32], [1; 16])
        }
    };
    if let Some((scratch, slot)) = worker() {
        let options = if slot == "log18" {
            UnlockOptions::AllowLogN18
        } else {
            UnlockOptions::Standard
        };
        let expected = if slot == "log18" {
            unlock("first")
        } else {
            unlock(&slot)
        };
        let bytes =
            root_file::open(&scratch.join(&slot).join("root.age"), passphrase(), options).unwrap();
        let payload = RootPayload::decode(&bytes).unwrap();
        payload.verify_pin(expected.repo_id()).unwrap();
        return;
    }

    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    for slot in ["first", "second"] {
        let dir = scratch.join(slot);
        fs::create_dir(&dir).unwrap();
        let mut bytes = Vec::new();
        encrypt::<4>(&mut bytes, &unlock(slot).encode(), passphrase()).unwrap();
        fs::write(dir.join("root.age"), bytes).unwrap();
    }
    let test = "root_file::acceptance::two_repositories_serialize_root_derivations";
    let mut first = Process::spawn(test, scratch, "first", "deriving", "");
    wait_until(|| scratch.join("first.deriving").exists());
    let mut second = Process::spawn(test, scratch, "second", "", "unlock.lock");
    wait_until(|| scratch.join("second.blocked").exists());
    assert!(!scratch.join("second.deriving").exists());
    fs::write(scratch.join("first.continue"), []).unwrap();
    first.wait_success();
    second.wait_success();
    assert!(scratch.join("second.deriving").exists());
}
