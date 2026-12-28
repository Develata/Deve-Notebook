use super::{child::Child, *};

pub(super) const STEPS: [&str; 8] = [
    "Look", "Stage", "Open", "Move", "Swap", "Durable", "Close", "OldFile",
];

pub(super) fn prepared() -> Fixture {
    prepare(None)
}

pub(super) fn prepare(at: Option<&Path>) -> Fixture {
    let f = with_editor();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "begin\nend\n");
    stop(host);
    let local = notes(&f);
    let path = at.unwrap_or(&local);
    fs::create_dir(path).unwrap();
    if at.is_some() {
        std::os::unix::fs::symlink(path, &local).unwrap();
    }
    bind(&f, path);
    f
}

pub(super) fn trial(f: &Fixture, step: &str, inject: Option<&str>, fault: bool) {
    let child = Child::start(f, "fast");
    scan(f);
    both(f, "a.md", "begin\nend\n");
    if let Some(text) = inject {
        fs::write(f.base.path().join("save-Move"), text).unwrap();
    }
    child.arm(f, step, fault);
    edit(f, "/a.md", 10, 0, "app\n");
    child.hear(step);
    if fault {
        scan(f);
        both(f, "a.md", "begin\nend\napp\n");
    }
    // Kill while the folder thread is still at the barrier.
    drop(child);
}

// Reopen after the host has stopped. Read the committed record and
// reconstruct the saved text at the heads actually named by each row.
pub(super) fn recorded(f: &Fixture, expected: &[(&str, &str, Option<&str>)]) {
    use deve_ledger::store::folder::{Candidate, Fingerprint, Record};
    use deve_model::{BranchId, Target};
    let store = f.open();
    assert!(store.table_rows("folder_publish").unwrap().is_empty());
    let reader = store.reader();
    let mut files = std::collections::BTreeMap::new();
    let mut candidates = std::collections::BTreeMap::new();
    reader
        .folder(|view| {
            let (id, _) = view.attached()?.unwrap();
            view.visit::<Record>(&id, |(_, node), row| {
                assert!(!row.gone && row.missing.is_none());
                assert!(
                    files
                        .insert(row.at.name, (node, row.doc.unwrap()))
                        .is_none()
                );
                Ok(true)
            })?;
            view.visit::<Candidate>(&[], |branch, row| {
                assert!(candidates.insert(row.doc, (branch, row.version)).is_none());
                Ok(true)
            })
        })
        .unwrap();
    reader
        .at_cut(|cut| {
            for &(name, text, candidate) in expected {
                let (doc, row) = files.remove(name).unwrap();
                let published = &row.history.visits.last().unwrap().version;
                assert!(row.pause.is_none());
                assert_eq!(row.observed, Fingerprint::of(text.as_bytes()));
                assert_eq!(published.text, row.observed);
                assert_eq!(
                    published.heads,
                    cut.heads(Target::Doc(doc), BranchId::MAIN)?
                );
                let (version, _) = cut
                    .text_view(doc, &published.heads, BranchId::MAIN)?
                    .unwrap();
                assert_eq!(version.text(), text);
                if let Some(save) = candidate {
                    let (branch, version) = candidates.remove(&doc).unwrap();
                    assert_eq!(version.text, Fingerprint::of(save.as_bytes()));
                    let (view, _) = cut.text_view(doc, &version.heads, branch)?.unwrap();
                    assert_eq!(view.text(), save);
                }
            }
            Ok(())
        })
        .unwrap();
    assert!(files.is_empty() && candidates.is_empty());
    store.close().unwrap();
}

#[test]
fn folder_kill_every_step() {
    kill_each(STEPS, prepared);
}

pub(super) fn kill_each(
    steps: impl IntoIterator<Item = &'static str>,
    mut next: impl FnMut() -> Fixture,
) {
    for step in steps {
        for fault in [false, true] {
            eprintln!("publish {step} error={fault}");
            let f = next();
            trial(&f, step, None, fault);
            let host = root(&f);
            scan(&f);
            both(&f, "a.md", "begin\nend\napp\n");
            authors(&f, "/a.md", 2, 0);
            assert!(command(&f, "candidates").is_empty());
            stop(host);
            recorded(&f, &[("a.md", "begin\nend\napp\n", None)]);
        }
    }
}

#[test]
fn folder_save_before_swap() {
    save_each(SAVE_STEPS, prepared);
}

pub(super) const SAVE_STEPS: [&str; 5] = ["Move", "Swap", "Durable", "Close", "OldFile"];

pub(super) fn save_each(
    steps: impl IntoIterator<Item = &'static str>,
    mut next: impl FnMut() -> Fixture,
) {
    for step in steps {
        for (save, merged, asked) in [
            ("out\nbegin\nend\n", "out\nbegin\nend\napp\n", None),
            ("begin", "beginapp\n", None),
            // Either newline could be the survivor in this prefix.
            // The app inserted at the edge of that slide.
            ("begin\n", "begin\nend\napp\n", Some("AmbiguousSlide")),
            ("", "begin\nend\napp\n", Some("CutShort")),
        ] {
            eprintln!("publish with an intervening save {step} {save:?}");
            let f = next();
            trial(&f, step, Some(save), false);
            let host = Child::start(&f, "fast");
            scan(&f);
            both(&f, "a.md", merged);
            drop(host);
            let host = root(&f);
            scan(&f);
            both(&f, "a.md", merged);
            authors(&f, "/a.md", 2, usize::from(asked.is_none()));
            let proposals = command(&f, "candidates");
            if let Some(reason) = asked {
                assert_eq!(proposals.lines().count(), 1, "{proposals}");
                assert!(proposals.contains(reason), "{proposals}");
            } else {
                assert!(proposals.is_empty(), "{proposals}");
            }
            stop(host);
            recorded(&f, &[("a.md", merged, asked.map(|_| save))]);
        }
    }
}

#[test]
fn folder_recovery_states() {
    for newer in [false, true] {
        for saved in [
            Some("begin\nend\napp\n".as_bytes()),
            Some(b"begin\nend\n"),
            Some(b"other\nbegin\nend\napp\n"),
            Some(b"\xff"),
            None,
        ] {
            let f = prepared();
            let host = Child::start(&f, "fast");
            scan(&f);
            let id = resolve(&f, "/a.md");
            host.arm(&f, "Swap", false);
            edit(&f, "/a.md", 10, 0, "app\n");
            host.hear("Swap");
            if newer {
                edit(&f, "/a.md", 14, 0, "later\n");
            }
            drop(host);
            let file = notes(&f).join("a.md");
            match saved {
                Some(s) => fs::write(&file, s).unwrap(),
                None => fs::remove_file(&file).unwrap(),
            }
            let host = Child::start(&f, "fast");
            scan(&f);
            let tail = if newer { "later\n" } else { "" };
            let leading = saved.is_some_and(|s| s.starts_with(b"other"));
            let prefix = if leading { "other\n" } else { "" };
            let want = format!("{prefix}begin\nend\napp\n{tail}");
            if saved.is_none() && !newer {
                // Swap had already shown the last edit. Deleting P after it
                // is an outside deletion, not the gap between 5a and 5c.
                assert!(!file.exists());
                assert!(done(ask(&f, &["tree", "list"], &["--trash"])).contains("a.md"));
                assert_eq!(done(ask(&f, &["checkout"], &["--id", &id])), want);
                let history = done(ask(&f, &["history"], &["--id", &id]));
                check_authors(&history, 2, 0);
                continue;
            }
            assert_eq!(text(&f, "/a.md"), want);
            if saved == Some(&[0xff][..]) {
                assert_eq!(fs::read(&file).unwrap(), [0xff]);
                assert!(status(&f).contains("NotUtf8"));
                assert!(!command(&f, "kept").is_empty());
            } else {
                both(&f, "a.md", &want);
            }
            authors(&f, "/a.md", 2 + usize::from(newer), usize::from(leading));
            drop(host);
        }
    }
}

#[test]
fn folder_cut_short() {
    let f = folder();
    let host = Child::start(&f, "fast");
    let initial = "X".repeat(10_000);
    let [_, _, previous] = ["a.md", "b.md", "c.md"].map(|name| {
        let path = format!("/{name}");
        create(&f, &path);
        edit(&f, &path, 0, 0, &initial)
    });
    scan(&f);
    drop(host);
    let mut worker = Child::start(&f, "miss");
    worker.hear("scan 0");
    for (name, count) in [("a.md", 4_096), ("b.md", 0), ("c.md", 4_000)] {
        fs::write(notes(&f).join(name), &initial[..count]).unwrap();
    }
    let first = request(&f, true);
    worker.hear("scan 0");
    worker.tick(2_000);
    worker.hear("scan 2000");
    both(&f, "c.md", &initial[..4_000]);
    worker.tick(59_999);
    worker.hear("time 59999");
    let second = request(&f, true);
    worker.hear("scan 59999");
    assert!(command(&f, "candidates").is_empty());
    for (name, count) in [("a.md", 4_096), ("b.md", 0)] {
        assert_eq!(text(&f, &format!("/{name}")), initial);
        assert_eq!(
            fs::read(notes(&f).join(name)).unwrap(),
            &initial.as_bytes()[..count]
        );
    }
    worker.tick(60_000);
    worker.hear("scan 60000");
    complete(first);
    complete(second);
    both(&f, "a.md", &initial);
    both(&f, "b.md", &initial);
    drop(worker);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", &initial);
    both(&f, "b.md", &initial);
    both(&f, "c.md", &initial[..4_000]);
    authors(&f, "/a.md", 1, 0);
    authors(&f, "/b.md", 1, 0);
    authors(&f, "/c.md", 1, 1);
    let list = command(&f, "candidates");
    assert_eq!(list.matches("CutShort").count(), 2, "{list}");
    let old = done(ask(
        &f,
        &["checkout"],
        &["--path", "/c.md", "--at", &previous],
    ));
    assert_eq!(old, initial);
    stop(host);
    recorded(
        &f,
        &[
            ("a.md", &initial, Some(&initial[..4_096])),
            ("b.md", &initial, Some("")),
            ("c.md", &initial[..4_000], None),
        ],
    );
}

#[test]
fn folder_candidates() {
    let f = folder();
    let host = Child::start(&f, "fast");
    let id = create(&f, "/a.md");
    let before = "ab".repeat(3_000);
    edit(&f, "/a.md", 0, 0, &before);
    scan(&f);
    for (idx, save) in ["", "", &before[..4096]].into_iter().enumerate() {
        fs::write(notes(&f).join("a.md"), save).unwrap();
        scan(&f);
        both(&f, "a.md", &before);
        assert_eq!(command(&f, "candidates").lines().count(), [1, 1, 2][idx]);
    }
    drop(host);
    let host = root(&f);
    scan(&f);
    let list = command(&f, "candidates");
    assert_eq!(list.lines().count(), 2, "{list}");
    for line in list.lines() {
        let items = line.split_whitespace().collect::<Vec<_>>();
        assert_eq!(items[1], id);
        assert_eq!(items[2], "CutShort");
        assert!(items[3].parse::<u64>().is_ok());
        let diff = done(ask(&f, &["folder", "candidates", "show"], &[items[0]]));
        assert!(
            diff.contains("--- N") && diff.contains("--- MAIN") && diff.contains("-\"abab"),
            "{diff}"
        );
    }
    both(&f, "a.md", &before);
    stop(host);
}
