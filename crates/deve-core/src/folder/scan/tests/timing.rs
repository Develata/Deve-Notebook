use super::*;

#[test]
fn new_files_cannot_mask_the_loss_of_a_cohort_that_existed_ten_minutes_ago() {
    let (_store, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for n in 0..20 {
        put(&fs, &format!("old{n}.md"), "");
    }
    names(&mut active, &mut e, NOW);
    for n in 0..50 {
        put(&fs, &format!("new{n}.md"), "");
    }
    names(&mut active, &mut e, NOW + WINDOW - 1);
    for n in 0..11 {
        fs::remove_file(root.join(format!("old{n}.md"))).unwrap();
    }
    let heads = tree(&e).heads;
    let seen = scan(&mut active, &mut e, NOW + WINDOW, 100);
    assert!(matches!(seen, Err(Error::Code(Code::FolderHalted))));
    assert_eq!(active.row.halt, Some(Halt::ManyMissing));
    assert_eq!(tree(&e).heads, heads);
    assert_eq!(tree(&e).live.len(), 70);
}

#[test]
fn a_confirmed_absence_survives_a_quick_rescan_and_two_restarts() {
    let (_store, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for p in ["a.md", "b.md"] {
        put(&fs, p, p);
    }
    names(&mut active, &mut e, NOW);
    let nodes = tree(&e).live;
    for &id in &nodes {
        take(&mut active, &mut e, id);
    }
    let before = e.store.table_rows("ops").unwrap().len();
    for p in ["a.md", "b.md"] {
        fs::remove_file(root.join(p)).unwrap();
    }
    let time = NOW + WINDOW;
    assert!(matches!(
        scan(&mut active, &mut e, time, 10),
        Err(Error::Code(Code::FolderHalted))
    ));
    answer(&mut active, &mut e, Answer::Files);
    for at in [time, time + 100, time + 9_999] {
        assert_eq!(names(&mut active, &mut e, at).missing, nodes);
        assert_eq!(tree(&e).live, nodes);
    }
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, time + 10_000);
    assert!(tree(&e).live.is_empty());
    assert_eq!(e.store.table_rows("ops").unwrap().len(), before + 2);
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, time + 11_000);
    assert_eq!(active.row.halt, None);
    assert_eq!(active.row.answer, Answer::None);
    assert!(tree(&e).live.is_empty());
    assert_eq!(e.store.table_rows("ops").unwrap().len(), before + 2);
    let mut intent = None;
    let mut heads = tree(&e).heads;
    for _ in 0..2 {
        let h = heads.iter().next().copied().unwrap();
        let op = e.reader().at_cut(|c| c.op(h)).unwrap().unwrap();
        assert_eq!(op.intent, *intent.get_or_insert(op.intent));
        assert_eq!(op.author, crate::support::actor("E"));
        assert!(matches!(
            op.payload,
            Payload::Move(TreeMove {
                new_parent: NodeId::TRASH,
                ..
            })
        ));
        heads = op.parents;
    }
}

// An unseen edit still has to reach a path that was taken away.
#[test]
fn an_unseen_edit_is_republished_after_a_kill_during_a_missing_period() {
    let (_store, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "base");
    names(&mut active, &mut e, NOW);
    let node = id(&e, "a.md");
    take(&mut active, &mut e, node);
    fs::remove_file(root.join("a.md")).unwrap();
    let at = NOW + WINDOW;
    assert!(names(&mut active, &mut e, at).missing.contains(&node));
    let mut op = w.get("t0").op.clone();
    op.target = Target::Doc(node);
    op.intent = IntentId::from_u64(10455);
    op.parents = e
        .reader()
        .at_cut(|c| c.heads(op.target, BranchId::MAIN))
        .unwrap();
    op.auth_deps = Frontier::root();
    op.payload = Payload::Insert {
        pos: 4,
        text: " + latest".into(),
    };
    admit(&mut e, &op, "D1");
    let report = names(&mut active, &mut e, at + 10_000);
    assert!(report.fill.contains(&node));
    assert!(!report.missing.contains(&node));
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let mut report = names(&mut active, &mut e, at + 10_001);
    assert!(report.fill.contains(&node));
    let mut targets = active
        .project_names(&mut e, &mut report, Some(at + 10_001))
        .unwrap();
    assert_eq!(targets.len(), 1);
    let target = targets.pop().unwrap();
    assert!(target.missing);
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    let value = read(&e, node);
    let mut batch = active.batch(&mut e, &root).unwrap();
    batch
        .stage(&mut e, target, heads, &value, Some(at + 10_001))
        .unwrap();
    assert!(
        batch
            .publish(&mut e, || Some(at + 10_001))
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read(root.join("a.md")).unwrap(), b"base + latest");
    assert_eq!(id(&e, "a.md"), node);
    let mut notes = vec![];
    e.reader()
        .folder(|v| {
            v.visit::<Mark>(&node.0, |_, m| {
                notes.push(m);
                Ok(true)
            })
        })
        .unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, Kind::Kept);
}

#[test]
fn a_verified_publish_can_rest_but_same_length_changes_wait_for_intake() {
    let (_store, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "alpha");
    names(&mut active, &mut e, NOW);
    let node = id(&e, "a.md");
    take(&mut active, &mut e, node);
    fs::remove_file(root.join("a.md")).unwrap();
    answer(&mut active, &mut e, Answer::Notebook);
    let mut report = names(&mut active, &mut e, NOW + 10);
    let target = active
        .project_names(&mut e, &mut report, Some(NOW + 10))
        .unwrap()
        .pop()
        .unwrap();
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    let mut batch = active.batch(&mut e, &root).unwrap();
    batch
        .stage(&mut e, target, heads, "alpha", Some(NOW + 10))
        .unwrap();
    assert!(batch.publish(&mut e, || Some(NOW + 10)).unwrap().is_empty());
    // The first post-publish walk verified the exact bytes.
    names(&mut active, &mut e, NOW + 11);
    assert!(record(&active, &e, node).doc.unwrap().read.is_none());
    let stat = fs.stat(Path::new("a.md")).unwrap();
    let later = stat.ctime.max(stat.mtime).seconds as u64 * 1_000 + 3_000;
    names(&mut active, &mut e, later);
    assert_eq!(
        record(&active, &e, node).doc.unwrap().read,
        Some(publish::attributes(stat))
    );
    put(&fs, "a.md", "bravo");
    names(&mut active, &mut e, later + 1);
    assert_eq!(read(&e, node), "alpha");
    assert!(record(&active, &e, node).doc.unwrap().read.is_none());
    take(&mut active, &mut e, node);
    assert_eq!(read(&e, node), "bravo");
}

#[test]
fn preview_after_restore_is_read_only_and_counts_only_recorded_files() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for x in ["a.md", "b.md", "c.md", "d.md"] {
        put(&fs, x, x);
    }
    names(&mut active, &mut e, NOW);
    for x in ["a.md", "b.md", "c.md", "d.md"] {
        let node = id(&e, x);
        take(&mut active, &mut e, node);
    }
    let a = id(&e, "a.md");
    put(&fs, "a.md", "changed");
    take(&mut active, &mut e, a);
    fs::remove_file(root.join("c.md")).unwrap();
    put(&fs, "a.md", "a.md");
    put(&fs, "b.md", "another");
    put(&fs, "new.md", "new");
    let mut halted = active.row.clone();
    halted.halt = Some(Halt::Restored);
    active.set(&mut e, halted).unwrap();
    let before = e.store.table_rows("folder_files").unwrap();
    let heads = tree(&e).heads;
    fs.calls.borrow_mut().clear();
    assert_eq!(active.differences(&mut e).unwrap(), (2, 1, 1));
    assert_eq!(e.store.table_rows("folder_files").unwrap(), before);
    assert_eq!(tree(&e).heads, heads);
    assert!(!fs.calls.borrow().iter().any(|(name, _)| matches!(
        *name,
        "create" | "rename" | "exchange" | "run" | "remove" | "rmdir" | "mkdir"
    )));
    assert_eq!(active.row.halt, Some(Halt::Restored));
}

#[test]
fn a_change_during_a_read_defers_only_that_file_in_both_pairing_modes() {
    for identity in [false, true] {
        for tracked in [false, true] {
            let (_dir, mut e, _) = fixture();
            let fs = disk();
            let root = fs.location().unwrap();
            let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
            let mut row = active.row.clone();
            row.identity = identity;
            active.set(&mut e, row).unwrap();
            put(&fs, "a.md", "first");
            let original = tracked.then(|| {
                names(&mut active, &mut e, NOW);
                let doc = id(&e, "a.md");
                take(&mut active, &mut e, doc);
                doc
            });
            put(&fs, "c.md", "another save");
            fs.before_read(Path::new("a.md"), move |_| {
                fs::write(root.join("a.md"), "second").unwrap();
            });
            let mut report = scan(&mut active, &mut e, NOW + 1, 100).unwrap();
            assert!(report.problems.is_empty(), "{:?}", report.problems);
            let c = id(&e, "c.md");
            take(&mut active, &mut e, c);
            assert_eq!(read(&e, c), "another save");
            let targets = active
                .project_names(&mut e, &mut report, Some(NOW + 1))
                .unwrap();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].node, c);
            if let Some(a) = original {
                assert_eq!(read(&e, a), "first");
                assert_eq!(
                    record(&active, &e, a).doc.unwrap().observed,
                    Fingerprint::of(b"first")
                );
            } else {
                assert_eq!(tree(&e).live, BTreeSet::from([c]));
            }
            names(&mut active, &mut e, NOW + 3_000);
            let a = id(&e, "a.md");
            assert!(original.is_none_or(|o| o == a));
            take(&mut active, &mut e, a);
            assert_eq!(read(&e, a), "second");
            assert_eq!(tree(&e).live.len(), 2);
        }
    }
}

#[test]
fn an_unstable_home_without_identity_cannot_be_reassigned_by_a_matching_text() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    let mut row = active.row.clone();
    row.identity = false;
    active.set(&mut e, row).unwrap();
    put(&fs, "a.md", "same");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    put(&fs, "copy.md", "same");
    put(&fs, "free.md", "independent");
    fs.before_read(Path::new("a.md"), move |_| {
        fs::write(root.join("a.md"), "changing").unwrap();
    });
    let before = record(&active, &e, a);
    let report = scan(&mut active, &mut e, NOW + 1, 100).unwrap();
    assert!(report.problems.is_empty());
    assert_eq!(record(&active, &e, a), before);
    assert_eq!(tree(&e).nodes[&a].at.name, "a.md");
    assert_eq!(tree(&e).live, BTreeSet::from([a, id(&e, "free.md")]));
    put(&fs, "a.md", "same");
    names(&mut active, &mut e, NOW + 3000);
    assert_eq!(id(&e, "a.md"), a);
    assert_ne!(id(&e, "copy.md"), a);
    assert_eq!(tree(&e).live.len(), 3);
}

#[test]
fn a_busy_file_cannot_turn_two_absences_out_of_three_into_a_missing_folder() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    let root = fs.location().unwrap();
    for path in ["a.md", "b.md", "c.md"] {
        put(&fs, path, path);
    }
    names(&mut active, &mut e, NOW);
    for path in ["a.md", "b.md", "c.md"] {
        let node = id(&e, path);
        take(&mut active, &mut e, node);
    }
    for name in ["b.md", "c.md"] {
        fs::remove_file(root.join(name)).unwrap();
    }
    let a = id(&e, "a.md");
    for n in [0, 11_000] {
        let path = root.join("a.md");
        fs.before_read(Path::new("a.md"), move |_| {
            fs::write(path, format!("changed at {n}")).unwrap()
        });
        let report = names(&mut active, &mut e, NOW + WINDOW + n);
        assert!(report.busy.contains_key(&a));
        assert!(active.row.halt.is_none());
    }
    assert_eq!(tree(&e).live, BTreeSet::from([a]));
    names(&mut active, &mut e, NOW + WINDOW + 15_000);
    take(&mut active, &mut e, a);
    assert_eq!(read(&e, a), "changed at 11000");
}

#[test]
fn a_busy_file_does_not_lose_the_restore_decision_over_a_restart() {
    use deve_ledger::store::folder::{Candidate, Reason};
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "main");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    answer(&mut active, &mut e, Answer::Notebook);
    let path = root.join("a.md");
    fs.before_read(Path::new("a.md"), move |_| {
        fs::write(path, "restored file").unwrap()
    });
    let report = names(&mut active, &mut e, NOW + 1);
    assert!(report.busy.contains_key(&a));
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 3_000);
    assert_eq!(record(&active, &e, a).answer, Answer::Notebook);
    let saved = intake::Saved {
        looked: None,
        node: a,
        old: None,
        path: "a.md".into(),
        seen: fs.stat(Path::new("a.md")).unwrap(),
        quiet: Duration::from_secs(3),
    };
    let result = active
        .take_save(&mut e, &root, &saved, intake::Limits::default())
        .unwrap();
    let intake::Taken::Asked(branch) = result else {
        panic!("{result:?}")
    };
    let candidate = e
        .reader()
        .folder(|v| v.get::<Candidate>(branch))
        .unwrap()
        .unwrap();
    assert_eq!(candidate.reason, Reason::Restored);
    assert_eq!(read(&e, a), "main");
    assert_eq!(record(&active, &e, a).answer, Answer::None);
}

#[test]
fn the_other_199_files_can_enter_before_the_last_file_settles() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for i in 0..200 {
        put(&fs, &format!("{i}.md"), "unchanged");
    }
    for i in 1..=3 {
        let path = fs.location().unwrap().join("0.md");
        fs.before_read(Path::new("0.md"), move |_| {
            fs::write(path, "changing".repeat(i as usize)).unwrap()
        });
        let report = names(&mut active, &mut e, NOW + i);
        assert!(report.revisit);
        assert_eq!(tree(&e).live.len(), 199);
    }
    let still = id(&e, "199.md");
    take(&mut active, &mut e, still);
    assert_eq!(read(&e, still), "unchanged");
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 5_000);
    let last = id(&e, "0.md");
    assert_eq!(tree(&e).live.len(), 200);
    take(&mut active, &mut e, last);
    assert_eq!(read(&e, last), "changingchangingchanging");
    assert_eq!(id(&e, "199.md"), still);
}

#[cfg(target_os = "macos")]
#[test]
fn same_second_on_hfs_plus_is_read_by_an_ordinary_scan_after_a_restart() {
    use deve_ledger::store::folder::Destination;
    crate::folder::trials::tests::image::image("HFS+", |fs| {
        let (store, mut e, w) = fixture();
        admit(&mut e, &w.get("c0").op, "D1");
        let node = NodeId(w.id("c0").0);
        shift(&mut e, &w, node, NodeId::ROOT, "same.md", 9002);
        let mut first = w.get("t0").op.clone();
        first.payload = Payload::Insert {
            pos: 0,
            text: "one\n".into(),
        };
        admit(&mut e, &first, "D1");
        let mut bound = Bound::attach(fs, &mut e, |_| {}).unwrap();
        let at = tree(&e).nodes[&node].at.clone();
        let path = Path::new(&at.name);
        let disk = fs.location().unwrap().join(path);
        let heads = e
            .reader()
            .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
            .unwrap();
        // Cross a second boundary only by accident. No delay can
        // stand in for observing the two equal timestamps.
        for _ in 0..10 {
            fs::write(&disk, "one\n").unwrap();
            let before = fs.stat(path).unwrap();
            let now = before.ctime.seconds as u64 * 1_000;
            let mut batch = bound.batch(&mut e, store.path()).unwrap();
            let to = Destination {
                at: at.clone(),
                chosen_for: at.clone(),
            };
            batch
                .stage(
                    &mut e,
                    publish::Target {
                        node,
                        path: path.into(),
                        to,
                        missing: false,
                    },
                    heads.clone(),
                    "one\n",
                    Some(now),
                )
                .unwrap();
            assert!(batch.publish(&mut e, || Some(now)).unwrap().is_empty());
            fs::write(&disk, "two\n").unwrap();
            let seen = fs.stat(path).unwrap();
            if seen.id != before.id || publish::attributes(seen) != publish::attributes(before) {
                continue;
            }
            let previous = Snapshot::read(&e, bound.id, node).unwrap().record.unwrap();
            drop(bound);
            let mut restarted = Bound::start(fs, &mut e, |_| {}).unwrap();
            let later = now + 10_000;
            let report = restarted
                .scan_names(
                    &mut e,
                    store.path(),
                    Options {
                        now: Some(later),
                        full: false,
                        again: &BTreeSet::new(),
                        limit: 10,
                    },
                )
                .unwrap();
            assert!(report.problems.is_empty());
            let after = Snapshot::read(&e, restarted.id, node)
                .unwrap()
                .record
                .unwrap();
            assert!(
                after.doc.unwrap().read.is_none(),
                "ordinary scan missed a same-second save"
            );
            assert!(
                previous.doc.unwrap().read.is_none(),
                "publish trusted a fresh timestamp"
            );
            let saved = intake::Saved {
                looked: Some(later),
                node,
                old: None,
                path: path.into(),
                seen,
                quiet: Duration::from_secs(60),
            };
            assert!(matches!(
                restarted
                    .take_save(&mut e, store.path(), &saved, intake::Limits::default())
                    .unwrap(),
                intake::Taken::Edited
            ));
            assert_eq!(read(&e, node), "two\n");
            return;
        }
        panic!("no pair of writes with identical HFS+ attributes");
    });
}

#[test]
fn young_files_remain_uncached_across_a_first_match_and_a_second_scan() {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    admit(&mut e, &w.get("c0").op, "D1");
    let node = NodeId(w.id("c0").0);
    shift(&mut e, &w, node, NodeId::ROOT, "same.md", 9002);
    put(&fs, "same.md", "");
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for at in [NOW, NOW + 1] {
        names(&mut active, &mut e, at);
        assert!(
            record(&active, &e, node).doc.unwrap().read.is_none(),
            "at {at}"
        );
    }
}
