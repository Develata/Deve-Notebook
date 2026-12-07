//! Device-key filesystem and PKCS#8 acceptance.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

use deve_app::device::{DeviceKey, DeviceKeyError, Domain, KeyStore};
use deve_model::{
    ActorId, BranchId, DocId, Frontier, IntentId, Op, OpId, Payload, RepoId, SignerKey, Target,
};
use ed25519::pkcs8::PrivateKeyInfo;
use ed25519::pkcs8::{
    EncodePrivateKey, KeypairBytes, PublicKeyBytes,
    spki::der::{SecretDocument, Tag, pem::LineEnding},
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
    let (label, der) = SecretDocument::from_pem(&pem).unwrap();
    assert_eq!(label, "PRIVATE KEY");
    let stored = PrivateKeyInfo::try_from(der.as_bytes()).unwrap();
    assert!(stored.public_key.is_none(), "writer emits PKCS#8 v1");
    // The fixed v1 SEQUENCE starts with the ASN.1 INTEGER 0, independently
    // of the decoded version above (which PrivateKeyInfo derives from fields).
    assert_eq!(
        &der.as_bytes()[..5],
        &[Tag::Sequence.octet(), 46, Tag::Integer.octet(), 1, 0]
    );
    let reopened = DeviceKey::open_or_create(&dir).unwrap();
    let public = first.public_key();
    assert_eq!(public, reopened.public_key());
    assert!(deve_ledger::key_is_valid(&public));

    let grant = OpId([5; 32]);
    let mut op = Op {
        rules: deve_ledger::RULES_V1,
        repo: RepoId([1; 32]),
        target: Target::Doc(DocId::from_u64(2)),
        branch: BranchId::MAIN,
        signer: public,
        author: ActorId([3; 32]),
        grant: Some(grant),
        intent: IntentId([4; 16]),
        parents: Frontier::root(),
        auth_deps: Frontier::from([grant]),
        payload: Payload::Insert {
            pos: 0,
            text: String::new(),
        },
    };
    let overhead = deve_ledger::encode(&op).len();
    op.payload = Payload::Insert {
        pos: 0,
        text: "a".repeat(deve_ledger::MAX_BODY_LEN - overhead),
    };
    let message = deve_ledger::encode(&op);
    assert_eq!(message.len(), 1024 * 1024);
    assert_eq!(deve_ledger::decode_body(&message).unwrap().op, op);
    deve_ledger::check_static(&op, deve_ledger::op_id(&message)).unwrap();
    let signature = reopened.sign(Domain::OpSig, &message).unwrap();
    deve_ledger::verify_op(&message, &public, &signature).unwrap();
    assert!(deve_ledger::verify_ed25519(&message, &public, &signature).is_err());
}

#[test]
fn refuses_fifo_without_waiting_for_a_writer() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let dir = private_scratch();
    let fifo = dir.path().join("device.key");
    let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: name is a valid C string in this test's private directory.
    #[allow(unsafe_code)]
    let status = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(status, 0);
    let path = dir.path().to_owned();
    let (done, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(DeviceKey::open_or_create(&path)).unwrap());
    assert!(matches!(
        result
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
        Err(DeviceKeyError::InsecureFile)
    ));
}

#[cfg(target_os = "macos")]
fn set_macos_acl(path: &Path, entry: &str) {
    use std::ffi::CString;
    use std::io;
    use std::os::fd::AsRawFd;

    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn acl_from_text(text: *const libc::c_char) -> *mut libc::c_void;
        fn acl_set_fd(fd: libc::c_int, acl: *mut libc::c_void) -> libc::c_int;
        fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    }

    let file = fs::File::open(path).unwrap();
    let text = CString::new(format!("!#acl 1\n{entry}")).unwrap();
    // SAFETY: text is NUL-terminated, file is live, and the non-null ACL is
    // owned by this function until acl_free.
    #[allow(unsafe_code)]
    unsafe {
        let acl = acl_from_text(text.as_ptr());
        assert!(!acl.is_null(), "{entry}: {}", io::Error::last_os_error());
        let status = acl_set_fd(file.as_raw_fd(), acl);
        let error = io::Error::last_os_error();
        acl_free(acl);
        assert_eq!(status, 0, "{}: {error}", path.display());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_inherited_acl_is_refused_on_directory_and_file() {
    let scratch = private_scratch();
    set_macos_acl(
        scratch.path(),
        "group::everyone::allow,file_inherit,directory_inherit:read",
    );
    let dir = scratch.path().join("device");
    assert!(matches!(
        DeviceKey::open_or_create(&dir),
        Err(DeviceKeyError::InsecureDirectory)
    ));
    assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
    assert!(fs::read_dir(&dir).unwrap().next().is_none());

    let key = dir.join("device.key");
    write_private(&key, include_bytes!("fixtures/rfc8410-v1.pem"));
    set_macos_acl(&dir, "");
    assert_eq!(key.metadata().unwrap().mode() & 0o777, 0o600);
    assert!(matches!(
        DeviceKey::open_or_create(&dir),
        Err(DeviceKeyError::InsecureFile)
    ));

    set_macos_acl(&key, "group::everyone::deny:execute");
    assert_eq!(
        DeviceKey::open_or_create(&dir).unwrap().public_key(),
        RFC_PUBLIC_KEY
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_owner_allow_acl_is_accepted_on_directory_and_file() {
    let dir = private_scratch();
    let key = dir.path().join("device.key");
    write_private(&key, include_bytes!("fixtures/rfc8410-v1.pem"));
    let owner = dir.path().metadata().unwrap().uid();
    let entry = format!("user:::{owner}:allow:read");
    set_macos_acl(dir.path(), &entry);
    set_macos_acl(&key, &entry);

    assert_eq!(
        DeviceKey::open_or_create(dir.path()).unwrap().public_key(),
        RFC_PUBLIC_KEY
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_posix_acl_xattr_is_refused_even_with_a_zero_mask() {
    use std::os::fd::AsRawFd;

    let dir = private_scratch();
    let key = dir.path().join("device.key");
    write_private(&key, include_bytes!("fixtures/rfc8410-v1.pem"));
    let file = fs::File::open(&key).unwrap();
    let other = file.metadata().unwrap().uid() ^ 1;
    let mut acl = 2_u32.to_le_bytes().to_vec();
    for (tag, permission, id) in [
        (1_u16, 6_u16, u32::MAX),
        (2, 4, other),
        (4, 0, u32::MAX),
        (16, 0, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(permission.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    // SAFETY: the file is live and acl is valid for reads up to its length.
    #[allow(unsafe_code)]
    let status = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            c"system.posix_acl_access".as_ptr(),
            acl.as_ptr().cast(),
            acl.len(),
            0,
        )
    };
    assert_eq!(status, 0, "{}", std::io::Error::last_os_error());
    assert_eq!(key.metadata().unwrap().mode() & 0o777, 0o600);
    assert!(matches!(
        DeviceKey::open_or_create(dir.path()),
        Err(DeviceKeyError::InsecureFile)
    ));
}

#[test]
fn directory_and_file_permissions_are_checked_before_parsing() {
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
}

#[test]
fn refuses_key_file_symlink() {
    let dir = private_scratch();
    write_private(
        &dir.path().join("target"),
        include_bytes!("fixtures/rfc8410-v1.pem"),
    );
    symlink("target", dir.path().join("device.key")).unwrap();
    assert!(matches!(
        DeviceKey::open_or_create(dir.path()),
        Err(DeviceKeyError::InsecureFile)
    ));
    assert!(matches!(
        DeviceKey::open(dir.path()),
        Err(DeviceKeyError::InsecureFile)
    ));
}

#[test]
fn refuses_directory_symlink() {
    let scratch = private_scratch();
    write_private(
        &scratch.path().join("device.key"),
        include_bytes!("fixtures/rfc8410-v1.pem"),
    );
    assert_eq!(
        DeviceKey::open(scratch.path()).unwrap().public_key(),
        RFC_PUBLIC_KEY
    );
    let alias = scratch.path().join("alias");
    symlink(scratch.path(), &alias).unwrap();
    assert!(matches!(
        DeviceKey::open_or_create(&alias),
        Err(DeviceKeyError::InsecureDirectory)
    ));
    assert!(matches!(
        DeviceKey::open(&alias),
        Err(DeviceKeyError::InsecureDirectory)
    ));
}

#[test]
fn refuses_directory_paths_ending_in_slash() {
    assert_refuses_directory_suffix("/");
}

#[test]
fn refuses_directory_paths_ending_in_slash_dot() {
    assert_refuses_directory_suffix("/.");
}

fn assert_refuses_directory_suffix(suffix: &str) {
    let scratch = private_scratch();
    let alias = scratch.path().join("alias");
    symlink(scratch.path(), &alias).unwrap();
    for target in [scratch.path(), &alias, &scratch.path().join("missing")] {
        let mut raw = target.as_os_str().to_owned();
        raw.push(suffix);
        let result = DeviceKey::open_or_create(Path::new(&raw));
        assert!(
            matches!(&result, Err(DeviceKeyError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidInput),
            "{raw:?}: {:?}",
            result.err()
        );
        let result = DeviceKey::open(Path::new(&raw));
        assert!(
            matches!(&result, Err(DeviceKeyError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidInput),
            "{raw:?}: {:?}",
            result.err()
        );
    }
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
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

#[test]
fn independently_generated_device_keys_are_distinct() {
    let first = private_scratch();
    let second = private_scratch();
    assert_ne!(
        DeviceKey::open_or_create(first.path())
            .unwrap()
            .public_key(),
        DeviceKey::open_or_create(second.path())
            .unwrap()
            .public_key(),
    );
}
