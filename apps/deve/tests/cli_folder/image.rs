#![cfg(target_os = "macos")]
use super::{child::Child, *};
use serde_json::Value;
use std::ffi::OsStr;
use std::io::{self, Error};
use std::process::{Command, ExitStatus, Stdio};

fn image(verb: &str) -> Command {
    let mut command = Command::new("gtimeout");
    command.args(["-k", "5s", "180s", "hdiutil", verb]);
    command
}

fn check(verb: &str, status: ExitStatus) -> io::Result<()> {
    if !status.success() {
        return Err(Error::other(format!("hdiutil {verb} exited with {status}")));
    }
    Ok(())
}

// Use the machine-readable reply even when the system language changes.
fn plist(verb: &str, args: &[&OsStr]) -> io::Result<Value> {
    let mut child = image(verb)
        .arg("-plist")
        .args(args)
        .stdout(Stdio::piped())
        .spawn()?;
    let json = Command::new("gtimeout")
        // The pipe may wait for the entire hdiutil deadline.
        .args(["210s", "plutil", "-convert", "json", "-o", "-", "-"])
        .stdin(child.stdout.take().unwrap())
        .output();
    check(verb, child.wait()?)?;
    let json = json?;
    if !json.status.success() {
        return Err(Error::other(format!("plutil exited with {}", json.status)));
    }
    Ok(serde_json::from_slice(&json.stdout)?)
}

fn device(image: &Value) -> io::Result<&str> {
    image["system-entities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["dev-entry"].as_str())
        .find(|name| {
            name.strip_prefix("/dev/disk")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .ok_or_else(|| Error::other("hdiutil returned no whole device"))
}

// A timeout can lose the reply after the image was attached, even inside
// create. Only recover the device belonging to this exact temporary file.
fn lookup(info: &Value, disk: &Path) -> io::Result<Option<String>> {
    info["images"]
        .as_array()
        .ok_or_else(|| Error::other("missing hdiutil images"))?
        .iter()
        .find(|image| image["image-path"].as_str().map(Path::new) == Some(disk))
        .map(|image| device(image).map(str::to_owned))
        .transpose()
}

struct Mounted {
    base: tempfile::TempDir,
    disk: PathBuf,
    device: Option<String>,
}

impl Mounted {
    fn create(kind: &str) -> io::Result<Self> {
        let mut base = tempfile::tempdir()?;
        let disk = base.path().canonicalize()?.join("folder.dmg");
        // Re-enable recursive removal only after a successful detach.
        base.disable_cleanup(true);
        let mut guard = Self {
            base,
            disk,
            device: None,
        };
        check(
            "create",
            image("create")
                .args(["-quiet", "-size", "96m", "-fs", kind, "-volname", "DEVECLI"])
                .arg(&guard.disk)
                .status()?,
        )?;
        let mount = guard.mount();
        fs::create_dir(&mount)?;
        let reply = plist(
            "attach",
            &[
                "-nobrowse".as_ref(),
                "-mountpoint".as_ref(),
                mount.as_os_str(),
                guard.disk.as_os_str(),
            ],
        )?;
        guard.device = Some(device(&reply)?.to_owned());
        Ok(guard)
    }

    fn mount(&self) -> PathBuf {
        self.disk.with_file_name("mount")
    }

    fn detach(&mut self) -> io::Result<()> {
        if self.device.is_none() {
            self.device = lookup(&plist("info", &[])?, &self.disk)?;
        }
        if let Some(dev) = &self.device {
            check("detach", image("detach").args(["-quiet", dev]).status()?)?;
        }
        // A missing reply or lookup must never allow recursive removal
        // of a live mount. Only remove an empty, unmounted directory.
        match fs::remove_dir(self.mount()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        if let Err(error) = self.detach() {
            eprintln!("Cannot detach {}: {error}", self.disk.display());
            if !std::thread::panicking() {
                panic!("{error}");
            }
        } else {
            self.base.disable_cleanup(false);
        }
    }
}

fn volume(kind: &str, body: impl FnOnce(&Path)) {
    let guard = Mounted::create(kind).unwrap();
    body(&guard.mount());
}

#[test]
fn create_failure_reports_its_exit_status() {
    // Check the load allowance without waiting three minutes.
    assert!(image("create").get_args().any(|arg| arg == "180s"));
    let error = Mounted::create("DEVE_INVALID_FS")
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("hdiutil create") && error.contains("exit status"),
        "{error}"
    );
}

#[test]
fn recovery_uses_only_the_exact_image_and_its_whole_device() {
    let info = serde_json::json!({"images": [
        {"image-path": "/other/folder.dmg", "system-entities": [{"dev-entry": "/dev/disk1"}]},
        {"image-path": "/test/folder.dmg", "system-entities": [{"dev-entry": "/dev/disk2s1"}, {"dev-entry": "/dev/disk2"}]},
        {"image-path": "/bad/folder.dmg", "system-entities": [{"dev-entry": "/dev/disk3s1"}]}
    ]});
    assert_eq!(
        lookup(&info, Path::new("/test/folder.dmg"))
            .unwrap()
            .as_deref(),
        Some("/dev/disk2")
    );
    assert!(lookup(&info, Path::new("/bad/folder.dmg")).is_err());
    assert!(
        lookup(&info, Path::new("/missing/folder.dmg"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn cleanup_recovers_a_lost_attachment_reply() {
    let mut guard = Mounted::create("HFS+").unwrap();
    let disk = guard.disk.clone();
    assert_eq!(
        lookup(&plist("info", &[]).unwrap(), &disk).unwrap(),
        guard.device
    );
    guard.device = None;
    drop(guard);
    assert!(
        lookup(&plist("info", &[]).unwrap(), &disk)
            .unwrap()
            .is_none()
    );
    assert!(!disk.parent().unwrap().exists());
}

fn fixtures(mount: &Path) -> impl FnMut() -> Fixture + '_ {
    let mut index = 0;
    move || {
        index += 1;
        restarts::prepare(Some(&mount.join(index.to_string())))
    }
}

#[test]
fn hfs_kill_and_io_at_every_step() {
    volume("HFS+", |mount| {
        restarts::kill_each(restarts::STEPS.into_iter().chain(["Gap"]), fixtures(mount));
    });
}

#[test]
fn hfs_saves_on_both_sides_of_the_gap() {
    volume("HFS+", |mount| {
        restarts::save_each(
            restarts::SAVE_STEPS.into_iter().chain(["Gap"]),
            fixtures(mount),
        );
    });
}

#[test]
fn folder_two_renames() {
    volume("HFS+", |mount| {
        let mut next = fixtures(mount);
        for kill in [true, false] {
            let f = next();
            let worker = Child::start(&f, "fast");
            scan(&f);
            both(&f, "a.md", "begin\nend\n");
            fs::write(f.base.path().join("save-Gap"), "new\nbegin\nend\n").unwrap();
            if kill {
                worker.arm(&f, "Gap", false);
            }
            edit(&f, "/a.md", 10, 0, "app\n");
            if kill {
                worker.hear("Gap");
                assert_eq!(
                    fs::read(notes(&f).join("a.md")).unwrap(),
                    b"new\nbegin\nend\n"
                );
            } else {
                // Exercise the exclusive rename with the new file still
                // present, as well as recovery from a kill in that gap.
                scan(&f);
                assert!(!f.base.path().join("save-Gap").exists());
                both(&f, "a.md", "new\nbegin\nend\napp\n");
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
            restarts::recorded(&f, &[("a.md", "new\nbegin\nend\napp\n", None)]);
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

fn operations(f: &Fixture) -> usize {
    let store = f.open();
    let n = store.table_rows("ops").unwrap().len();
    store.close().unwrap();
    n
}

#[test]
fn hfs_directory_spelling_is_not_a_tree_move() {
    volume("HFS+", |mount| {
        let f = with_editor();
        let host = root(&f);
        commits(&f, &["dir", "create"], &["--path", "/café"]);
        let folder = resolve(&f, "/café");
        let doc = create(&f, "/café/été.md");
        edit(&f, "/café/été.md", 0, 0, "first");
        let flat = create(&f, "/café.md");
        edit(&f, "/café.md", 0, 0, "second");
        stop(host);
        let before = operations(&f);
        let dir = mount.join("notes");
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&dir, notes(&f)).unwrap();
        bind(&f, &dir);
        for _ in 0..2 {
            let host = root(&f);
            scan(&f);
            let listed = |here: &Path| {
                fs::read_dir(here)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect::<Vec<_>>()
            };
            assert!(listed(&dir).contains(&"cafe\u{301}.md".into()));
            assert!(listed(&dir).contains(&"cafe\u{301}".into()));
            assert!(listed(&dir.join("café")).contains(&"e\u{301}te\u{301}.md".into()));
            assert_eq!(resolve(&f, "/café"), folder);
            assert_eq!(resolve(&f, "/café/été.md"), doc);
            assert_eq!(resolve(&f, "/café.md"), flat);
            both(&f, "café/été.md", "first");
            both(&f, "café.md", "second");
            stop(host);
            assert_eq!(operations(&f), before);
        }
        let host = root(&f);
        commits(
            &f,
            &["tree", "rename"],
            &["--id", &flat, "--name", "résumé.md"],
        );
        commits(
            &f,
            &["tree", "rename"],
            &["--id", &folder, "--name", "dépôt"],
        );
        edit(&f, "/dépôt/été.md", 5, 0, " app");
        scan(&f);
        stop(host);
        assert_eq!(operations(&f), before + 3);
        fs::rename(dir.join("résumé.md"), dir.join("user.md")).unwrap();
        let host = root(&f);
        scan(&f);
        assert_eq!(resolve(&f, "/user.md"), flat);
        assert_eq!(resolve(&f, "/dépôt/été.md"), doc);
        both(&f, "dépôt/été.md", "first app");
        both(&f, "user.md", "second");
        stop(host);
        assert_eq!(operations(&f), before + 4);
    });
}

#[test]
fn an_equal_existing_hfs_path_binds_without_a_second_node_or_an_alias() {
    volume("HFS+", |mount| {
        let f = with_editor();
        let host = root(&f);
        commits(&f, &["dir", "create"], &["--path", "/café"]);
        let doc = create(&f, "/café/été.md");
        edit(&f, "/café/été.md", 0, 0, "initial");
        let flat = create(&f, "/café.md");
        edit(&f, "/café.md", 0, 0, "flat");
        stop(host);
        let dir = mount.join("notes");
        fs::create_dir_all(dir.join("café")).unwrap();
        fs::write(dir.join("café/été.md"), "initial").unwrap();
        fs::write(dir.join("café.md"), "flat").unwrap();
        std::os::unix::fs::symlink(&dir, notes(&f)).unwrap();
        let before = operations(&f);
        let host = root(&f);
        let count = super::attach::attach(&f, &dir);
        assert!(count.contains("0 incoming, 0 outgoing, 2 equal"), "{count}");
        stop(host);
        for _ in 0..2 {
            let host = root(&f);
            scan(&f);
            assert_eq!(resolve(&f, "/café/été.md"), doc);
            assert_eq!(resolve(&f, "/café.md"), flat);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
            assert_eq!(fs::read_dir(dir.join("café")).unwrap().count(), 1);
            both(&f, "café/été.md", "initial");
            both(&f, "café.md", "flat");
            stop(host);
            assert_eq!(operations(&f), before);
        }
    });
}

#[test]
fn a_same_tick_rewrite_between_export_blocks_cannot_publish_mixed_bytes() {
    use std::os::unix::fs::MetadataExt;
    let times = |path: &Path| {
        let s = fs::metadata(path).unwrap();
        (
            s.ino(),
            s.len(),
            s.mtime(),
            s.mtime_nsec(),
            s.ctime(),
            s.ctime_nsec(),
        )
    };
    volume("HFS+", |mount| {
        let f = with_editor();
        let dir = mount.join("notes");
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&dir, notes(&f)).unwrap();
        bind(&f, &dir);
        let host = Child::start(&f, "fast");
        scan(&f);
        let path = dir.join(".deve/old/orphan");
        let old = vec![0xab; 131_073];
        let new = vec![0xcd; old.len()];
        for again in [true, false] {
            let mut caught = false;
            for i in 0..8 {
                fs::write(&path, &old).unwrap();
                let initial = times(&path);
                let key = super::invalid::copies(&f).pop().unwrap();
                let output = f.base.path().join(format!("partial-{again}-{i}"));
                fs::write(f.base.path().join("save-ExportBlock"), &new).unwrap();
                if again {
                    fs::write(f.base.path().join("save-ExportMiddle"), &old).unwrap();
                }
                let (code, _, _) = common::cli::said(ask(
                    &f,
                    &["folder", "kept", "export"],
                    &[&key, output.to_str().unwrap()],
                ));
                assert_eq!(&fs::read(&path).unwrap(), if again { &old } else { &new });
                if times(&path) == initial {
                    caught = true;
                    assert_ne!(code, 0, "published a mix of two versions");
                    assert!(!output.exists());
                    break;
                }
            }
            assert!(caught, "no two writes in the same tick");
        }
        host.terminate();
        let host = root(&f);
        let key = super::invalid::copies(&f).pop().unwrap();
        assert_eq!(super::invalid::export(&f, &key, "whole"), new);
        stop(host);
    });
}

#[test]
fn a_move_to_a_different_volume_uses_its_own_rename_trial() {
    volume("HFS+", |mount| {
        let f = restarts::prepared();
        let host = root(&f);
        scan(&f);
        assert!(status(&f).contains("strategy: exchange"));
        stop(host);

        // The user moved the directory while the host was stopped.
        // Preserve the marker and the run but change the volume.
        let src = f.base.path().join("former");
        fs::rename(notes(&f), &src).unwrap();
        let dir = mount.join("moved");
        fs::create_dir_all(dir.join(".deve/new")).unwrap();
        fs::create_dir(dir.join(".deve/old")).unwrap();
        for name in ["folder.json", ".gitignore", "lock", "run"] {
            let path = Path::new(".deve").join(name);
            fs::copy(src.join(&path), dir.join(&path)).unwrap();
        }
        let before = fs::read(dir.join(".deve/run")).unwrap();
        fs::write(dir.join("a.md"), "outside\nbegin\nend\n").unwrap();
        let host = root(&f);
        failure(&f, &["folder", "scan"], &[], "FolderHalted");
        done(ask(&f, &["folder", "move"], &[dir.to_str().unwrap()]));
        failure(&f, &["folder", "scan"], &[], "FolderRestored");
        assert_eq!(fs::read(dir.join(".deve/run")).unwrap(), before);
        assert_eq!(
            fs::read(dir.join("a.md")).unwrap(),
            b"outside\nbegin\nend\n"
        );
        done(ask(&f, &["folder", "restore"], &["--yes"]));
        let shown = status(&f);
        assert!(shown.contains("strategy: two renames"), "{shown}");
        scan(&f);
        assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"begin\nend\n");
        let candidates = command(&f, "candidates");
        assert_eq!(candidates.lines().count(), 1, "{candidates}");
        let id = candidates.split_whitespace().next().unwrap();
        assert!(done(ask(&f, &["folder", "candidates", "show"], &[id])).contains("outside"));
        stop(host);

        let host = root(&f);
        scan(&f);
        assert!(status(&f).contains("strategy: two renames"));
        edit(&f, "/a.md", 10, 0, "after");
        scan(&f);
        assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"begin\nend\nafter");
        assert_eq!(text(&f, "/a.md"), "begin\nend\nafter");
        assert_eq!(command(&f, "candidates"), candidates);
        assert_eq!(fs::read(src.join("a.md")).unwrap(), b"begin\nend\n");
        stop(host);
    });
}
