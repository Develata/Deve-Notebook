use super::*;

fn app_insert(e: &mut Engine, w: &World, node: NodeId, line: &str) {
    let mut op = w.get("t0").op.clone();
    op.target = Target::Doc(node);
    op.parents = e
        .reader()
        .at_cut(|c| c.heads(op.target, BranchId::MAIN))
        .unwrap();
    op.auth_deps = Frontier::root();
    op.intent = IntentId::from_u64(10733);
    op.payload = Payload::Insert {
        pos: 0,
        text: line.to_owned(),
    };
    admit(e, &op, "D1");
}

#[test]
fn m6_a_rename_during_a_publish() {
    use crate::folder::drive::converge;
    for dest in ["b.md", "d/b.md"] {
        for at in 1..=400 {
            let (_store, mut e, w) = fixture();
            let fs = Faults::new();
            let root = fs.location().unwrap();
            let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
            fs::create_dir(root.join("d")).unwrap();
            put(&fs, "a.md", "first line\n");
            converge(&mut active, &mut e, &root, NOW).unwrap();
            let a = id(&e, "a.md");
            let saved = e
                .reader()
                .at_cut(|cut| cut.heads(Target::Doc(a), BranchId::MAIN))
                .unwrap();
            app_insert(&mut e, &w, a, "app\n");
            let dir = root.clone();
            let start = fs.calls.borrow().len();
            fs.before_call.replace(Some((
                start + at,
                Box::new(move || {
                    fs::rename(dir.join("a.md"), dir.join(dest)).unwrap();
                }),
            )));
            let _ = converge(&mut active, &mut e, &root, NOW + 155_000);
            if fs.before_call.take().is_some() {
                assert!(at > 1);
                break;
            }
            assert!(at < 400, "did not exhaust the pass");
            converge(&mut active, &mut e, &root, NOW + 600_000).unwrap();
            let t = tree(&e);
            assert_eq!(
                t.live
                    .iter()
                    .filter(|n| t.nodes[n].kind == NodeKind::Doc)
                    .count(),
                1,
                "{dest} at {at}"
            );
            assert_eq!(id(&e, "b.md"), a);
            assert!(!root.join("a.md").exists());
            assert_eq!(
                intake::text(e.reader(), a, &saved, BranchId::MAIN).unwrap(),
                "first line\n"
            );
            assert_eq!(read(&e, a), "app\nfirst line\n");
            assert_eq!(fs::read_to_string(root.join(dest)).unwrap(), read(&e, a));
        }
    }
}

fn install(active: &mut Bound<'_, Faults>, e: &mut Engine, target: publish::Target, now: u64) {
    let node = target.node;
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    let expected = read(e, node);
    let mut batch = active.batch(e, &active.fs.location().unwrap()).unwrap();
    batch.stage(e, target, heads, &expected, Some(now)).unwrap();
    assert!(batch.publish(e, || Some(now)).unwrap().is_empty());
}

#[test]
fn a_missing_document_with_an_unpublished_edit_must_not_replace_the_new_owner() {
    for (body, cut, power, identity) in [
        ("same", None, false, true),
        ("different", None, false, true),
        ("same", Some(0), false, true),
        ("same", Some(3), false, true),
        ("same", Some(3), false, false),
        ("different", Some(0), true, false),
        ("different", Some(3), true, false),
    ] {
        let (_store, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "a.md", "same");
        put(&fs, "b.md", body);
        names(&mut active, &mut e, NOW);
        let a = id(&e, "a.md");
        let b = id(&e, "b.md");
        for node in [a, b] {
            take(&mut active, &mut e, node);
        }
        let b_file = record(&active, &e, b).file;
        app_insert(&mut e, &w, a, "pending ");
        fs::rename(root.join("b.md"), root.join("a.md")).unwrap();
        let report = names(&mut active, &mut e, NOW + 1);
        assert_eq!(report.missing, BTreeSet::from([a]));
        let mut report = names(&mut active, &mut e, NOW + 10_001);
        assert_eq!(report.fill, BTreeSet::from([a]));
        let targets = active
            .project_names(&mut e, &mut report, Some(NOW + 10_001))
            .unwrap();
        let fill = targets.into_iter().find(|t| t.node == a).unwrap();
        let alias = fill.path.clone();
        assert_ne!(alias, Path::new("a.md"));
        if let Some(delay) = cut {
            super::renames::interrupt(&fs, delay, || {
                install(&mut active, &mut e, fill, NOW + 10_001)
            });
            assert!(catalog(&active, &e).opens.contains_key(&a));
            if power {
                fs.power(Default::default());
            }
            if !identity {
                let mut row = active.row.clone();
                row.identity = false;
                active.set(&mut e, row).unwrap();
            }
        } else {
            install(&mut active, &mut e, fill, NOW + 10_001);
        }
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        let mut report = names(&mut active, &mut e, NOW + 10_002);
        assert!(catalog(&active, &e).opens.is_empty());
        if power || cut == Some(0) {
            assert!(report.fill.contains(&a));
            let project = active
                .project_names(&mut e, &mut report, Some(NOW + 10_002))
                .unwrap();
            let fill = project.into_iter().find(|t| t.node == a).unwrap();
            assert_eq!(fill.path, alias);
            install(&mut active, &mut e, fill, NOW + 10_002);
            names(&mut active, &mut e, NOW + 10_003);
        }
        assert_eq!(record(&active, &e, b).file, b_file);
        assert_eq!(fs.stat(Path::new("a.md")).unwrap().id, b_file);
        assert_eq!(fs::read(root.join("a.md")).unwrap(), body.as_bytes());
        assert_eq!(fs::read(root.join(alias)).unwrap(), b"pending same");
        assert_eq!(read(&e, b), body);
        for n in [a, b] {
            assert_eq!(tree(&e).nodes[&n].at.name, "a.md");
        }
        assert_eq!(tree(&e).live.len(), 2);
    }
}

#[test]
fn filling_a_gap_cannot_overwrite_a_new_file_with_equal_contents() {
    let (_store, mut e, w) = fixture();
    let fs = disk();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "same");
    names(&mut active, &mut e, NOW);
    let node = id(&e, "a.md");
    take(&mut active, &mut e, node);
    app_insert(&mut e, &w, node, "not seen ");
    fs::remove_file(fs.location().unwrap().join("a.md")).unwrap();
    names(&mut active, &mut e, NOW + 1);
    let mut report = names(&mut active, &mut e, NOW + 10_001);
    let gap = active
        .project_names(&mut e, &mut report, Some(NOW + 10_001))
        .unwrap()
        .pop()
        .unwrap();
    assert!(gap.missing);
    put(&fs, "a.md", "same");
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    let mut batch = active.batch(&mut e, &fs.location().unwrap()).unwrap();
    assert!(matches!(
        batch.stage(&mut e, gap, heads, "not seen same", Some(NOW + 10_001)),
        Err(Error::Stale)
    ));
    assert!(fs.list(Path::new(".deve/new")).unwrap().is_empty());
}

#[test]
fn a_late_edit_or_tree_move_invalidates_the_corresponding_plan() {
    let (_store, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "one");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    for edit in [true, false] {
        let mut planned = Plan::new(&tree(&e));
        planned.create(
            crate::command::folder::Parent::Existing(NodeId::ROOT),
            NodeKind::Doc,
            "never.md".into(),
            record(&active, &e, a).file,
        );
        if edit {
            planned.guard(
                a,
                e.reader()
                    .at_cut(|c| c.heads(Target::Doc(a), BranchId::MAIN))
                    .unwrap(),
            );
            app_insert(&mut e, &w, a, "late ");
        } else {
            shift(&mut e, &w, a, NodeId::ROOT, "elsewhere.md", 10_860);
        }
        let heads = tree(&e).heads;
        assert!(matches!(
            planned.apply(&mut active, &mut e, &root, 10, Answer::None, Some(NOW)),
            Err(Error::Stale)
        ));
        assert_eq!(tree(&e).heads, heads);
        assert_eq!(catalog(&active, &e).rows.len(), 1);
    }
}

#[test]
fn a_restore_covers_the_last_save_even_if_the_record_goes_before_intake() {
    use deve_ledger::store::folder::Reason;
    for answer_first in [false, true] {
        let (_dir, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "a.md", "before");
        names(&mut active, &mut e, NOW);
        let a = id(&e, "a.md");
        take(&mut active, &mut e, a);
        put(&fs, "a.md", "last save");
        shift(&mut e, &w, a, NodeId::TRASH, "a.md", 10_897);
        if answer_first {
            answer(&mut active, &mut e, Answer::Notebook);
        }
        let mut report = names(&mut active, &mut e, NOW + 1);
        active
            .project_names(&mut e, &mut report, Some(NOW + 1))
            .unwrap();
        assert!(Snapshot::read(&e, active.id, a).unwrap().record.is_none());
        if !answer_first {
            answer(&mut active, &mut e, Answer::Notebook);
        }
        names(&mut active, &mut e, NOW + 2);
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        let files = publish::Inventory::load(&fs, &e, active.id).unwrap();
        let old = publish::Displaced::read(&e, active.id, files.old(a)[0]).unwrap();
        let path = old.path();
        let source = intake::Saved {
            looked: None,
            node: a,
            old: Some(old.name),
            seen: fs.stat(&path).unwrap(),
            path,
            quiet: Duration::from_secs(3),
        };
        let taken = active
            .take_save(&mut e, &root, &source, intake::Limits::default())
            .unwrap();
        assert_eq!(read(&e, a), "before", "{answer_first} {taken:?}");
        let (branch, row) = taken.only_candidate(&e);
        assert_eq!(row.reason, Reason::Restored);
        assert_eq!(
            intake::text(e.reader(), a, &row.version.heads, branch).unwrap(),
            "last save"
        );
        names(&mut active, &mut e, NOW + 3);
        assert_eq!(active.row.answer, Answer::None);
        assert!(!tree(&e).live.contains(&a));
    }
}

#[test]
fn a_pending_child_needs_its_disappeared_ancestors_even_after_a_kill() {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "d/sub/a.md", "one");
    put(&fs, "d/sub/b.md", "two");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    let b = id(&e, "b.md");
    let sub = id(&e, "sub");
    let d = id(&e, "d");
    take(&mut active, &mut e, a);
    take(&mut active, &mut e, b);
    app_insert(&mut e, &w, a, "pending ");
    fs::rename(root.join("d"), root.join(".hold")).unwrap();
    names(&mut active, &mut e, NOW + 1);
    names(&mut active, &mut e, NOW + 10_001);
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let mut report = names(&mut active, &mut e, NOW + 10_002);
    assert_eq!(report.fill, BTreeSet::from([a, sub, d]));
    let mut targets = active
        .project_names(&mut e, &mut report, Some(NOW + 10_002))
        .unwrap();
    assert_eq!(targets.len(), 1);
    install(&mut active, &mut e, targets.pop().unwrap(), NOW + 10_002);
    names(&mut active, &mut e, NOW + 10_003);
    assert_eq!(fs::read(root.join("d/sub/a.md")).unwrap(), b"pending one");
    assert!(!root.join("d/sub/b.md").exists());
    assert_eq!(id(&e, "a.md"), a);
    assert_eq!(id(&e, "d"), d);
    assert!(!tree(&e).live.contains(&b));
    assert_eq!(read(&e, b), "two");
}

#[test]
fn the_staged_text_can_move_over_another_document_without_identity() {
    let (_store, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    let mut row = active.row.clone();
    row.identity = false;
    active.set(&mut e, row).unwrap();
    put(&fs, "a.md", "A");
    put(&fs, "b.md", "B");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    let b = id(&e, "b.md");
    take(&mut active, &mut e, a);
    take(&mut active, &mut e, b);
    app_insert(&mut e, &w, a, "new ");
    let mut report = names(&mut active, &mut e, NOW + 1);
    let project = active
        .project_names(&mut e, &mut report, Some(NOW + 1))
        .unwrap();
    let target = project.into_iter().find(|t| t.node == a).unwrap();
    // The swap follows the move into old/, two directory syncs and
    // a stat of P. Stop before the directories become durable.
    super::renames::interrupt(&fs, 4, || install(&mut active, &mut e, target, NOW + 1));
    drop(active);
    assert_eq!(fs::read(root.join("a.md")).unwrap(), b"new A");
    fs::rename(root.join("a.md"), root.join("b.md")).unwrap();
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let report = names(&mut active, &mut e, NOW + 2);
    assert_eq!(report.missing, BTreeSet::from([b]));
    assert_eq!(catalog(&active, &e).paths()[&a], Path::new("b.md"));
    assert_eq!(tree(&e).nodes[&a].at.name, "b.md");
    assert!(catalog(&active, &e).opens.is_empty());
    assert_eq!(read(&e, b), "B");
    assert_eq!(read(&e, a), "new A");
}

#[test]
fn two_folders_keep_separate_histories_and_first_publish_respects_occupied_paths() {
    use crate::folder::jobs;
    let (_store, mut e, _) = fixture();
    let first = disk();
    let second = disk();
    let root = second.location().unwrap();
    let mut active = Bound::attach(&first, &mut e, |_| {}).unwrap();
    let original = active.id;
    for n in 0..5 {
        put(&first, &format!("{n}.md"), &format!("base{n}"));
    }
    names(&mut active, &mut e, NOW);
    let docs: Vec<_> = (0..5).map(|i| id(&e, &format!("{i}.md"))).collect();
    for &node in &docs {
        take(&mut active, &mut e, node);
    }
    let before = e.store.table_rows("ops").unwrap().len();
    drop(active);
    assert_eq!(jobs::detach(&mut e).unwrap(), original);
    put(&first, "4.md", "saved while away");
    put(&second, "0.md", "base0");
    put(&second, "1.md", "local to B");
    fs::write(root.join("2.md"), [0xff]).unwrap();
    let mut active = Bound::attach(&second, &mut e, |_| {}).unwrap();
    assert_ne!(active.id, original);
    let mut report = scan(&mut active, &mut e, NOW + 1, 10).unwrap();
    assert!(report.problems.is_empty());
    assert_eq!(report.blocked.get(Path::new("2.md")), Some(&Code::NotUtf8));
    assert_eq!(e.store.table_rows("ops").unwrap().len(), before + 1);
    let locations = catalog(&active, &e).paths();
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[&docs[0]], Path::new("0.md"));
    let other = *locations.keys().find(|n| !docs.contains(n)).unwrap();
    assert_eq!(locations[&other], Path::new("1.md"));
    take(&mut active, &mut e, other);
    assert_eq!(read(&e, other), "local to B");
    let targets = active
        .project_names(&mut e, &mut report, Some(NOW + 1))
        .unwrap();
    assert_eq!(targets.len(), 6);
    for t in targets {
        if !locations.contains_key(&t.node) {
            install(&mut active, &mut e, t, NOW + 1);
        }
    }
    let at = catalog(&active, &e).paths();
    assert_eq!(at.len(), 6);
    assert_eq!(at.values().collect::<BTreeSet<_>>().len(), 6);
    for (n, node) in docs.iter().enumerate() {
        assert_eq!(
            fs::read_to_string(root.join(&at[node])).unwrap(),
            format!("base{n}")
        );
    }
    assert_eq!(fs::read(root.join("2.md")).unwrap(), [0xff]);
    assert_eq!(fs::read(root.join("1.md")).unwrap(), b"local to B");
    drop(active);
    jobs::detach(&mut e).unwrap();
    let mut active = Bound::attach(&first, &mut e, |_| {}).unwrap();
    assert_eq!(active.id, original);
    names(&mut active, &mut e, NOW + 2);
    let count = e.store.table_rows("ops").unwrap().len();
    for &node in &docs[..4] {
        take(&mut active, &mut e, node);
    }
    assert_eq!(e.store.table_rows("ops").unwrap().len(), count);
    take(&mut active, &mut e, docs[4]);
    assert_eq!(read(&e, docs[4]), "saved while away");
    let once = e.store.table_rows("ops").unwrap().len();
    assert!(once > count);
    drop(active);
    let mut active = Bound::start(&first, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 3);
    take(&mut active, &mut e, docs[4]);
    assert_eq!(e.store.table_rows("ops").unwrap().len(), once);
    assert_eq!(tree(&e).live.len(), 6);
}

#[test]
fn a_child_moved_into_a_missing_directory_brings_its_parent_back() {
    for removed_first in [true, false] {
        let (_dir, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "left/sub/lost.md", "old");
        put(&fs, "right/y.md", "y");
        put(&fs, "right/z.md", "z");
        names(&mut active, &mut e, NOW);
        let [x, y, z] = ["lost.md", "y.md", "z.md"].map(|s| id(&e, s));
        let [left, sub] = ["left", "sub"].map(|s| id(&e, s));
        for node in [x, y, z] {
            take(&mut active, &mut e, node);
        }
        if removed_first {
            fs::rename(root.join("left"), root.join(".aside")).unwrap();
            names(&mut active, &mut e, NOW + 1);
        }
        shift(&mut e, &w, y, sub, "y.md", 789);
        if !removed_first {
            fs::rename(root.join("left"), root.join(".aside")).unwrap();
        }
        names(&mut active, &mut e, NOW + 2);
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        app_insert(&mut e, &w, y, "after restart ");
        for n in 1..=3 {
            let now = NOW + n * 11_000;
            let mut report = names(&mut active, &mut e, now);
            let targets = active
                .project_names(&mut e, &mut report, Some(now))
                .unwrap();
            assert!(!report.problems.contains_key(&y), "{:?}", report.problems);
            for t in targets.into_iter().filter(|t| t.node == y) {
                if fs::read(root.join(&t.path)).unwrap() != b"after restart y" {
                    install(&mut active, &mut e, t, now);
                }
            }
        }
        assert_eq!(
            fs::read(root.join("left/sub/y.md")).unwrap(),
            b"after restart y"
        );
        assert!(!root.join("right/y.md").exists());
        assert!(!root.join("left/sub/lost.md").exists());
        assert_eq!(fs::read(root.join("right/z.md")).unwrap(), b"z");
        assert_eq!(tree(&e).nodes[&y].at.parent, sub);
        assert_eq!(tree(&e).nodes[&sub].at.parent, left);
        assert!(!tree(&e).live.contains(&x));
        assert_eq!(read(&e, x), "old");
    }
}

#[test]
fn removing_a_directory_outside_leaves_an_unshown_child_in_the_tree() {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "top/sub/shown.md", "first");
    put(&fs, "b.md", "second");
    names(&mut active, &mut e, NOW);
    let [a, b, top, sub] = ["shown.md", "b.md", "top", "sub"].map(|s| id(&e, s));
    take(&mut active, &mut e, a);
    take(&mut active, &mut e, b);
    shift(&mut e, &w, b, sub, ".hidden.md", 207);
    let mut seen = scan(&mut active, &mut e, NOW + 1, 10).unwrap();
    active
        .project_names(&mut e, &mut seen, Some(NOW + 1))
        .unwrap();
    fs::rename(root.join("top"), root.join(".aside")).unwrap();
    for n in 1..=3 {
        let mut report = scan(&mut active, &mut e, NOW + n * 11_000, 10).unwrap();
        active
            .project_names(&mut e, &mut report, Some(NOW + n * 11_000))
            .unwrap();
        assert!(matches!(report.problems.get(&b), Some(Code::Ignored)));
    }
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let mut report = scan(&mut active, &mut e, NOW + 60_000, 10).unwrap();
    active
        .project_names(&mut e, &mut report, Some(NOW + 60_000))
        .unwrap();
    let cut = tree(&e);
    assert!(cut.hidden.contains(&b));
    assert!(cut.live.contains(&top) && cut.live.contains(&sub));
    assert!(!cut.live.contains(&a));
    assert!(!root.join("top").exists());
    assert_eq!(cut.nodes[&b].at.parent, sub);
    assert_eq!(read(&e, b), "second");
    assert_eq!(fs::read(root.join("b.md")).unwrap(), b"second");
}

#[test]
fn removing_the_directory_of_an_ignored_file_does_not_thaw_its_record() {
    let (_dir, mut e, _) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "top/shown.md", "shown");
    put(&fs, "top/ignored.md", "ignored");
    names(&mut active, &mut e, NOW);
    let [shown, ignored, parent] = ["shown.md", "ignored.md", "top"].map(|s| id(&e, s));
    for node in [shown, ignored] {
        take(&mut active, &mut e, node);
    }
    let before = record(&active, &e, ignored);
    put(&fs, ".deveignore", "top/ignored.md\n");
    fs::rename(root.join("top"), root.join(".aside")).unwrap();
    for n in [1, 11_000, 22_000] {
        let mut report = scan(&mut active, &mut e, NOW + n, 10).unwrap();
        active
            .project_names(&mut e, &mut report, Some(NOW + n))
            .unwrap();
        assert_eq!(report.problems.get(&ignored), Some(&Code::Ignored));
        assert_eq!(record(&active, &e, ignored), before);
    }
    let cut = tree(&e);
    assert!(!cut.live.contains(&shown));
    assert_eq!(cut.live, BTreeSet::from([parent, ignored]));
    assert!(!root.join("top").exists());
    assert_eq!(read(&e, ignored), "ignored");
}

#[test]
fn a_busy_first_publish_still_has_its_answer_after_a_second_crash() {
    use crate::folder::jobs;
    let (_store, mut e, _) = fixture();
    let first = disk();
    let mut active = Bound::attach(&first, &mut e, |_| {}).unwrap();
    put(&first, "a.md", "main");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    drop(active);
    jobs::detach(&mut e).unwrap();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    // A busy file at the place chosen for an unbound node must
    // not produce an alias. No observations for the new node yet.
    put(&fs, "a.md", "unknown");
    let path = root.join("a.md");
    fs.before_read(Path::new("a.md"), move |_| fs::write(path, "main").unwrap());
    let mut report = names(&mut active, &mut e, NOW + 1);
    assert!(
        active
            .project_names(&mut e, &mut report, Some(NOW + 1))
            .unwrap()
            .is_empty()
    );
    assert!(catalog(&active, &e).rows.is_empty());
    fs::remove_file(root.join("a.md")).unwrap();
    let mut report = names(&mut active, &mut e, NOW + 2);
    let target = active
        .project_names(&mut e, &mut report, Some(NOW + 2))
        .unwrap()
        .pop()
        .unwrap();
    super::renames::interrupt(&fs, 3, || install(&mut active, &mut e, target, NOW + 2));
    assert_eq!(fs::read(root.join("a.md")).unwrap(), b"main");
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    answer(&mut active, &mut e, Answer::Notebook);
    let path = root.join("a.md");
    fs.before_read(Path::new("a.md"), move |_| {
        fs::write(path, "local change").unwrap()
    });
    let report = names(&mut active, &mut e, NOW + 3);
    assert!(report.busy.contains_key(&a));
    assert!(catalog(&active, &e).opens.contains_key(&a));
    assert_eq!(active.row.answer, Answer::Notebook);
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 4_000);
    assert_eq!(record(&active, &e, a).answer, Answer::Notebook);
    assert_eq!(active.row.answer, Answer::None);
    take(&mut active, &mut e, a);
    assert_eq!(read(&e, a), "main");
    assert_eq!(e.store.table_rows("folder_candidates").unwrap().len(), 1);
}
