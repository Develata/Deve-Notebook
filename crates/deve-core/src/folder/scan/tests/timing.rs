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
    let stat = fs.stat(Path::new("a.md")).unwrap();
    assert_eq!(
        record(&active, &e, node).doc.unwrap().read,
        Some(publish::attributes(stat))
    );
    put(&fs, "a.md", "bravo");
    names(&mut active, &mut e, NOW + 12);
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
