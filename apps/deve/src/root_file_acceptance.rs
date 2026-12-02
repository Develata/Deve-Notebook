//! Go age fixture, the production writer, init adoption, and file/card restore.
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;

use crate::paper_card::{CardError, PaperCard, RestoreError};
use crate::root_payload::{PayloadError, RootPayload};
use crate::test_support::{Process, wait_until, worker};
use deve_ledger::Descriptor;
use deve_model::RepoId;
use tempfile::tempdir;

use super::{
    self as root_file, FileRestoreError, IdentityConflict, InitRootError, Passphrase,
    RootFileError, UnlockOptions, encrypt, open_or_create_for_init,
};

const R1: &[u8] = include_bytes!("../tests/fixtures/root-payload-v1.bin");
const GO18: &[u8] = include_bytes!("../tests/fixtures/go-logn18.age");

fn passphrase() -> Passphrase {
    Passphrase::from(include_str!("../tests/fixtures/go-logn18.passphrase").trim_end())
}

fn descriptor(payload: &RootPayload) -> Descriptor {
    Descriptor {
        root_key: payload.public_key(),
        nonce: payload.nonce(),
    }
}

#[test]
fn init_retry_adopts_the_root_published_before_a_pin() {
    if let Some((scratch, _)) = worker() {
        let root = scratch.join("root.age");
        let payload =
            open_or_create_for_init(&root, None, None, passphrase(), UnlockOptions::Standard)
                .unwrap();
        fs::write(scratch.join("pin"), payload.repo_id().0).unwrap();
        return;
    }
    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    let root = scratch.join("root.age");
    let test = "root_file::acceptance::init_retry_adopts_the_root_published_before_a_pin";
    let mut creator = Process::spawn(test, scratch, "creator", "linked", "");
    wait_until(|| scratch.join("creator.linked").exists());
    assert_eq!(creator.kill().signal(), Some(libc::SIGKILL));
    assert!(!scratch.join("pin").exists());

    let original = fs::read(&root).unwrap();
    let inode = root.metadata().unwrap().ino();
    assert_eq!(root.metadata().unwrap().nlink(), 2);
    let mut retry = Process::spawn(test, scratch, "retry", "", "");
    retry.wait_success();

    let bytes = root_file::open(&root, passphrase(), UnlockOptions::Standard).unwrap();
    let payload = RootPayload::decode(&bytes).unwrap();
    assert_eq!(fs::read(scratch.join("pin")).unwrap(), payload.repo_id().0);
    assert!(!scratch.join("retry.generating").exists());
    assert!(scratch.join("retry.directory-synced").is_file());
    assert_eq!(fs::read(&root).unwrap(), original);
    assert_eq!(root.metadata().unwrap().ino(), inode);
    assert_eq!(root.metadata().unwrap().nlink(), 1);
}

#[test]
fn pinned_init_refuses_another_repository_and_accepts_the_matching_identity() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    let pinned = RootPayload::decode(R1).unwrap().repo_id();
    let other = RootPayload::from_seed(&[2; 32], [5; 16]);
    let options = UnlockOptions::Standard;
    assert_ne!(pinned, other.repo_id());
    root_file::seal_at::<4>(&root, &other.encode(), passphrase(), options).unwrap();
    let original = fs::read(&root).unwrap();

    assert!(matches!(
        open_or_create_for_init(&root, Some(pinned), None, passphrase(), options),
        Err(InitRootError::Payload(PayloadError::PinMismatch))
    ));
    let matched =
        open_or_create_for_init(&root, Some(other.repo_id()), None, passphrase(), options).unwrap();
    assert_eq!(matched.repo_id(), other.repo_id());
    assert_eq!(matched.public_key(), other.public_key());
    assert_eq!(matched.nonce(), other.nonce());
    assert_eq!(fs::read(&root).unwrap(), original);
}

#[test]
fn pinned_init_requires_restore_before_generating_or_publishing() {
    if let Some((scratch, _)) = worker() {
        let root = scratch.join("root.age");
        let pin = RootPayload::decode(R1).unwrap().repo_id();
        let options = UnlockOptions::Standard;
        let result = open_or_create_for_init(&root, Some(pin), None, passphrase(), options);
        assert!(!root.exists(), "pinned init published a new identity");
        assert!(matches!(result, Err(InitRootError::IdentityNeedsRestore)));
        assert!(matches!(
            open_or_create_for_init(
                &scratch.join("missing").join("root.age"),
                Some(pin),
                None,
                passphrase(),
                options,
            ),
            Err(InitRootError::IdentityNeedsRestore)
        ));
        return;
    }
    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    let test =
        "root_file::acceptance::pinned_init_requires_restore_before_generating_or_publishing";
    Process::spawn(test, scratch, "retry", "", "").wait_success();
    assert!(!scratch.join("retry.temp-created").exists());
    assert!(!scratch.join("retry.generating").exists());
    assert!(!scratch.join("root.age").exists());
}

#[test]
fn descriptor_only_init_requires_restore_before_generating_or_publishing() {
    if let Some((scratch, _)) = worker() {
        let root = scratch.join("root.age");
        let descriptor = descriptor(&RootPayload::decode(R1).unwrap());
        let result = open_or_create_for_init(
            &root,
            None,
            Some(descriptor),
            passphrase(),
            UnlockOptions::Standard,
        );
        assert!(
            !root.exists(),
            "descriptor-only init published a new identity"
        );
        assert!(matches!(result, Err(InitRootError::IdentityNeedsRestore)));
        return;
    }
    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    let test = "root_file::acceptance::descriptor_only_init_requires_restore_before_generating_or_publishing";
    Process::spawn(test, scratch, "retry", "", "").wait_success();
    assert!(!scratch.join("retry.temp-created").exists());
    assert!(!scratch.join("retry.generating").exists());
    assert!(!scratch.join("root.age").exists());
}

#[test]
fn descriptor_only_init_refuses_another_repository() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    let expected = RootPayload::decode(R1).unwrap();
    let other = RootPayload::from_seed(&[2; 32], [5; 16]);
    let options = UnlockOptions::Standard;
    assert_ne!(expected.repo_id(), other.repo_id());
    root_file::seal_at::<4>(&root, &other.encode(), passphrase(), options).unwrap();
    let original = fs::read(&root).unwrap();

    assert!(matches!(
        open_or_create_for_init(
            &root,
            None,
            Some(descriptor(&expected)),
            passphrase(),
            options
        ),
        Err(InitRootError::Payload(PayloadError::PinMismatch))
    ));
    assert_eq!(fs::read(&root).unwrap(), original);
}

#[test]
fn init_refuses_a_conflicting_pin_and_descriptor_before_opening_the_root() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    fs::write(&root, b"malformed root").unwrap();
    let expected = RootPayload::decode(R1).unwrap();
    let other = RootPayload::from_seed(&[2; 32], [5; 16]);
    assert_ne!(expected.repo_id(), other.repo_id());

    assert!(matches!(
        open_or_create_for_init(
            &root,
            Some(other.repo_id()),
            Some(descriptor(&expected)),
            passphrase(),
            UnlockOptions::Standard,
        ),
        Err(InitRootError::IdentityConflict(IdentityConflict))
    ));
    // Init can only open the root after acquiring this publication lock.
    assert!(!scratch.path().join(".root.age.lock").exists());
}

#[test]
fn init_treats_an_agreeing_pin_and_descriptor_as_a_pin() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    let expected = RootPayload::decode(R1).unwrap();
    let pin = Some(expected.repo_id());
    let descriptor = Some(descriptor(&expected));
    let options = UnlockOptions::Standard;
    root_file::seal_at::<4>(&root, R1, passphrase(), options).unwrap();

    let matched = open_or_create_for_init(&root, pin, descriptor, passphrase(), options).unwrap();
    assert_eq!(matched.repo_id(), expected.repo_id());
    assert_eq!(matched.public_key(), expected.public_key());
    assert_eq!(matched.nonce(), expected.nonce());

    fs::remove_file(&root).unwrap();
    assert!(matches!(
        open_or_create_for_init(&root, pin, descriptor, passphrase(), options),
        Err(InitRootError::IdentityNeedsRestore)
    ));
    assert!(!root.exists());
}

#[test]
fn concurrent_inits_return_one_identity() {
    if let Some((scratch, slot)) = worker() {
        let payload = open_or_create_for_init(
            &scratch.join("root.age"),
            None,
            None,
            passphrase(),
            UnlockOptions::Standard,
        )
        .unwrap();
        fs::write(scratch.join(format!("{slot}.pin")), payload.repo_id().0).unwrap();
        return;
    }
    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    let test = "root_file::acceptance::concurrent_inits_return_one_identity";
    let mut first = Process::spawn(test, scratch, "first", "temp-created", "");
    wait_until(|| scratch.join("first.temp-created").exists());
    let mut second = Process::spawn(test, scratch, "second", "", ".root.age.lock");
    wait_until(|| scratch.join("second.blocked").exists());
    fs::write(scratch.join("first.continue"), []).unwrap();
    first.wait_success();
    second.wait_success();

    assert!(scratch.join("first.generating").is_file());
    assert!(!scratch.join("second.generating").exists());
    assert_eq!(
        fs::read(scratch.join("first.pin")).unwrap(),
        fs::read(scratch.join("second.pin")).unwrap()
    );
}

#[test]
fn init_retry_with_wrong_passphrase_refuses_without_generating() {
    if let Some((scratch, _)) = worker() {
        let result = open_or_create_for_init(
            &scratch.join("root.age"),
            None,
            None,
            Passphrase::from("wrong"),
            UnlockOptions::Standard,
        );
        assert!(matches!(
            result,
            Err(InitRootError::File(
                RootFileError::WrongPassphraseOrDamagedStanza
            ))
        ));
        return;
    }
    let scratch = tempdir().unwrap();
    let scratch = scratch.path();
    let root = scratch.join("root.age");
    root_file::seal_at::<4>(&root, R1, passphrase(), UnlockOptions::Standard).unwrap();
    let original = fs::read(&root).unwrap();
    let test = "root_file::acceptance::init_retry_with_wrong_passphrase_refuses_without_generating";
    let mut retry = Process::spawn(test, scratch, "retry", "", "");
    retry.wait_success();
    assert!(!scratch.join("retry.generating").exists());
    assert_eq!(fs::read(&root).unwrap(), original);
}

#[test]
fn init_refuses_an_authenticated_payload_with_a_wrong_repo_id() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    let mut malformed = R1.to_vec();
    *malformed.last_mut().unwrap() ^= 1;
    root_file::seal_at::<4>(&root, &malformed, passphrase(), UnlockOptions::Standard).unwrap();
    let original = fs::read(&root).unwrap();
    assert!(matches!(
        open_or_create_for_init(&root, None, None, passphrase(), UnlockOptions::Standard),
        Err(InitRootError::Payload(PayloadError::RepoMismatch))
    ));
    assert_eq!(fs::read(&root).unwrap(), original);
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
    let leftover = scratch.path().join(".root.age.0123456789abcdef.tmp");
    fs::write(&leftover, b"left by an earlier publication").unwrap();
    card.restore(pin, &root, passphrase(), UnlockOptions::Standard)
        .unwrap();
    assert_eq!(
        fs::read(&leftover).expect("card restore removed a pre-existing temporary file"),
        b"left by an earlier publication"
    );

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
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let backup = backups.join("backup.age");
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
fn restore_accepts_user_named_backups_through_an_ancestor_symlink() {
    let scratch = tempdir().unwrap();
    let real = scratch.path().join("real");
    fs::create_dir_all(real.join("backups")).unwrap();
    let alias = scratch.path().join("alias");
    symlink(&real, &alias).unwrap();
    let backups = alias.join("backups");
    let pin = RootPayload::decode(R1).unwrap().repo_id();
    let options = UnlockOptions::Standard;
    let mut encrypted = Vec::new();
    encrypt::<4>(&mut encrypted, R1, passphrase()).unwrap();
    for (name, destination) in [
        ("Root.age", "root.age"),
        ("root backup.age", "spaces.age"),
        ("root (1).age", "parentheses.age"),
    ] {
        let source = backups.join(name);
        let destination = scratch.path().join(destination);
        fs::write(&source, &encrypted).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            root_file::open(&source, passphrase(), options),
            Err(RootFileError::Io(error)) if error.kind() == io::ErrorKind::InvalidInput
        ));
        root_file::restore(
            &source,
            &destination,
            pin,
            passphrase(),
            passphrase(),
            options,
        )
        .unwrap_or_else(|error| panic!("restoring {name}: {error}"));
        let restored = root_file::open(&destination, passphrase(), options).unwrap();
        assert!(restored.as_slice() == R1, "wrong payload from {name}");
    }
}

fn restore_fixture(source: &Path, destination: &Path) -> Result<(), FileRestoreError> {
    root_file::restore(
        source,
        destination,
        RootPayload::decode(R1).unwrap().repo_id(),
        passphrase(),
        passphrase(),
        UnlockOptions::Standard,
    )
}

#[test]
fn restore_preserves_leftovers_until_init() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let source = backups.join("backup.age");
    let destination = scratch.path().join("root.age");
    root_file::seal_at::<4>(&source, R1, passphrase(), UnlockOptions::Standard).unwrap();

    let leftover = scratch.path().join(".root.age.0123456789abcdef.tmp");
    let original = b"left by an earlier publication";
    fs::write(&leftover, original).unwrap();
    for stage in ["first restore", "restore retry"] {
        restore_fixture(&source, &destination).unwrap();
        assert_eq!(
            fs::read(&leftover).unwrap_or_else(|error| panic!("{stage}: {error}")),
            original,
            "{stage} changed the leftover"
        );
        // The backup directory, final file, lock and pre-existing leftover.
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 4, "{stage}");
    }

    let pin = RootPayload::decode(R1).unwrap().repo_id();
    let adopted = open_or_create_for_init(
        &destination,
        Some(pin),
        None,
        passphrase(),
        UnlockOptions::Standard,
    )
    .unwrap();
    assert!(adopted.encode().as_slice() == R1);
    assert!(!leftover.exists());
}

fn assert_refuses_restore_source(source: &Path, destination: &Path) -> FileRestoreError {
    let mut encrypted = Vec::new();
    encrypt::<4>(&mut encrypted, R1, passphrase()).unwrap();
    fs::write(source, &encrypted).unwrap();
    let source_inode = source.metadata().unwrap().ino();
    let destination_existed = destination.exists();

    let result = restore_fixture(source, destination);

    let backup = fs::read(source);
    assert!(
        backup.as_ref().is_ok_and(|bytes| bytes == &encrypted),
        "{source:?}: source bytes changed or missing ({:?}), restore: {result:?}",
        backup.err()
    );
    assert_eq!(source.metadata().unwrap().ino(), source_inode);
    assert_eq!(destination.exists(), destination_existed, "{result:?}");
    assert!(
        !destination.with_file_name(".root.age.lock").exists(),
        "{result:?}"
    );
    assert!(
        matches!(&result, Err(FileRestoreError::File(RootFileError::Io(error)))
            if error.kind() == io::ErrorKind::InvalidInput),
        "{source:?}: {result:?}"
    );
    result.unwrap_err()
}

#[test]
fn restore_refuses_a_source_in_the_destination_directory() {
    if let Some((scratch, _)) = worker() {
        assert_refuses_restore_source(&scratch.join("backup.age"), &scratch.join("root.age"));
        return;
    }
    let scratch = tempdir().unwrap();
    let test = "root_file::acceptance::restore_refuses_a_source_in_the_destination_directory";
    let mut restore = Process::spawn(test, scratch.path(), "restore", "", "");
    restore.wait_success();
    assert!(!scratch.path().join("restore.deriving").exists());
}

#[test]
fn restore_refuses_a_source_in_the_destination_directory_through_an_ancestor_alias() {
    let scratch = tempdir().unwrap();
    let real = scratch.path().join("real");
    fs::create_dir_all(real.join("state")).unwrap();
    let alias = scratch.path().join("alias");
    symlink(&real, &alias).unwrap();
    let error = assert_refuses_restore_source(
        &alias.join("state/backup.age"),
        &real.join("state/root.age"),
    );
    assert!(
        error
            .to_string()
            .contains("Retry from a separate backup directory"),
        "{error}"
    );
}

#[test]
fn restore_refuses_its_temporary_names_in_another_directory() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let destination = scratch.path().join("root.age");
    for name in [
        ".root.age.0123456789abcdef.tmp",
        ".ROOT.AGE.0123456789ABCDEF.TMP",
    ] {
        assert_refuses_restore_source(&backups.join(name), &destination);
    }
}

#[test]
fn restore_refuses_its_lock_name_in_another_directory() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    assert_refuses_restore_source(
        &backups.join(".ROOT.AGE.lock"),
        &scratch.path().join("root.age"),
    );
}

#[test]
fn restore_accepts_another_finals_lock_and_temporary_names() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let destination = scratch.path().join("root.age");
    let mut encrypted = Vec::new();
    encrypt::<4>(&mut encrypted, R1, passphrase()).unwrap();
    let names = [".other.age.lock", ".other.age.0123456789abcdef.tmp"];
    let results = names.map(|name| {
        let source = backups.join(name);
        fs::write(&source, &encrypted).unwrap();
        let result = restore_fixture(&source, &destination);
        assert_eq!(fs::read(source).unwrap(), encrypted);
        result
    });
    assert!(results.iter().all(Result::is_ok), "{names:?}: {results:?}");
    let restored = root_file::open(&destination, passphrase(), UnlockOptions::Standard).unwrap();
    assert!(restored.as_slice() == R1);
}

#[test]
fn restore_refuses_its_final_name_before_publication() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("root.age");
    assert_refuses_restore_source(&root, &root);
}

#[test]
fn restore_refuses_a_symlink_or_non_directory_as_its_source_parent() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let backup = backups.join("backup.age");
    root_file::seal_at::<4>(&backup, R1, passphrase(), UnlockOptions::Standard).unwrap();
    let alias = scratch.path().join("alias");
    symlink(&backups, &alias).unwrap();
    let cycle = scratch.path().join("cycle");
    symlink(&cycle, &cycle).unwrap();
    let destination = scratch.path().join("root.age");

    for (parent, expected_errnos) in [
        (alias, &[libc::ENOTDIR, libc::ELOOP][..]),
        (backup, &[libc::ENOTDIR][..]),
        (cycle.join("backups"), &[libc::ELOOP][..]),
    ] {
        let result = restore_fixture(&parent.join("backup.age"), &destination);
        assert!(
            matches!(&result, Err(FileRestoreError::File(RootFileError::UnsafePath(error)))
                if error.raw_os_error().is_some_and(|errno| expected_errnos.contains(&errno))),
            "{parent:?}: {result:?}"
        );
        assert!(!destination.exists());
        assert!(!scratch.path().join(".root.age.lock").exists());
    }
}

#[test]
fn restore_limits_source_ciphertext_before_parsing() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let source = backups.join("backup.age");
    let destination = scratch.path().join("root.age");
    let bytes = [b'X'; 8_193];

    fs::write(&source, &bytes[..8_192]).unwrap();
    assert!(matches!(
        restore_fixture(&source, &destination),
        Err(FileRestoreError::File(RootFileError::MalformedHeader))
    ));
    fs::write(&source, bytes).unwrap();
    assert!(matches!(
        restore_fixture(&source, &destination),
        Err(FileRestoreError::File(RootFileError::CiphertextTooLarge))
    ));
    assert!(!destination.exists());
    assert!(!scratch.path().join(".root.age.lock").exists());
}

#[test]
fn restore_refuses_a_symlink_source() {
    let scratch = tempdir().unwrap();
    let backup = scratch.path().join("backup.age");
    let source = scratch.path().join("alias.age");
    let destination = scratch.path().join("root.age");
    root_file::seal_at::<4>(&backup, R1, passphrase(), UnlockOptions::Standard).unwrap();
    symlink(&backup, &source).unwrap();

    let result = restore_fixture(&source, &destination);
    assert!(
        matches!(&result, Err(FileRestoreError::File(RootFileError::Io(error)))
            if error.raw_os_error() == Some(libc::ELOOP)),
        "{result:?}"
    );
    assert!(!destination.exists());
    assert!(!scratch.path().join(".root.age.lock").exists());
}

#[test]
fn restore_refuses_a_fifo_source_without_waiting_for_a_writer() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let source = backups.join("backup.age");
    let destination = scratch.path().join("root.age");
    let fifo = std::ffi::CString::new(source.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: fifo is a valid C string in this test's private directory.
    #[allow(unsafe_code)]
    let status = unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) };
    assert_eq!(status, 0, "{}", io::Error::last_os_error());
    let (done, result) = std::sync::mpsc::channel();
    let target = destination.clone();
    std::thread::spawn(move || done.send(restore_fixture(&source, &target)).unwrap());

    let result = result
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("restore waited for a FIFO writer");
    assert!(
        matches!(&result, Err(FileRestoreError::File(RootFileError::Io(error)))
            if error.kind() == io::ErrorKind::InvalidInput),
        "{result:?}"
    );
    assert!(!destination.exists());
    assert!(!scratch.path().join(".root.age.lock").exists());
}

#[test]
fn restore_refuses_source_paths_with_trailing_separators() {
    let scratch = tempdir().unwrap();
    let backup = scratch.path().join("backup.age");
    let destination = scratch.path().join("root.age");
    root_file::seal_at::<4>(&backup, R1, passphrase(), UnlockOptions::Standard).unwrap();

    for suffix in ["/", "/."] {
        let mut source = backup.as_os_str().to_owned();
        source.push(suffix);
        let result = restore_fixture(Path::new(&source), &destination);
        assert!(
            matches!(&result, Err(FileRestoreError::File(RootFileError::Io(error)))
                if error.kind() == io::ErrorKind::InvalidInput),
            "{source:?}: {result:?}"
        );
        assert!(!destination.exists());
        assert!(!scratch.path().join(".root.age.lock").exists());
    }
}

#[test]
fn restore_refuses_a_noncanonical_destination() {
    let scratch = tempdir().unwrap();
    let backups = scratch.path().join("backups");
    fs::create_dir(&backups).unwrap();
    let source = backups.join("backup.age");
    let destination = scratch.path().join("Root.age");
    let pin = RootPayload::decode(R1).unwrap().repo_id();
    let options = UnlockOptions::Standard;
    root_file::seal_at::<4>(&source, R1, passphrase(), options).unwrap();

    assert!(matches!(
        root_file::restore(&source, &destination, pin, passphrase(), passphrase(), options),
        Err(FileRestoreError::File(RootFileError::Io(error)))
            if error.kind() == io::ErrorKind::InvalidInput
    ));
    assert!(!destination.exists());
    assert!(!scratch.path().join(".Root.age.lock").exists());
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
