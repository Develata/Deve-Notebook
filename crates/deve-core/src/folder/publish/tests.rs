use super::restart::{end_open, settle, tidy};
use super::*;
use crate::Engine;
use crate::folder::{
    files::faults::{Bytes, Faults, Power},
    jobs,
    tests::fixture,
};
use deve_ledger::store::{self, folder::Place};
use deve_model::{NodeId, OpId};
use std::panic::{AssertUnwindSafe, catch_unwind};

const P: &str = "notes.md";
const BEFORE: &str = "my original words\n";
const AFTER: &str = "\u{feff}my new text\0\t\r\n\r\n\r\u{85}\u{2028}\u{2029}e\u{301}";
const LATER: u64 = 3_000_000;
const NOW: u64 = 2_000_000;

fn node() -> NodeId {
    NodeId::from_u64(20)
}
fn heads(n: u64) -> Frontier {
    Frontier::from([OpId::from_u64(n)])
}

fn target() -> Target {
    let at = Place {
        parent: NodeId::ROOT,
        name: P.to_owned(),
    };
    Target {
        node: node(),
        path: P.into(),
        to: Destination {
            at: at.clone(),
            chosen_for: at,
        },
        missing: false,
    }
}

fn files() -> Faults {
    let mut fs = Faults::new();
    fs.cannot_ask = true;
    fs
}

fn attach<'a>(fs: &'a Faults, writer: &mut Engine, way: Strategy) -> Bound<'a, Faults> {
    let mut active = Bound::attach(fs, writer, |_| {}).unwrap();
    let mut row = active.row.clone();
    row.strategy = way;
    active.set(writer, row).unwrap();
    active
}

fn initial<'a>(fs: &'a Faults, writer: &mut Engine, way: Strategy) -> Bound<'a, Faults> {
    let mut active = attach(fs, writer, way);
    let time = Time {
        seconds: 9_000,
        nanos: 38_999_100,
    };
    fs.create(Path::new(P), BEFORE.as_bytes(), 0o640, Some(time))
        .unwrap();
    let mut batch = active.batch(writer, &fs.location().unwrap()).unwrap();
    batch
        .stage(writer, target(), heads(1), BEFORE, Some(1_000))
        .unwrap();
    assert!(batch.publish(writer, || Some(1_000)).unwrap().is_empty());
    active
}

fn stage<'a>(active: &'a mut Bound<'_, Faults>, writer: &mut impl Writer) -> Batch<'a, Faults> {
    let root = active.fs.location().unwrap();
    let mut batch = active.batch(writer, &root).unwrap();
    batch
        .stage(writer, target(), heads(2), AFTER, Some(NOW))
        .unwrap();
    batch
}

fn opened(active: &mut Bound<'_, Faults>, writer: &mut impl Writer) -> Staged {
    let mut batch = stage(active, writer);
    batch.open(writer).unwrap();
    batch.work.pop().unwrap()
}

fn old<F: Files>(active: &Bound<'_, F>, writer: &impl Writer) -> Vec<Displaced> {
    let mut result = vec![];
    writer
        .reader()
        .folder(|rows| {
            rows.visit::<Old>(&active.id, |(_, name), row| {
                result.push(Displaced { name, row });
                Ok(true)
            })
        })
        .unwrap();
    result
}

fn snapshot<F: Files>(active: &Bound<'_, F>, writer: &impl Writer) -> Snapshot {
    Snapshot::read(writer, active.id, node()).unwrap()
}

fn recover(active: &Bound<'_, Faults>, writer: &mut impl Writer) -> Result<()> {
    let before = snapshot(active, writer);
    if let Some(open) = &before.open {
        let p = Path::new(P);
        settle(active.fs, p, open)?;
        let paired = stat(active.fs, p)?.map(|_| p);
        let change = end_open(active.fs, before, paired, Some(NOW))?;
        state::commit(writer, active.id, &active.row, vec![change])?;
    }
    tidy(active, writer)
}

fn text(fs: &impl Files, path: &Path) -> String {
    String::from_utf8(fs.read(path, 1024).unwrap().1).unwrap()
}

#[test]
fn exact_bytes_and_later_mtime_then_no_second_write() {
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let (_dir, mut writer, _) = fixture();
        let fs = files();
        let mut active = initial(&fs, &mut writer, way);
        let p = Path::new(P);
        let before = fs.stat(p).unwrap();
        let batch = stage(&mut active, &mut writer);
        assert!(batch.publish(&mut writer, || Some(NOW)).unwrap().is_empty());
        let after = fs.stat(p).unwrap();
        assert_eq!(text(&fs, p), AFTER);
        assert_eq!(after.mode, before.mode);
        assert!(after.mtime.seconds >= before.mtime.seconds + 2);
        let displaced = old(&active, &writer).pop().unwrap();
        assert_eq!(text(&fs, &displaced.path()), BEFORE);
        assert_eq!(
            displaced.row.history.visits.last().unwrap().version.heads,
            heads(1)
        );
        assert_eq!(
            displaced
                .retire(&mut active, &mut writer, Some(NOW + WAIT - 1))
                .unwrap(),
            Inspection::Waiting { timed: true }
        );
        assert!(matches!(
            displaced
                .retire(&mut active, &mut writer, Some(NOW + WAIT))
                .unwrap(),
            Inspection::Retire(Some(_))
        ));
        assert!(old(&active, &writer).is_empty());
        let mut equal = active.batch(&mut writer, &fs.location().unwrap()).unwrap();
        equal
            .stage(&mut writer, target(), heads(3), AFTER, Some(LATER))
            .unwrap();
        assert!(
            equal
                .publish(&mut writer, || Some(LATER))
                .unwrap()
                .is_empty()
        );
        assert_eq!(after, fs.stat(p).unwrap());
        let doc = snapshot(&active, &writer).record.unwrap().doc.unwrap();
        assert_eq!(doc.observed, Fingerprint::of(AFTER.as_bytes()));
        assert_eq!(doc.history.visits.last().unwrap().version.heads, heads(3));
    }
}

// Fold the local transaction calls into exactly the same schedule as
// Files. A failure after commit has to be resolved by reading the store.
struct Scheduled<'a> {
    engine: &'a mut Engine,
    fs: &'a Faults,
}

impl Writer for Scheduled<'_> {
    fn reader(&self) -> &store::Reader {
        self.engine.reader()
    }
    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> store::Result<T> + Send + 'static,
    ) -> store::Result<T> {
        self.fs
            .call("tx", Path::new(""), || Ok(work(self.engine)))
            .map_err(|_| store::StoreError::StoreStopped)?
    }
}

fn try_once(
    active: &mut Bound<'_, Faults>,
    writer: &mut impl Writer,
    fail: Option<(Failure, usize)>,
) -> Result<()> {
    let fs = active.fs;
    let mut batch = active.batch(writer, &fs.location()?)?;
    fs.calls.borrow_mut().clear();
    if let Some((failure, i)) = fail {
        match failure {
            Failure::Before => fs.fail.set(Some(i)),
            Failure::After => fs.fail_after.set(Some(i)),
            _ => fs.stop.set(Some(i)),
        }
    }
    batch.stage(writer, target(), heads(2), AFTER, Some(NOW))?;
    if let Some((_, error)) = batch.publish(writer, || Some(NOW))?.pop() {
        return Err(error);
    }
    for file in old(active, writer) {
        file.retire(active, writer, Some(LATER))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum Failure {
    Before,
    After,
    Kill,
    Power(Power),
}

// Only the quiet suffix can advance the clock and try again. Never
// retry inside the numbered fault schedule or accept a changed file.
fn finish_old(active: &mut Bound<'_, Faults>, writer: &mut Engine, now: u64) {
    'files: for file in old(active, writer) {
        let path = file.path();
        for pass in 0..3 {
            let result = file
                .retire(active, writer, Some(now + pass * 1_000))
                .unwrap();
            if matches!(result, Inspection::Retire(_)) {
                continue 'files;
            }
            // A busy question stops after verifying the bytes. A
            // writer can also appear at the final unlink itself.
            assert_eq!(result, Inspection::Waiting { timed: false }, "{path:?}");
            {
                let trace = active.fs.calls.borrow();
                let (op, last) = trace.last().unwrap();
                assert_eq!(last, &path);
                if active.row.can_ask {
                    assert!(matches!(*op, "fingerprint" | "remove idle"), "{trace:?}");
                } else {
                    assert_eq!(*op, "remove");
                }
            }
            assert_eq!(
                Displaced::read(writer, active.id, file.name).unwrap().row,
                file.row
            );
            let (seen, bytes) = active.fs.fingerprint(&path).unwrap();
            assert_eq!(seen.links, 1);
            assert!(file.row.expected == bytes || file.row.also == Some(bytes));
        }
        panic!("still busy after three scans: {path:?}");
    }
}

fn finish(active: &mut Bound<'_, Faults>, writer: &mut Engine) {
    recover(active, writer).unwrap();
    finish_old(active, writer, LATER);
    let p = Path::new(P);
    let fs = active.fs;
    let at = stat(fs, p).unwrap();
    if at.is_some() {
        assert!(matches!(text(fs, p).as_str(), BEFORE | AFTER));
    }
    let mut batch = active.batch(writer, &fs.location().unwrap()).unwrap();
    batch
        .stage(
            writer,
            Target {
                missing: at.is_none(),
                ..target()
            },
            heads(2),
            AFTER,
            Some(LATER),
        )
        .unwrap();
    assert!(batch.publish(writer, || Some(LATER)).unwrap().is_empty());
    finish_old(active, writer, LATER + WAIT);
    let saved = snapshot(active, writer);
    assert!(saved.open.is_none());
    let doc = saved.record.unwrap().doc.unwrap();
    assert_eq!(text(fs, p), AFTER);
    assert_eq!(doc.observed, Fingerprint::of(AFTER.as_bytes()));
    assert_eq!(doc.history.visits.last().unwrap().version.heads, heads(2));
    assert!(old(active, writer).is_empty());
    for dir in [NEW, OLD] {
        assert!(fs.list(Path::new(dir)).unwrap().is_empty(), "{dir}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn an_open_file_can_delay_the_last_unlink_after_recovery() {
    use crate::folder::files::Hold;

    let (_dir, mut writer, _) = fixture();
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let fs = Faults::new();
        let mut active = initial(&fs, &mut writer, way);
        assert!(
            stage(&mut active, &mut writer)
                .publish(&mut writer, || Some(NOW))
                .unwrap()
                .is_empty()
        );
        let saved = old(&active, &writer).pop().unwrap();
        let path = saved.path();
        let held = fs.disk.hold(&path, Hold::Descriptor).unwrap();

        // Trace the real calls through the refused question, then replay
        // them with the descriptor released on the very next call.
        fs.calls.borrow_mut().clear();
        recover(&active, &mut writer).unwrap();
        assert_eq!(
            saved.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
            Inspection::Waiting { timed: false }
        );
        let calls = fs.calls.take();
        assert!(
            calls
                .iter()
                .any(|(op, p)| *op == "remove idle" && p.starts_with(NEW))
        );
        assert!(
            !calls
                .iter()
                .any(|(op, p)| *op == "remove idle" && *p == path)
        );
        assert_eq!(fs.disk.read(&path, 1024).unwrap().1, BEFORE.as_bytes());
        assert_eq!(old(&active, &writer).pop().unwrap().row, saved.row);
        fs.before_call
            .replace(Some((calls.len() + 1, Box::new(move || drop(held)))));
        finish(&mut active, &mut writer);
        assert!(fs.before_call.borrow().is_none());
        jobs::detach(&mut writer).unwrap();
    }
}

#[test]
fn interruption_before_and_after_every_call_including_the_transactions() {
    let (_dir, mut writer, _) = fixture();
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let trace = {
            let fs = files();
            let mut active = initial(&fs, &mut writer, way);
            try_once(
                &mut active,
                &mut Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                },
                None,
            )
            .unwrap();
            jobs::detach(&mut writer).unwrap();
            fs.calls.take()
        };
        let calls: Vec<_> = trace.iter().map(|(call, _)| *call).collect();
        assert_eq!(calls.iter().filter(|&&c| c == "tx").count(), 3);
        assert!((22..60).contains(&calls.len()), "{calls:?}");
        for failure in [
            Failure::Before,
            Failure::After,
            Failure::Kill,
            Failure::Power(Power::default()),
            Failure::Power(Power {
                keep: 1,
                bytes: Bytes::Half,
            }),
            Failure::Power(Power {
                keep: 2,
                bytes: Bytes::All,
            }),
        ] {
            for i in 1..=calls.len() {
                let fs = files();
                let mut active = initial(&fs, &mut writer, way);
                let before = writer.store.table_rows("ops").unwrap();
                let mut scheduled = Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                };
                let ran = catch_unwind(AssertUnwindSafe(|| {
                    try_once(&mut active, &mut scheduled, Some((failure, i)))
                }));
                let killed = matches!(failure, Failure::Kill | Failure::Power(_));
                assert_eq!(ran.is_err(), killed, "{way:?}/{failure:?}/{i}: {calls:?}");
                if !killed {
                    assert!(ran.unwrap().is_err(), "{way:?}/{failure:?}/{i}: {calls:?}");
                }
                assert_eq!(fs.calls.borrow().len(), i, "{way:?}/{failure:?}/{i}");
                drop(active);
                fs.stop.set(None);
                fs.fail.set(None);
                fs.fail_after.set(None);
                if let Failure::Power(power) = failure {
                    fs.power(power);
                }
                let mut restarted = Bound::start(&fs, &mut writer, |_| {}).unwrap();
                finish(&mut restarted, &mut writer);
                assert_eq!(writer.store.table_rows("ops").unwrap(), before);
                let id = jobs::detach(&mut writer).unwrap();
                jobs::forget(&mut writer, &[], id, true, false).unwrap();
            }
        }
    }
}

fn write_public(fs: &Faults, p: &Path, bytes: &[u8]) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(fs.location().unwrap().join(p))
        .unwrap();
    std::io::Write::write_all(&mut file, bytes).unwrap();
    file.sync_all().unwrap();
    fs.disk.sync(p.parent().unwrap(), true).unwrap();
}

#[test]
fn outside_save_after_look_is_never_disposed_of_as_staged() {
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        for outside in ["an editor wrote", "", &AFTER[..9]] {
            for close in [false, true] {
                let (_dir, mut writer, _) = fixture();
                let fs = files();
                let mut active = initial(&fs, &mut writer, way);
                let work = opened(&mut active, &mut writer);
                write_public(&fs, Path::new(P), outside.as_bytes());
                let changed = work.install(&fs, way, Some(NOW)).unwrap();
                if close {
                    state::commit(&mut writer, active.id, &active.row, vec![changed]).unwrap();
                }
                drop(active);
                let mut active = Bound::start(&fs, &mut writer, |_| {}).unwrap();
                recover(&active, &mut writer).unwrap();
                assert_eq!(text(&fs, Path::new(P)), AFTER);
                let files = old(&active, &writer);
                assert_eq!(files.len(), 1);
                let file = &files[0];
                assert_eq!(file.row.expected, Fingerprint::of(BEFORE.as_bytes()));
                assert_eq!(
                    file.row.also,
                    (!close).then(|| Fingerprint::of(AFTER.as_bytes()))
                );
                assert!(matches!(
                    file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
                    Inspection::Changed(_)
                ));
                assert_eq!(text(&fs, &file.path()), outside);
                assert_eq!(file.row.history.visits[0].version.heads, heads(1));
            }
        }
    }
}

#[test]
fn in_the_gap_a_new_file_wins_the_exclusive_rename() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::TwoRenames);
    let work = opened(&mut active, &mut writer);
    let p = Path::new(P);
    let Some(Publish::Write {
        stage,
        old: Some(name),
        ..
    }) = work.snapshot.open
    else {
        panic!()
    };
    write_public(&fs, p, b"just before");
    fs.before_rename(p, |disk| {
        let p = Path::new(P);
        assert!(stat(disk, p).unwrap().is_none());
        disk.create(p, b"inside gap", 0o600, None).unwrap();
        disk.sync(p, false).unwrap();
        disk.sync(Path::new(""), true).unwrap();
    });
    assert!(matches!(work.install(&fs, Strategy::TwoRenames, Some(NOW)),
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists));
    recover(&active, &mut writer).unwrap();
    let doc = snapshot(&active, &writer).record.unwrap().doc.unwrap();
    assert_eq!(doc.history.visits.len(), 1, "S never reached P");
    assert_eq!(text(&fs, p), "inside gap");
    let previous = Displaced::read(&writer, active.id, name).unwrap();
    assert!(matches!(
        previous
            .retire(&mut active, &mut writer, Some(LATER))
            .unwrap(),
        Inspection::Changed(_)
    ));
    assert_eq!(text(&fs, &previous.path()), "just before");
    let staged = Displaced::read(&writer, active.id, stage).unwrap();
    assert!(matches!(
        staged
            .retire(&mut active, &mut writer, Some(LATER))
            .unwrap(),
        Inspection::Retire(Some(_))
    ));
}

#[test]
fn crash_after_swap_then_another_writer_replaces_the_public_name() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let work = opened(&mut active, &mut writer);
    work.install(&fs, Strategy::Exchange, Some(NOW)).unwrap();
    write_public(&fs, Path::new(P), b"one more save");
    recover(&active, &mut writer).unwrap();
    let doc = snapshot(&active, &writer).record.unwrap().doc.unwrap();
    assert_eq!(doc.history.visits.len(), 2);
    assert_eq!(doc.history.visits.last().unwrap().version.heads, heads(2));
    assert!(doc.read.is_none());
    assert_eq!(text(&fs, Path::new(P)), "one more save");
}

#[test]
fn crash_at_open_cannot_put_an_unseen_version_in_the_record() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let _opened = opened(&mut active, &mut writer);
    tidy(&active, &writer).unwrap();
    assert_eq!(fs.list(Path::new(NEW)).unwrap().len(), 1);
    fs.calls.borrow_mut().clear();
    fs.fail.set(Some(2));
    assert!(recover(&active, &mut writer).is_err());
    fs.fail.set(None);
    assert!(snapshot(&active, &writer).open.is_some());
    recover(&active, &mut writer).unwrap();
    let doc = snapshot(&active, &writer).record.unwrap().doc.unwrap();
    assert_eq!(doc.history.visits.len(), 1);
    assert_eq!(doc.history.visits[0].version.heads, heads(1));
    assert!(fs.list(Path::new(NEW)).unwrap().is_empty());
}

#[test]
fn publication_never_overwrites_a_stranger_or_an_unobserved_save() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = attach(&fs, &mut writer, Strategy::Exchange);
    let p = Path::new(P);
    write_public(&fs, p, b"foreign");
    let at = fs.location().unwrap();
    let mut first = active.batch(&mut writer, &at).unwrap();
    assert!(matches!(
        first.stage(&mut writer, target(), heads(1), BEFORE, Some(NOW)),
        Err(Error::Code(Code::PathBlocked))
    ));
    assert_eq!(text(&fs, p), "foreign");
    first
        .stage(&mut writer, target(), heads(1), "foreign", Some(NOW))
        .unwrap();
    first.publish(&mut writer, || Some(NOW)).unwrap();
    write_public(&fs, p, b"edited");
    let mut next = active.batch(&mut writer, &at).unwrap();
    assert!(matches!(
        next.stage(&mut writer, target(), heads(2), AFTER, Some(LATER)),
        Err(Error::Stale)
    ));
    assert_eq!(text(&fs, p), "edited");
    assert!(fs.list(Path::new(NEW)).unwrap().is_empty());
}

#[test]
fn the_last_link_and_a_late_write_both_matter() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let at = fs.location().unwrap();
    let other = at.join("beside");
    std::fs::hard_link(at.join(P), &other).unwrap();
    let mut first = active.batch(&mut writer, &at).unwrap();
    assert!(matches!(
        first.stage(&mut writer, target(), heads(2), AFTER, Some(NOW)),
        Err(Error::Code(Code::HardLinked))
    ));
    std::fs::remove_file(&other).unwrap();
    let mut row = active.row.clone();
    row.can_ask = true;
    active.set(&mut writer, row).unwrap();
    fs.opened.set(Some(true));
    let work = opened(&mut active, &mut writer);
    fs.before_rename(Path::new(P), |disk| {
        let root = disk.location().unwrap();
        std::fs::hard_link(root.join(P), root.join("beside")).unwrap();
    });
    let change = work.install(&fs, Strategy::Exchange, Some(NOW)).unwrap();
    let saved = private(OLD, change.displaced[0].0);
    state::commit(&mut writer, active.id, &active.row, vec![change]).unwrap();
    let file = old(&active, &writer).pop().unwrap();
    fs.opened.set(Some(false));
    assert!(matches!(
        file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
        Inspection::Waiting { .. }
    ));
    std::fs::remove_file(other).unwrap();
    fs.opened.set(Some(true));
    assert_eq!(
        file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
        Inspection::Waiting { timed: false }
    );
    let late = "L".repeat(BEFORE.len());
    write_public(&fs, &saved, late.as_bytes());
    fs.opened.set(Some(false));
    fs.calls.borrow_mut().clear();
    assert!(matches!(
        file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
        Inspection::Changed(_)
    ));
    assert_eq!(text(&fs, &saved), late);
    let calls = fs.calls.borrow();
    let locate = |name| calls.iter().position(|(what, _)| *what == name).unwrap();
    #[cfg(target_os = "linux")]
    {
        assert!(locate("stat") < locate("open"));
        assert!(locate("open") < locate("fingerprint"));
    }
    #[cfg(target_os = "macos")]
    {
        assert!(locate("stat") < locate("link"));
        assert!(locate("link") < locate("remove idle"));
        assert!(locate("remove idle") < locate("fingerprint"));
    }
}

#[test]
fn space_is_reserved_before_staging_and_unknown_names_are_never_reused() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::TwoRenames);
    let dir = fs.location().unwrap();
    let n1 = [10; 16];
    let n2 = [11; 16];
    let n3 = [12; 16];
    let n4 = [13; 16];
    let n5 = [14; 16];
    fs.create(&private(OLD, n1), b"", 0o600, None).unwrap();
    fs.create(&private(NEW, n2), b"unknown", 0o600, None)
        .unwrap();
    let id = active.id;
    jobs::local(&mut writer, move |_, _, changes, _, _| {
        changes.set((id, NodeId::from_u64(31)), &Publish::Remove(n3))?;
        Ok(deve_ledger::store::folder::Write::Rows(Ok(())))
    })
    .unwrap();
    let mut batch = active.batch(&mut writer, &dir).unwrap();
    batch.inventory.bytes = LIMIT;
    assert!(matches!(
        batch.stage(&mut writer, target(), heads(2), AFTER, Some(NOW)),
        Err(Error::Code(Code::OldFilesFull))
    ));
    batch.inventory.bytes = 0;
    fs.space.set(Some((true, LIMIT + AFTER.len() as u64 - 1)));
    assert!(matches!(
        batch.stage(&mut writer, target(), heads(2), AFTER, Some(NOW)),
        Err(Error::Code(Code::LowSpace))
    ));
    assert_eq!(fs.list(Path::new(NEW)).unwrap().len(), 1);
    fs.space.set(Some((true, LIMIT + AFTER.len() as u64)));
    fs.draws.replace(vec![n5, n4, n4, n3, n2, n1]);
    batch
        .stage(&mut writer, target(), heads(2), AFTER, Some(NOW))
        .unwrap();
    assert!(
        matches!(batch.work[0].snapshot.open, Some(Publish::Write{stage,old:Some(o),..}) if stage==n4 && o==n5)
    );
    assert!(batch.publish(&mut writer, || Some(NOW)).unwrap().is_empty());
    let files = old(&active, &writer);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, n5);
    assert_eq!(text(&fs, &private(OLD, n1)), "");
    assert_eq!(text(&fs, &private(NEW, n2)), "unknown");
    files[0]
        .retire(&mut active, &mut writer, Some(LATER))
        .unwrap();
    assert_eq!(text(&fs, &private(OLD, n1)), "");
}

#[test]
fn history_keeps_256_visits_and_the_earliest_witness() {
    let version = |n: u64| Version {
        heads: heads(n),
        text: Fingerprint::of(&n.to_be_bytes()),
    };
    let mut history = state::history(version(1), true);
    for n in 2..=260 {
        state::visit(&mut history, version(n), n % 2 == 1);
    }
    assert_eq!(history.witness.unwrap().version, version(1));
    assert_eq!(history.visits.len(), 256);
    assert_eq!(history.visits[0].version, version(5));
    assert_eq!(history.visits.last().unwrap().version, version(260));
}
mod more;
#[cfg(target_os = "macos")]
mod question;
mod retry;
