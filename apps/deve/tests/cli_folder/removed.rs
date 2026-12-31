use super::{child::Child, *};

#[test]
fn folder_deleted_outside() {
    let f = folder();
    let host = root(&f);
    commits(&f, &["dir", "create"], &["--path", "/gone"]);
    let a = create(&f, "/one.md");
    let b = create(&f, "/gone/two.md");
    create(&f, "/pending.md");
    for path in ["/one.md", "/gone/two.md", "/pending.md"] {
        edit(&f, path, 0, 0, path);
    }
    scan(&f);
    stop(host);

    let park = f.base.path().join("one.txt");
    fs::rename(notes(&f).join("one.md"), &park).unwrap();
    fs::remove_file(notes(&f).join("gone/two.md")).unwrap();
    fs::remove_dir(notes(&f).join("gone")).unwrap();
    let worker = Child::start(&f, "fast");
    scan(&f);
    drop(worker);
    let host = root(&f);
    scan(&f);
    let trash = done(ask(&f, &["tree", "list"], &["--trash"]));
    for name in ["one.md", "gone"] {
        assert!(trash.contains(name), "{trash}");
    }
    assert_eq!(done(ask(&f, &["checkout"], &["--id", &b])), "/gone/two.md");
    fs::rename(&park, notes(&f).join("returned.md")).unwrap();
    scan(&f);
    assert_eq!(resolve(&f, "/returned.md"), a);
    both(&f, "returned.md", "/one.md");
    stop(host);
    let mut host = Child::after(&f, "miss", 30_000);
    host.hear("scan 0");
    edit(&f, "/pending.md", 11, 0, " changed");
    fs::remove_file(notes(&f).join("pending.md")).unwrap();
    let capture = request(&f, true);
    host.hear("scan 0");
    host.tick(11_000);
    host.hear("scan 11000");
    complete(capture);
    drop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "pending.md", "/pending.md changed");
    assert!(command(&f, "marks").contains("Kept"));
    stop(host);
}

fn deleted(f: &Fixture, id: &str, undone: bool) {
    let host = root(f);
    scan(f);
    assert_eq!(done(ask(f, &["checkout"], &["--id", id])), "the last save");
    let history = done(ask(f, &["history"], &["--id", id]));
    let intent = format!("  author {} intent ", "05".repeat(32));
    assert_eq!(history.matches(&intent).count(), 1, "{history}");
    let trash = done(ask(f, &["tree", "list"], &["--trash"]));
    assert_ne!(trash.contains("a.md"), undone, "{trash}");
    failure(
        f,
        &["tree", "resolve"],
        &["--path", "/a.md"],
        "PathNotFound",
    );
    assert!(!notes(f).join("a.md").exists());
    let path = f.base.path().join("refused");
    fs::write(&path, "not allowed").unwrap();
    let outcome = common::writes::tell(
        f,
        &["doc", "edit"],
        &[
            "--id",
            id,
            "--base",
            "tip",
            "--file",
            path.to_str().unwrap(),
        ],
    );
    let code = if undone {
        "TargetUnplaced"
    } else {
        "TargetTrashed"
    };
    assert_eq!(outcome.code(), code, "{outcome:?}");
    assert_eq!(done(ask(f, &["checkout"], &["--id", id])), "the last save");
    stop(host);
}

#[test]
fn folder_deleted_unread() {
    for undone in [false, true] {
        for step in [
            "BeforeRemove",
            "Removed",
            "RemoveSynced",
            "RemoveClosed",
            "OldFile",
        ] {
            eprintln!("app removal {step} undo={undone}");
            let f = folder();
            let host = root(&f);
            let made = commits(&f, &["doc", "create"], &["--path", "/a.md"]);
            let id = made["detail"]["node"].as_str().unwrap();
            scan(&f);
            stop(host);
            let worker = Child::start(&f, "miss");
            worker.hear("scan 0");
            worker.arm(&f, step, false);
            fs::write(notes(&f).join("a.md"), "the last save").unwrap();
            if undone {
                let intent = made["request"]["intent"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{made}"));
                commits(&f, &["undo"], &[intent]);
            } else {
                commits(&f, &["tree", "delete"], &["--id", id]);
            }
            let client = request(&f, true);
            worker.hear(step);
            // Cancel the client first. Otherwise it can see a dead
            // socket and start a different host during the kill.
            drop(client);
            drop(worker);
            let worker = Child::start(&f, "fast");
            scan(&f);
            drop(worker);
            deleted(&f, id, undone);
        }
    }
}

#[test]
fn deleting_a_visible_subtree_keeps_its_hidden_child_and_accepts_an_incoming_move() {
    let f = folder();
    let host = root(&f);
    commits(&f, &["dir", "create"], &["--path", "/top"]);
    commits(&f, &["dir", "create"], &["--path", "/top/sub"]);
    let parent = resolve(&f, "/top/sub");
    let shown = create(&f, "/top/sub/shown.md");
    let hidden = create(&f, "/other.md");
    let moving = create(&f, "/new.md");
    for path in ["/top/sub/shown.md", "/other.md", "/new.md"] {
        edit(&f, path, 0, 0, path);
    }
    scan(&f);
    commits(
        &f,
        &["tree", "rename"],
        &["--id", &hidden, "--name", ".hidden.md"],
    );
    commits(
        &f,
        &["tree", "move"],
        &["--id", &hidden, "--to-id", &parent],
    );
    scan(&f);
    stop(host);
    let root_path = notes(&f);
    let away = f.base.path().join("offsite");
    fs::rename(root_path.join("top"), &away).unwrap();
    // A file that was replaced stays for ten minutes where the disk cannot
    // say whether it is open, and its document is not deleted before.
    let mut worker = Child::after(&f, "miss", 600_000);
    worker.hear("scan 0");
    worker.tick(11_000);
    worker.hear("scan 11000");
    assert_eq!(resolve(&f, "/top/sub/.hidden.md"), hidden);
    let state = status(&f);
    assert!(
        !state.contains("pending") && !state.contains("PathBlocked"),
        "{state}"
    );
    scan(&f);
    assert_eq!(resolve(&f, "/top/sub"), parent);
    assert!(!root_path.join("top").exists());
    assert!(status(&f).contains("Ignored"));
    assert_eq!(fs::read(root_path.join("other.md")).unwrap(), b"/other.md");
    assert_eq!(
        done(ask(&f, &["checkout"], &["--id", &shown])),
        "/top/sub/shown.md"
    );
    failure(
        &f,
        &["tree", "resolve"],
        &["--path", "/top/sub/shown.md"],
        "PathNotFound",
    );
    drop(worker);
    let host = root(&f);
    commits(
        &f,
        &["tree", "move"],
        &["--id", &moving, "--to-id", &parent],
    );
    edit(&f, "/top/sub/new.md", 7, 0, " again");
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/top/sub/new.md"), moving);
    both(&f, "top/sub/new.md", "/new.md again");
    assert!(!root_path.join("new.md").exists());
    assert!(!root_path.join("top/sub/shown.md").exists());
    assert_eq!(text(&f, "/top/sub/.hidden.md"), "/other.md");
    assert!(!root_path.join("top/sub/.hidden.md").exists());
    assert_eq!(
        fs::read(away.join("sub/shown.md")).unwrap(),
        b"/top/sub/shown.md"
    );
    commits(
        &f,
        &["tree", "rename"],
        &["--id", &hidden, "--name", "visible.md"],
    );
    scan(&f);
    both(&f, "top/sub/visible.md", "/other.md");
    assert!(!root_path.join("other.md").exists());
    stop(host);
}
