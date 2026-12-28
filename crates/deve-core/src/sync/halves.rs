use super::scratch::tests::Memory;
use super::tests::{create, put};
use super::*;
use crate::support::World;
use deve_ledger::store::{Options, Store};
use deve_model::wire::sync::Body;

fn freeze(s: &Store, pool: &Scratch) -> Arc<Frozen> {
    Arc::new(Frozen::capture(&s.reader(), pool, &false.into()).unwrap())
}

fn compare(a: Arc<Frozen>, b: Arc<Frozen>, slots: usize) -> (Source, Body, Receiver) {
    let (mut rx, diff) = Receiver::start(b.clone(), &a.cut()).unwrap();
    let (mut tx, dir) = Source::start(a, &b.cut(), diff.as_ref(), slots).unwrap();
    let mut reply = rx.answer(&dir).unwrap();
    for _ in 0..1024 {
        let msg = tx.advance(reply.as_ref()).unwrap();
        if matches!(msg, Body::Boundary { .. }) {
            let hint = rx.boundary(&msg).unwrap();
            return (tx, hint, rx);
        }
        reply = rx.answer(&msg).unwrap();
    }
    panic!("no boundary")
}

#[test]
fn frozen_positive_stops_only_below_it() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0"]);
    let pool = Scratch::new(72, 1 << 24, Memory);
    let (x, y) = (freeze(&a, &pool), freeze(&b, &pool));
    put(&mut b, &w, &["t0", "tX"]);
    assert!(y.contains(w.id("c0")).unwrap());
    assert!(!y.contains(w.id("t0")).unwrap());
    let (tx, hint, rx) = compare(x.clone(), y, 1);
    assert!(tx.finished());
    assert!(matches!(hint, Body::Hint { .. }));
    assert!(!rx.head_gap().unwrap());
    let d = x.walk(&tx.common, 100).unwrap().unwrap();
    assert_eq!(d.len, 2);
    assert_eq!(source::vertex(d.get(0).unwrap()), w.id("t0"));
}

#[test]
fn capture_stops_on_store_error() {
    let w = World::build();
    let (_d, mut a) = create(Default::default());
    put(&mut a, &w, &["g1"]);
    let r = a.reader();
    let s = Scratch::new(72, 1 << 20, Memory);
    assert!(matches!(
        Frozen::capture(&r, &s, &true.into()),
        Err(Error::Reset)
    ));
    a.test_remove_log(Target::Repository, 0).unwrap();
    assert!(matches!(
        Frozen::capture(&r, &s, &false.into()),
        Err(Error::Store(StoreError::StoreCorrupt(_)))
    ));
    assert!(matches!(
        r.at_cut(|v| v.delivery_position()),
        Err(StoreError::StoreStopped)
    ));
    assert_eq!(s.usage().0, 0);
}

use deve_model::wire::{
    Bytes,
    sync::{Mode as WireMode, Summary},
};
fn versions(reader: &Reader) -> Bytes {
    let mut v = vec![0; 8192];
    for &x in reader.supported_versions() {
        v[x as usize / 8] |= 1 << (x % 8)
    }
    Bytes(v)
}

#[test]
fn ordered_scan_matches_walk_and_live_want() {
    let w = World::build();
    let (_da, mut a) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX", "n5"]);
    let pool = Scratch::new(72, 1 << 24, Memory);
    let x = freeze(&a, &pool);
    let (tx, _, _) = compare(x.clone(), freeze(&b, &pool), 2);
    put(&mut a, &w, &["g7", "tm"]);
    let scan = x.scan(&tx.common).unwrap();
    let walk = x.walk(&tx.common, 100).unwrap().unwrap();
    assert_eq!(scan.len, 5);
    assert_eq!(scan.len, walk.len);
    for i in 0..scan.len {
        assert_eq!(scan.get(i).unwrap(), walk.get(i).unwrap())
    }
    let mut plan = tx
        .plan(
            &Body::Hint {
                summary: Summary::Exact,
            },
            &versions(&b.reader()),
            2,
            2 << 20,
        )
        .unwrap();
    assert_eq!(plan.skipped.0[0], 4);
    let first = plan.page().unwrap();
    assert_eq!(
        want(&b.reader(), &first).unwrap(),
        Body::Want {
            mask: Bytes(vec![3])
        }
    );
    put(&mut b, &w, &["g1", "c0"]);
    let selection = want(&b.reader(), &first).unwrap();
    assert_eq!(
        selection,
        Body::Want {
            mask: Bytes(vec![0])
        }
    );
    assert!(plan.part(Some(&selection), 0).unwrap().is_none());
    assert!(matches!(
        plan.page().unwrap(),
        Body::Page {
            mode: WireMode::Exact,
            index: 1,
            ..
        }
    ));
    assert!(matches!(
        plan.page().unwrap(),
        Body::End { pages: 2, slots: 4 }
    ));
}

#[test]
fn whole_rows_or_retry() {
    let w = World::build();
    let (_da, mut a) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    let (_db, b) = create(Default::default());
    let pool = Scratch::new(72, 1 << 24, Memory);
    let (tx, hint, _) = compare(freeze(&a, &pool), freeze(&b, &pool), 2);
    let v = versions(&b.reader());
    let start = tx.plan(&hint, &v, 2, 2 << 20).unwrap().follow();
    assert!(start.batch(&v).unwrap().is_none());
    put(&mut a, &w, &["g1"]);
    put(&mut a, &w, &["c0", "t0", "tX"]);
    put(&mut a, &w, &["n5"]);
    let first = start.batch(&v).unwrap().unwrap();
    assert_eq!(first.position().number, 1);
    assert_eq!(first.slots.len, 1);
    let mut second = first.follow().batch(&v).unwrap().unwrap();
    assert_eq!(second.position().number, 2);
    assert!(matches!(
        second.declaration(),
        Body::Plan {
            pages: 2,
            slots: 3,
            ..
        }
    ));
    assert!(matches!(
        second.page().unwrap(),
        Body::Page {
            mode: WireMode::Exact,
            ..
        }
    ));
    let last = second.follow().batch(&v).unwrap().unwrap();
    assert_eq!(last.position().number, 3);
    assert_eq!(last.skipped.0[0], 4);
    assert_eq!(last.slots.len, 0);
    let tail = last.follow();
    assert!(tail.batch(&v).unwrap().is_none());
    a.close().unwrap();
    assert!(matches!(
        tail.batch(&v),
        Err(Error::Store(StoreError::StoreStopped))
    ));
}
