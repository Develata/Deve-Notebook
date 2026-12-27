use super::*;
use crate::support::{World, key as signer, repo};
use deve_ledger::{
    Descriptor, Response, encode_frame,
    store::{DeliveryBudget, Options, Store},
};
use tempfile::TempDir;

pub(super) fn create(options: Options<'_>) -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::create(
        dir.path(),
        &Descriptor {
            root_key: signer("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        options,
        &|| Some(1),
    )
    .unwrap();
    (dir, store)
}

pub(super) fn put(store: &mut Store, w: &World, names: &[&str]) {
    let frames = names
        .iter()
        .map(|name| {
            let s = w.get(name);
            encode_frame(&s.body, &s.signature)
        })
        .collect::<Vec<_>>();
    let responses = store
        .deliver_batch(
            &frames.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            &|| Some(1),
        )
        .unwrap();
    assert!(
        responses
            .iter()
            .all(|r| matches!(r, Response::New(_) | Response::Duplicate(_))),
        "{responses:?}"
    );
}

pub(super) fn capture(store: &Store, slots: usize) -> Cut {
    Cut::capture(
        &store.reader(),
        Limits {
            slots,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn append_between_heads_and_position() {
    let w = World::build();
    let (_dir, mut s) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    let (_other, r) = create(Default::default());
    put(&mut s, &w, &["g1", "c0"]);
    let reader = s.reader();
    let cut = std::thread::scope(|scope| {
        let (ready, paused) = std::sync::mpsc::sync_channel(0);
        let (resume, wait) = std::sync::mpsc::sync_channel(0);
        let worker = scope.spawn(|| {
            Cut::capture_with(
                &reader,
                Limits {
                    slots: 1,
                    ..Default::default()
                },
                move || {
                    ready.send(()).unwrap();
                    wait.recv().unwrap();
                },
            )
        });
        paused.recv().unwrap();
        put(&mut s, &w, &["tX", "t0"]);
        resume.send(()).unwrap();
        worker.join().unwrap().unwrap()
    });
    assert!(cut.contains(w.id("c0")).unwrap());
    assert!(!cut.contains(w.id("t0")).unwrap());
    assert_eq!(cut.position.number, 1);
    put(&mut s, &w, &["n2"]);
    let after_two = reader.at_cut(|v| v.delivery_position()).unwrap();
    let only = cut
        .suffix(
            &reader,
            reader
                .delivery_commit(cut.position)
                .unwrap()
                .unwrap()
                .unwrap()
                .position(),
            &r.reader(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(only.position, after_two);
    assert!(only.slots.is_empty());
    assert_eq!(only.skipped, BTreeSet::from([2]));
    put(&mut s, &w, &["g7"]);
    let follow = |at| cut.suffix(&reader, at, &r.reader()).unwrap().unwrap();
    let first = follow(cut.position);
    assert_eq!(
        first.slots.iter().map(|s| s.id).collect::<Vec<_>>(),
        [w.id("t0"), w.id("tX")]
    );
    let second = follow(first.position);
    assert_eq!(second.skipped, BTreeSet::from([2]));
    assert_eq!(second.slots[0].id, w.id("g7"));
    assert!(
        cut.suffix(&reader, second.position, &r.reader())
            .unwrap()
            .is_none()
    );
    let mut bad = second.position;
    bad.fingerprint[0] ^= 1;
    let reset = |p| {
        assert!(matches!(
            cut.suffix(&reader, p, &r.reader()),
            Err(Error::Reset)
        ))
    };
    reset(bad);
    bad.number += 1;
    reset(bad);
    bad.generation[0] ^= 1;
    reset(bad);
    assert!(matches!(
        cut.suffix(&r.reader(), cut.position, &reader),
        Err(Error::Reset)
    ));
    assert!(matches!(
        Cut::capture(
            &reader,
            Limits {
                scratch: 1,
                ..Default::default()
            }
        ),
        Err(Error::Limit)
    ));
}

#[test]
fn eviction_and_store_failure_are_not_absence() {
    let w = World::build();
    let (_dir, mut s) = create(Options {
        delivery: DeliveryBudget {
            row_bytes: 1,
            ..Default::default()
        },
        ..Default::default()
    });
    let cut = capture(&s, 2);
    put(&mut s, &w, &["g1"]);
    let reader = s.reader();
    assert!(matches!(
        cut.suffix(&reader, cut.position, &reader),
        Err(Error::Reset)
    ));
    let at = capture(&s, 2);
    assert!(at.suffix(&reader, at.position, &reader).unwrap().is_none());
    s.test_remove_log(Target::Repository, 0).unwrap();
    assert!(matches!(
        Cut::capture(&reader, Default::default()),
        Err(Error::Store(StoreError::StoreCorrupt(_)))
    ));
    assert!(matches!(
        at.contains(w.id("g1")),
        Err(Error::Store(StoreError::StoreStopped))
    ));
}

mod exchange;

#[test]
fn unequal_page_profiles_cannot_start() {
    let (_da, a) = create(Default::default());
    let (_db, b) = create(Default::default());
    assert!(matches!(
        capture(&a, 2).plan(&capture(&b, 1)),
        Err(Error::Invalid)
    ));
}
