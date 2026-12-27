use super::*;
use crate::{
    Engine,
    folder::{
        files::faults::Faults,
        intake::{self, Saved},
        tests::fixture,
    },
};
use deve_ledger::store::folder::{Destination, Place};
use deve_model::{BranchId, NodeId, Target};
use std::{path::PathBuf, time::Duration};

const P: &str = "a.md";
const FIRST: u64 = 1_200_000;

fn files() -> Faults {
    let mut disk = Faults::new();
    disk.cannot_ask = true;
    disk
}

fn start<'a>(fs: &'a Faults, e: &mut Engine) -> (Bound<'a, Faults>, NodeId) {
    let mut binding = Bound::attach(fs, e, |_| {}).unwrap();
    std::fs::write(fs.location().unwrap().join(P), b"").unwrap();
    let mut report = binding
        .scan_names(
            e,
            &fs.location().unwrap(),
            super::super::scan::Options {
                now: Some(FIRST),
                full: true,
                again: &Default::default(),
                limit: 1000,
            },
        )
        .unwrap();
    let target = binding
        .project_names(e, &mut report, Some(FIRST))
        .unwrap()
        .pop()
        .unwrap();
    (binding, target.node)
}

fn observe(
    active: &mut Bound<'_, Faults>,
    e: &mut Engine,
    node: NodeId,
    path: PathBuf,
    old: Option<Token>,
) -> Result<Taken> {
    let root = active.fs.location()?;
    let saved = Saved {
        looked: None,
        node,
        seen: active.fs.stat(&path)?,
        old,
        path,
        quiet: Duration::from_secs(61),
    };
    active.observe(e, &root, &saved, Limits::default())
}

fn save(
    active: &mut Bound<'_, Faults>,
    e: &mut Engine,
    node: NodeId,
    bytes: &[u8],
) -> Result<Taken> {
    std::fs::write(active.fs.location()?.join(P), bytes)?;
    observe(active, e, node, P.into(), None)
}

fn publish(active: &mut Bound<'_, Faults>, e: &mut Engine, node: NodeId) -> Result<()> {
    let at = Place {
        parent: NodeId::ROOT,
        name: P.into(),
    };
    let target = publish::Target {
        node,
        path: P.into(),
        to: Destination {
            at: at.clone(),
            chosen_for: at,
        },
        missing: false,
    };
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))?;
    let value = intake::text(e.reader(), node, &heads, BranchId::MAIN)?;
    let mut batch = active.batch(e, &active.fs.location()?)?;
    batch.stage(e, target, heads, &value, Some(FIRST))?;
    assert!(batch.publish(e, || Some(FIRST))?.is_empty());
    Ok(())
}

fn document(e: &Engine, id: Token, node: NodeId) -> store::folder::Document {
    *Snapshot::read(e, id, node)
        .unwrap()
        .record
        .unwrap()
        .doc
        .unwrap()
}
fn kept(e: &Engine, node: NodeId, bytes: &[u8]) -> Option<Vec<u8>> {
    e.reader()
        .folder(|v| v.get::<Kept>((node, Fingerprint::of(bytes).hash)))
        .unwrap()
        .map(|k| k.0)
}
fn count(e: &Engine) -> usize {
    e.reader().folder(|v| v.kept()).unwrap().len()
}

#[test]
fn every_invalid_version_is_kept_once_and_a_valid_save_resumes_from_the_last_text() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let first = [0xff, 0xf0, 0x1a, 0x00];
    let other = [0xff, 0xe7, 0x8f, 0x00];
    assert!(matches!(
        save(&mut active, &mut e, node, b"before").unwrap(),
        Taken::Edited
    ));
    let initial = document(&e, active.id, node);
    let before = e.store.table_rows("ops").unwrap();
    for bytes in [first, other, first] {
        assert!(matches!(
            save(&mut active, &mut e, node, &bytes).unwrap(),
            Taken::Paused(Code::NotUtf8)
        ));
        let doc = document(&e, active.id, node);
        assert_eq!(doc.history, initial.history);
        let pause = doc.pause.unwrap();
        assert_eq!(pause.copied, Some(Fingerprint::of(&bytes)));
        assert!(!pause.old);
        assert!(publish(&mut active, &mut e, node).is_err());
        assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
    }
    assert_eq!(count(&e), 2);
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    assert!(document(&e, active.id, node).pause.is_some());
    assert_eq!(kept(&e, node, &other).unwrap(), other);
    assert!(matches!(
        save(&mut active, &mut e, node, b"before!").unwrap(),
        Taken::Edited
    ));
    assert!(document(&e, active.id, node).pause.is_none());
    let after = e.store.table_rows("ops").unwrap();
    assert_eq!(after.len(), before.len() + 1);
    assert!(matches!(
        observe(&mut active, &mut e, node, P.into(), None).unwrap(),
        Taken::Recorded
    ));
    assert_eq!(e.store.table_rows("ops").unwrap(), after);
    assert_eq!(count(&e), 2);
}

#[test]
fn failure_does_not_acknowledge_the_bytes_or_authorize_overwriting_them() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let bytes = [255, 0, 10];
    let initial = document(&e, active.id, node);
    fs.space.set(Some((false, publish::LIMIT + 2)));
    assert!(matches!(
        save(&mut active, &mut e, node, &bytes),
        Err(Error::Code(Code::LowSpace))
    ));
    assert_eq!(count(&e), 0);
    assert_eq!(document(&e, active.id, node), initial);
    fs.space.set(Some((false, publish::LIMIT + 3)));
    assert!(matches!(
        save(&mut active, &mut e, node, &bytes).unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    assert_eq!(count(&e), 1);
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    assert!(publish(&mut active, &mut e, node).is_err());
    assert!(matches!(
        observe(&mut active, &mut e, node, P.into(), None).unwrap(),
        Taken::Recorded
    ));
    publish(&mut active, &mut e, node).unwrap();
    assert_eq!(fs.read(Path::new(P), 4).unwrap().1, b"");
    let old = publish::Inventory::load(&fs, &e, active.id).unwrap();
    let name = old.old(node)[0];
    let saved = Displaced::read(&e, active.id, name).unwrap();
    assert_eq!(saved.row.expected, Fingerprint::of(&bytes));
    assert!(matches!(
        saved
            .retire(&mut active, &mut e, Some(FIRST + 600_000))
            .unwrap(),
        publish::Inspection::Retire(_)
    ));
    assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
}

#[test]
fn a_late_writer_can_leave_several_versions_and_only_explicit_resume_allows_the_public_file() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let original = [255, 0];
    save(&mut active, &mut e, node, &original).unwrap();
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    observe(&mut active, &mut e, node, P.into(), None).unwrap();
    publish(&mut active, &mut e, node).unwrap();
    let list = publish::Inventory::load(&fs, &e, active.id).unwrap();
    let name = list.old(node)[0];
    let item = Displaced::read(&e, active.id, name).unwrap();
    let root = fs.location().unwrap();
    let initial = document(&e, active.id, node);
    for bytes in [[0xfe, 3], [0xfe, 4]] {
        std::fs::write(root.join(item.path()), bytes).unwrap();
        let seen = observe(&mut active, &mut e, node, item.path(), Some(name)).unwrap();
        assert!(matches!(seen, Taken::Paused(Code::NotUtf8)));
        let doc = document(&e, active.id, node);
        assert_eq!(doc.history, initial.history);
        assert_eq!(doc.observed, initial.observed);
        assert!(doc.pause.unwrap().old);
        assert_eq!(kept(&e, node, &bytes).unwrap(), bytes);
        assert_eq!(
            Displaced::read(&e, active.id, name).unwrap().row.expected,
            Fingerprint::of(&bytes)
        );
    }
    assert_eq!(count(&e), 3);
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let before = e.store.table_rows("ops").unwrap();
    assert!(matches!(
        save(&mut active, &mut e, node, b"changed").unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    assert!(
        active
            .answer_document(&mut e, node, Answer::Notebook)
            .is_err()
    );
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
    active.answer_document(&mut e, node, Answer::Files).unwrap();
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
    assert!(document(&e, active.id, node).pause.is_none());
    assert!(matches!(
        observe(&mut active, &mut e, node, P.into(), None).unwrap(),
        Taken::Edited
    ));
    assert_eq!(e.store.table_rows("ops").unwrap().len(), before.len() + 1);
    assert_eq!(count(&e), 3);
}

#[test]
fn quotas_include_the_last_allowed_copy_but_never_authorize_discarding_a_larger_one() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let copy = Copy::new(vec![255, 42], u64::MAX);
    assert!(copy.fits(255_999_998, 63));
    assert!(!copy.fits(255_999_999, 63));
    assert!(!copy.fits(0, 64));
    for i in 0..64 {
        assert!(matches!(
            save(&mut active, &mut e, node, &[255, i]).unwrap(),
            Taken::Paused(Code::NotUtf8)
        ));
    }
    assert!(matches!(
        save(&mut active, &mut e, node, &[255, 42]).unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    let refused = [255, 66];
    assert!(matches!(
        save(&mut active, &mut e, node, &refused).unwrap(),
        Taken::Paused(Code::KeptFull)
    ));
    assert_eq!(count(&e), 64);
    assert!(kept(&e, node, &refused).is_none());
    let pause = document(&e, active.id, node).pause.unwrap();
    assert!(pause.copied.is_none());
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    assert!(matches!(
        observe(&mut active, &mut e, node, P.into(), None).unwrap(),
        Taken::Paused(Code::KeptFull)
    ));
    assert!(publish(&mut active, &mut e, node).is_err());
    assert_eq!(fs.read(Path::new(P), 3).unwrap().1, refused);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(fs.location().unwrap().join(P))
        .unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    drop(file);
    fs.calls.borrow_mut().clear();
    assert!(matches!(
        observe(&mut active, &mut e, node, P.into(), None).unwrap(),
        Taken::Paused(Code::FileTooLarge)
    ));
    assert!(
        !fs.calls
            .borrow()
            .iter()
            .any(|(op, p)| *op == "read" && p == Path::new(P))
    );
    assert_eq!(count(&e), 64);
    assert!(publish(&mut active, &mut e, node).is_err());
}

#[test]
fn late_text_in_a_paused_old_file_is_not_an_edit_until_resume() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    save(&mut active, &mut e, node, b"before").unwrap();
    save(&mut active, &mut e, node, &[0xff, 1]).unwrap();
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    observe(&mut active, &mut e, node, P.into(), None).unwrap();
    publish(&mut active, &mut e, node).unwrap();
    let root = fs.location().unwrap();
    let list = publish::Inventory::load(&fs, &e, active.id).unwrap();
    let name = list.old(node)[0];
    let old = Displaced::read(&e, active.id, name).unwrap();
    let path = old.path();
    std::fs::write(root.join(&path), [0xff, 2]).unwrap();
    assert!(matches!(
        observe(&mut active, &mut e, node, path.clone(), Some(name)).unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    let before = e.store.table_rows("ops").unwrap();
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    std::fs::write(root.join(&path), b"after").unwrap();
    let got = observe(&mut active, &mut e, node, path.clone(), Some(name)).unwrap();
    assert!(matches!(got, Taken::Paused(Code::NotUtf8)), "{got:?}");
    assert_eq!(before, e.store.table_rows("ops").unwrap());
    let pending = Displaced::read(&e, active.id, name).unwrap();
    assert!(matches!(
        pending
            .inspect(
                &fs,
                &mut e,
                active.id,
                &mut active.row,
                Some(FIRST + 700_000)
            )
            .unwrap(),
        publish::Inspection::Changed(_)
    ));
    assert_eq!(std::fs::read(root.join(&path)).unwrap(), b"after");
    assert_eq!(kept(&e, node, &[0xff, 2]).unwrap(), [0xff, 2]);
    active.answer_document(&mut e, node, Answer::Files).unwrap();
    assert_eq!(before, e.store.table_rows("ops").unwrap());
    assert!(matches!(
        observe(&mut active, &mut e, node, path.clone(), Some(name)).unwrap(),
        Taken::Edited
    ));
    let heads = e
        .reader()
        .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))
        .unwrap();
    assert_eq!(
        intake::text(e.reader(), node, &heads, BranchId::MAIN).unwrap(),
        "after"
    );
    let once = e.store.table_rows("ops").unwrap();
    assert!(matches!(
        observe(&mut active, &mut e, node, path, Some(name)).unwrap(),
        Taken::Recorded
    ));
    assert_eq!(once, e.store.table_rows("ops").unwrap());
}

#[test]
fn an_over_limit_text_is_kept_and_stays_paused_until_an_explicit_answer() {
    for (limits, reason) in [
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
        let (_dir, mut e, _) = fixture();
        let fs = files();
        let root = fs.location().unwrap();
        let (mut active, node) = start(&fs, &mut e);
        save(&mut active, &mut e, node, b"a\nb\n").unwrap();
        let draft = b"a\r\nb\r\n";
        std::fs::write(root.join(P), draft).unwrap();
        let before = e.store.table_rows("ops").unwrap();
        let source = Saved {
            looked: None,
            node,
            old: None,
            path: P.into(),
            seen: fs.stat(Path::new(P)).unwrap(),
            quiet: Duration::from_secs(3),
        };
        let got = active.observe(&mut e, &root, &source, limits).unwrap();
        assert!(matches!(got,Taken::Paused(code) if code==reason), "{got:?}");
        assert_eq!(kept(&e, node, draft).unwrap(), draft);
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        assert!(
            matches!(observe(&mut active,&mut e,node,P.into(),None).unwrap(),Taken::Paused(code) if code==reason)
        );
        assert!(publish(&mut active, &mut e, node).is_err());
        assert_eq!(e.store.table_rows("ops").unwrap(), before);
        assert_eq!(std::fs::read(root.join(P)).unwrap(), draft);
        active
            .answer_document(&mut e, node, Answer::Notebook)
            .unwrap();
        let resumed = active.observe(&mut e, &root, &source, limits).unwrap();
        assert!(matches!(resumed, Taken::Recorded), "{resumed:?}");
        publish(&mut active, &mut e, node).unwrap();
        assert_eq!(std::fs::read(root.join(P)).unwrap(), b"a\nb\n");
        assert_eq!(kept(&e, node, draft).unwrap(), draft);
        assert_eq!(e.store.table_rows("ops").unwrap(), before);
        assert!(document(&e, active.id, node).pause.is_none());
    }
}

#[test]
fn a_kept_old_pause_outlasts_a_missing_public_file() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let root = fs.location().unwrap();
    let (mut active, node) = start(&fs, &mut e);
    save(&mut active, &mut e, node, &[0xff, 1]).unwrap();
    active
        .answer_document(&mut e, node, Answer::Notebook)
        .unwrap();
    observe(&mut active, &mut e, node, P.into(), None).unwrap();
    publish(&mut active, &mut e, node).unwrap();
    let name = publish::Inventory::load(&fs, &e, active.id)
        .unwrap()
        .old(node)[0];
    let item = Displaced::read(&e, active.id, name).unwrap();
    std::fs::write(root.join(item.path()), [0xff, 2]).unwrap();
    observe(&mut active, &mut e, node, item.path(), Some(name)).unwrap();
    Displaced::read(&e, active.id, name)
        .unwrap()
        .retire(&mut active, &mut e, Some(FIRST + 600_000))
        .unwrap();
    assert!(!root.join(item.path()).exists());
    let before = e.store.table_rows("ops").unwrap();
    std::fs::remove_file(root.join(P)).unwrap();
    for at in [FIRST + 601_000, FIRST + 612_000] {
        active
            .scan_names(
                &mut e,
                &root,
                super::super::scan::Options {
                    now: Some(at),
                    full: true,
                    again: &Default::default(),
                    limit: 1000,
                },
            )
            .unwrap();
    }
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
    assert!(document(&e, active.id, node).pause.unwrap().old);
    assert_eq!(kept(&e, node, &[0xff, 2]).unwrap(), [0xff, 2]);
    active.answer_document(&mut e, node, Answer::Files).unwrap();
    assert!(document(&e, active.id, node).pause.is_none());
    assert_eq!(e.store.table_rows("ops").unwrap(), before);
}

#[test]
fn a_new_version_does_not_replace_an_observation_queued_on_an_earlier_record() {
    let (_dir, mut e, _) = fixture();
    let fs = files();
    let (mut active, node) = start(&fs, &mut e);
    let p = fs.location().unwrap().join(P);
    std::fs::write(&p, [0xff, 10]).unwrap();
    let source = Saved {
        looked: None,
        node,
        old: None,
        path: P.into(),
        seen: fs.stat(Path::new(P)).unwrap(),
        quiet: Duration::from_secs(3),
    };
    let observed = Observed::load(&active, &e, &source).unwrap();
    let late = Copy::new(vec![0xff, 10], u64::MAX);
    assert!(matches!(
        save(&mut active, &mut e, node, &[0xff, 20]).unwrap(),
        Taken::Paused(Code::NotUtf8)
    ));
    let previous = document(&e, active.id, node);
    assert!(matches!(
        observed.pause(&mut e, Code::NotUtf8, Some(late)),
        Err(Error::Stale)
    ));
    assert_eq!(document(&e, active.id, node), previous);
    assert_eq!(count(&e), 1);
    assert_eq!(kept(&e, node, &[0xff, 20]).unwrap(), [0xff, 20]);
    assert!(kept(&e, node, &[0xff, 10]).is_none());
}

mod answers;
