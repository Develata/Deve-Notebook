use super::*;
use crate::folder::{jobs, scan};

fn names(binding: &mut Bound<'_, Faults>, engine: &mut Engine, time: u64) -> scan::Report {
    binding
        .scan_names(
            engine,
            &binding.fs.location().unwrap(),
            scan::Options {
                now: Some(time),
                full: true,
                again: &Default::default(),
                limit: 1000,
            },
        )
        .unwrap()
}

#[test]
fn restoring_one_document_retries_the_best_name_after_the_conflict_is_gone() {
    let (_dir, mut e, _) = fixture();
    let first = files();
    let (mut active, node) = start(&first, &mut e);
    save(&mut active, &mut e, node, b"mine").unwrap();
    drop(active);
    jobs::detach(&mut e).unwrap();
    let fs = files();
    let root = fs.location().unwrap();
    std::fs::write(root.join(P), [0xff, 1]).unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    let mut report = names(&mut active, &mut e, FIRST);
    let target = active
        .project_names(&mut e, &mut report, Some(FIRST))
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(target.node, node);
    let alias = target.path.clone();
    assert_ne!(alias, Path::new(P));
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    let mut batch = active.batch(&mut e, &root).unwrap();
    batch
        .stage(&mut e, target, heads, "mine", Some(FIRST))
        .unwrap();
    assert!(batch.publish(&mut e, || Some(FIRST)).unwrap().is_empty());
    std::fs::rename(root.join(P), root.join(".saved")).unwrap();
    let before = e.store.table_rows("ops").unwrap();
    let mut report = names(&mut active, &mut e, FIRST + 31_000);
    let still = active
        .project_names(&mut e, &mut report, Some(FIRST + 31_000))
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(still.path, alias);
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let mut report = names(&mut active, &mut e, FIRST + 32_000);
    observe(&mut active, &mut e, node, alias.clone(), None).unwrap();
    let best = active
        .project_names(&mut e, &mut report, Some(FIRST + 32_000))
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(best.path, Path::new(P));
    assert!(!root.join(alias).exists());
    assert_eq!(std::fs::read(root.join(P)).unwrap(), b"mine");
    assert_eq!(std::fs::read(root.join(".saved")).unwrap(), [0xff, 1]);
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
}

#[test]
fn an_old_copy_without_quota_stays_on_disk_until_its_bytes_can_be_kept() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let root = fs.location().unwrap();
    let (mut active, node) = start(&fs, &mut e);
    let first = [255, 0];
    save(&mut active, &mut e, node, &first).unwrap();
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    observe(&mut active, &mut e, node, P.into(), None).unwrap();
    publish(&mut active, &mut e, node).unwrap();
    let name = publish::Inventory::load(&fs, &e, active.id)
        .unwrap()
        .old(node)[0];
    let old = Displaced::read(&e, active.id, name).unwrap();
    let other = NodeId::from_u64(107);
    jobs::local(&mut e, move |_, _, writes, _, _| {
        for i in 1..64 {
            let bytes = vec![255, i];
            writes.set((other, Fingerprint::of(&bytes).hash), &Kept(bytes))?;
        }
        Ok(Write::Rows(Ok(())))
    })
    .unwrap();
    assert_eq!(count(&e), 64);
    let next = [0xff, 99];
    std::fs::write(root.join(old.path()), next).unwrap();
    let got = observe(&mut active, &mut e, node, old.path(), Some(name)).unwrap();
    assert!(matches!(got, Taken::Paused(Code::KeptFull)), "{got:?}");
    assert!(kept(&e, node, &next).is_none());
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let old = Displaced::read(&e, active.id, name).unwrap();
    assert_eq!(old.row.expected, Fingerprint::of(&first));
    assert!(matches!(
        old.retire(&mut active, &mut e, Some(FIRST + 601_000))
            .unwrap(),
        publish::Inspection::Changed(_)
    ));
    assert_eq!(std::fs::read(root.join(old.path())).unwrap(), next);
    jobs::local(&mut e, move |_, _, writes, _, _| {
        writes.remove::<Kept>((other, Fingerprint::of(&[255, 1]).hash));
        Ok(Write::Rows(Ok(())))
    })
    .unwrap();
    let mut active = active;
    assert!(matches!(
        observe(&mut active, &mut e, node, old.path(), Some(name)).unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    assert_eq!(count(&e), 64);
    assert_eq!(kept(&e, node, &next).unwrap(), next);
    assert_eq!(kept(&e, node, &first).unwrap(), first);
    let old = Displaced::read(&e, active.id, name).unwrap();
    assert_eq!(old.row.expected, Fingerprint::of(&next));
    assert!(matches!(
        old.retire(&mut active, &mut e, Some(FIRST + 601_000))
            .unwrap(),
        publish::Inspection::Retire(_)
    ));
    assert!(document(&e, active.id, node).pause.unwrap().old);
    assert_eq!(std::fs::read(root.join(P)).unwrap(), b"");
}

#[test]
fn deleting_a_public_invalid_file_only_ends_its_own_pause() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let bytes = [0xff, 77];
    save(&mut active, &mut e, node, &bytes).unwrap();
    std::fs::remove_file(fs.location().unwrap().join(P)).unwrap();
    let report = names(&mut active, &mut e, FIRST + 1);
    assert!(report.missing.contains(&node));
    assert!(document(&e, active.id, node).pause.is_some());
    assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
    names(&mut active, &mut e, FIRST + 10_001);
    assert!(document(&e, active.id, node).pause.is_none());
    assert!(
        Snapshot::read(&e, active.id, node)
            .unwrap()
            .record
            .unwrap()
            .gone
    );
    assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
}

#[test]
fn an_earlier_external_rename_survives_a_per_document_answer() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let root = fs.location().unwrap();
    let (mut active, node) = start(&fs, &mut e);
    save(&mut active, &mut e, node, b"mine").unwrap();
    let path = "new.md";
    std::fs::rename(root.join(P), root.join(path)).unwrap();
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    let mut report = names(&mut active, &mut e, FIRST + 1);
    observe(&mut active, &mut e, node, path.into(), None).unwrap();
    let target = active
        .project_names(&mut e, &mut report, Some(FIRST + 1))
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(target.path, Path::new(path));
    assert_eq!(target.to.chosen_for.name, path);
    assert_eq!(target.node, node);
    assert_eq!(std::fs::read(root.join(path)).unwrap(), b"mine");
    assert!(!root.join(P).exists());
}

#[test]
fn pause_detects_a_different_folder_answer_or_old_row_without_an_op() {
    for binding in [true, false] {
        let (_dir, mut e, _) = fixture();
        let fs = files();
        let (mut active, node) = start(&fs, &mut e);
        save(&mut active, &mut e, node, &[0xff, 1]).unwrap();
        active
            .answer_document(&mut e, node, Answer::Notebook)
            .unwrap();
        observe(&mut active, &mut e, node, P.into(), None).unwrap();
        publish(&mut active, &mut e, node).unwrap();
        let id = active.id;
        let name = publish::Inventory::load(&fs, &e, id).unwrap().old(node)[0];
        let item = Displaced::read(&e, id, name).unwrap();
        let path = item.path();
        let saved = Saved {
            looked: None,
            node,
            old: Some(name),
            seen: fs.stat(&path).unwrap(),
            path,
            quiet: Duration::from_secs(3),
        };
        let observed = Observed::load(&active, &e, &saved).unwrap();
        if binding {
            let mut row = active.row.clone();
            row.answer = Answer::Notebook;
            active.set(&mut e, row).unwrap();
        } else {
            let mut updated = item.row;
            updated.since = Some(FIRST + 1);
            jobs::local(&mut e, move |_, _, writes, _, _| {
                writes.set((id, name), &updated)?;
                Ok(Write::Rows(Ok(())))
            })
            .unwrap();
        }
        let copy = Copy::new(vec![0xff, 2], u64::MAX);
        assert!(matches!(
            observed.pause(&mut e, Code::NotUtf8, Some(copy)),
            Err(Error::Stale)
        ));
        assert_eq!(count(&e), 1);
        assert!(document(&e, id, node).pause.is_none());
        assert_eq!(
            Displaced::read(&e, id, name).unwrap().row.expected,
            Fingerprint::of(&[0xff, 1])
        );
    }
}

#[test]
fn neither_failed_sync_permits_a_pause_or_copy_to_be_reported() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let root = fs.location().unwrap();
    let bytes = [255, 1];
    std::fs::write(root.join(P), bytes).unwrap();
    let saved = Saved {
        looked: None,
        node,
        old: None,
        path: P.into(),
        seen: fs.stat(Path::new(P)).unwrap(),
        quiet: Duration::from_secs(3),
    };
    fs.calls.borrow_mut().clear();
    assert!(matches!(
        active
            .take_save(&mut e, &root, &saved, Limits::default())
            .unwrap(),
        Taken::Keep(Code::NotUtf8, _)
    ));
    let syncs: Vec<_> = fs
        .calls
        .borrow()
        .iter()
        .enumerate()
        .filter_map(|(i, (op, _))| matches!(*op, "sync file" | "sync dir").then_some(i + 1))
        .collect();
    assert_eq!(syncs.len(), 2, "{:?}", fs.calls.borrow());
    for step in syncs {
        for fail in [&fs.fail, &fs.fail_after] {
            fs.calls.borrow_mut().clear();
            fail.set(Some(step));
            let result = active.observe(&mut e, &root, &saved, Limits::default());
            fail.set(None);
            assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
            assert!(document(&e, active.id, node).pause.is_none());
            assert_eq!(count(&e), 0);
            assert_eq!(std::fs::read(root.join(P)).unwrap(), bytes);
        }
    }
    assert!(matches!(
        active
            .observe(&mut e, &root, &saved, Limits::default())
            .unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    assert_eq!(count(&e), 1);
}

#[test]
fn an_incomplete_kept_pair_never_authorises_replacement() {
    for (table, value) in [
        ("folder_kept", Some(&[1, 0, 0, 0, 3][..])),
        ("folder_kept", None),
        ("folder_kept_bytes", None),
        ("folder_kept_bytes", Some(&[1, 0, 0, 0, 2, 0, 0][..])),
    ] {
        let (_dir, mut e, _) = fixture();
        let fs = files();
        let (mut active, node) = start(&fs, &mut e);
        let bytes = [0xfe, 0xfd];
        save(&mut active, &mut e, node, &bytes).unwrap();
        active
            .answer_document(&mut e, node, Answer::Notebook)
            .unwrap();
        let before = document(&e, active.id, node);
        let key = e.store.table_rows("folder_kept").unwrap().remove(0).0;
        e.store.test_edit_raw_row(table, &key, value).unwrap();
        let result = observe(&mut active, &mut e, node, P.into(), None);
        assert!(
            matches!(&result,Err(err) if err.code()==Code::FolderCorrupt),
            "{table} {value:?} {result:?}"
        );
        assert_eq!(document(&e, active.id, node), before);
        assert!(publish(&mut active, &mut e, node).is_err());
        assert_eq!(
            std::fs::read(fs.location().unwrap().join(P)).unwrap(),
            bytes
        );
    }
}

#[test]
fn a_short_absence_does_not_end_a_public_pause() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let bytes = [0xff, 0x17];
    let root = fs.location().unwrap();
    save(&mut active, &mut e, node, b"before").unwrap();
    save(&mut active, &mut e, node, &bytes).unwrap();
    let pause = document(&e, active.id, node).pause.unwrap();
    std::fs::remove_file(root.join(P)).unwrap();
    let miss = names(&mut active, &mut e, FIRST + 1);
    assert!(miss.missing.contains(&node));
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    std::fs::write(root.join(P), bytes).unwrap();
    names(&mut active, &mut e, FIRST + 9_999);
    assert_eq!(document(&e, active.id, node).pause, Some(pause));
    assert!(publish(&mut active, &mut e, node).is_err());
    assert_eq!(std::fs::read(root.join(P)).unwrap(), bytes);
    assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
    assert_eq!(count(&e), 1);
}

#[test]
fn a_restore_cannot_spend_the_same_answer_on_different_bytes() {
    for before_observe in [false, true] {
        let (_dir, mut e, _) = fixture();
        let fs = files();
        let (mut active, node) = start(&fs, &mut e);
        let first = [0xff, 0];
        let next = [0xff, 1];
        save(&mut active, &mut e, node, b"mine").unwrap();
        save(&mut active, &mut e, node, &first).unwrap();
        active
            .answer_document(&mut e, node, Answer::Notebook)
            .unwrap();
        if !before_observe {
            assert!(matches!(
                observe(&mut active, &mut e, node, P.into(), None).unwrap(),
                Taken::Recorded
            ));
        }
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        for _ in 0..2 {
            let taken = save(&mut active, &mut e, node, &next).unwrap();
            assert!(matches!(taken, Taken::Paused(Code::NotUtf8)), "{taken:?}");
            assert!(publish(&mut active, &mut e, node).is_err());
            assert_eq!(std::fs::read(fs.location().unwrap().join(P)).unwrap(), next);
        }
        for bytes in [first, next] {
            assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
        }
        assert_eq!(count(&e), 2);
        active
            .answer_document(&mut e, node, Answer::Notebook)
            .unwrap();
        observe(&mut active, &mut e, node, P.into(), None).unwrap();
        publish(&mut active, &mut e, node).unwrap();
        assert_eq!(
            std::fs::read(fs.location().unwrap().join(P)).unwrap(),
            b"mine"
        );
    }
}

#[test]
fn recovery_can_also_name_a_second_expected_copy() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let first = [0xff, 1];
    let other = [0xfe, 2];
    save(&mut active, &mut e, node, &other).unwrap();
    save(&mut active, &mut e, node, &first).unwrap();
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    observe(&mut active, &mut e, node, P.into(), None).unwrap();
    publish(&mut active, &mut e, node).unwrap();
    let id = active.id;
    let name = publish::Inventory::load(&fs, &e, id).unwrap().old(node)[0];
    let mut old = Displaced::read(&e, id, name).unwrap().row;
    let second = Fingerprint::of(&other);
    old.also = Some(second);
    jobs::local(&mut e, move |_, _, writes, _, _| {
        writes.set((id, name), &old)?;
        Ok(Write::Rows(Ok(())))
    })
    .unwrap();
    e.reader()
        .folder(|view| {
            assert!(referenced(view, node, second.hash)?);
            assert!(!referenced(view, node, Fingerprint::of(b"unrelated").hash)?);
            assert!(!referenced(view, NodeId::from_u64(117), second.hash)?);
            Ok(())
        })
        .unwrap();
}
