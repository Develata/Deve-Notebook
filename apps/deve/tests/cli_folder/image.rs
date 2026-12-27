#![cfg(target_os = "macos")]
use super::{child::Child, *};
use std::process::Command;

struct Mounted(Option<tempfile::TempDir>);
fn image() -> Command {
    let mut command = Command::new("gtimeout");
    command.args(["-k", "5s", "45s", "hdiutil"]);
    command
}
impl Drop for Mounted {
    fn drop(&mut self) {
        let base = self.0.take().unwrap();
        let status = image()
            .args(["detach", "-quiet"])
            .arg(base.path().join("mount"))
            .status();
        if !status.is_ok_and(|s| s.success()) {
            // A live mount is never TempDir's to clean recursively.
            let _ = base.keep();
            if !std::thread::panicking() {
                panic!("cannot detach the test volume");
            }
        }
    }
}

fn volume(kind: &str, body: impl FnOnce(&Path)) {
    let base = tempfile::tempdir().unwrap();
    let disk = base.path().join("folder.dmg");
    let mount = base.path().join("mount");
    assert!(
        image()
            .args([
                "create", "-quiet", "-size", "96m", "-fs", kind, "-volname", "DEVECLI"
            ])
            .arg(&disk)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(&mount).unwrap();
    let _mounted = Mounted(Some(base));
    assert!(
        image()
            .args(["attach", "-quiet", "-nobrowse", "-mountpoint"])
            .arg(&mount)
            .arg(&disk)
            .status()
            .unwrap()
            .success()
    );
    body(&mount);
}

#[test]
fn folder_two_renames() {
    volume("HFS+", |mount| {
        for (index, step) in ["Gap", "Swap", "Durable", "Close", "OldFile", "Occupied"]
            .into_iter()
            .enumerate()
        {
            let f = with_editor();
            let host = root(&f);
            create(&f, "/a.md");
            edit(&f, "/a.md", 0, 0, "begin\nend\n");
            stop(host);
            let dir = mount.join(index.to_string());
            fs::create_dir(&dir).unwrap();
            std::os::unix::fs::symlink(&dir, notes(&f)).unwrap();
            bind(&f, &dir);
            let worker = Child::start(&f, "fast");
            scan(&f);
            both(&f, "a.md", "begin\nend\n");
            if step == "Occupied" {
                fs::write(f.base.path().join("save-Gap"), "new\nbegin\nend\n").unwrap();
                worker.arm(&f, "Gap", false);
            } else {
                fs::write(f.base.path().join("save-Move"), "new\nbegin\nend\n").unwrap();
                worker.arm(&f, step, false);
            }
            edit(&f, "/a.md", 10, 0, "app\n");
            worker.hear(if step == "Occupied" { "Gap" } else { step });
            if step == "Occupied" {
                assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"new\nbegin\nend\n");
            }
            drop(worker);
            let host = Child::start(&f, "fast");
            scan(&f);
            both(&f, "a.md", "new\nbegin\nend\napp\n");
            drop(host);
            let host = root(&f);
            scan(&f);
            both(&f, "a.md", "new\nbegin\nend\napp\n");
            authors(&f, "/a.md", 2, 1);
            stop(host);
        }
    });
}

#[test]
fn a_failed_second_rename_reports_the_missing_file_and_keeps_the_receipt() {
    volume("HFS+", |mount| {
        let f = with_editor();
        let host = root(&f);
        let id = create(&f, "/a.md");
        edit(&f, "/a.md", 0, 0, "before");
        stop(host);
        let dir = mount.join("gap");
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&dir, notes(&f)).unwrap();
        bind(&f, &dir);
        let mut worker = Child::start(&f, "miss");
        scan(&f);
        both(&f, "a.md", "before");
        worker.flush();
        worker.arm(&f, "Gap", true);
        edit(&f, "/a.md", 6, 0, " after");
        let pending = request(&f, true);
        worker.hear("scan 0");
        worker.tick(2_000);
        worker.hear("Gap");
        worker.hear("scan 2000");
        let shown = status(&f);
        assert!(!dir.join("a.md").exists());
        assert!(
            shown.lines().any(|p| p.contains(&id)
                && p.contains("FolderIo (OS 5)")
                && p.contains("missing")
                && p.contains(" since ")),
            "{shown}"
        );
        assert_eq!(text(&f, "/a.md"), "before after");
        drop(pending);
        drop(worker);
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", "before after");
        authors(&f, "/a.md", 2, 0);
        stop(host);
    });
}

#[test]
fn folder_attach_refused() {
    volume("ExFAT", |mount| {
        let f = with_editor();
        let dir = mount.join("notes");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("keep.md"), "mine").unwrap();
        let inventory = || {
            fs::read_dir(&dir)
                .unwrap()
                .map(Result::unwrap)
                .map(|e| {
                    (
                        e.file_name(),
                        if e.path().is_file() {
                            Some(fs::read(e.path()).unwrap())
                        } else {
                            None
                        },
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let before = inventory();
        let host = root(&f);
        let (exit, _, err) = said(ask(
            &f,
            &["folder", "attach"],
            &[dir.to_str().unwrap(), "--yes"],
        ));
        assert_eq!(exit, 1, "{err}");
        assert!(
            err.contains("FolderUnsupported")
                && err.contains("exfat")
                && (err.contains("rename") || err.contains("sync") || err.contains("lock")),
            "{err}"
        );
        assert_eq!(inventory(), before, "{err}");
        assert_eq!(fs::read(dir.join("keep.md")).unwrap(), b"mine");
        stop(host);
        let host = root(&f);
        failure(&f, &["folder", "status"], &[], "NoFolder");
        assert_eq!(inventory(), before, "{err}");
        stop(host);
    });
}
