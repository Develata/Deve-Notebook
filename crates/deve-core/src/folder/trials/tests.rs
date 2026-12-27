use super::*;
use crate::folder::files::{faults::Faults, unix::Disk};

fn prepare(files: &impl Files) -> &Path {
    let admin = Path::new(".deve");
    files.mkdir(admin, 0o700).unwrap();
    files.mkdir(&admin.join("new"), 0o700).unwrap();
    admin
}

fn run(fs: &Disk) -> Capabilities {
    let admin = prepare(fs);
    let _guard = lock(fs, admin, 0, |wait| {
        assert_eq!(wait, Duration::from_secs(1))
    })
    .unwrap();
    assert!(matches!(lock(fs, admin, 1, |_| {}), Err(Error::InUse)));
    let caps = probe(fs, admin, 0).unwrap();
    assert_eq!(fs.list(admin).unwrap(), ["lock", "new"]);
    assert!(fs.list(&admin.join("new")).unwrap().is_empty());
    caps
}

#[test]
fn no_trial_takes_a_preexisting_name() {
    let files = Faults::new();
    let admin = prepare(&files);
    let private = admin.join(format!("new/trial-{:032x}", 1));
    files.mkdir(&private, 0o700).unwrap();
    let original = private.join("one");
    files.create(&original, b"known", 0o600, None).unwrap();
    assert!(probe(&files, admin, 1).is_err());
    assert_eq!(files.read(&original, 5).unwrap().1, b"known");
}

#[test]
fn the_trials_require_an_exclusive_lock_and_sync() {
    let mut files = Faults::new();
    let admin = prepare(&files).to_owned();
    files.locks_both = true;
    assert!(matches!(
        lock(&files, &admin, 2, |_| {}),
        Err(Error::Unsupported {
            operation: "second lock",
            ..
        })
    ));
    files.locks_both = false;
    let _guard = lock(&files, &admin, 3, |_| {}).unwrap();
    files.calls.borrow_mut().clear();
    files.misses_mapping = true;
    assert!(!probe(&files, &admin, 4).unwrap().can_ask);
    let n = |call| {
        files
            .calls
            .borrow()
            .iter()
            .position(|t| t.0 == call)
            .unwrap()
            + 1
    };
    let sync = n("sync file");
    let rename = n("rename");
    for (i, operation) in [(sync, "sync"), (rename, "exclusive rename")] {
        files.calls.borrow_mut().clear();
        files.fail.set(Some(i));
        assert!(
            matches!(probe(&files,&admin,4), Err(Error::Unsupported{operation:op,..}) if op==operation)
        );
        assert!(files.disk.list(&admin.join("new")).unwrap().is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn linux_rename_and_open_probe() {
    let dir = tempfile::tempdir().unwrap();
    let fs = Disk::open(dir.path()).unwrap();
    let caps = run(&fs);
    assert!(caps.exchange);
    let volume = fs.filesystem().unwrap();
    eprintln!("Linux {volume} {caps:?}");
    if matches!(volume.as_str(), "0xef53" | "0x1021994") {
        assert!(caps.identity && caps.can_ask);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn apfs_exchange_identity_and_open_probe() {
    let dir = tempfile::tempdir().unwrap();
    let fs = Disk::open(dir.path()).unwrap();
    assert_eq!(fs.filesystem().unwrap(), "apfs");
    assert_eq!(
        run(&fs),
        Capabilities {
            exchange: true,
            identity: true,
            can_ask: true
        }
    );
}

#[cfg(target_os = "macos")]
pub(in crate::folder) mod image {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    struct Mounted(Option<TempDir>);

    fn tool() -> Command {
        let mut command = Command::new("gtimeout");
        command.args(["-k", "5s", "45s", "hdiutil"]);
        command
    }

    impl Drop for Mounted {
        fn drop(&mut self) {
            let dir = self.0.take().unwrap();
            let status = tool()
                .args(["detach", "-quiet"])
                .arg(dir.path().join("mnt"))
                .status();
            if !status.is_ok_and(|s| s.success()) {
                // Never recursively clean a still-mounted volume.
                let _ = dir.keep();
                if !std::thread::panicking() {
                    panic!("could not detach test image");
                }
            }
        }
    }

    pub(in crate::folder) fn image(format: &str, run: impl FnOnce(&Disk)) {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("test.dmg");
        let mount = dir.path().join("mnt");
        assert!(
            tool()
                .args([
                    "create",
                    "-quiet",
                    "-size",
                    "64m",
                    "-fs",
                    format,
                    "-volname",
                    "DEVETRIAL"
                ])
                .arg(&image)
                .status()
                .unwrap()
                .success()
        );
        std::fs::create_dir(&mount).unwrap();
        let _mounted = Mounted(Some(dir));
        assert!(
            tool()
                .args(["attach", "-quiet", "-nobrowse", "-mountpoint"])
                .arg(&mount)
                .arg(image)
                .status()
                .unwrap()
                .success()
        );
        let root = mount.join("notes");
        std::fs::create_dir(&root).unwrap();
        run(&Disk::open(&root).unwrap())
    }
    #[test]
    fn hfs_plus_two_renames_identity_and_open_probe() {
        image("HFS+", |fs| {
            assert_eq!(fs.filesystem().unwrap(), "hfs");
            assert_eq!(
                run(fs),
                Capabilities {
                    exchange: false,
                    identity: true,
                    can_ask: true
                }
            );
        })
    }
    #[test]
    fn exfat_attach_refuses_without_leaving_a_binding() {
        use crate::folder::{Code, binding::Bound, tests::fixture};
        let (_store, mut writer, _) = fixture();
        image("ExFAT", |fs| {
            assert_eq!(fs.filesystem().unwrap(), "exfat");
            let before = fs.list(Path::new("")).unwrap();
            let Err(e) = Bound::attach(fs, &mut writer, |_| {}) else {
                panic!("exFAT accepted")
            };
            assert_eq!(e.code(), Code::FolderUnsupported, "{e}");
            assert_eq!(fs.list(Path::new("")).unwrap(), before);
            assert!(writer.reader.folder(|r| r.attached()).unwrap().is_none());
        })
    }
}
