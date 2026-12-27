use super::*;

#[test]
fn compare_damage_is_a_store_error() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0", "t0"]);
    let ca = capture(&a, 2);
    let cb = capture(&b, 2);
    // The first nonhead probe hits the damaged record after directory answers.
    b.test_edit_raw_row("ops", &w.id("t0").0, Some(&[0]))
        .unwrap();
    assert!(matches!(
        ca.compare(&cb),
        Err(Error::Store(StoreError::StoreCorrupt("record version")))
    ));
    assert!(matches!(
        cb.contains(w.id("g1")),
        Err(Error::Store(StoreError::StoreStopped))
    ));
}

#[test]
fn requests_damage_is_a_store_error() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let ca = capture(&a, 4);
    let cb = capture(&b, 4);
    let plan = ca
        .ordered(&cb, ca.compare(&cb).unwrap(), None, |_| Some(true))
        .unwrap();
    put(&mut b, &w, &["g1", "c0"]);
    b.test_edit_raw_row("ops", &w.id("c0").0, Some(&[0]))
        .unwrap();
    assert!(matches!(
        plan.requests(0),
        Err(Error::Store(StoreError::StoreCorrupt("record version")))
    ));
}

#[test]
fn frozen_answers_survive_receiver_appends() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0"]);
    let ca = capture(&a, 2);
    let cb = capture(&b, 2);
    put(&mut b, &w, &["t0", "tX"]);
    let result = ca.compare(&cb).unwrap();
    assert_eq!(result.residual, [(2, w.id("t0")), (3, w.id("tX"))]);
    assert_eq!(result.probes, 1);
}

#[test]
fn two_changed_targets_both_contribute_probes() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    for store in [&mut a, &mut b] {
        put(store, &w, &["g1", "c0", "t0", "tX"]);
    }
    put(&mut a, &w, &["AN3"]);
    let mut child = w.get("tX").op.clone();
    child.parents = [w.id("tX")].into();
    child.intent = IntentId::from_u64(999);
    assert_eq!(
        a.deliver(&wire(&child).1, &|| None).unwrap(),
        Response::New(State::Admitted)
    );
    // With one slot, both the directory and the probe round span pages.
    let ca = capture(&a, 1);
    let cb = capture(&b, 1);
    let snapshots = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = snapshots.clone();
    let result = store::with_point_observer(
        move |point, n| {
            if point == store::Point::ReaderSnapshot {
                count.set(n);
            }
        },
        || ca.compare(&cb).unwrap(),
    );
    // Directory, expansion, answers, residual.
    assert_eq!(snapshots.get(), 4);
    assert_eq!(result.probes, 2);
    assert_eq!(
        result.common,
        Frontier::from([w.id("g1"), w.id("c0"), w.id("t0")])
    );
}

#[test]
fn repository_parents_remove_heads() {
    let w = World::build();
    let (_dir, mut a) = create(Default::default());
    put(&mut a, &w, &["g1", "g2"]);
    let mut anchor = w.get("AN3").op.clone();
    anchor.parents = [w.id("g2")].into();
    let (id, frame) = wire(&anchor);
    assert_eq!(
        a.deliver(&frame, &|| None).unwrap(),
        Response::New(State::Admitted)
    );
    assert_eq!(capture(&a, 2).heads, Frontier::from([id]));
}

#[test]
fn refused_copy_stops_even_a_recorded_slot() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1"]);
    let ca = capture(&a, 2);
    let cb = capture(&b, 2);
    let plan = ca.plan(&cb).unwrap();
    put(&mut b, &w, &["g1"]);
    let result = plan.exchange(
        |_| {
            Ok(vec![Response::CopyRefused(
                deve_ledger::Error::BadSignature,
            )])
        },
        |_| true,
    );
    assert!(matches!(result, Err(Error::Invalid)));
}

#[test]
fn row_fingerprint_covers_the_next_admissions() {
    let w = World::build();
    let (_dir, mut a) = create(Default::default());
    let before = capture(&a, 2);
    put(&mut a, &w, &["g1"]);
    // S1 full row with a wrong fingerprint, no timestamp and no touched branch.
    let mut row = vec![1, 1];
    row.extend([0; 33]);
    row.extend(1u32.to_be_bytes());
    row.extend(w.id("g1").0);
    row.extend(0u32.to_be_bytes());
    a.test_edit_raw_row("delivery", &1u64.to_be_bytes(), Some(&row))
        .unwrap();
    let reader = a.reader();
    assert!(matches!(
        suffix::read(&reader, before.position, &reader, before.limits),
        Err(Error::Reset)
    ));
}
