//! Device-key filesystem and PKCS#8 acceptance.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

use deve_app::device::{DeviceKey, DeviceKeyError, Domain, KeyStore};
use deve_model::SignerKey;
use ed25519::pkcs8::{
    DecodePrivateKey, EncodePrivateKey, KeypairBytes, PublicKeyBytes, spki::der::pem::LineEnding,
};
use tempfile::{TempDir, tempdir};
use zeroize::Zeroizing;

const RFC_PUBLIC_KEY: SignerKey = SignerKey([
    0x19, 0xbf, 0x44, 0x09, 0x69, 0x84, 0xcd, 0xfe, 0x85, 0x41, 0xba, 0xc1, 0x67, 0xdc, 0x3b, 0x96,
    0xc8, 0x50, 0x86, 0xaa, 0x30, 0xb6, 0xb6, 0xcb, 0x0c, 0x5c, 0x38, 0xad, 0x70, 0x31, 0x66, 0xe1,
]);

fn write_private(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn private_scratch() -> TempDir {
    let dir = tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

#[test]
fn round_trip_and_signature() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().join("device");
    let first = DeviceKey::open_or_create(&dir).unwrap();
    let path = dir.join("device.key");
    assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o7777, 0o700);
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o600);
    let pem = Zeroizing::new(fs::read_to_string(path).unwrap());
    let stored = KeypairBytes::from_pkcs8_pem(&pem).unwrap();
    assert!(stored.public_key.is_none(), "writer emits PKCS#8 v1");
    let reopened = DeviceKey::open_or_create(&dir).unwrap();
    let public = first.public_key();
    assert_eq!(public, reopened.public_key());
    assert!(deve_ledger::key_is_valid(&public));

    let message = b"an op body";
    let signature = reopened.sign(Domain::OpSig, message);
    deve_ledger::verify_op(message, &public, &signature).unwrap();
    assert!(deve_ledger::verify_ed25519(message, &public, &signature).is_err());
}

#[test]
fn directory_file_and_link_permissions_are_checked_before_parsing() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().join("device");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let path = dir.join("device.key");
    write_private(&path, b"deliberately malformed");
    assert!(matches!(
        DeviceKey::open_or_create(&dir),
        Err(DeviceKeyError::InsecureDirectory)
    ));

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(
        DeviceKey::open_or_create(&dir),
        Err(DeviceKeyError::InsecureFile)
    ));

    fs::rename(&path, dir.join("target")).unwrap();
    fs::set_permissions(dir.join("target"), fs::Permissions::from_mode(0o600)).unwrap();
    symlink("target", &path).unwrap();
    assert!(matches!(
        DeviceKey::open_or_create(&dir),
        Err(DeviceKeyError::InsecureFile)
    ));

    let alias = scratch.path().join("alias");
    symlink(&dir, &alias).unwrap();
    for path in [&alias, &alias.join(""), &alias.join(".")] {
        assert!(matches!(
            DeviceKey::open_or_create(path),
            Err(DeviceKeyError::InsecureDirectory)
        ));
    }
}

#[test]
fn rfc8410_v1_and_v2_decode_to_the_stated_public_key() {
    let dir = private_scratch();
    let path = dir.path().join("device.key");
    for pem in [
        include_bytes!("fixtures/rfc8410-v1.pem").as_slice(),
        include_bytes!("fixtures/rfc8410-v2.pem").as_slice(),
    ] {
        write_private(&path, pem);
        let device = DeviceKey::open_or_create(dir.path()).unwrap();
        assert_eq!(device.public_key(), RFC_PUBLIC_KEY);
        let still_on_disk = Zeroizing::new(fs::read(&path).unwrap());
        assert!(
            still_on_disk.as_slice() == pem,
            "existing key bytes changed"
        );
    }
}

#[test]
fn version_two_requires_the_embedded_public_key_to_match() {
    let dir = private_scratch();
    let path = dir.path().join("device.key");
    let mismatched = KeypairBytes {
        secret_key: [1; 32],
        public_key: Some(PublicKeyBytes(deve_ledger::public_key(&[2; 32]).0)),
    };
    let pem = mismatched.to_pkcs8_pem(LineEnding::LF).unwrap();
    write_private(&path, pem.as_bytes());
    assert!(matches!(
        DeviceKey::open_or_create(dir.path()),
        Err(DeviceKeyError::InvalidKey)
    ));
}
