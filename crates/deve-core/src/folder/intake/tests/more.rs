use super::*;

#[test]
fn job_never_advances_past_a_failed_sync_or_a_concurrent_edit() {
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "draft");
    let save = write_file(&fs, &w, "draft plus", 3);
    let before = public(&e, &w, active.id);
    let source = Source::load(&e, active.id, &active.row, &save).unwrap();
    let draft = "draft plus";
    let fp = Fingerprint::of(draft.as_bytes());
    let decision = versions::decide(e.reader(), active.id, &source, draft, fp).unwrap();
    let pending =
        write::Pending::new(&active, source, decision, fp, u64::MAX, Limits::default()).unwrap();
    append(&mut e, &w, 980, " later");
    assert!(matches!(
        pending.apply(&mut e, draft.into()),
        Err(Error::Stale)
    ));
    assert_eq!(main(&e, &w), "draft later");
    assert_eq!(public(&e, &w, active.id), before);
    fs.calls.borrow_mut().clear();
    fs.space.set(Some((false, publish::LIMIT + 1024)));
    assert!(matches!(
        active.take_save(&mut e, store.path(), &save, Limits::default()),
        Err(Error::Code(Code::LowSpace))
    ));
    let at = fs
        .calls
        .borrow()
        .iter()
        .position(|(what, _)| *what == "sync file")
        .unwrap()
        + 1;
    fs.space.set(Some((false, u64::MAX)));
    for i in [at, at + 1] {
        fs.calls.borrow_mut().clear();
        fs.fail.set(Some(i));
        assert!(matches!(
            active.take_save(&mut e, store.path(), &save, Limits::default()),
            Err(Error::Io(_))
        ));
        assert_eq!(main(&e, &w), "draft later");
        assert_eq!(public(&e, &w, active.id), before);
    }
    fs.fail.set(None);
    let _ = write_file(&fs, &w, "overwritten outside", 20);
    assert!(matches!(
        active.take_save(&mut e, store.path(), &save, Limits::default()),
        Err(Error::Stale)
    ));
    assert_eq!(public(&e, &w, active.id), before);
}

#[test]
fn quiet_includes_an_open_writer_for_at_most_a_minute() {
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "draft");
    let mut row = active.row.clone();
    row.can_ask = true;
    active.set(&mut e, row).unwrap();
    let mut save = write_file(&fs, &w, "draft+", 1);
    assert!(matches!(
        active.take_save(&mut e, store.path(), &save, Limits::default()).unwrap(),
        Taken::Wait(d) if d == Duration::from_secs(1)
    ));
    fs.opened.set(Some(true));
    save.quiet = QUIET;
    assert!(matches!(
        active.take_save(&mut e, store.path(), &save, Limits::default()).unwrap(),
        Taken::Wait(d) if d == Duration::from_secs(58)
    ));
    #[cfg(target_os = "macos")]
    {
        let mut row = active.row.clone();
        row.can_ask = false;
        active.set(&mut e, row).unwrap();
        fs.calls.take();
        assert!(matches!(
            active.take_save(&mut e, store.path(), &save, Limits::default()).unwrap(),
            Taken::Wait(d) if d == Duration::from_secs(58)
        ));
        let trace = fs.calls.take();
        assert!(trace.contains(&("open", Path::new(PATH).to_owned())));
        assert!(!trace.iter().any(|(op, _)| *op == "link"));
    }
    save.quiet = LONG;
    assert!(matches!(
        active
            .take_save(&mut e, store.path(), &save, Limits::default())
            .unwrap(),
        Taken::Edited
    ));
    assert_eq!(main(&e, &w), "draft+");
}

#[test]
fn the_grant_is_checked_again_on_the_writer_cut() {
    let (_store, mut e, w) = fixture();
    let fs = files();
    let active = start(&mut e, &w, &fs, "draft");
    let save = write_file(&fs, &w, "new", 2);
    let file = Source::load(&e, active.id, &active.row, &save).unwrap();
    let fp = Fingerprint::of(b"new");
    let decision = versions::decide(e.reader(), active.id, &file, "new", fp).unwrap();
    let pending =
        write::Pending::new(&active, file, decision, fp, u64::MAX, Limits::default()).unwrap();
    let mut revoke = w.get("g1").op.clone();
    revoke.intent = IntentId::from_u64(9521);
    revoke.parents = [w.id("g1")].into();
    revoke.payload = Payload::Revocation(deve_model::Revocation {
        grant: w.id("g1"),
        reason: deve_model::RevocationReason::Revoked,
    });
    admit(&mut e, &revoke, "R");
    assert!(matches!(
        pending.apply(&mut e, "new".into()),
        Err(Error::Code(Code::FolderAuthorMissing))
    ));
    assert_eq!(main(&e, &w), "draft");
    assert_eq!(
        public(&e, &w, active.id).observed,
        Fingerprint::of(b"draft")
    );
}

#[test]
fn limit_checks_leave_no_prefix_and_return_the_exact_unentered_bytes() {
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "a\nb\n");
    let draft = b"a\r\nb\r\n";
    let save = write_file(&fs, &w, std::str::from_utf8(draft).unwrap(), 3);
    let before = e.store.table_rows("ops").unwrap();
    assert_eq!(Limits::default().ops, 100_000);
    for (limit, code) in [
        (
            Limits {
                ops: 1,
                ..Limits::default()
            },
            Code::TooManyChanges,
        ),
        (
            Limits {
                body: 150,
                ..Limits::default()
            },
            Code::BaseNotRepresentable,
        ),
    ] {
        let got = active
            .take_save(&mut e, store.path(), &save, limit)
            .unwrap();
        assert!(
            matches!(&got,Taken::Keep(c,Some(b)) if *c==code && b==draft),
            "{got:?}"
        );
        assert_eq!(e.store.table_rows("ops").unwrap(), before);
        assert_eq!(main(&e, &w), "a\nb\n");
    }
    let outcome = active
        .take_save(
            &mut e,
            store.path(),
            &save,
            Limits {
                ops: 2,
                ..Limits::default()
            },
        )
        .unwrap();
    assert!(matches!(outcome, Taken::Edited), "{outcome:?}");
    assert_eq!(e.store.table_rows("ops").unwrap().len(), before.len() + 2);
    assert_eq!(main(&e, &w).as_bytes(), draft);
    let visible = e
        .reader()
        .at_cut(|c| {
            Ok(c.text_view(
                doc(&w),
                &c.heads(Target::Doc(doc(&w)), BranchId::MAIN)?,
                BranchId::MAIN,
            )?
            .unwrap()
            .0)
        })
        .unwrap();
    let original = public(&e, &w, active.id).history.visits[0]
        .version
        .heads
        .clone();
    let kept: u32 = visible
        .visible_runs()
        .filter(|(op, _, _)| original.contains(op))
        .map(|(_, _, n)| n)
        .sum();
    assert_eq!(kept, 4);
}

#[test]
fn held_by_the_character_limit_keeps_the_saved_text_without_admitting_it() {
    use crate::{
        folder::tests::Device,
        support::{key, repo},
    };
    let store = tempfile::tempdir().unwrap();
    let s = store::Store::create(
        store.path(),
        &deve_ledger::Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        store::Options {
            limits: store::Limits {
                chars: 9,
                ..Default::default()
            },
            ..Default::default()
        },
        &|| None,
    )
    .unwrap();
    let mut e = Engine::new(
        s,
        store.path(),
        2_000_000,
        Box::new(Device),
        Box::new(|| Some(1000)),
    )
    .unwrap();
    let w = World::build();
    admit(&mut e, &w.get("g1").op, "R");
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "abc");
    let draft = "abc12345678";
    let save = write_file(&fs, &w, draft, 4);
    let before = e.store.table_rows("ops").unwrap();
    let got = active
        .take_save(&mut e, store.path(), &save, Limits::default())
        .unwrap();
    assert!(
        matches!(&got,Taken::Keep(Code::CapacityExceeded,Some(data)) if data==draft.as_bytes()),
        "{got:?}"
    );
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
    let kept = active
        .observe(&mut e, store.path(), &save, Limits::default())
        .unwrap();
    assert!(
        matches!(kept, Taken::Paused(Code::CapacityExceeded)),
        "{kept:?}"
    );
    let hash = Fingerprint::of(draft.as_bytes()).hash;
    let copy = e
        .reader()
        .folder(|v| v.get::<store::folder::Kept>((doc(&w), hash)))
        .unwrap()
        .unwrap();
    assert_eq!(copy.0, draft.as_bytes());
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let still = active
        .observe(&mut e, store.path(), &save, Limits::default())
        .unwrap();
    assert!(matches!(still, Taken::Paused(Code::CapacityExceeded)));
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
    assert_eq!(main(&e, &w), "abc");
    e.store.test_audit_primary().unwrap();
}

#[test]
fn only_the_newest_thousand_marks_of_each_document_survive() {
    use deve_ledger::store::folder::Kind;
    let (_store, mut e, w) = fixture();
    let fs = files();
    let _active = start(&mut e, &w, &fs, "original");
    let id = doc(&w);
    let other = NodeId::from_u64(222);
    for (node, range) in [(id, 0..1040), (other, 7..12), (id, 1040..1043)] {
        jobs::local(&mut e, move |_, view, writes, _, _| {
            let pending: Vec<_> = range
                .map(|i| Mark {
                    kind: Kind::SavedOver,
                    intent: None,
                    heads: Frontier::root(),
                    range: i..i + 1,
                })
                .collect();
            write::marks(view, writes, node, &pending)?;
            Ok(store::folder::Write::Rows(Ok(())))
        })
        .unwrap();
    }
    let retained = marks(&e, id);
    assert_eq!(retained.len(), 1000);
    assert_eq!(retained[0].range, 43..44);
    assert_eq!(retained.last().unwrap().range, 1042..1043);
    assert_eq!(marks(&e, other).len(), 5);
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(12))]
    #[test]
    fn current_base_intake_replays_exact_bytes(
        initial in "[a-c\r\n λ中🎓]{0,46}", replacement in "[a-c\r\n λ中🎓]{1,50}"
    ) {
        let (store,mut e,w)=fixture();
        let fs=files();
        let mut active=start(&mut e,&w,&fs,&initial);
        let saved=write_file(&fs,&w,&replacement,60);
        let got=active.take_save(&mut e,store.path(),&saved,Limits::default()).unwrap();
        assert!(matches!(got,Taken::Recorded | Taken::Edited),"{got:?}");
        assert_eq!(main(&e,&w),replacement);
        let last=public(&e,&w,active.id);
        assert_eq!(last.observed,Fingerprint::of(replacement.as_bytes()));
        assert_eq!(last.history.visits.last().unwrap().version.heads,heads(&e,&w));
        e.store.test_audit_primary().unwrap();
    }
}

// Check the actual command and folder limits on the same chunking
// rule. A one-byte insert fits each body. Stop on the first signature
// so a normal test need not sign and index 100,000 operations.
#[test]
fn a_save_can_plan_one_hundred_thousand_ops_but_never_one_more() {
    use crate::{DeviceSignError, DeviceSigner, support::key};
    struct NoSignature;
    impl DeviceSigner for NoSignature {
        fn public_key(&self) -> deve_model::SignerKey {
            key("D1")
        }
        fn sign_op_body(&self, _: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
            Err(DeviceSignError::SignRefused)
        }
    }
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "a");
    e.signer = Box::new(NoSignature);
    fs.space.set(Some((false, u64::MAX)));
    let before = e.store.table_rows("ops").unwrap();
    let initial = public(&e, &w, active.id);
    let limits = Limits {
        body: 246,
        ..Default::default()
    };
    for n in [10_001usize, 99_999, 100_000, 100_001] {
        let draft = format!("a{}", "x".repeat(n));
        let save = write_file(&fs, &w, &draft, 3);
        let got = active.take_save(&mut e, store.path(), &save, limits);
        if n <= 100_000 {
            assert!(
                matches!(got, Err(Error::Code(Code::SignRefused))),
                "{n}: {:?}",
                got.as_ref().err().map(Error::code)
            );
        } else {
            assert!(
                matches!(got, Ok(Taken::Keep(Code::TooManyChanges, Some(bytes))) if bytes == draft.as_bytes())
            );
        }
        assert_eq!(before, e.store.table_rows("ops").unwrap());
        assert_eq!(initial, public(&e, &w, active.id));
        assert_eq!(
            std::fs::read(fs.location().unwrap().join(PATH)).unwrap(),
            draft.as_bytes()
        );
    }
}
