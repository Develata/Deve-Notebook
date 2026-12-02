//! Root-payload and paper-card field vectors.
#![cfg(feature = "owner")]

use deve_app::paper_card::{CardError, PaperCard};
use deve_app::root_payload::{PayloadError, RootPayload};
use deve_model::RepoId;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const R1: &[u8] = include_bytes!("fixtures/root-payload-v1.bin");

fn payload() -> RootPayload {
    RootPayload::from_seed(&[1; 32], [0; 16])
}

#[test]
fn root_payload_vector_and_pin() {
    let encoded = payload().encode();
    assert!(&encoded[..] == R1, "draft R1 payload vector mismatch");
    assert_eq!(
        format!("{:x}", Sha256::digest(R1)),
        "ef626b6f9428e00e4d6fbcc041540b735b92558103e0d92ec3623b488a7056fe",
    );
    let decoded = RootPayload::decode(R1).unwrap();
    assert_eq!(decoded.nonce(), [0; 16]);
    assert_eq!(decoded.public_key(), deve_ledger::public_key(&[1; 32]));
    decoded.verify_pin(payload().repo_id()).unwrap();
    assert_eq!(
        decoded.verify_pin(RepoId([0; 32])),
        Err(PayloadError::PinMismatch)
    );
}

#[test]
fn root_payload_refuses_bad_fields() {
    assert!(matches!(
        RootPayload::decode(&R1[..104]),
        Err(PayloadError::Length)
    ));
    let mut bytes = Zeroizing::new(R1.to_vec());
    for (offset, replacement, expected) in [
        (0, b'x', PayloadError::Magic),
        (24, 2, PayloadError::Version(2)),
        (104, 0, PayloadError::RepoMismatch),
    ] {
        bytes[offset] = replacement;
        assert_eq!(RootPayload::decode(&bytes).err().unwrap(), expected);
        bytes[offset] = R1[offset];
    }
    bytes.swap(23, 24);
    assert_eq!(
        RootPayload::decode(&bytes).err(),
        Some(PayloadError::Version(256))
    );
}

#[cfg(unix)]
#[test]
fn generated_root_keys_and_descriptor_nonces_are_independent() {
    let a = RootPayload::generate().unwrap();
    let b = RootPayload::generate().unwrap();
    assert_ne!(a.public_key(), b.public_key());
    assert_ne!(a.nonce(), b.nonce());
    assert_ne!(a.repo_id(), b.repo_id());
}

#[test]
fn bip39_english_256_bit_vectors() {
    let rows = include_str!("fixtures/bip39-english-256.tsv");
    assert_eq!(rows.lines().count(), 8);
    for (index, row) in rows.lines().enumerate() {
        let (entropy, words) = row.split_once('\t').unwrap();
        let mut seed = Zeroizing::new([0; 32]);
        for (index, out) in seed.iter_mut().enumerate() {
            *out = u8::from_str_radix(&entropy[index * 2..index * 2 + 2], 16).unwrap();
        }
        let payload = RootPayload::from_seed(&seed, [0; 16]);
        let mut card = PaperCard::encode(&payload);
        assert!(card.words.as_str() == words, "encoding vector {index}");
        card.words = Zeroizing::new(words.to_owned());
        let restored = card.decode().unwrap();
        assert!(
            restored.encode()[..] == payload.encode()[..],
            "raw entropy vector {index}"
        );
    }
}

#[test]
fn paper_round_trip_and_field_errors() {
    let payload = RootPayload::from_seed(&[1; 32], [0xab; 16]);
    let mut card = PaperCard::encode(&payload);
    assert_eq!(card.nonce, "ab".repeat(16));
    assert!(card.decode().unwrap().encode()[..] == payload.encode()[..]);

    card.version = 2;
    assert_eq!(card.decode().err(), Some(CardError::Version(2)));
    card.version = 1;
    card.nonce.make_ascii_uppercase();
    assert_eq!(card.decode().err(), Some(CardError::Nonce));
    card.nonce.make_ascii_lowercase();
    card.nonce.replace_range(..2, "00");
    assert_eq!(card.decode().err(), Some(CardError::RepoMismatch));
    card.nonce.replace_range(..2, "ab");
    card.repo.truncate(63);
    assert_eq!(card.decode().err(), Some(CardError::Repo));
    card.repo = "0".repeat(64);
    assert_eq!(card.decode().err(), Some(CardError::RepoMismatch));
}

#[test]
fn paper_refuses_bad_word_count_word_and_checksum() {
    let mut card = PaperCard::encode(&payload());
    card.words = Zeroizing::new("abandon".into());
    assert_eq!(card.decode().err(), Some(CardError::WordCount));
    card.words = Zeroizing::new(format!("{}invalidword", "abandon ".repeat(23)));
    assert_eq!(card.decode().err(), Some(CardError::UnknownWord));
    card.words = Zeroizing::new(format!("{}abandon", "abandon ".repeat(23)));
    assert_eq!(card.decode().err(), Some(CardError::Checksum));
}
