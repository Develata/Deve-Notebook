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
