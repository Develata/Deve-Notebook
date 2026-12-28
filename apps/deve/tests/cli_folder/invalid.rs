use super::*;

fn invalid(f: &Fixture, path: &str, bytes: &[u8], id: &str) {
    let shown = status(f);
    assert!(shown.contains(id) && shown.contains("NotUtf8"), "{shown}");
    assert_eq!(fs::read(notes(f).join(path)).unwrap(), bytes);
}

#[test]
fn folder_not_utf8_new() {
    let f = folder();
    let file = notes(&f).join("bad.md");
    fs::write(&file, [0xff]).unwrap();
    for _ in 0..2 {
        let host = root(&f);
        scan(&f);
        invalid(&f, "bad.md", &[0xff], "bad.md");
        let problem = status(&f);
        assert!(problem.contains("bad.md  NotUtf8 since "), "{problem}");
        failure(
            &f,
            &["tree", "resolve"],
            &["--path", "/bad.md"],
            "PathNotFound",
        );
        assert!(command(&f, "kept").is_empty());
        stop(host);
    }
}

#[test]
fn folder_not_utf8_tracked() {
    let f = folder();
    let host = root(&f);
    let bad = create(&f, "/bad.md");
    let first = create(&f, "/first.md");
    create(&f, "/good.md");
    edit(&f, "/bad.md", 0, 0, "before");
    scan(&f);
    let path = notes(&f).join("bad.md");
    fs::write(&path, [0xff, 0]).unwrap();
    scan(&f);
    invalid(&f, "bad.md", &[0xff, 0], &bad);
    edit(&f, "/bad.md", 6, 0, " app");
    edit(&f, "/good.md", 0, 0, "ok");
    scan(&f);
    invalid(&f, "bad.md", &[0xff, 0], &bad);
    both(&f, "good.md", "ok");
    assert_eq!(text(&f, "/bad.md"), "before app");
    stop(host);
    fs::write(notes(&f).join("first.md"), [0xf6]).unwrap();
    let host = root(&f);
    scan(&f);
    invalid(&f, "first.md", &[0xf6], &first);
    invalid(&f, "bad.md", &[0xff, 0], &bad);
    authors(&f, "/bad.md", 2, 0);
    assert_eq!(text(&f, "/first.md"), "");
    both(&f, "good.md", "ok");
    done(ask(&f, &["folder", "restore"], &[&bad]));
    scan(&f);
    both(&f, "bad.md", "before app");
    assert!(command(&f, "kept").contains(&bad));
    invalid(&f, "first.md", &[0xf6], &first);
    stop(host);
}

#[test]
fn folder_not_utf8_resumes() {
    let f = folder();
    let host = root(&f);
    let id = create(&f, "/story.md");
    edit(&f, "/story.md", 0, 0, "body\n");
    scan(&f);
    let story = notes(&f).join("story.md");
    fs::write(&story, [0xff]).unwrap();
    scan(&f);
    invalid(&f, "story.md", &[0xff], &id);
    edit(&f, "/story.md", 0, 0, "title\n");
    scan(&f);
    stop(host);
    fs::write(&story, "body\nend\n").unwrap();
    for _ in 0..2 {
        let host = root(&f);
        scan(&f);
        both(&f, "story.md", "title\nbody\nend\n");
        authors(&f, "/story.md", 2, 1);
        assert!(!status(&f).contains("NotUtf8"));
        assert!(command(&f, "kept").contains(&id));
        stop(host);
    }
}

pub(super) fn copies(f: &Fixture) -> Vec<String> {
    command(f, "kept")
        .lines()
        .map(|l| l.split_whitespace().next().unwrap().to_owned())
        .collect()
}

pub(super) fn export(f: &Fixture, key: &str, file: &str) -> Vec<u8> {
    let path = f.base.path().join(file);
    done(ask(
        f,
        &["folder", "kept", "export"],
        &[key, path.to_str().unwrap()],
    ));
    fs::read(path).unwrap()
}

#[test]
fn folder_kept() {
    let mut f = folder();
    let host = root(&f);
    let id = create(&f, "/bad.md");
    scan(&f);
    let filename = notes(&f).join("bad.md");
    let mut versions = Vec::new();
    for size in [1, 65_536, 133_000] {
        let data = vec![0xff; size];
        fs::write(&filename, &data).unwrap();
        scan(&f);
        invalid(&f, "bad.md", &data, &id);
        let key = copies(&f)
            .into_iter()
            .find(|key| !versions.iter().any(|(old, _)| old == key))
            .unwrap();
        assert!(key.starts_with(&id));
        versions.push((key, data));
    }
    stop(host);
    let copy = f.base.path().join("copy");
    common::writes::copy_store(&f.store, &copy);
    for (i, store) in [f.store.clone(), copy].into_iter().enumerate() {
        f.store = store;
        let host = root(&f);
        for (j, (key, bytes)) in versions.iter().enumerate() {
            assert_eq!(&export(&f, key, &format!("saved-{i}-{j}")), bytes);
        }
        assert_eq!(copies(&f).len(), versions.len());
        stop(host);
    }
    let host = root(&f);
    let key = &versions[0].0;
    done(ask(&f, &["folder", "kept", "discard"], &[key]));
    stop(host);
    let host = root(&f);
    assert!(!copies(&f).contains(key));
    assert_eq!(copies(&f).len(), 2);
    assert_eq!(fs::read(&filename).unwrap(), versions[2].1);
    stop(host);
}

#[test]
fn folder_not_utf8_old_file() {
    use std::io::Write;
    let f = folder();
    let host = root(&f);
    let id = create(&f, "/hold.md");
    edit(&f, "/hold.md", 0, 0, "base");
    scan(&f);
    let path = notes(&f).join("hold.md");
    let mut old = fs::OpenOptions::new().write(true).open(&path).unwrap();
    edit(&f, "/hold.md", 4, 0, " app");
    scan(&f);
    both(&f, "hold.md", "base app");
    old.write_all(&[0xfd]).unwrap();
    old.sync_all().unwrap();
    drop(old);
    scan(&f);
    assert!(status(&f).contains("NotUtf8"));
    stop(host);
    let host = root(&f);
    fs::write(&path, "base app + me").unwrap();
    scan(&f);
    assert!(status(&f).contains("NotUtf8"));
    assert_eq!(text(&f, "/hold.md"), "base app");
    done(ask(&f, &["folder", "resume"], &[&id]));
    scan(&f);
    both(&f, "hold.md", "base app + me");
    assert!(!status(&f).contains("NotUtf8"));
    stop(host);
    let host = root(&f);
    scan(&f);
    authors(&f, "/hold.md", 2, 1);
    assert_eq!(export(&f, &copies(&f)[0], "held"), b"\xfdase");
    stop(host);
}

#[test]
fn unclaimed_old_files_can_be_listed_copied_and_discarded_across_restarts() {
    let f = folder();
    let path = notes(&f).join(".deve/old/orphan");
    let bytes = vec![0xff; 70_000];
    fs::write(&path, &bytes).unwrap();
    let host = root(&f);
    scan(&f);
    let copies = copies(&f);
    let key = &copies[0];
    assert!(key.starts_with("old:"));
    stop(host);
    let host = root(&f);
    assert_eq!(export(&f, key, "unclaimed"), bytes);
    let file = f.base.path().join("unclaimed");
    fs::write(&file, b"earlier").unwrap();
    let (code, _, _) = common::cli::said(ask(
        &f,
        &["folder", "kept", "export"],
        &[key, file.to_str().unwrap()],
    ));
    assert_eq!(code, 1);
    assert_eq!(fs::read(file).unwrap(), b"earlier");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    done(ask(&f, &["folder", "kept", "discard"], &[key]));
    stop(host);
    let host = root(&f);
    assert!(command(&f, "kept").is_empty());
    assert!(!path.exists());
    stop(host);
}

#[test]
fn folder_pause_kill() {
    use super::child::Child;
    for step in ["BeforePause", "AfterPause", "BeforeResume", "AfterResume"] {
        eprintln!("pause/resume {step}");
        let f = folder();
        let host = Child::start(&f, "fast");
        let id = create(&f, "/a.md");
        edit(&f, "/a.md", 0, 0, "first");
        scan(&f);
        host.arm(&f, step, false);
        let path = notes(&f).join("a.md");
        fs::write(&path, [0xfe, 0]).unwrap();
        let client = if step.ends_with("Pause") {
            request(&f, true)
        } else {
            scan(&f);
            invalid(&f, "a.md", &[0xfe, 0], &id);
            Running::spawn(ask(&f, &["folder", "resume"], &[&id]))
        };
        host.hear(step);
        drop(client);
        drop(host);
        let copied = step != "BeforePause";
        {
            let store = f.open();
            assert_eq!(
                store.table_rows("folder_kept").unwrap().len(),
                usize::from(copied)
            );
            assert_eq!(
                store.table_rows("folder_kept_bytes").unwrap().len(),
                usize::from(copied)
            );
            store.close().unwrap();
        }
        fs::write(&path, "first and second").unwrap();
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", "first and second");
        assert!(!status(&f).contains("NotUtf8"));
        assert_eq!(copies(&f).len(), usize::from(copied));
        if copied {
            assert_eq!(export(&f, &copies(&f)[0], "kept"), [0xfe, 0]);
        }
        authors(&f, "/a.md", 1, 1);
        stop(host);
    }
}

#[test]
fn damaged_lengths_cannot_export_or_discard_the_only_copy() {
    let f = folder();
    let host = root(&f);
    create(&f, "/bad.md");
    scan(&f);
    fs::write(notes(&f).join("bad.md"), [0xff, 0]).unwrap();
    scan(&f);
    let key = copies(&f).pop().unwrap();
    stop(host);
    let mut store = f.open();
    let (raw, _) = store.table_rows("folder_kept").unwrap().remove(0);
    let data = store.table_rows("folder_kept_bytes").unwrap();
    store
        .test_edit_raw_row("folder_kept", &raw, Some(&[1, 0, 0, 0, 1]))
        .unwrap();
    store.close().unwrap();
    let host = root(&f);
    let file = f.base.path().join("copy");
    failure(
        &f,
        &["folder", "kept", "export"],
        &[&key, file.to_str().unwrap()],
        "FolderCorrupt",
    );
    assert!(!file.exists());
    failure(&f, &["folder", "kept", "discard"], &[&key], "FolderCorrupt");
    assert_eq!(text(&f, "/bad.md"), "");
    stop(host);
    let store = f.open();
    assert_eq!(store.table_rows("folder_kept_bytes").unwrap(), data);
    store.close().unwrap();
}

#[test]
fn held_store_copies_are_available_while_the_root_is_missing() {
    let f = folder();
    let host = super::child::Child::start(&f, "fast");
    create(&f, "/bad.md");
    scan(&f);
    fs::write(notes(&f).join("bad.md"), [0xff]).unwrap();
    scan(&f);
    let known = copies(&f);
    assert_eq!(known.len(), 1);
    let dir = notes(&f);
    let moved = f.base.path().join("moved");
    fs::rename(&dir, &moved).unwrap();
    fs::create_dir_all(dir.join(".deve/old")).unwrap();
    let stranger = dir.join(".deve/old/someone");
    fs::write(&stranger, "do not touch").unwrap();
    failure(&f, &["folder", "scan"], &[], "FolderHalted");
    assert_eq!(copies(&f), known);
    assert_eq!(export(&f, &known[0], "first"), [0xff]);
    drop(host);
    let host = root(&f);
    failure(&f, &["folder", "scan"], &[], "FolderHalted");
    assert_eq!(copies(&f), known);
    assert_eq!(export(&f, &known[0], "second"), [0xff]);
    assert_eq!(fs::read(stranger).unwrap(), b"do not touch");
    stop(host);
}

fn must_retain(f: &Fixture, key: &str, file: &str) {
    let (code, _, err) = said(ask(f, &["folder", "kept", "discard"], &[key]));
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("PathBlocked") && err.contains("still referenced"),
        "{err}"
    );
    assert_eq!(export(f, key, file), [255, 7]);
}

#[test]
fn a_kept_copy_survives_discard_while_any_binding_still_observes_it() {
    let f = folder();
    let host = root(&f);
    create(&f, "/held.md");
    scan(&f);
    fs::write(notes(&f).join("held.md"), [255, 7]).unwrap();
    scan(&f);
    let key = copies(&f).pop().unwrap();
    must_retain(&f, &key, "active");
    done(ask(&f, &["folder", "detach"], &[]));
    stop(host);
    let host = root(&f);
    must_retain(&f, &key, "detached");
    let other = f.base.path().join("other");
    fs::create_dir(&other).unwrap();
    super::attach::attach(&f, &other);
    must_retain(&f, &key, "switched");
    stop(host);
}

#[test]
fn a_displaced_file_protects_its_expected_bytes_until_retirement() {
    let f = folder();
    // Advance the quiet interval of a real open descriptor with the test clock.
    let host = super::child::Child::start(&f, "fast");
    let id = create(&f, "/held.md");
    edit(&f, "/held.md", 0, 0, "original");
    scan(&f);
    let path = notes(&f).join("held.md");
    fs::write(&path, [255, 7]).unwrap();
    let handle = fs::OpenOptions::new().write(true).open(&path).unwrap();
    scan(&f);
    let key = copies(&f).pop().unwrap();
    done(ask(&f, &["folder", "restore"], &[&id]));
    scan(&f);
    both(&f, "held.md", "original");
    drop(host);
    let host = root(&f);
    scan(&f);
    must_retain(&f, &key, "old");
    drop(handle);
    stop(host);
    let mut host = super::child::Child::start(&f, "miss");
    host.tick(1_500_000);
    host.hear("time 1500000");
    scan(&f);
    done(ask(&f, &["folder", "kept", "discard"], &[&key]));
    drop(host);
    let host = root(&f);
    assert!(copies(&f).is_empty());
    both(&f, "held.md", "original");
    stop(host);
}

#[test]
fn a_return_after_confirmed_absence_still_needs_an_answer() {
    for name in ["held.md", "returned.md"] {
        let f = folder();
        let host = root(&f);
        let id = create(&f, "/held.md");
        edit(&f, "/held.md", 0, 0, "body");
        scan(&f);
        let path = notes(&f).join("held.md");
        fs::write(&path, [255, 8]).unwrap();
        scan(&f);
        invalid(&f, "held.md", &[255, 8], &id);
        stop(host);

        let aside = notes(&f).join(".save");
        fs::rename(&path, &aside).unwrap();
        let mut worker = super::child::Child::start(&f, "miss");
        worker.hear("scan 0");
        worker.tick(11_000);
        worker.hear("scan 11000");
        assert!(done(ask(&f, &["tree", "list"], &["--trash"])).contains("held.md"));
        drop(worker);
        fs::rename(&aside, notes(&f).join(name)).unwrap();
        let host = root(&f);
        scan(&f);
        let place = format!("/{name}");
        assert_eq!(resolve(&f, &place), id);
        edit(&f, &place, 4, 0, " in app");
        scan(&f);
        invalid(&f, name, &[255, 8], &id);
        assert_eq!(text(&f, &place), "body in app");
        assert_eq!(copies(&f).len(), 1);
        done(ask(&f, &["folder", "restore"], &[&id]));
        scan(&f);
        both(&f, name, "body in app");
        stop(host);
    }
}

#[test]
fn one_missing_scan_does_not_authorize_writing_over_a_returned_file() {
    let f = folder();
    let host = root(&f);
    let id = create(&f, "/held.md");
    edit(&f, "/held.md", 0, 0, "body");
    scan(&f);
    let path = notes(&f).join("held.md");
    fs::write(&path, [255, 8]).unwrap();
    scan(&f);
    invalid(&f, "held.md", &[255, 8], &id);
    edit(&f, "/held.md", 4, 0, " in app");
    stop(host);
    let aside = notes(&f).join(".save");
    fs::rename(&path, &aside).unwrap();
    let host = super::child::Child::start(&f, "miss");
    host.hear("scan 0");
    drop(host);
    fs::rename(aside, &path).unwrap();
    let host = root(&f);
    scan(&f);
    invalid(&f, "held.md", &[255, 8], &id);
    assert_eq!(text(&f, "/held.md"), "body in app");
    assert_eq!(copies(&f).len(), 1);
    done(ask(&f, &["folder", "restore"], &[&id]));
    scan(&f);
    both(&f, "held.md", "body in app");
    stop(host);
}

#[test]
fn a_restore_killed_before_publish_needs_an_answer_for_a_later_broken_save() {
    let f = folder();
    let host = super::child::Child::start(&f, "fast");
    let id = create(&f, "/held.md");
    edit(&f, "/held.md", 0, 0, "body");
    scan(&f);
    let path = notes(&f).join("held.md");
    fs::write(&path, [255, 9]).unwrap();
    scan(&f);
    invalid(&f, "held.md", &[255, 9], &id);
    // The copy and the answer are durable. Publication has not opened.
    host.arm(&f, "Look", false);
    done(ask(&f, &["folder", "restore"], &[&id]));
    host.hear("Look");
    drop(host);
    fs::write(&path, [255, 8]).unwrap();
    let host = root(&f);
    scan(&f);
    invalid(&f, "held.md", &[255, 8], &id);
    assert_eq!(text(&f, "/held.md"), "body");
    let mut found = copies(&f)
        .into_iter()
        .enumerate()
        .map(|(i, key)| export(&f, &key, &format!("broken-{i}")))
        .collect::<Vec<_>>();
    found.sort();
    assert_eq!(found, [[255, 8], [255, 9]]);
    done(ask(&f, &["folder", "restore"], &[&id]));
    scan(&f);
    both(&f, "held.md", "body");
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "held.md", "body");
    assert_eq!(copies(&f).len(), 2);
    authors(&f, "/held.md", 1, 0);
    stop(host);
}

#[test]
fn a_late_save_cannot_be_discarded_or_exported_as_an_earlier_unclaimed_copy() {
    let f = folder();
    let file = notes(&f).join(".deve/old/orphan");
    let old = vec![0xff; 70_000];
    let saved = vec![0xfe; old.len()];
    fs::write(&file, &old).unwrap();
    let host = root(&f);
    let key = copies(&f).pop().unwrap();
    assert_eq!(export(&f, &key, "first"), old);
    stop(host);
    // An editor can still write through the old file after restoring
    // a store whose rows no longer name it.
    fs::write(&file, &saved).unwrap();
    let host = root(&f);
    let out = f.base.path().join("refused");
    failure(
        &f,
        &["folder", "kept", "export"],
        &[&key, out.to_str().unwrap()],
        "PathBlocked",
    );
    let discard = common::cli::said(ask(&f, &["folder", "kept", "discard"], &[&key]));
    assert!(file.exists(), "discard of the old key returned {discard:?}");
    assert_eq!(fs::read(&file).unwrap(), saved);
    assert_ne!(discard.0, 0);
    assert!(!out.exists());
    let fresh = copies(&f).pop().unwrap();
    assert_ne!(fresh, key);
    stop(host);
    let host = root(&f);
    assert_eq!(export(&f, &fresh, "new"), saved);
    done(ask(&f, &["folder", "kept", "discard"], &[&fresh]));
    assert!(!file.exists());
    assert!(command(&f, "kept").is_empty());
    stop(host);
}

#[test]
fn a_page_of_old_files_uses_the_selected_spelling_and_revision() {
    let f = folder();
    let dir = notes(&f).join(".deve/old");
    let files = deve_model::wire::FOLDER_ROWS * 2 + 1;
    for index in 0..files {
        fs::write(dir.join(format!("held-{index:03}")), index.to_be_bytes()).unwrap();
    }
    let host = root(&f);
    let all = copies(&f);
    assert_eq!(all.len(), files);
    let mut keys = all.clone();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), files);
    stop(host);
    let host = root(&f);
    assert_eq!(copies(&f), all);
    for index in [0, 31, 32, 63, 64] {
        assert_eq!(
            export(&f, &all[index], &format!("copy-{index}")),
            index.to_be_bytes()
        );
    }
    let first = dir.join("held-000");
    let other = f.base.path().join("also");
    fs::hard_link(&first, &other).unwrap();
    failure(
        &f,
        &["folder", "kept", "discard"],
        &[&all[0]],
        "PathBlocked",
    );
    assert!(first.exists());
    fs::remove_file(other).unwrap();
    done(ask(&f, &["folder", "kept", "discard"], &[&all[0]]));
    assert!(!first.exists());
    stop(host);
    let host = root(&f);
    assert_eq!(copies(&f), all[1..]);
    stop(host);
}
