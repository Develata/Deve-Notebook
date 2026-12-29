//! Barriers for name commits. Stop after the ledger selected a name
//! and before a reader could have used it as a text.
use super::{child::Child, *};

#[test]
fn a_rename_paired_by_path_remains_unread_across_a_second_kill() {
    // The empty document may have been published before the text. The line
    // that stays keeps the save nearer to the text in either case.
    let (old, new) = ("a line that stays\nold", "a line that stays\nnew");
    let f = folder();
    let worker = Child::start(&f, "fast");
    let a = create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, old);
    scan(&f);
    worker.arm(&f, "Renamed", false);
    commits(
        &f,
        &["tree", "rename"],
        &["--path", "/a.md", "--name", "b.md"],
    );
    worker.hear("Renamed");
    drop(worker);
    let dir = notes(&f);
    fs::write(dir.join(".save"), new).unwrap();
    fs::rename(dir.join(".save"), dir.join("b.md")).unwrap();
    fs::write(f.base.path().join("AfterNames"), "stop").unwrap();
    let worker = Child::start(&f, "fast");
    worker.hear("AfterNames");
    assert_eq!(text(&f, "/b.md"), old);
    drop(worker);

    let host = root(&f);
    scan(&f);
    both(&f, "b.md", new);
    assert_eq!(resolve(&f, "/b.md"), a);
    let notes = command(&f, "marks");
    assert_eq!(notes.matches("OtherFile").count(), 1, "{notes}");
    authors(&f, "/b.md", 1, 1);
    stop(host);
}

#[test]
fn a_staged_file_renamed_over_another_without_birth_times_keeps_its_document() {
    let f = with_editor();
    fs::create_dir(notes(&f)).unwrap();
    let mut e = engine(&f);
    e.test_bind_trial(&notes(&f).canonicalize().unwrap(), true, Some(false))
        .unwrap();
    e.close().unwrap();
    let worker = Child::start(&f, "fast");
    let a = create(&f, "/a.md");
    let b = create(&f, "/b.md");
    edit(&f, "/a.md", 0, 0, "A");
    edit(&f, "/b.md", 0, 0, "B");
    scan(&f);
    worker.arm(&f, "Swap", false);
    edit(&f, "/a.md", 0, 0, "new ");
    worker.hear("Swap");
    drop(worker);
    let dir = notes(&f);
    assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"new A");
    fs::rename(dir.join("a.md"), dir.join("b.md")).unwrap();
    let worker = Child::start(&f, "fast");
    scan(&f);
    drop(worker);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/b.md"), a);
    both(&f, "b.md", "new A");
    authors(&f, "/b.md", 2, 0);
    assert_eq!(done(ask(&f, &["checkout"], &["--id", &b])), "B");
    stop(host);
}

#[test]
fn a_single_answer_covers_every_portion_of_moves_after_a_kill() {
    for choice in ["resume", "restore"] {
        let f = folder();
        let worker = Child::start(&f, "fast");
        let ids: Vec<_> = (0..5).map(|i| create(&f, &format!("/{i}.md"))).collect();
        scan(&f);
        drop(worker);
        let dir = notes(&f);
        for i in 0..ids.len() {
            fs::rename(dir.join(format!("{i}.md")), dir.join(format!("new-{i}.md"))).unwrap();
        }
        let base = f.base.path();
        fs::write(base.join("NameLimit"), "limit").unwrap();
        let worker = Child::start(&f, "fast");
        failure(&f, &["folder", "scan"], &[], "FolderHalted");
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(&resolve(&f, &format!("/{i}.md")), id);
        }
        worker.arm(&f, "Portion", false);
        done(ask(&f, &["folder", choice], &[]));
        worker.hear("Portion");
        drop(worker);
        assert!(!base.join("Portion").exists());
        let worker = Child::start(&f, "fast");
        scan(&f);
        assert!(!status(&f).contains("FolderHalted"));
        drop(worker);
        let host = root(&f);
        scan(&f);
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(&resolve(&f, &format!("/new-{i}.md")), id);
            both(&f, &format!("new-{i}.md"), "");
        }
        stop(host);
    }
}

#[test]
fn directory_moves_and_removals_preserve_other_files_at_each_step() {
    for action in ["rename", "delete"] {
        let stops = if action == "rename" {
            ["BeforeRename", "Renamed", "RenameSynced", "RenameClosed"]
        } else {
            ["BeforeRemove", "Removed", "RemoveSynced", "RemoveClosed"]
        };
        for step in stops {
            eprintln!("directory {action} {step}");
            let f = folder();
            let worker = Child::start(&f, "fast");
            commits(&f, &["dir", "create"], &["--path", "/dir"]);
            let id = create(&f, "/dir/doc.md");
            edit(&f, "/dir/doc.md", 0, 0, "inside");
            scan(&f);
            let dir = notes(&f);
            fs::write(dir.join("dir/photo.jpg"), [0xfd, 0xca]).unwrap();
            worker.arm(&f, step, false);
            let args = if action == "rename" {
                &["--path", "/dir", "--name", "other"][..]
            } else {
                &["--path", "/dir"][..]
            };
            commits(&f, &["tree", action], args);
            worker.hear(step);
            drop(worker);
            let host = root(&f);
            scan(&f);
            if action == "rename" {
                assert_eq!(resolve(&f, "/other/doc.md"), id);
                both(&f, "other/doc.md", "inside");
                authors(&f, "/other/doc.md", 1, 0);
                assert!(!dir.join("dir").exists());
                assert_eq!(fs::read(dir.join("other/photo.jpg")).unwrap(), [0xfd, 0xca]);
            } else {
                assert_eq!(fs::read(dir.join("dir/photo.jpg")).unwrap(), [0xfd, 0xca]);
                assert!(!dir.join("dir/doc.md").exists());
                assert_eq!(done(ask(&f, &["checkout"], &["--id", &id])), "inside");
                let trash = done(ask(&f, &["tree", "list"], &["--trash"]));
                assert!(trash.contains("dir"), "{trash}");
            }
            stop(host);
        }
    }
}
