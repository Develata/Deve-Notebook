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
    let mut host = Child::start(&f, "miss");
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
