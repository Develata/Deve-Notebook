//! P6 runtime-directory and socket checks, isolated from the account home.
#![cfg(unix)]

use std::fs::{self, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Output;
use std::process::{Command, ExitStatus};
use std::sync::{PoisonError, RwLock, RwLockReadGuard};

use deve_app::endpoint::{publish, remove_if_same};
use deve_local::endpoint::{
    MAX_PATH_BYTES, Refusal, SocketName, check, check_with, resolve, socket_path,
};
use deve_local::launch;
use deve_model::RepoId;
use deve_model::code::Code;
use deve_model::wire::{EndpointReason as Reason, StartFailure};

/// While a thread of this process spawns a child, the child holds a copy of every
/// descriptor the process has open until it has exec'd, and `CLOEXEC` does not
/// shorten that. A listener that another test thread has just dropped therefore
/// stays connectable for the length of the spawn, and `publish` takes it for a live
/// one. Every spawn holds the lock exclusively and waits for its child; a test that
/// needs a dropped listener to refuse holds it shared.
static SPAWN: RwLock<()> = RwLock::new(());

fn no_spawn() -> RwLockReadGuard<'static, ()> {
    SPAWN.read().unwrap_or_else(PoisonError::into_inner)
}

trait Spawn {
    fn spawned_status(&mut self) -> std::io::Result<ExitStatus>;
    #[cfg(target_os = "macos")]
    fn spawned_output(&mut self) -> std::io::Result<Output>;
}

impl Spawn for Command {
    fn spawned_status(&mut self) -> std::io::Result<ExitStatus> {
        let _alone = SPAWN.write().unwrap_or_else(PoisonError::into_inner);
        Command::status(self)
    }
    #[cfg(target_os = "macos")]
    fn spawned_output(&mut self) -> std::io::Result<Output> {
        let _alone = SPAWN.write().unwrap_or_else(PoisonError::into_inner);
        Command::output(self)
    }
}

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, Permissions::from_mode(bits)).unwrap();
}

fn scratch() -> tempfile::TempDir {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    mode(dir.path(), 0o700);
    dir
}

fn private(path: &Path) {
    fs::create_dir(path).unwrap();
    mode(path, 0o700);
}

fn owner(path: &Path) -> u32 {
    path.metadata().unwrap().uid()
}

fn refused(error: Refusal, path: &Path, reason: Reason) {
    assert_eq!(error.path, path);
    assert_eq!(error.reason, reason);
    let failure = StartFailure::from(error);
    assert_eq!(failure.code, Code::EndpointRefused);
    assert_eq!(failure.detail.path.unwrap().0, path.as_os_str().as_bytes());
    assert_eq!(failure.detail.errno.is_some(), reason == Reason::Io);
    assert_eq!(failure.detail.reason, Some(reason));
    assert_eq!(failure.detail.found, None);
}

#[test]
fn missing_leaf_and_non_directory_components() {
    let base = scratch();
    let uid = owner(base.path());
    let path = base.path().join("run");
    refused(check(&path, uid).unwrap_err(), &path, Reason::Missing);
    assert!(!path.exists());
    fs::write(&path, "data").unwrap();
    refused(check(&path, uid).unwrap_err(), &path, Reason::NotADirectory);
    refused(
        check(&path.join("run"), uid).unwrap_err(),
        &path.canonicalize().unwrap(),
        Reason::NotADirectory,
    );
    refused(
        check(&path.join("mid/run"), uid).unwrap_err(),
        &path.canonicalize().unwrap(),
        Reason::NotADirectory,
    );
    let cycle = base.path().join("cycle");
    symlink("cycle", &cycle).unwrap();
    let through_cycle = cycle.join("run");
    refused(
        check(&through_cycle, uid).unwrap_err(),
        &through_cycle,
        Reason::NotADirectory,
    );
}

#[test]
fn final_symlink_is_never_followed() {
    let base = scratch();
    let uid = owner(base.path());
    let real = base.path().canonicalize().unwrap();
    private(&base.path().join("valid-target"));
    for target in ["valid-target", "missing"] {
        let link = base.path().join("link");
        symlink(target, &link).unwrap();
        for spelling in [link.clone(), link.join(""), link.join(".")] {
            refused(
                check(&spelling, uid).unwrap_err(),
                &link,
                Reason::NotADirectory,
            );
            assert_eq!(resolve(&spelling).unwrap(), real.join("link"));
        }
        fs::remove_file(link).unwrap();
    }
}

#[test]
fn resolve_relative_and_non_normal_endings() {
    let cwd = Path::new(".").canonicalize().unwrap();
    assert_eq!(resolve(Path::new("run")).unwrap(), cwd.join("run"));
    for path in [".", "src/..", "/"].map(Path::new) {
        assert_eq!(resolve(path).unwrap(), path.canonicalize().unwrap());
    }
}

#[test]
fn swap_ancestor_after_resolution() {
    let base = scratch();
    let root = base.path().canonicalize().unwrap();
    let uid = owner(&root);
    let a = root.join("a");
    let other = root.join("other");
    for tree in [&a, &other] {
        private(tree);
        private(&tree.join("b"));
        let run = tree.join("b/run");
        private(&run);
        assert_eq!(check(&run, uid).unwrap().path(), run);
    }
    let result = check_with(&a.join("b/run"), uid, || {
        fs::rename(&a, root.join("old")).unwrap();
        symlink(&other, &a).unwrap();
    });
    refused(result.unwrap_err(), &a, Reason::NotADirectory);
}

#[test]
fn swap_leaf_after_resolution() {
    let base = scratch();
    let root = base.path().canonicalize().unwrap();
    let uid = owner(&root);
    let run = root.join("run");
    let other = root.join("other");
    private(&run);
    private(&other);
    check(&run, uid).unwrap();
    check(&other, uid).unwrap();
    let result = check_with(&run, uid, || {
        fs::rename(&run, root.join("old")).unwrap();
        symlink(&other, &run).unwrap();
    });
    refused(result.unwrap_err(), &run, Reason::NotADirectory);
}

#[test]
fn exact_owner_and_mode() {
    let base = scratch();
    let path = base.path();
    let uid = owner(path);
    refused(check(path, uid + 1).unwrap_err(), path, Reason::Owner);
    for bits in [0o755, 0o770, 0o500, 0o1700] {
        mode(path, bits);
        refused(check(path, uid).unwrap_err(), path, Reason::Mode);
    }
    mode(path, 0o700);
    check(path, uid).unwrap();
}

#[test]
fn resolved_ancestors_require_sticky_when_writable() {
    let base = scratch();
    let uid = owner(base.path());
    let parent = base.path().join("above");
    let alias = base.path().join("alias");
    private(&parent);
    private(&parent.join("mid"));
    private(&parent.join("mid/run"));
    symlink(parent.join("mid"), &alias).unwrap();
    let path = alias.join("run");
    for bits in [0o702, 0o720] {
        mode(&parent, bits);
        refused(
            check(&path, uid).unwrap_err(),
            &parent.canonicalize().unwrap(),
            Reason::Mode,
        );
        mode(&parent, bits | 0o1000);
        assert_eq!(
            check(&path, uid).unwrap().path(),
            path.canonicalize().unwrap()
        );
    }
}

#[test]
fn unreadable_ancestor() {
    let base = scratch();
    let uid = owner(base.path());
    if uid == 0 {
        // A privileged process bypasses the read denial. Run this case unprivileged.
        use std::os::unix::process::CommandExt;
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "unreadable_ancestor"])
                .uid(65534)
                .spawned_status()
                .unwrap()
                .success()
        );
        return;
    }
    let parent = base.path().canonicalize().unwrap();
    let path = parent.join("run");
    private(&path);
    private(&path.join("nested"));
    for bits in [0o100, 0] {
        mode(&parent, bits);
        let results = [check(&path, uid), check(&path.join("nested"), uid)];
        mode(&parent, 0o700);
        for result in results {
            let err = result.unwrap_err();
            assert_eq!(err.errno, Some(libc::EACCES as u32));
            refused(err, &parent, Reason::Io);
        }
    }
}

#[test]
fn same_socket_path_across_parent_aliases() {
    let base = scratch();
    let root = base.path().canonicalize().unwrap();
    let uid = owner(&root);
    let name = SocketName::new(&root).unwrap();
    let via_alias = |alias: &str, target: &str| {
        let target = root.join(target);
        private(&target);
        private(&target.join("run"));
        symlink(&target, root.join(alias)).unwrap();
        (
            root.join(alias).join("run"),
            target.join("run").join(name.as_str()),
        )
    };

    let (raw, full) = via_alias(&"a".repeat(90), "short");
    assert!(raw.join(name.as_str()).as_os_str().len() > MAX_PATH_BYTES);
    assert!(full.as_os_str().len() < MAX_PATH_BYTES);
    assert_eq!(socket_path(&raw, &name).unwrap(), full);
    assert_eq!(check(&raw, uid).unwrap().socket_path(&name).unwrap(), full);

    let (raw, full) = via_alias("s", &"b".repeat(90));
    assert!(raw.join(name.as_str()).as_os_str().len() < MAX_PATH_BYTES);
    assert!(full.as_os_str().len() > MAX_PATH_BYTES);
    refused(
        socket_path(&raw, &name).unwrap_err(),
        &full,
        Reason::TooLong,
    );
    refused(
        check(&raw, uid).unwrap().socket_path(&name).unwrap_err(),
        &full,
        Reason::TooLong,
    );
}

#[test]
fn resolved_name_and_path_limit() {
    if !child("077", "resolved_name_and_path_limit") {
        return;
    }
    let base = scratch();
    let uid = owner(base.path());
    let real = base.path().canonicalize().unwrap();
    let repo = RepoId([4; 32]);
    let name = SocketName::new(&real).unwrap();
    let log = deve_local::endpoint::InstanceName::new(repo, &real).unwrap();
    let alias = real.join("a".repeat(90));
    symlink(&real, &alias).unwrap();
    assert_eq!(
        deve_local::endpoint::InstanceName::new(repo, &alias).unwrap(),
        log
    );
    assert!(SocketName::new(&alias).is_err());
    assert_ne!(
        deve_local::endpoint::InstanceName::new(RepoId([5; 32]), &alias).unwrap(),
        log
    );
    for size in [103, 104] {
        let leaf = format!("é{}", "x".repeat(size - 36 - real.as_os_str().len()));
        let path = real.join(&leaf);
        private(&path);
        assert_ne!(SocketName::new(&path).unwrap(), name);
        assert_eq!(
            SocketName::new(&path).unwrap(),
            SocketName::new(&alias.join(&leaf)).unwrap()
        );
        let dir = check(&alias.join(&leaf), uid).unwrap();
        let full = path.join(name.as_str());
        assert_eq!(full.as_os_str().len(), size);
        if size == 103 {
            assert_eq!(dir.socket_path(&name).unwrap(), full);
            let _listener = publish(&dir, &name, || {}).unwrap();
            UnixStream::connect(launch::socket_path(&alias.join(&leaf), &name).unwrap()).unwrap();
        } else {
            refused(dir.socket_path(&name).unwrap_err(), &full, Reason::TooLong);
            refused(
                publish(&dir, &name, || {}).unwrap_err(),
                &full,
                Reason::TooLong,
            );
            assert!(!full.exists());
        }
    }
}

#[cfg(target_os = "macos")]
fn add_acl(path: &Path, entry: &str) {
    let result = Command::new("/bin/chmod")
        .args(["+a", entry])
        .arg(path)
        .spawned_output()
        .expect("need macOS chmod +a for ACL fixtures");
    assert!(result.status.success(), "could not set {entry}: {result:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn acl_including_deny_and_inheritance() {
    for rule in [
        "deny delete_child",
        "deny write,file_inherit,only_inherit",
        "allow read",
    ] {
        let base = scratch();
        let path = base.path();
        add_acl(path, &format!("everyone {rule}"));
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o700);
        refused(check(path, owner(path)).unwrap_err(), path, Reason::Acl);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn ancestor_acl_that_grants_write() {
    let base = scratch();
    let root = base.path().canonicalize().unwrap();
    let uid = owner(&root);
    assert_eq!(check(base.path(), uid).unwrap().path(), root);
    let parent = root.join("parent");
    let run = parent.join("run");
    private(&parent);
    private(&run);
    check(&run, uid).unwrap();

    let id = Command::new("/usr/bin/id")
        .arg("-un")
        .spawned_output()
        .unwrap();
    assert!(id.status.success());
    let name = String::from_utf8(id.stdout).unwrap();
    let own = format!("user:{} allow list,add_file,search", name.trim());
    // The second account of the cases below must exist and differ from ours.
    let other = Command::new("/usr/bin/id")
        .args(["-u", "nobody"])
        .spawned_output()
        .unwrap();
    assert!(other.status.success(), "the account `nobody` must exist");
    assert_ne!(
        String::from_utf8(other.stdout).unwrap().trim(),
        uid.to_string()
    );
    let write = "group:everyone allow list,add_file,search,delete_child";
    // Each write-like right alone, then the cases that must stay accepted.
    // A sticky parent tolerates what the sticky bit already allows others to
    // do: add_file, add_subdirectory, and changes to its times and attributes.
    let cases = [
        (write, 0o700, true),
        ("group:everyone allow add_subdirectory", 0o700, true),
        ("group:everyone allow add_file", 0o700, true),
        ("group:everyone allow delete_child", 0o700, true),
        ("group:everyone allow delete", 0o700, true),
        ("group:everyone allow writeattr", 0o700, true),
        ("group:everyone allow writeextattr", 0o700, true),
        ("group:everyone allow writesecurity", 0o700, true),
        ("group:everyone allow chown", 0o700, true),
        ("user:nobody allow add_file", 0o700, true),
        ("group:everyone allow list,search,readattr", 0o700, false),
        ("group:everyone deny delete", 0o700, false),
        ("group:everyone deny add_file,delete_child", 0o700, false),
        (own.as_str(), 0o700, false),
        ("group:everyone allow list,add_file,search", 0o1700, false),
        ("group:everyone allow add_subdirectory", 0o1700, false),
        ("group:everyone allow writeattr,writeextattr", 0o1700, false),
        (write, 0o1700, true),
        ("group:everyone allow delete", 0o1700, true),
        ("group:everyone allow writesecurity", 0o1700, true),
        ("group:everyone allow chown", 0o1700, true),
        ("group:everyone allow readsecurity", 0o1700, false),
    ];
    for (entry, bits, refuse) in cases {
        mode(&parent, bits);
        add_acl(&parent, entry);
        let actual = parent.metadata().unwrap().mode() & 0o7777;
        let result = check(&run, uid);
        // Clear deny-delete before any assertion can unwind into TempDir cleanup.
        assert!(
            Command::new("/bin/chmod")
                .arg("-N")
                .arg(&parent)
                .spawned_status()
                .unwrap()
                .success()
        );
        assert_eq!(actual, bits, "{entry}");
        if refuse {
            refused(result.expect_err(entry), &parent, Reason::Acl);
        } else {
            assert_eq!(result.expect(entry).path(), run);
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn acl_even_with_zero_mask_and_default_only() {
    use std::os::fd::AsRawFd;
    for default in [false, true] {
        let base = scratch();
        let path = base.path();
        let file = fs::File::open(path).unwrap();
        let mut acl = 2_u32.to_le_bytes().to_vec();
        let undefined = u32::MAX;
        let (attr, entries) = if default {
            (
                c"system.posix_acl_default",
                vec![
                    (1u16, 5u16, undefined),
                    (4, 0, undefined),
                    (32, 0, undefined),
                ],
            )
        } else {
            (
                c"system.posix_acl_access",
                vec![
                    (1, 7, undefined),
                    (2, 0, 12345),
                    (4, 0, undefined),
                    (16, 0, undefined),
                    (32, 0, undefined),
                ],
            )
        };
        for (tag, permissions, id) in entries {
            acl.extend(tag.to_le_bytes());
            acl.extend(permissions.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        // SAFETY: file and attribute name are live and acl has acl.len() readable bytes.
        #[allow(unsafe_code)]
        let status = unsafe {
            libc::fsetxattr(
                file.as_raw_fd(),
                attr.as_ptr(),
                acl.as_ptr().cast(),
                acl.len(),
                0,
            )
        };
        assert_eq!(
            status,
            0,
            "cannot install {attr:?}: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o700);
        refused(check(path, owner(path)).unwrap_err(), path, Reason::Acl);
    }
}

// Set the mask in a child shell before exec, never in the parallel test process.
fn child(mask: &str, test: &str) -> bool {
    if std::env::var_os("DEVE_ENDPOINT_TEST_CHILD").is_some() {
        return true;
    }
    let status = Command::new("/bin/sh")
        .args([
            "-ec",
            r#"umask "$1"; exec "$2" --exact "$3" --nocapture"#,
            "sh",
            mask,
        ])
        .arg(std::env::current_exe().unwrap())
        .arg(test)
        .env("DEVE_ENDPOINT_TEST_CHILD", test)
        .spawned_status()
        .unwrap();
    assert!(status.success(), "{test} in child: {status}");
    false
}

fn socket(base: &Path) -> (deve_local::endpoint::CheckedDirectory, SocketName, PathBuf) {
    let dir = check(base, owner(base)).unwrap();
    let name = SocketName::new(base).unwrap();
    let path = dir.socket_path(&name).unwrap();
    (dir, name, path)
}

#[test]
fn publish_dead_and_remove_only_same() {
    if !child("077", "publish_dead_and_remove_only_same") {
        return;
    }
    let _quiet = no_spawn();
    let base = scratch();
    let (dir, name, path) = socket(base.path());
    drop(UnixListener::bind(&path).unwrap());
    let listener = publish(&dir, &name, || {}).unwrap();
    let meta = path.symlink_metadata().unwrap();
    assert_eq!(meta.mode() & 0o777, 0o700);
    let _client = UnixStream::connect(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener.accept().unwrap();
    drop(listener);
    let (dev, ino) = (meta.dev(), meta.ino());
    assert!(!remove_if_same(&path, dev ^ 1, ino).unwrap());
    assert!(!remove_if_same(&path, dev, ino ^ 1).unwrap());
    assert!(remove_if_same(&path, dev, ino).unwrap());
    assert!(!path.exists());
    assert!(!remove_if_same(&path, dev, ino).unwrap());
}

#[test]
fn publish_keeps_regular_symlink_and_live_socket() {
    let base = scratch();
    let (dir, name, path) = socket(base.path());
    let in_use = || {
        refused(
            publish(&dir, &name, || panic!("not stale")).unwrap_err(),
            &path,
            Reason::NameInUse,
        )
    };
    fs::write(&path, b"keep").unwrap();
    in_use();
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    fs::remove_file(&path).unwrap();
    symlink("missing", &path).unwrap();
    in_use();
    assert!(path.is_symlink());
    fs::remove_file(&path).unwrap();
    let live = UnixListener::bind(&path).unwrap();
    let ino = path.metadata().unwrap().ino();
    in_use();
    assert_eq!(path.metadata().unwrap().ino(), ino);
    live.set_nonblocking(true).unwrap();
    live.accept().unwrap();
}

#[test]
fn publish_keeps_swapped_inode() {
    let _quiet = no_spawn();
    let base = scratch();
    let (dir, name, path) = socket(base.path());
    drop(UnixListener::bind(&path).unwrap());
    let replacement = dir.path().join("replacement");
    let _other = UnixListener::bind(&replacement).unwrap();
    let ino = replacement.metadata().unwrap().ino();
    let err = publish(&dir, &name, || fs::rename(&replacement, &path).unwrap()).unwrap_err();
    refused(err, &path, Reason::NameInUse);
    assert_eq!(path.metadata().unwrap().ino(), ino);
    UnixStream::connect(&path).unwrap();
}

#[test]
fn post_bind_mode_with_zero_umask() {
    if !child("000", "post_bind_mode_with_zero_umask") {
        return;
    }
    let base = scratch();
    let (dir, name, path) = socket(base.path());
    refused(
        publish(&dir, &name, || {}).unwrap_err(),
        &path,
        Reason::Mode,
    );
    assert!(!path.exists());
}
