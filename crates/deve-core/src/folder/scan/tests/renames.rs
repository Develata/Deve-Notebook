use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) fn interrupt(fs: &Faults, delay: usize, apply: impl FnOnce()) {
    fs.calls.borrow_mut().clear();
    fs.after_move.set(Some(delay));
    let Err(reason) = catch_unwind(AssertUnwindSafe(apply)) else {
        panic!("no stop after rename")
    };
    if !reason
        .downcast_ref::<String>()
        .is_some_and(|s| s.starts_with("stopped after "))
    {
        std::panic::resume_unwind(reason);
    }
    assert_eq!(fs.stop.take(), Some(fs.calls.borrow().len()));
}

#[test]
fn a_move_into_a_nonempty_directory_can_restart_on_each_side_of_a_child_commit() {
    for after in 0..=4 {
        let (_store, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "a/photo", "source");
        put(&fs, "a/b.md", "b");
        put(&fs, "a/c.md", "c");
        put(&fs, "new/photo", "target");
        names(&mut active, &mut e, NOW);
        let dir = id(&e, "a");
        let b = id(&e, "b.md");
        let c = id(&e, "c.md");
        take(&mut active, &mut e, b);
        take(&mut active, &mut e, c);
        shift(&mut e, &w, dir, NodeId::ROOT, "new", 9_101);
        let mut report = names(&mut active, &mut e, NOW + 1);
        interrupt(&fs, after, || {
            active
                .project_names(&mut e, &mut report, Some(NOW + 1))
                .unwrap();
        });
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        let mut report = names(&mut active, &mut e, NOW + 2);
        active
            .project_names(&mut e, &mut report, Some(NOW + 2))
            .unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        names(&mut active, &mut e, NOW + 3);
        assert_eq!(catalog(&active, &e).paths()[&b], Path::new("new/b.md"));
        assert_eq!(catalog(&active, &e).paths()[&c], Path::new("new/c.md"));
        assert!(catalog(&active, &e).opens.is_empty());
        assert_eq!(tree(&e).live.len(), 3);
        for (name, contents) in [
            ("a/photo", "source"),
            ("new/photo", "target"),
            ("new/b.md", "b"),
            ("new/c.md", "c"),
        ] {
            assert_eq!(fs::read(root.join(name)).unwrap(), contents.as_bytes());
        }
    }
}

#[test]
fn an_interrupted_rename_paired_by_path_has_a_mark_even_with_the_same_size() {
    let (_store, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a.md", "old");
    names(&mut active, &mut e, NOW);
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    shift(&mut e, &w, a, NodeId::ROOT, "b.md", 9_102);
    let mut report = names(&mut active, &mut e, NOW + 1);
    interrupt(&fs, 0, || {
        active
            .project_names(&mut e, &mut report, Some(NOW + 1))
            .unwrap();
    });
    drop(active);
    put(&fs, ".temp", "new");
    fs::rename(root.join(".temp"), root.join("b.md")).unwrap();
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 2);
    assert_eq!(id(&e, "b.md"), a);
    assert!(record(&active, &e, a).doc.unwrap().read.is_none());
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    names(&mut active, &mut e, NOW + 3);
    take(&mut active, &mut e, a);
    assert_eq!(read(&e, a), "new");
    let mut marks = vec![];
    e.reader()
        .folder(|v| {
            v.visit::<Mark>(&a.0, |_, m| {
                marks.push(m);
                Ok(true)
            })
        })
        .unwrap();
    assert_eq!(
        marks.iter().filter(|m| m.kind == Kind::OtherFile).count(),
        1,
        "{marks:?}"
    );
    assert_eq!(tree(&e).live.len(), 1);
}

#[test]
fn a_blocked_child_keeps_its_parent_record_through_an_app_deletion() {
    use std::os::unix::fs::symlink;
    let (_store, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "a/a.md", "old");
    names(&mut active, &mut e, NOW);
    let dir = id(&e, "a");
    let a = id(&e, "a.md");
    take(&mut active, &mut e, a);
    shift(&mut e, &w, dir, NodeId::TRASH, "a", 9_103);
    let path = root.join("a/a.md");
    fs::rename(&path, root.join("outside")).unwrap();
    symlink(root.join("outside"), &path).unwrap();
    let mut report = scan(&mut active, &mut e, NOW + 1, 20).unwrap();
    assert_eq!(report.problems.get(&a), Some(&Code::PathBlocked));
    active
        .project_names(&mut e, &mut report, Some(NOW + 1))
        .unwrap();
    assert_eq!(
        catalog(&active, &e).paths().get(&a).map(PathBuf::as_path),
        Some(Path::new("a/a.md"))
    );
    fs::remove_file(&path).unwrap();
    fs::rename(root.join("outside"), &path).unwrap();
    put(&fs, "a/a.md", "repaired");
    let mut report = names(&mut active, &mut e, NOW + 2);
    active
        .project_names(&mut e, &mut report, Some(NOW + 2))
        .unwrap();
    let files = catalog(&active, &e);
    assert!(files.old.contains_key(&a));
    assert!(!files.rows.contains_key(&a));
    assert!(!files.rows.contains_key(&dir));
    assert!(!root.join("a").exists());
    assert!(tree(&e).live.is_empty());
}

#[test]
fn an_app_swap_can_restart_after_parking_one_document() {
    for after in [0, 1, 2, 3] {
        let (_store, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "a.md", "A");
        put(&fs, "b.md", "B");
        names(&mut active, &mut e, NOW);
        let a = id(&e, "a.md");
        let b = id(&e, "b.md");
        take(&mut active, &mut e, a);
        take(&mut active, &mut e, b);
        shift(&mut e, &w, a, NodeId::ROOT, "b.md", 9_201);
        shift(&mut e, &w, b, NodeId::ROOT, "a.md", 9_202);
        let heads = tree(&e).heads;
        let mut report = names(&mut active, &mut e, NOW + 1);
        interrupt(&fs, after, || {
            active
                .project_names(&mut e, &mut report, Some(NOW + 1))
                .unwrap();
        });
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        for n in 2..=5 {
            let mut report = scan(&mut active, &mut e, NOW + n, 10).unwrap();
            active
                .project_names(&mut e, &mut report, Some(NOW + n))
                .unwrap();
        }
        let files = catalog(&active, &e);
        assert_eq!(tree(&e).heads, heads, "{after:?}");
        assert!(files.opens.is_empty(), "{after} {:?}", files.opens);
        assert_eq!(files.paths()[&a], Path::new("b.md"), "{after}");
        assert_eq!(files.paths()[&b], Path::new("a.md"), "{after}");
        assert_eq!(fs::read(root.join("a.md")).unwrap(), b"B");
        assert_eq!(fs::read(root.join("b.md")).unwrap(), b"A");
        assert!(fs.list(Path::new(".deve/old")).unwrap().is_empty());
    }
}

#[test]
fn a_split_directory_move_cannot_publish_a_frozen_child() {
    for blocked in ["src/a.md", "dest/a.md"] {
        let (_dir, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        put(&fs, "src/a.md", "initial");
        put(&fs, "dest/photo", "untouched");
        names(&mut active, &mut e, NOW);
        let src = id(&e, "src");
        let a = id(&e, "a.md");
        take(&mut active, &mut e, a);
        shift(&mut e, &w, src, NodeId::ROOT, "dest", 9_341);
        put(&fs, ".deveignore", blocked);
        put(&fs, "src/a.md", "private");
        for n in [1, 2, 12_000] {
            let mut report = scan(&mut active, &mut e, NOW + n, 10).unwrap();
            active
                .project_names(&mut e, &mut report, Some(NOW + n))
                .unwrap();
            assert!(root.join("src/a.md").exists(), "{blocked}");
            assert!(!root.join("dest/a.md").exists(), "{blocked}");
            assert_eq!(read(&e, a), "initial");
            assert_eq!(tree(&e).live.len(), 2);
            drop(active);
            active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        }
        fs::remove_file(root.join(".deveignore")).unwrap();
        let mut report = names(&mut active, &mut e, NOW + 12_001);
        active
            .project_names(&mut e, &mut report, Some(NOW + 12_001))
            .unwrap();
        names(&mut active, &mut e, NOW + 12_002);
        assert_eq!(fs::read(root.join("dest/a.md")).unwrap(), b"private");
        assert_eq!(tree(&e).live.len(), 2);
        assert_eq!(id(&e, "a.md"), a);
    }
}

#[test]
fn an_interrupted_split_keeps_both_trees_out_of_the_next_scan_until_it_can_finish() {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    put(&fs, "src/a.md", "a");
    put(&fs, "src/b.md", "b");
    put(&fs, "dest/photo", "untouched");
    names(&mut active, &mut e, NOW);
    let src = id(&e, "src");
    let a = id(&e, "a.md");
    let b = id(&e, "b.md");
    take(&mut active, &mut e, a);
    take(&mut active, &mut e, b);
    shift(&mut e, &w, src, NodeId::ROOT, "dest", 9_342);
    let mut report = names(&mut active, &mut e, NOW + 1);
    interrupt(&fs, 0, || {
        active
            .project_names(&mut e, &mut report, Some(NOW + 1))
            .unwrap();
    });
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let late = if root.join("src/a.md").exists() {
        "a.md"
    } else {
        "b.md"
    };
    let refused = root.join("src").join(late);
    fs::rename(&refused, root.join("saved")).unwrap();
    std::os::unix::fs::symlink(root.join("saved"), &refused).unwrap();
    put(&fs, "free.md", "free");
    for n in [2, 11_000, 22_000] {
        let mut report = scan(&mut active, &mut e, NOW + n, 10).unwrap();
        active
            .project_names(&mut e, &mut report, Some(NOW + n))
            .unwrap();
        assert_eq!(
            tree(&e).live,
            BTreeSet::from([src, a, b, id(&e, "free.md")]),
            "pass {n}"
        );
        assert!(report.problems.contains_key(&src));
    }
    fs::remove_file(&refused).unwrap();
    fs::rename(root.join("saved"), &refused).unwrap();
    let mut report = names(&mut active, &mut e, NOW + 22_001);
    active
        .project_names(&mut e, &mut report, Some(NOW + 22_001))
        .unwrap();
    names(&mut active, &mut e, NOW + 22_002);
    assert_eq!(tree(&e).live.len(), 4);
    assert_eq!(fs::read(root.join("dest/a.md")).unwrap(), b"a");
    assert_eq!(fs::read(root.join("dest/b.md")).unwrap(), b"b");
}
