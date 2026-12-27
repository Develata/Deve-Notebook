use std::fs;
use std::os::unix::fs::symlink;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::faults::Faults;
use super::unix::Disk;
use super::*;

fn p(name: &str) -> &Path {
    Path::new(name)
}

#[test]
fn stay_under_the_open_root_and_reject_links() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let fs = Disk::open(&folder).unwrap();
    assert!(fs.root_here().unwrap());
    let target = temp.path().join("other");
    fs::write(&target, b"outside").unwrap();
    symlink(&target, folder.join("link")).unwrap();
    symlink(temp.path(), folder.join("parent")).unwrap();
    for name in [p("../other"), p("parent/other"), p("link"), &target] {
        assert!(fs.read(name, 32).is_err());
        assert!(fs.create(name, b"no", 0o600, None).is_err());
    }
    assert_eq!(fs.stat(p("link")).unwrap().kind, Kind::Blocked);
    assert!(fs.mkdir(p("parent/new"), 0o700).is_err());
    assert_eq!(fs::read(target).unwrap(), b"outside");
    assert!(Disk::open(&folder.join("parent")).is_err());
    fs::rename(&folder, temp.path().join("former")).unwrap();
    fs::create_dir(&folder).unwrap();
    assert!(!fs.root_here().unwrap());
    assert_eq!(fs.list(p("")).unwrap(), ["link", "parent"]);
}

#[test]
fn no_overwrite_even_on_an_existing_path() {
    let fs = Faults::new();
    let root = p("");
    let a = p("a.MD");
    let b = p("b.md");
    let stamp = Time {
        seconds: 1_700_000_002,
        nanos: 0,
    };
    let attr = fs.create(a, b"abc", 0o640, Some(stamp)).unwrap();
    assert!(attr.ours);
    assert!(fs.free().unwrap() > 0);
    assert_eq!(attr.mode, 0o640);
    assert_eq!(attr.mtime, stamp);
    assert_eq!(
        fs.read(a, 2).unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
    fs.create(b, b"1234", 0o600, None).unwrap();
    assert_eq!(
        fs.create(b, b"", 0o600, None).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        fs.rename(a, b, Move::Exclusive).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert!(fs.rename(a, b, Move::Run).is_err());
    assert_eq!(fs.read(a, 3).unwrap(), (attr, b"abc".to_vec()));
    assert_eq!(fs.read(b, 4).unwrap().1, b"1234");
    assert_eq!(fs.list(root).unwrap(), fs.list(root).unwrap());
    fs.rename(a, b, Move::Exchange).unwrap();
    assert_eq!(fs.read(a, 4).unwrap().1, b"1234");
    assert_eq!(fs.read(b, 3).unwrap().0.id, attr.id);
    fs.rename(b, p("c"), Move::Exclusive).unwrap();
    assert_eq!(fs.list(root).unwrap(), ["a.MD", "c"]);
}

fn write(fs: &impl Files) -> io::Result<()> {
    fs.mkdir(p("dir"), 0o700)?;
    fs.sync(p(""), true)?;
    fs.create(p("dir/new"), b"text", 0o600, None)?;
    fs.sync(p("dir/new"), false)?;
    fs.sync(p("dir"), true)?;
    fs.rename(p("dir/new"), p("page.md"), Move::Exclusive)?;
    fs.sync(p(""), true)?;
    fs.sync(p("dir"), true)
}

#[test]
fn each_call_can_fail_or_be_the_last() {
    for i in 1..=8 {
        let files = Faults::new();
        files.fail.set(Some(i));
        assert_eq!(write(&files).unwrap_err().raw_os_error(), Some(libc::EIO));
        assert_eq!(files.calls.borrow().len(), i);

        let files = Faults::new();
        files.stop.set(Some(i));
        assert!(catch_unwind(AssertUnwindSafe(|| write(&files))).is_err());
        assert_eq!(files.calls.borrow().len(), i);
        files.power(Default::default());
        assert_eq!(files.disk.stat(p("dir")).is_ok(), i >= 2);
        assert_eq!(files.disk.stat(p("dir/new")).is_ok(), (5..8).contains(&i));
        assert_eq!(files.disk.stat(p("page.md")).is_ok(), i == 8);
        if i >= 5 {
            let path = if i == 8 { "page.md" } else { "dir/new" };
            assert_eq!(files.disk.read(p(path), 4).unwrap().1, b"text");
        }
    }
}

#[test]
fn a_durable_name_alone_does_not_keep_bytes() {
    let fs = Faults::new();
    fs.create(p("a"), b"gone", 0o600, None).unwrap();
    fs.sync(p(""), true).unwrap();
    fs.power(Default::default());
    assert_eq!(fs.read(p("a"), 4).unwrap().1, b"");
    fs.create(p("b"), b"keep", 0o600, None).unwrap();
    fs.sync(p("b"), false).unwrap();
    fs.sync(p(""), true).unwrap();
    fs.rename(p("a"), p("b"), Move::Exchange).unwrap();
    fs.power(Default::default());
    assert_eq!(fs.read(p("b"), 4).unwrap().1, b"keep");
    fs.mkdir(p(".deve"), 0o700).unwrap();
    fs.rename(p("b"), p(".deve/b"), Move::Exclusive).unwrap();
    fs.sync(p(""), true).unwrap();
    fs.sync(p(".deve"), true).unwrap();
    fs.remove(p(".deve/b"), false).unwrap();
    fs.power(Default::default());
    assert_eq!(fs.read(p(".deve/b"), 4).unwrap().1, b"keep");
}

#[cfg(target_os = "macos")]
#[test]
fn other_users_may_hold_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let disk = Disk::open(dir.path()).unwrap();
    for (name, mode) in [("acl", 0o600), ("group", 0o620), ("others", 0o602)] {
        disk.create(p(name), b"x", mode, None).unwrap();
        if name == "acl" {
            assert!(!disk.open_elsewhere(p(name)).unwrap());
            assert!(
                std::process::Command::new("gtimeout")
                    .args(["10s", "chmod", "+a", "everyone allow read"])
                    .arg(dir.path().join(name))
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(disk.stat(p(name)).unwrap().mode, 0o600);
        }
        assert!(
            disk.open_elsewhere(p(name)).is_err(),
            "{name} cannot be answered by libproc"
        );
    }
}

#[test]
fn public_files_cannot_be_unlinked() {
    let dir = tempfile::tempdir().unwrap();
    let disk = Disk::open(dir.path()).unwrap();
    #[cfg(target_os = "macos")]
    disk.mkdir(p(".deve"), 0o700).unwrap();
    for name in [
        "page.md",
        "notes.txt",
        ".ignore",
        ".git/config",
        "dir/.deve/page.md",
    ] {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"outside").unwrap();
        assert!(disk.remove(p(name), false).is_err(), "{name}");
        #[cfg(target_os = "macos")]
        {
            assert!(disk.remove_idle(p(name)).is_err(), "{name}");
            assert!(disk.link(p(name), p(".deve/probe")).is_err(), "{name}");
            assert!(!dir.path().join(".deve/probe").exists());
        }
        assert_eq!(fs::read(path).unwrap(), b"outside");
    }
}

#[test]
fn document_directories_inherit_access() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let disk = Disk::open(dir.path()).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o750)).unwrap();
    disk.mkdir(p("group"), disk.stat(p("")).unwrap().mode)
        .unwrap();
    assert_eq!(disk.stat(p("group")).unwrap().mode, 0o750);
}

#[test]
fn losing_an_earlier_move_keeps_a_later_outside_file() {
    let fs = Faults::new();
    fs.disk.create(p("source"), b"first", 0o600, None).unwrap();
    fs.rename(p("source"), p("page.md"), Move::Exclusive)
        .unwrap();
    fs.disk
        .rename(p("page.md"), p("elsewhere"), Move::Exclusive)
        .unwrap();
    fs.disk.create(p("page.md"), b"later", 0o600, None).unwrap();
    fs.power(Default::default());
    assert_eq!(fs.disk.read(p("page.md"), 5).unwrap().1, b"later");
}

#[test]
fn an_error_after_the_call_can_leave_a_visible_change() {
    let fs = Faults::new();
    fs.fail_after.set(Some(6));
    assert_eq!(write(&fs).unwrap_err().raw_os_error(), Some(libc::EIO));
    assert_eq!(fs.disk.read(p("page.md"), 4).unwrap().1, b"text");
    fs.power(Default::default());
    assert_eq!(fs.disk.read(p("dir/new"), 4).unwrap().1, b"text");
}

#[test]
fn power_retains_a_prefix_and_separately_some_contents() {
    use super::faults::{Bytes, Power};
    for keep in 0..=3 {
        for (bytes, want) in [
            (Bytes::Empty, &b""[..]),
            (Bytes::Half, &b"te"[..]),
            (Bytes::All, &b"text"[..]),
        ] {
            let fs = Faults::new();
            fs.create(p("a"), b"text", 0o600, None).unwrap();
            fs.rename(p("a"), p("b"), Move::Exclusive).unwrap();
            fs.create(p("c"), b"last", 0o600, None).unwrap();
            fs.power(Power { keep, bytes });
            assert_eq!(fs.disk.stat(p("c")).is_ok(), keep == 3);
            assert_eq!(fs.disk.stat(p("a")).is_ok(), keep == 1);
            assert_eq!(fs.disk.stat(p("b")).is_ok(), keep >= 2);
            if keep > 0 {
                assert_eq!(
                    fs.disk
                        .read(p(if keep == 1 { "a" } else { "b" }), 4)
                        .unwrap()
                        .1,
                    want
                )
            }
        }
    }
}
