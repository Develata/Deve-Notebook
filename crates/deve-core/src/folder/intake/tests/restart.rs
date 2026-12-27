use super::*;
use crate::folder::publish::restart;
use deve_ledger::store::folder::Strategy;

// Leave the final job unsubmitted. The real swap is visible and the
// ledger can still name both the previous and the staged text.
struct LoseClose<'a>(&'a mut Engine, usize);

impl Writer for LoseClose<'_> {
    fn reader(&self) -> &store::Reader {
        self.0.reader()
    }
    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> store::Result<T> + Send + 'static,
    ) -> store::Result<T> {
        self.1 += 1;
        if self.1 == 2 {
            return Err(store::StoreError::StoreStopped);
        }
        work(self.0)
    }
}

fn interrupted(active: &mut Bound<'_, Faults>, e: &mut Engine, w: &World) {
    let at = Place {
        parent: NodeId::ROOT,
        name: PATH.into(),
    };
    let heads = heads(e, w);
    let latest = main(e, w);
    let mut batch = active.batch(e, &active.fs.location().unwrap()).unwrap();
    batch
        .stage(
            e,
            publish::Target {
                node: doc(w),
                path: PATH.into(),
                to: Destination {
                    at: at.clone(),
                    chosen_for: at,
                },
                missing: false,
            },
            heads,
            &latest,
            Some(TIME + 120_000),
        )
        .unwrap();
    let mut lose = LoseClose(e, 0);
    assert!(matches!(
        batch.publish(&mut lose, || Some(TIME + 120_000)),
        Err(Error::Store(store::StoreError::StoreStopped))
    ));
    assert_eq!(lose.1, 2);
}

fn settle<'a>(fs: &'a Faults, e: &mut Engine, w: &World) -> Bound<'a, Faults> {
    let active = Bound::start(fs, e, |_| {}).unwrap();
    let snap = Snapshot::read(e, active.id, doc(w)).unwrap();
    let path = Path::new(PATH);
    restart::settle(fs, path, snap.open.as_ref().unwrap()).unwrap();
    let change = restart::end_open(fs, snap, Some(path), Some(TIME + 140_000)).unwrap();
    state::commit(e, active.id, &active.row, vec![change]).unwrap();
    restart::tidy(&active, e).unwrap();
    active
}

#[test]
fn a_return_before_close_counts_as_the_previous_record_not_an_undo() {
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        for newer in [false, true] {
            let (store, mut e, w) = fixture();
            let fs = files();
            let mut active = start(&mut e, &w, &fs, "paper");
            let mut row = active.row.clone();
            row.strategy = way;
            active.set(&mut e, row).unwrap();
            append(&mut e, &w, 870, " / edit");
            let staged = heads(&e, &w);
            interrupted(&mut active, &mut e, &w);
            drop(active);
            if newer {
                append(&mut e, &w, 871, " / next");
            }
            let before = e.store.table_rows("ops").unwrap();
            let draft = write_file(&fs, &w, "paper", 3);
            let mut active = settle(&fs, &mut e, &w);
            let got = active
                .take_save(&mut e, store.path(), &draft, Limits::default())
                .unwrap();
            assert!(
                matches!(got, Taken::Recorded),
                "{way:?}, newer {newer}: {got:?}"
            );
            let record = public(&e, &w, active.id);
            assert_eq!(record.history.visits.last().unwrap().version.heads, staged);
            assert_eq!(record.observed, Fingerprint::of(b"paper"));
            assert_eq!(record.read, Some(publish::attributes(draft.seen)));
            publish_tip(&mut active, &mut e, &w, TIME + 210_000);
            assert_eq!(
                std::fs::read(fs.location().unwrap().join(PATH)).unwrap(),
                main(&e, &w).as_bytes()
            );
            assert_eq!(e.store.table_rows("ops").unwrap(), before);
        }
    }
}

#[test]
fn a_later_save_between_swap_and_restart_is_judged_once() {
    for (value, known) in [("paper / edit", true), ("new words / edit", false)] {
        let (store, mut e, w) = fixture();
        let fs = files();
        let mut active = start(&mut e, &w, &fs, "paper");
        append(&mut e, &w, 870, " / edit");
        interrupted(&mut active, &mut e, &w);
        drop(active);
        let draft = write_file(&fs, &w, value, 3);
        let mut active = settle(&fs, &mut e, &w);
        let got = active
            .take_save(&mut e, store.path(), &draft, Limits::default())
            .unwrap();
        if known {
            assert!(matches!(got, Taken::Recorded), "{got:?}");
            assert_eq!(main(&e, &w), "paper / edit");
        } else {
            assert!(matches!(got, Taken::Edited), "{got:?}");
            assert_eq!(main(&e, &w), "new words / edit");
        }
        let before = e.store.table_rows("ops").unwrap();
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        assert!(matches!(
            active
                .take_save(&mut e, store.path(), &draft, Limits::default())
                .unwrap(),
            Taken::Recorded
        ));
        assert_eq!(e.store.table_rows("ops").unwrap(), before);
    }
}

#[test]
fn intake_must_not_certify_a_young_timestamp_for_a_later_scan() {
    let (store, mut e, w) = fixture();
    let fs = files();
    let mut active = start(&mut e, &w, &fs, "one");
    let mut saved = write_file(&fs, &w, "two", 60);
    saved.looked = Some(TIME);
    assert!(matches!(
        active
            .take_save(&mut e, store.path(), &saved, Limits::default())
            .unwrap(),
        Taken::Edited
    ));
    assert_eq!(main(&e, &w), "two");
    assert!(public(&e, &w, active.id).read.is_none());
}
