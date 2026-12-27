use super::*;

#[test]
fn app_delete_followed_by_a_scan_never_revives_or_loses_the_final_save() {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "before");
    names(&mut active, &mut e, NOW);
    let one = id(&e, "a.md");
    take(&mut active, &mut e, one);
    put(&fs, "a.md", "last save");
    shift(&mut e, &w, one, NodeId::TRASH, "a.md", 9000);
    fs::rename(root.join("a.md"), root.join("new.md")).unwrap();
    let mut report = names(&mut active, &mut e, NOW + 1);
    assert!(!tree(&e).live.contains(&one));
    assert_eq!(record(&active, &e, one).at.name, "new.md");
    assert!(
        active
            .project_names(&mut e, &mut report, Some(NOW))
            .unwrap()
            .is_empty()
    );
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert!(!root.join("new.md").exists());
    assert!(Snapshot::read(&e, active.id, one).unwrap().record.is_none());
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let old = publish::Inventory::load(&fs, &e, active.id).unwrap();
    let saved = publish::Displaced::read(&e, active.id, old.old(one)[0]).unwrap();
    let path = saved.path();
    assert_eq!(fs.read(&path, 1024).unwrap().1, b"last save");
    let source = intake::Saved {
        looked: None,
        node: one,
        old: Some(saved.name),
        seen: fs.stat(&path).unwrap(),
        path,
        quiet: Duration::from_secs(3),
    };
    let taken = active
        .take_save(&mut e, &root, &source, intake::Limits::default())
        .unwrap();
    assert!(matches!(taken, intake::Taken::Edited), "{taken:?}");
    assert_eq!(read(&e, one), "last save");
    assert_eq!(tree(&e).nodes[&one].at.parent, NodeId::TRASH);
    put(&fs, "new.md", "another");
    names(&mut active, &mut e, NOW + 2);
    assert_ne!(id(&e, "new.md"), one);
    assert!(!tree(&e).live.contains(&one));
}

#[test]
fn stable_missing_majority_halts_before_the_deletion_and_restore_revives_the_cohort() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for n in 0..20 {
        put(&fs, &format!("{n}.md"), "");
    }
    names(&mut active, &mut e, NOW);
    let ids = tree(&e).live;
    assert_eq!(ids.len(), 20);
    let now = NOW + WINDOW + 1;
    for n in 0..10 {
        fs::remove_file(root.join(format!("{n}.md"))).unwrap();
        names(&mut active, &mut e, now + n * 11_000);
        names(&mut active, &mut e, now + n * 11_000 + 10_000);
    }
    assert_eq!(tree(&e).live.len(), 10);
    fs::remove_file(root.join("10.md")).unwrap();
    let outcome = scan(&mut active, &mut e, now + 111_000, 100);
    assert!(matches!(outcome, Err(Error::Code(Code::FolderHalted))));
    assert_eq!(tree(&e).live.len(), 10);
    assert_eq!(active.row.halt, Some(Halt::ManyMissing));
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    assert_eq!(active.row.halt, Some(Halt::ManyMissing));
    answer(&mut active, &mut e, Answer::Notebook);
    let report = names(&mut active, &mut e, now + 120_000);
    assert_eq!(report.fill.len(), 11);
    assert_eq!(tree(&e).live, ids);
    assert_eq!(active.row.answer, Answer::None);
}

#[test]
fn an_answer_survives_portions_and_a_restart() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for i in 0..5 {
        put(&fs, &format!("a{i}.md"), &format!("file{i}"));
    }
    for pass in 1..=3 {
        let report = scan(&mut active, &mut e, NOW, 2).unwrap();
        assert_eq!(tree(&e).live.len(), (pass * 2).min(5));
        assert_eq!(report.deferred, pass < 3);
    }
    let ids = tree(&e).live;
    for i in 0..5 {
        fs::rename(root.join(format!("a{i}.md")), root.join(format!("b{i}.md"))).unwrap();
    }
    let before = tree(&e).heads;
    assert!(matches!(
        scan(&mut active, &mut e, NOW + 1, 2),
        Err(Error::Code(Code::FolderHalted))
    ));
    assert_eq!(active.row.halt, Some(Halt::ManyNames));
    assert_eq!(tree(&e).heads, before);
    answer(&mut active, &mut e, Answer::Files);
    for pass in 1..=3 {
        let report = scan(&mut active, &mut e, NOW + 1, 2).unwrap();
        assert_eq!(tree(&e).live, ids);
        assert_eq!(report.deferred, pass < 3);
        assert_eq!(
            active.row.answer,
            if pass < 3 {
                Answer::Files
            } else {
                Answer::None
            }
        );
        drop(active);
        active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    }
    for i in 0..5 {
        assert!(ids.contains(&id(&e, &format!("b{i}.md"))));
    }
}

#[test]
fn ignored_and_symlinked_directories_never_supply_a_deletion_or_a_save() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "dir/a.md", "tracked");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    put(&fs, ".deveignore", "dir/\n");
    put(&fs, "dir/a.md", "secret");
    let report = scan(&mut active, &mut e, NOW + 1, 100).unwrap();
    assert_eq!(report.problems[&a], Code::Ignored);
    fs::remove_file(root.join(".deveignore")).unwrap();
    fs::rename(root.join("dir"), root.join(".backup")).unwrap();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("a.md"), "outside").unwrap();
    std::os::unix::fs::symlink(other.path(), root.join("dir")).unwrap();
    for time in [NOW + 2, NOW + 30_000] {
        let mut report = scan(&mut active, &mut e, time, 100).unwrap();
        assert_eq!(report.problems.get(&a), Some(&Code::PathBlocked));
        assert!(
            active
                .project_names(&mut e, &mut report, Some(time))
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(read(&e, a), "tracked");
    assert_eq!(fs::read(other.path().join("a.md")).unwrap(), b"outside");
    assert!(record(&active, &e, a).missing.is_none());
    fs::remove_file(root.join("dir")).unwrap();
    fs::rename(root.join(".backup"), root.join("dir")).unwrap();
    names(&mut active, &mut e, NOW + 31_000);
    take(&mut active, &mut e, a);
    assert_eq!(read(&e, a), "secret");
}

#[test]
fn a_directory_rename_into_an_occupied_name_moves_just_our_documents() {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a/photo.jpg", "ours?");
    put(&fs, "a/sub/photo.jpg", "sub");
    put(&fs, "a/sub/a.md", "one");
    put(&fs, "a/b.md", "two");
    put(&fs, "b/photo.jpg", "other");
    names(&mut active, &mut e, NOW);
    let dir = id(&e, "a");
    let a = id(&e, "a.md");
    let b = id(&e, "b.md");
    take(&mut active, &mut e, a);
    take(&mut active, &mut e, b);
    shift(&mut e, &w, dir, NodeId::ROOT, "b", 9001);
    let mut report = names(&mut active, &mut e, NOW + 1);
    assert_eq!(
        active
            .project_names(&mut e, &mut report, Some(NOW))
            .unwrap()
            .len(),
        2
    );
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(fs::read(root.join("a/photo.jpg")).unwrap(), b"ours?");
    assert_eq!(fs::read(root.join("a/sub/photo.jpg")).unwrap(), b"sub");
    assert_eq!(fs::read(root.join("b/photo.jpg")).unwrap(), b"other");
    assert_eq!(fs::read(root.join("b/sub/a.md")).unwrap(), b"one");
    assert_eq!(fs::read(root.join("b/b.md")).unwrap(), b"two");
    assert!(!root.join("a/b.md").exists());
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 2);
    assert_eq!(tree(&e).live.len(), 4);
    assert_eq!(id(&e, "a.md"), a);
    assert_eq!(id(&e, "b.md"), b);
}

// The ledger already knows a.md from another folder. The second
// binding must confirm it durably before recording the match.
fn first_equal(inject: impl FnOnce(&Faults), inspect: impl FnOnce(&Report, NodeId)) -> usize {
    let (_store, mut e, _) = fixture();
    let first = disk();
    let mut active = Bound::attach(&first, &mut e, |_| {}).unwrap();
    put(&first, "a.md", "same");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    drop(active);
    crate::folder::jobs::detach(&mut e).unwrap();

    let second = disk();
    put(&second, "a.md", "same");
    put(&second, "b.md", "neighbour");
    let mut active = Bound::attach(&second, &mut e, |_| {}).unwrap();
    second.calls.borrow_mut().clear();
    inject(&second);
    let mut report = scan(&mut active, &mut e, NOW + 1, 10).unwrap();
    second.fail.set(None);
    second.fail_after.set(None);
    let start = second
        .calls
        .borrow()
        .iter()
        .position(|(op, path)| *op == "sync file" && path == Path::new("a.md"))
        .unwrap()
        + 1;
    inspect(&report, a);
    let b = id(&e, "b.md");
    assert_eq!(tree(&e).live.len(), 2);
    let stopped = report.stopped(a);
    assert_eq!(catalog(&active, &e).rows.contains_key(&a), !stopped);
    let targets = active
        .project_names(&mut e, &mut report, Some(NOW + 1))
        .unwrap();
    assert_eq!(targets.iter().any(|t| t.node == a), !stopped);
    take(&mut active, &mut e, b);
    assert_eq!(read(&e, b), "neighbour");
    assert_eq!(read(&e, a), "same");
    let path = second.location().unwrap().join("a.md");
    if report.busy.contains_key(&a) {
        assert_eq!(fs::read(&path).unwrap(), b"late save");
        // Never bind the changed bytes to an equal version.
        names(&mut active, &mut e, NOW + 2);
        assert_eq!(tree(&e).live.len(), 3);
        let arrived = *tree(&e).live.iter().find(|&&n| n != a && n != b).unwrap();
        take(&mut active, &mut e, arrived);
        assert_eq!(read(&e, arrived), "late save");
        assert_eq!(read(&e, a), "same");
        assert_eq!(fs::read(path).unwrap(), b"late save");
    } else {
        assert_eq!(fs::read(path).unwrap(), b"same");
        names(&mut active, &mut e, NOW + 2);
        assert_eq!(catalog(&active, &e).paths()[&a], Path::new("a.md"));
        assert_eq!(tree(&e).live.len(), 2);
    }
    start
}

#[test]
fn a_failed_first_match_does_not_block_its_neighbour_or_publish_an_alias() {
    let start = first_equal(|_| {}, |r, a| assert!(!r.stopped(a)));
    for at in start..=start + 2 {
        for after in [false, true] {
            let index = first_equal(
                |fs| {
                    if after {
                        fs.fail_after.set(Some(at))
                    } else {
                        fs.fail.set(Some(at))
                    }
                },
                |r, a| {
                    assert_eq!(r.problems.get(&a), Some(&Code::FolderIo));
                    assert_eq!(r.system.get(&a), Some(&libc::EIO));
                },
            );
            assert_eq!(index, start);
        }
    }
}

#[test]
fn a_late_save_at_the_first_match_does_not_cancel_a_neighbouring_save() {
    let start = first_equal(|_| {}, |r, a| assert!(!r.stopped(a)));
    first_equal(
        |fs| {
            let path = fs.disk.location().unwrap().join("a.md");
            fs.before_call.replace(Some((
                start + 2,
                Box::new(move || {
                    fs::write(path, "late save").unwrap();
                }),
            )));
        },
        |r, a| {
            assert!(r.revisit);
            assert!(r.busy.contains_key(&a));
            assert!(r.problems.is_empty());
        },
    );
}

#[test]
fn a_bad_line_blocks_only_new_bindings_and_counts_the_preview() {
    for bad in [b"{a".as_slice(), b"\xff".as_slice()] {
        let (_dir, mut e, _) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "a.md", "already here");
        names(&mut active, &mut e, NOW);
        let a = id(&e, "a.md");
        take(&mut active, &mut e, a);
        fs::create_dir(root.join("dir")).unwrap();
        fs::rename(root.join("a.md"), root.join("dir/a.md")).unwrap();
        put(&fs, "left.md", "left");
        put(&fs, "right.md", "right");
        put(&fs, "later/b.md", "new");
        let rules = [b"left.md\n".as_slice(), bad, b"\nright.md\n"].concat();
        fs::write(root.join(".deveignore"), rules).unwrap();
        let preview = active.preview(&e).unwrap();
        assert_eq!((preview.incoming, preview.blocked), (0, 1));
        let report = scan(&mut active, &mut e, NOW + 1, 100).unwrap();
        assert!(report.problems.is_empty());
        assert_eq!(tree(&e).live.len(), 2);
        assert_eq!(record(&active, &e, a).at.parent, id(&e, "dir"));
        assert_eq!(read(&e, a), "already here");
        put(&fs, ".deveignore", "left.md\nright.md\n");
        let updated = active.preview(&e).unwrap();
        assert_ne!(updated.stamp, preview.stamp);
        assert_eq!((updated.incoming, updated.blocked), (1, 0));
        names(&mut active, &mut e, NOW + 2);
        let b = id(&e, "b.md");
        take(&mut active, &mut e, b);
        assert_eq!(read(&e, b), "new");
        assert_eq!(tree(&e).live.len(), 4);
    }
}

#[test]
fn a_rule_changed_in_place_before_pairing_cannot_admit_a_new_document() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, ".deveignore", "#a\n");
    put(&fs, "would_enter.md", "outside");
    let ignore = fs.location().unwrap().join(".deveignore");
    fs.before_read(Path::new("would_enter.md"), move |_| {
        // Same name, length and directory time. Only the bytes
        // distinguish the comment from a malformed pattern.
        fs::write(ignore, b"{a\n").unwrap();
    });
    let attempt = scan(&mut active, &mut e, NOW, 100);
    assert!(tree(&e).live.is_empty());
    assert!(matches!(attempt, Err(Error::Stale)));
    let report = scan(&mut active, &mut e, NOW + 1, 100).unwrap();
    assert!(matches!(report.ignore, Some(Error::Ignore { line: 1, .. })));
    assert!(tree(&e).live.is_empty());
    put(&fs, ".deveignore", "#a\n");
    names(&mut active, &mut e, NOW + 2);
    assert_eq!(tree(&e).live.len(), 1);
}
