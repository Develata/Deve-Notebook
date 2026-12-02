//! Go age fixture, the production writer, and file/card restore.
#![cfg(all(feature = "owner", unix))]

use std::fs;

use deve_app::paper_card::{PaperCard, RestoreError};
use deve_app::root_file::{self, Passphrase, RootFileError, UnlockOptions};
use deve_app::root_payload::{PayloadError, RootPayload};
use deve_model::RepoId;
use tempfile::tempdir;

const R1: &[u8] = include_bytes!("fixtures/root-payload-v1.bin");

fn passphrase() -> Passphrase {
    Passphrase::from(include_str!("fixtures/go-logn18.passphrase").trim_end())
}

#[test]
fn go_age_logn18_requires_explicit_opt_in() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("go.age");
    let lock = scratch.path().join("unlock");
    let ciphertext = include_bytes!("fixtures/go-logn18.age");
    assert!(
        ciphertext
            .split(|&byte| byte == b'\n')
            .nth(1)
            .unwrap()
            .ends_with(b" 18")
    );
    fs::write(&root, ciphertext).unwrap();
    let default_error = root_file::open(&root, passphrase(), &lock, UnlockOptions::default())
        .err()
        .unwrap();
    assert!(matches!(
        default_error,
        RootFileError::WorkFactorAboveCap { log_n: 18, cap: 17 }
    ));
    assert!(default_error.to_string().contains("AllowLogN18"));
    let plaintext =
        root_file::open(&root, passphrase(), &lock, UnlockOptions::AllowLogN18).unwrap();
    assert!(plaintext.as_slice() == R1, "Go fixture plaintext mismatch");
}

#[test]
fn production_card_restore_writes_logn17_and_preserves_identity() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    let lock = scratch.path().join("unlock");
    let payload = RootPayload::decode(R1).unwrap();
    let pin = payload.repo_id();
    let card = PaperCard::encode(&payload);
    assert!(matches!(
        card.restore(RepoId([0; 32]), &root, passphrase()),
        Err(RestoreError::Payload(PayloadError::PinMismatch))
    ));
    assert!(!root.exists());
    card.restore(pin, &root, passphrase()).unwrap();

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
    let bytes = root_file::open(&root, passphrase(), &lock, UnlockOptions::default()).unwrap();
    let restored = RootPayload::decode(&bytes).unwrap();
    restored.verify_pin(pin).unwrap();
    assert_eq!(restored.repo_id(), card.decode().unwrap().repo_id());
    assert_eq!(restored.nonce(), payload.nonce());
}
