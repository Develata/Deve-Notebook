use super::*;
use deve_model::OpId;

#[test]
fn equal_items_only_ask_when_the_alignment_matters() {
    for concurrent in [false, true] {
        let (dir, mut e, w) = fixture();
        let fs = files();
        let mut active = start(&mut e, &w, &fs, "aaaa");
        if concurrent {
            let mut op = w.get("t0").op.clone();
            op.intent = IntentId::from_u64(4123);
            op.parents = heads(&e, &w);
            op.auth_deps = Frontier::root();
            op.payload = Payload::Insert {
                pos: 2,
                text: "x".into(),
            };
            admit(&mut e, &op, "D1");
        }
        let rows = e.store.table_rows("ops").unwrap().len();
        let saved = write_file(&fs, &w, "aaaaa", 2);
        let result = active
            .take_save(&mut e, dir.path(), &saved, Limits::default())
            .unwrap();
        if concurrent {
            let Taken::Asked(branch) = result else {
                panic!("{result:?}")
            };
            let item = e
                .reader()
                .folder(|view| view.get::<Candidate>(branch))
                .unwrap()
                .unwrap();
            assert_eq!(item.reason, Reason::AmbiguousSlide);
            assert_eq!(main(&e, &w), "aaxaa");
            assert_eq!(
                text(e.reader(), doc(&w), &item.version.heads, branch).unwrap(),
                "aaaaa"
            );
        } else {
            assert!(matches!(result, Taken::Edited));
            assert_eq!(main(&e, &w), "aaaaa");
        }
        assert_eq!(e.store.table_rows("ops").unwrap().len(), rows + 1);
    }
}

#[test]
fn a_local_visit_with_unknown_heads_never_fails_the_writer() {
    let (dir, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "ab");
    append(&mut e, &w, 4124, "cd");
    publish_tip(&mut active, &mut e, &w, TIME + 40_000);
    let mut change = Snapshot::read(&e, active.id, doc(&w)).unwrap().change();
    let doc = change.record.as_mut().unwrap().doc.as_mut().unwrap();
    doc.history.visits[0].version.heads = [OpId::from_u64(10_001)].into();
    state::commit(&mut e, active.id, &active.row, vec![change]).unwrap();
    let saved = write_file(&fs, &w, "abcd!", 3);
    let result = active.take_save(&mut e, dir.path(), &saved, Limits::default());
    assert_eq!(result.unwrap_err().code(), Code::FolderCorrupt);
    append(&mut e, &w, 4125, " safe");
    assert_eq!(main(&e, &w), "abcd safe");
    assert_eq!(
        std::fs::read(fs.location().unwrap().join(PATH)).unwrap(),
        b"abcd!"
    );
}

#[test]
fn a_changed_record_or_binding_invalidates_even_an_unchanged_main() {
    for folder in [false, true] {
        let (_dir, mut e, w) = fixture();
        let fs = files();
        let mut active = start(&mut e, &w, &fs, "draft");
        let written = "new text";
        let saved = write_file(&fs, &w, written, 3);
        let fp = Fingerprint::of(written.as_bytes());
        let file = Source::load(&e, active.id, &active.row, &saved).unwrap();
        let decision = versions::decide(e.reader(), active.id, &file, written, fp).unwrap();
        let pending =
            write::Pending::new(&active, file, decision, fp, u64::MAX, Limits::default()).unwrap();
        if folder {
            let mut changed = active.row.clone();
            changed.halt = Some(store::folder::Halt::Folder);
            active.set(&mut e, changed).unwrap();
        } else {
            let mut change = Snapshot::read(&e, active.id, doc(&w)).unwrap().change();
            change.record.as_mut().unwrap().answer = Answer::Notebook;
            state::commit(&mut e, active.id, &active.row, vec![change]).unwrap();
        }
        let before = e.store.table_rows("folder_files").unwrap();
        assert!(matches!(
            pending.apply(&mut e, written.into()),
            Err(Error::Stale)
        ));
        assert_eq!(e.store.table_rows("folder_files").unwrap(), before);
        assert_eq!(main(&e, &w), "draft");
    }
}
