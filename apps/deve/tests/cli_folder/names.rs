use super::{child::Child, *};

fn outside(f: &Fixture, dir: &str) -> Vec<String> {
    let mut names = fs::read_dir(notes(f).join(dir))
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn folder_names() {
    let f = folder();
    let host = root(&f);
    let paths = [
        "/Plan.md",
        "/plan.md",
        "/é.md",
        "/e\u{301}.md",
        "/a.txt",
        "/CON.md",
        "/x\u{378}.md", // rejected by some APFS volumes
    ];
    let mut ids = Vec::new();
    for path in &paths {
        ids.push(create(&f, path));
        edit(&f, path, 0, 0, path);
    }
    scan(&f);
    let names = outside(&f, "");
    assert_eq!(
        names.len(),
        paths.len(),
        "{names:?} {:?} {}",
        ids,
        status(&f)
    );
    assert!(names.iter().any(|s| s == "a.txt.md"));
    let mut texts = Vec::new();
    for name in &names {
        let value = fs::read_to_string(notes(&f).join(name)).unwrap();
        if value == "/CON.md" {
            assert_ne!(name, "CON.md");
            fs::rename(notes(&f).join(name), notes(&f).join("outside.md")).unwrap();
        }
        texts.push(value);
    }
    assert!(
        paths.iter().all(|p| texts.iter().any(|s| s == p)),
        "{texts:?}"
    );
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    for (path, id) in paths.iter().zip(ids) {
        let path = if path == &"/CON.md" {
            "/outside.md"
        } else {
            *path
        };
        assert_eq!(resolve(&f, path), id);
    }
    both(&f, "outside.md", "/CON.md");
    let renamed = create(&f, "/regular.md");
    edit(&f, "/regular.md", 0, 0, "same document");
    scan(&f);
    commits(
        &f,
        &["tree", "rename"],
        &["--path", "/regular.md", "--name", "new\u{378}.md"],
    );
    commits(&f, &["dir", "create"], &["--path", "/dir\u{378}"]);
    create(&f, "/dir\u{378}/file.md");
    edit(&f, "/dir\u{378}/file.md", 0, 0, "nested");
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/new\u{378}.md"), renamed);
    assert!(!notes(&f).join("regular.md").exists());
    let entries = outside(&f, "");
    let named = |prefix: &str| {
        let entry = entries
            .iter()
            .find(|name| name.starts_with(prefix))
            .unwrap_or_else(|| panic!("{entries:?} {}", status(&f)));
        notes(&f).join(entry)
    };
    assert_eq!(fs::read(named("new")).unwrap(), b"same document");
    assert_eq!(fs::read(named("dir").join("file.md")).unwrap(), b"nested");
    stop(host);
}

#[test]
fn folder_ignore() {
    let f = folder();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "visible");
    scan(&f);
    stop(host);
    let dir = notes(&f);
    fs::write(dir.join(".deveignore"), "a.md\nb.md\nignored/\n").unwrap();
    fs::write(dir.join("a.md"), "changed outside").unwrap();
    fs::write(dir.join("b.md"), [0xff]).unwrap();
    fs::write(dir.join(".private.md"), [0xff]).unwrap();
    fs::create_dir(dir.join("ignored")).unwrap();
    fs::write(dir.join("ignored/doc.md"), "skip").unwrap();
    let host = root(&f);
    scan(&f);
    assert_eq!(text(&f, "/a.md"), "visible");
    assert!(!status(&f).contains("NotUtf8"));
    for name in ["/b.md", "/.private.md", "/ignored"] {
        failure(&f, &["tree", "resolve"], &["--path", name], "PathNotFound");
    }
    fs::write(dir.join(".deveignore"), "b.md\nignored/\n").unwrap();
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "changed outside");
    assert_eq!(fs::read(dir.join(".private.md")).unwrap(), [0xff]);
    authors(&f, "/a.md", 1, 1);
    stop(host);
}

#[test]
fn folder_inside() {
    use std::os::unix::fs::symlink;
    let f = folder();
    let host = root(&f);
    commits(&f, &["dir", "create"], &["--path", "/dir"]);
    let a = create(&f, "/dir/a.md");
    let b = create(&f, "/b.md");
    scan(&f);
    stop(host);
    let other = f.base.path().join("another-directory");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("a.md"), "outside").unwrap();
    let dir = notes(&f);
    fs::rename(dir.join("dir"), f.base.path().join("old-dir")).unwrap();
    fs::remove_file(dir.join("b.md")).unwrap();
    symlink(&other, dir.join("dir")).unwrap();
    symlink(other.join("a.md"), dir.join("b.md")).unwrap();
    let host = root(&f);
    scan(&f);
    edit(&f, "/dir/a.md", 0, 0, "a");
    edit(&f, "/b.md", 0, 0, "b");
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    let shown = status(&f);
    for id in [a, b] {
        assert!(
            shown
                .lines()
                .any(|l| l.contains(&id) && l.contains("PathBlocked")),
            "{shown}"
        );
    }
    assert_eq!(text(&f, "/dir/a.md"), "a");
    assert_eq!(text(&f, "/b.md"), "b");
    assert_eq!(fs::read_to_string(other.join("a.md")).unwrap(), "outside");
    assert_eq!(fs::read_dir(other).unwrap().count(), 1);
    assert!(dir.join("dir").is_symlink() && dir.join("b.md").is_symlink());
    stop(host);
}

#[test]
fn folder_renamed_outside() {
    let f = folder();
    let host = root(&f);
    commits(&f, &["dir", "create"], &["--path", "/dir"]);
    let a = create(&f, "/a.md");
    let b = create(&f, "/dir/b.md");
    edit(&f, "/a.md", 0, 0, "A");
    edit(&f, "/dir/b.md", 0, 0, "B");
    scan(&f);
    stop(host);
    let dir = notes(&f);
    fs::rename(dir.join("a.md"), dir.join("dir/renamed.md")).unwrap();
    fs::write(dir.join("dir/renamed.md"), "C").unwrap();
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/dir/renamed.md"), a);
    both(&f, "dir/renamed.md", "C");
    stop(host);
    fs::rename(dir.join("dir"), dir.join("moved")).unwrap();
    let now = dir.join("moved");
    fs::rename(now.join("renamed.md"), now.join("parked")).unwrap();
    fs::rename(now.join("b.md"), now.join("renamed.md")).unwrap();
    fs::rename(now.join("parked"), now.join("b.md")).unwrap();
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/moved/renamed.md"), b);
    assert_eq!(resolve(&f, "/moved/b.md"), a);
    both(&f, "moved/renamed.md", "B");
    both(&f, "moved/b.md", "C");
    stop(host);
    fs::rename(now.join("renamed.md"), now.join("b.md")).unwrap();
    let host = Child::start(&f, "fast");
    scan(&f);
    drop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/moved/b.md"), b);
    both(&f, "moved/b.md", "B");
    stop(host);
}

#[test]
fn folder_lost_candidacy() {
    for scan_between in [false, true] {
        let f = folder();
        let host = root(&f);
        let old = create(&f, "/a.md");
        edit(&f, "/a.md", 0, 0, "first");
        scan(&f);
        stop(host);
        let dir = notes(&f);
        fs::rename(dir.join("a.md"), dir.join("a.txt")).unwrap();
        if scan_between {
            let worker = Child::start(&f, "fast");
            scan(&f);
            failure(
                &f,
                &["tree", "resolve"],
                &["--path", "/a.md"],
                "PathNotFound",
            );
            drop(worker);
        }
        fs::write(dir.join("a.md"), "new draft").unwrap();
        let host = root(&f);
        scan(&f);
        assert_eq!(resolve(&f, "/a.md") == old, !scan_between);
        both(&f, "a.md", "new draft");
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "first");
        failure(
            &f,
            &["tree", "resolve"],
            &["--path", "/a.txt"],
            "PathNotFound",
        );
        if scan_between {
            fs::rename(dir.join("a.txt"), dir.join("b.md")).unwrap();
            scan(&f);
            assert_eq!(resolve(&f, "/b.md"), old);
            both(&f, "b.md", "first");
        }
        stop(host);
    }
}

#[test]
fn folder_moved_by_ledger() {
    let f = folder();
    let host = root(&f);
    commits(&f, &["dir", "create"], &["--path", "/a"]);
    let doc = create(&f, "/a/b.md");
    edit(&f, "/a/b.md", 0, 0, "kept");
    scan(&f);
    let base = notes(&f);
    fs::write(base.join("a/photo.jpg"), [0, 1, 2]).unwrap();
    commits(&f, &["tree", "rename"], &["--path", "/a", "--name", "new"]);
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/new/b.md"), doc);
    both(&f, "new/b.md", "kept");
    assert_eq!(fs::read(base.join("new/photo.jpg")).unwrap(), [0, 1, 2]);
    commits(&f, &["tree", "delete"], &["--path", "/new"]);
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(outside(&f, "new"), ["photo.jpg"]);
    assert_eq!(fs::read(base.join("new/photo.jpg")).unwrap(), [0, 1, 2]);
    let listing = done(ask(&f, &["tree", "list"], &["--trash"]));
    assert!(listing.contains("new"), "{listing}");
    stop(host);
}

#[test]
fn folder_path_taken() {
    let f = with_editor();
    let host = root(&f);
    for path in ["/same.md", "/other.md", "/raw.md"] {
        create(&f, path);
        edit(&f, path, 0, 0, path);
    }
    stop(host);
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("same.md"), "/same.md").unwrap();
    fs::write(dir.join("other.md"), "outside").unwrap();
    fs::write(dir.join("raw.md"), [0xff]).unwrap();
    bind(&f, &dir);
    for _ in 0..2 {
        let host = root(&f);
        scan(&f);
        both(&f, "same.md", "/same.md");
        authors(&f, "/same.md", 1, 0);
        let names = outside(&f, "");
        let mut values = names
            .iter()
            .map(|name| fs::read(dir.join(name)).unwrap())
            .collect::<Vec<_>>();
        values.sort();
        assert_eq!(
            values,
            [
                b"/other.md".to_vec(),
                b"/raw.md".to_vec(),
                b"/same.md".to_vec(),
                b"outside".to_vec(),
                vec![0xff]
            ]
        );
        assert_eq!(fs::read(dir.join("raw.md")).unwrap(), [0xff]);
        assert!(status(&f).contains("NotUtf8"));
        stop(host);
    }
}

#[test]
fn a_move_between_the_two_looks_is_decided_only_on_the_next_consistent_pair() {
    let f = super::restarts::prepared();
    let host = root(&f);
    scan(&f);
    let id = resolve(&f, "/a.md");
    stop(host);
    let mut host = Child::start(&f, "miss");
    host.hear("scan 0");
    fs::write(f.base.path().join("rename-now"), []).unwrap();
    let check = request(&f, true);
    host.hear("scan 0");
    assert!(!notes(&f).join("a.md").exists());
    assert_eq!(resolve(&f, "/a.md"), id);
    host.tick(1_000);
    host.hear("scan 1000");
    complete(check);
    assert_eq!(resolve(&f, "/renamed.md"), id);
    drop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "renamed.md", "begin\nend\n");
    assert_eq!(resolve(&f, "/renamed.md"), id);
    authors(&f, "/renamed.md", 1, 0);
    stop(host);
}

#[test]
fn a_case_change_in_a_chain_keeps_the_file_and_the_next_edit() {
    let f = folder();
    let host = root(&f);
    let a = create(&f, "/a.md");
    let b = create(&f, "/b.md");
    edit(&f, "/a.md", 0, 0, "first");
    edit(&f, "/b.md", 0, 0, "second");
    scan(&f);
    let dir = notes(&f);
    let folds = dir.join("A.md").exists();
    // Make both ledger moves visible to the same pass.
    done(ask(&f, &["folder", "detach"], &[]));
    commits(&f, &["tree", "rename"], &["--id", &a, "--name", "A.md"]);
    commits(&f, &["tree", "rename"], &["--id", &b, "--name", "a.md"]);
    fs::write(dir.join("a.md"), "first outside").unwrap();
    super::attach::attach(&f, &dir);
    scan(&f);
    let second = outside(&f, "").into_iter().find(|s| s != "A.md").unwrap();
    if folds {
        assert!(second.starts_with("a ("), "{second}");
    } else {
        assert_eq!(second, "a.md");
    }
    assert_eq!(resolve(&f, "/A.md"), a);
    assert_eq!(resolve(&f, "/a.md"), b);
    both(&f, "A.md", "first outside");
    assert_eq!(text(&f, "/a.md"), "second");
    assert_eq!(fs::read(dir.join(&second)).unwrap(), b"second");
    assert!(!status(&f).contains("FolderIo"));
    stop(host);
    let host = root(&f);
    edit(&f, "/A.md", 13, 0, " after restart");
    edit(&f, "/a.md", 6, 0, " too");
    scan(&f);
    both(&f, "A.md", "first outside after restart");
    assert_eq!(fs::read(dir.join(&second)).unwrap(), b"second too");
    assert_eq!(text(&f, "/a.md"), "second too");
    authors(&f, "/A.md", 2, 1);
    authors(&f, "/a.md", 2, 0);
    stop(host);
}

#[test]
fn a_kill_while_parked_cannot_strand_a_late_write_behind_two_occupied_names() {
    use std::io::Write;
    let f = folder();
    let dir = notes(&f);
    fs::write(dir.join("a.md"), "one").unwrap();
    fs::write(dir.join("b.md"), "two").unwrap();
    let host = root(&f);
    scan(&f);
    let a = resolve(&f, "/a.md");
    let b = resolve(&f, "/b.md");
    done(ask(&f, &["folder", "detach"], &[]));
    for (id, name) in [(&a, "temporary.md"), (&b, "a.md"), (&a, "b.md")] {
        commits(&f, &["tree", "rename"], &["--id", id, "--name", name]);
    }
    stop(host);
    let mut handles = ["a.md", "b.md"].map(|name| {
        fs::OpenOptions::new()
            .append(true)
            .open(dir.join(name))
            .unwrap()
    });
    let worker = Child::start(&f, "fast");
    worker.arm(&f, "Parked", false);
    let attach = Running::spawn(ask(
        &f,
        &["folder", "attach"],
        &[dir.to_str().unwrap(), "--yes"],
    ));
    worker.hear("Parked");
    let (at, slot) = if !dir.join("a.md").exists() {
        (0, "a.md")
    } else {
        (1, "b.md")
    };
    let gone = dir.join(slot);
    assert!(!gone.exists());
    handles[at].write_all(b" late").unwrap();
    handles[at].sync_all().unwrap();
    drop(handles);
    fs::write(&gone, "new occupant").unwrap();
    drop(attach);
    drop(worker);
    let store = f.open();
    assert_eq!(store.table_rows("folder_old").unwrap().len(), 1);
    assert_eq!(store.table_rows("folder_publish").unwrap().len(), 1);
    store.close().unwrap();
    for _ in 0..2 {
        let host = root(&f);
        scan(&f);
        assert_eq!(fs::read(&gone).unwrap(), b"new occupant");
        let state = status(&f);
        assert!(!state.contains("FolderIo"), "{state}");
        let public = outside(&f, "")
            .into_iter()
            .map(|file| fs::read_to_string(dir.join(file)).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(public.len(), 3, "{public:?}");
        for (i, (id, body)) in [(&a, "one"), (&b, "two")].into_iter().enumerate() {
            let value = format!("{body}{}", if i == at { " late" } else { "" });
            assert_eq!(done(ask(&f, &["checkout"], &["--id", id])), value);
            assert_eq!(
                public.iter().filter(|s| *s == &value).count(),
                1,
                "{public:?}"
            );
        }
        assert_eq!(fs::read_dir(dir.join(".deve/old")).unwrap().count(), 0);
        stop(host);
        let store = f.open();
        assert!(store.table_rows("folder_publish").unwrap().is_empty());
        assert!(store.table_rows("folder_old").unwrap().is_empty());
        store.close().unwrap();
    }
}

#[test]
fn an_outside_change_of_case_or_unicode_spelling_is_still_a_rename() {
    let f = folder();
    let host = root(&f);
    let id = create(&f, "/café.md");
    edit(&f, "/café.md", 0, 0, "note");
    scan(&f);
    stop(host);
    let dir = notes(&f);
    let initial = outside(&f, "").pop().unwrap();
    let requested = if initial == "café.md" {
        "cafe\u{301}.md"
    } else {
        "CAFÉ.md"
    };
    fs::rename(dir.join(&initial), dir.join("via")).unwrap();
    fs::rename(dir.join("via"), dir.join(requested)).unwrap();
    let mut actual = outside(&f, "").pop().unwrap();
    if initial == actual {
        fs::rename(dir.join(&initial), dir.join("via")).unwrap();
        fs::rename(dir.join("via"), dir.join("CAFÉ.md")).unwrap();
        actual = outside(&f, "").pop().unwrap();
    }
    assert_ne!(initial, actual);
    let current = format!("/{actual}");
    for _ in 0..2 {
        let host = root(&f);
        scan(&f);
        assert_eq!(resolve(&f, &current), id);
        both(&f, &actual, "note");
        authors(&f, &current, 1, 0);
        stop(host);
    }
}

#[test]
fn a_bad_ignore_pattern_reports_the_file_and_line() {
    bad_ignore(
        b"\xef\xbb\xbfleft.md\r\n# comment\r\n\r\n{a\r\nright.md\r\n",
        4,
        "FolderIo",
    );
}

#[test]
fn invalid_utf8_in_ignore_rules_reports_the_file_and_line() {
    bad_ignore(b"left.md\n\xff\nright.md\n", 2, "NotUtf8");
}

// A status with problems has pages before the summary.
fn status_result(f: &Fixture) -> serde_json::Value {
    let output = done(ask(f, &["folder", "status"], &["--json"]));
    let mut last: serde_json::Value = serde_json::from_str(output.lines().last().unwrap()).unwrap();
    assert_eq!(last["outcome"], "done", "{last}");
    last["result"].take()
}

fn bad_ignore(bytes: &[u8], line: u64, code: &str) {
    // First publish only the completed text. An empty predecessor
    // could make "changed" a better match for an older version.
    let f = with_editor();
    fs::create_dir(notes(&f)).unwrap();
    let host = root(&f);
    let dir = notes(&f);
    let doc = create(&f, "/a.md");
    for path in ["/left.md", "/right.md", "/b.md"] {
        create(&f, path);
    }
    for path in ["/left.md", "/right.md", "/a.md", "/b.md"] {
        edit(&f, path, 0, 0, "start");
    }
    super::attach::attach(&f, &dir);
    scan(&f);
    stop(host);
    let ignore = dir.join(".deveignore");
    fs::write(&ignore, bytes).unwrap();
    for name in ["left.md", "a.md", "right.md", "new.md"] {
        fs::write(dir.join(name), "changed").unwrap();
    }
    fs::create_dir(dir.join("later")).unwrap();
    fs::write(dir.join("later/new.md"), "nested").unwrap();
    let host = root(&f);
    edit(&f, "/b.md", 5, 0, " app");
    scan(&f);
    let at = format!(".deveignore line {line}");
    let check = || {
        let current = status(&f);
        assert!(current.contains(code) && current.contains(&at), "{current}");
        let summary = done(ask(&f, &["repo", "status"], &[]));
        assert!(summary.contains(code) && summary.contains(&at), "{summary}");
        let state = status_result(&f);
        assert_eq!(state["deveignore_line"], line.to_string(), "{state}");
        assert_eq!(state["code"], code, "{state}");
        for name in ["left.md", "right.md"] {
            assert_eq!(text(&f, &format!("/{name}")), "start");
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"changed");
        }
        for path in ["/new.md", "/later"] {
            failure(&f, &["tree", "resolve"], &["--path", path], "PathNotFound");
        }
        both(&f, "a.md", "changed");
        both(&f, "b.md", "start app");
    };
    check();
    done(ask(&f, &["folder", "detach"], &[]));
    super::attach::attach(&f, &dir);
    scan(&f);
    check();
    stop(host);
    let host = root(&f);
    scan(&f);
    check();
    fs::write(&ignore, b"left.md\nright.md\n").unwrap();
    ordinary_scan(&f);
    assert!(!status(&f).contains(".deveignore"));
    both(&f, "new.md", "changed");
    both(&f, "later/new.md", "nested");
    fs::remove_file(&ignore).unwrap();
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/a.md"), doc);
    for name in ["left.md", "right.md", "a.md", "new.md"] {
        both(&f, name, "changed");
    }
    authors(&f, "/a.md", 1, 1);
    authors(&f, "/b.md", 2, 0);
    authors(&f, "/new.md", 0, 1);
    stop(host);
}

#[test]
fn unreadable_ignore_on_a_cold_start_does_not_thaw_a_file() {
    let f = folder();
    let dir = notes(&f);
    let rules = dir.join(".deveignore");
    let file = dir.join("c.md");
    let host = root(&f);
    create(&f, "/c.md");
    edit(&f, "/c.md", 0, 0, "start");
    scan(&f);
    fs::write(&rules, "c.md\n").unwrap();
    scan(&f);
    assert!(status(&f).contains("Ignored"));
    edit(&f, "/c.md", 5, 0, " frozen");
    scan(&f);
    assert_eq!(fs::read(&file).unwrap(), b"start");
    stop(host);

    common::mode(&rules, 0);
    let host = root(&f);
    failure(&f, &["folder", "scan"], &["--full"], "FolderIo");
    let info = status_result(&f);
    assert_eq!(info["system"], libc::EACCES, "{info}");
    assert!(info["last_scan"].is_null(), "{info}");
    assert_eq!(text(&f, "/c.md"), "start frozen");
    assert_eq!(fs::read(&file).unwrap(), b"start");

    common::mode(&rules, 0o600);
    scan(&f);
    assert!(status(&f).contains("Ignored"));
    assert_eq!(fs::read(&file).unwrap(), b"start");
    fs::remove_file(rules).unwrap();
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "c.md", "start frozen");
    authors(&f, "/c.md", 2, 0);
    stop(host);
}

#[test]
fn a_moved_directory_can_put_an_existing_file_under_an_ignore_rule() {
    let f = folder();
    let dir = notes(&f);
    let rules = dir.join(".deveignore");
    let host = root(&f);
    commits(&f, &["dir", "create"], &["--path", "/one"]);
    let id = create(&f, "/one/c.md");
    edit(&f, "/one/c.md", 0, 0, "start");
    fs::write(&rules, "two/c.md\n").unwrap();
    scan(&f);
    both(&f, "one/c.md", "start");
    done(ask(&f, &["folder", "detach"], &[]));
    edit(&f, "/one/c.md", 5, 0, " frozen");
    commits(
        &f,
        &["tree", "rename"],
        &["--path", "/one", "--name", "two"],
    );
    stop(host);

    // Reattach with both the edit and its parent's rename pending.
    let host = root(&f);
    done(ask(
        &f,
        &["folder", "attach"],
        &[dir.to_str().unwrap(), "--yes"],
    ));
    scan(&f);
    assert_eq!(resolve(&f, "/two/c.md"), id);
    assert!(!dir.join("one").exists());
    assert!(status(&f).contains("Ignored"));
    assert_eq!(fs::read(dir.join("two/c.md")).unwrap(), b"start");
    stop(host);

    let host = root(&f);
    scan(&f);
    assert_eq!(fs::read(dir.join("two/c.md")).unwrap(), b"start");
    fs::remove_file(rules).unwrap();
    scan(&f);
    both(&f, "two/c.md", "start frozen");
    assert_eq!(resolve(&f, "/two/c.md"), id);
    authors(&f, "/two/c.md", 2, 0);
    stop(host);
}

#[test]
fn unreadable_ignore_waits_for_saves_but_keeps_publishing() {
    let f = folder();
    let dir = notes(&f);
    let ignore = dir.join(".deveignore");
    let host = root(&f);
    for path in ["/a.md", "/b.md", "/c.md", "/d.md"] {
        create(&f, path);
        edit(&f, path, 0, 0, "start");
    }
    scan(&f);
    stop(host);
    fs::write(&ignore, b"c.md\n").unwrap();
    let mut host = Child::after(&f, "miss", 30_000);
    host.hear("scan 0");
    scan(&f);
    assert!(status(&f).contains("Ignored"));
    let previous = status_result(&f)["last_scan"].clone();
    common::mode(&ignore, 0);
    assert_eq!(
        fs::read(&ignore).unwrap_err().raw_os_error(),
        Some(libc::EACCES),
        "run the folder tests as an ordinary user"
    );
    fs::write(dir.join("a.md"), "saved").unwrap();
    fs::write(dir.join("new.md"), "later").unwrap();
    fs::remove_file(dir.join("d.md")).unwrap();
    edit(&f, "/b.md", 5, 0, " app");
    edit(&f, "/c.md", 5, 0, " frozen");
    failure(&f, &["folder", "scan"], &["--full"], "FolderIo");
    for now in [3_000, 20_000] {
        host.tick(now);
        host.hear(&format!("scan {now}"));
    }
    let report = status(&f);
    let state = status_result(&f);
    assert_eq!(state["system"], libc::EACCES, "{state}");
    assert_eq!(state["last_scan"], previous, "{state}");
    assert_eq!(text(&f, "/a.md"), "start");
    assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"saved");
    failure(
        &f,
        &["tree", "resolve"],
        &["--path", "/new.md"],
        "PathNotFound",
    );
    assert_eq!(text(&f, "/d.md"), "start");
    assert!(!dir.join("d.md").exists());
    both(&f, "b.md", "start app");
    assert_eq!(fs::read(dir.join("c.md")).unwrap(), b"start");

    assert!(
        report.contains(".deveignore") && report.contains("FolderIo"),
        "{report}"
    );

    // Repair without a watcher hint. The next retry sees the files
    // for the first time. A disappearance during the outage is new.
    fs::write(dir.join("d.md"), "start").unwrap();
    common::mode(&ignore, 0o600);
    host.tick(21_000);
    host.hear("scan 21000");
    host.tick(24_000);
    host.hear("scan 24000");
    both(&f, "a.md", "saved");
    both(&f, "new.md", "later");
    assert!(!status(&f).contains(".deveignore"));
    drop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "saved");
    both(&f, "b.md", "start app");
    both(&f, "new.md", "later");
    assert_eq!(fs::read(dir.join("c.md")).unwrap(), b"start");
    fs::remove_file(ignore).unwrap();
    scan(&f);
    both(&f, "c.md", "start frozen");
    authors(&f, "/a.md", 1, 1);
    authors(&f, "/b.md", 2, 0);
    authors(&f, "/new.md", 0, 1);
    stop(host);
}

#[test]
fn unreadable_ignore_never_publishes_over_an_exchanged_twin() {
    let f = folder();
    let dir = notes(&f);
    let ignore = dir.join(".deveignore");
    let host = root(&f);
    let first = create(&f, "/x.md");
    create(&f, "/y.md");
    for path in ["/x.md", "/y.md"] {
        edit(&f, path, 0, 0, "same");
    }
    scan(&f);
    let identity = status_result(&f)["identity"].as_bool().unwrap();
    stop(host);
    let mut host = Child::start(&f, "miss");
    host.hear("scan 0");
    fs::write(&ignore, b"# temporarily unavailable\n").unwrap();
    common::mode(&ignore, 0);
    for (from, to) in [("x.md", "tmp"), ("y.md", "x.md"), ("tmp", "y.md")] {
        fs::rename(dir.join(from), dir.join(to)).unwrap();
    }
    edit(&f, "/x.md", 4, 0, " app");
    failure(&f, &["folder", "scan"], &[], "FolderIo");
    host.tick(3_000);
    host.hear("scan 3000");
    let expected: &[u8] = if identity { b"same" } else { b"same app" };
    assert_eq!(fs::read(dir.join("x.md")).unwrap(), expected);
    assert_eq!(fs::read(dir.join("y.md")).unwrap(), b"same");
    drop(host);
    common::mode(&ignore, 0o600);
    let host = root(&f);
    scan(&f);
    let (changed, other) = if identity {
        ("y.md", "x.md")
    } else {
        ("x.md", "y.md")
    };
    assert_eq!(resolve(&f, &format!("/{changed}")), first);
    both(&f, changed, "same app");
    both(&f, other, "same");
    stop(host);
}
