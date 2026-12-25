use super::harness::{frame, node};
use super::support::World;
use super::*;
use deve_ledger::store::{
    ChangeSink, CommitInfo, DeliverySliceLimits, StoreError, ViewUpdateFault,
    with_view_update_fault,
};
use deve_model::{BranchId, Frontier, OpId, Target};
use proptest::prelude::*;

struct Ignore;
impl ChangeSink for Ignore {
    fn insert(&mut self, _: u32, _: OpId, _: u32, _: u32) {}
    fn delete(&mut self, _: u32, _: u32) {}
}

fn admit_fixture(store: &mut Store, world: &World) -> CommitInfo {
    let frames = ["g1", "c0", "t0"].map(|name| frame(world.get(name)));
    store
        .deliver_product_slice(
            &frames.each_ref().map(Vec::as_slice),
            DeliverySliceLimits {
                time: std::time::Duration::MAX,
                ..DeliverySliceLimits::default()
            },
            CLOCK,
        )
        .unwrap()
        .commit
        .unwrap()
}

#[test]
fn command_view_update_errors_keep_class_and_leave_the_stop_to_the_caller() {
    for text in [false, true] {
        for fault in [
            ViewUpdateFault::Io,
            ViewUpdateFault::Corrupt,
            ViewUpdateFault::RedbCorrupt,
        ] {
            let world = World::build();
            let (_db, mut store) = Database::create();
            let reader = store.reader();
            let ordinary_read =
                reader.at_cut::<()>(|_| Err(std::io::Error::other("ordinary read").into()));
            assert!(matches!(ordinary_read, Err(StoreError::Io(_))));
            assert!(!reader.initialized().unwrap());
            let mut doc = reader
                .text_view(node(&world, "c0"), &Frontier::default(), BranchId::MAIN)
                .unwrap()
                .unwrap()
                .0;
            let mut tree = reader
                .tree_view(&Frontier::default(), BranchId::MAIN)
                .unwrap()
                .unwrap()
                .0;
            let commit = admit_fixture(&mut store, &world);
            let failure = with_view_update_fault(1, fault, || {
                if text {
                    reader.update_text(&mut doc, &commit, &mut Ignore)
                } else {
                    reader.update_tree(&mut tree, &commit)
                }
            });
            match fault {
                ViewUpdateFault::Io => assert!(
                    matches!(failure, Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::Other && e.to_string() == "view update test fault")
                ),
                ViewUpdateFault::Corrupt => assert!(matches!(
                    failure,
                    Err(StoreError::StoreCorrupt("view update test fault"))
                )),
                ViewUpdateFault::RedbCorrupt => {
                    assert!(matches!(failure, Err(StoreError::Redb(_))))
                }
            }
            // As any read: corruption stops the store, another error does
            // not. A caller acting for a durable commit stops it itself.
            let corrupt = !matches!(fault, ViewUpdateFault::Io);
            assert_eq!(
                matches!(reader.initialized(), Err(StoreError::StoreStopped)),
                corrupt,
                "{fault:?}, text {text}"
            );
            if !corrupt {
                assert!(reader.initialized().unwrap());
                reader.stop_after_commit_error(&StoreError::StoreStopped);
            }
            assert!(matches!(
                store.deliver(&[], CLOCK),
                Err(StoreError::StoreStopped)
            ));
        }
    }
}

#[test]
fn command_view_update_fault_counts_entries_once_and_is_scoped() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let reader = store.reader();
    let empty = || {
        reader
            .tree_view(&Frontier::default(), BranchId::MAIN)
            .unwrap()
            .unwrap()
            .0
    };
    let (mut a, mut b, mut c) = (empty(), empty(), empty());
    let commit = admit_fixture(&mut store, &world);
    with_view_update_fault(2, ViewUpdateFault::Corrupt, || {
        assert!(reader.update_tree(&mut a, &commit).unwrap());
        assert!(reader.initialized().unwrap());
    });
    with_view_update_fault(2, ViewUpdateFault::Io, || {
        assert!(reader.update_tree(&mut b, &commit).unwrap());
        assert_eq!(a.nodes(), b.nodes());
        assert!(matches!(
            reader.update_tree(&mut c, &commit),
            Err(StoreError::Io(_))
        ));
        assert!(c.nodes().is_empty());
    });
}

#[test]
fn command_tree_update_reports_no_partial_commit() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let reader = store.reader();
    let empty = || {
        reader
            .tree_view(&Frontier::root(), BranchId::MAIN)
            .unwrap()
            .unwrap()
            .0
    };
    let frames = ["g1", "c0", "m1", "m2"].map(|name| frame(world.get(name)));
    let mut commit = store
        .deliver_product_slice(
            &frames.each_ref().map(Vec::as_slice),
            DeliverySliceLimits {
                time: std::time::Duration::MAX,
                ..Default::default()
            },
            CLOCK,
        )
        .unwrap()
        .commit
        .unwrap();
    assert_eq!(commit.admissions.len(), 4);
    let mut view = empty();
    let charge = view.charge();
    commit.fingerprint[0] ^= 1;
    assert_eq!(
        reader.update_tree_reporting(&mut view, &commit).unwrap(),
        None
    );
    assert_eq!((view.test_replayed_entries(), view.charge()), (0, charge));
    commit.fingerprint[0] ^= 1;
    let old = reader
        .update_tree_reporting(&mut view, &commit)
        .unwrap()
        .unwrap();
    let ids = ["c0", "m1"].map(|name| node(&world, name));
    assert_eq!(old, ids.map(|id| (id, None)).into());
    assert_eq!(view.node(ids[1]).unwrap().name, "b.md");
    let (cold, _) = reader
        .tree_view(&[world.id("m2")].into(), BranchId::MAIN)
        .unwrap()
        .unwrap();
    assert_eq!((view.nodes(), view.charge()), (cold.nodes(), cold.charge()));

    // The first two placements succeeded before the third row went missing.
    // No partial list is returned. Discard the view and the stopped handle.
    let mut failed = empty();
    store
        .test_edit_raw_row("ops", &world.id("m2").0, None)
        .unwrap();
    assert!(matches!(
        reader.update_tree_reporting(&mut failed, &commit),
        Err(StoreError::StoreCorrupt("view update op"))
    ));
    assert_eq!(failed.test_replayed_entries(), 2);
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20))]
    #[test]
    fn command_view_charge_matches_judging_lru(order in prop::collection::vec(0usize..9, 0..20)) {
        let world = World::build();
        let names = ["g1", "c0", "t0", "tX", "g2", "e1", "g7", "m1", "m2"];
        let (_db, mut store) = Database::with(Options {
            replica_budget: u64::MAX,
            ..Options::default()
        });
        let reader = store.reader();
        let doc = node(&world, "c0");
        let mut warm_text = reader.text_view(doc, &Frontier::default(), BranchId::MAIN).unwrap().unwrap().0;
        let mut warm_tree = reader.tree_view(&Frontier::default(), BranchId::MAIN).unwrap().unwrap().0;
        for index in order.into_iter().chain(0..names.len()) {
            let raw = frame(world.get(names[index]));
            let delivery = store.deliver_product_slice(&[&raw], DeliverySliceLimits::default(), CLOCK).unwrap();
            if let Some(commit) = delivery.commit {
                prop_assert!(reader.update_text(&mut warm_text, &commit, &mut Ignore).unwrap());
                prop_assert!(reader.update_tree(&mut warm_tree, &commit).unwrap());
            }
            reader.at_cut(|cut| {
                let text = cut.text_view(doc, &cut.heads(Target::Doc(doc), BranchId::MAIN)?, BranchId::MAIN)?.unwrap().0;
                let tree = cut.tree_view(&cut.heads(Target::Tree, BranchId::MAIN)?, BranchId::MAIN)?.unwrap().0;
                assert_eq!(warm_text.charge(), text.charge());
                assert_eq!(warm_tree.charge(), tree.charge());
                for (hot_doc, charge) in store.test_hot() {
                    assert_eq!(hot_doc, doc);
                    // One history in one order: the same heap. A view names
                    // its document and branch (48 B), a judging replica
                    // keeps its totals (24 B).
                    assert_eq!(text.charge(), Some(charge + 24));
                }
                Ok(())
            }).unwrap();
        }
        prop_assert_eq!(store.test_hot().len(), 1);
    }
}
