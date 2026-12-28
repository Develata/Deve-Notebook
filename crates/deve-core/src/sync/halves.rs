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
fn seeded_reference_both_directions() {
    use deve_model::wire::sync::Exceptions;
    let w = World::build();
    let mut seed = 418123u64;
    let mut draw = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed >> 32
    };
    for n in 0..12 {
        let (_da, mut a) = create(Options {
            simulated: &[2],
            ..Default::default()
        });
        let (_db, mut b) = create(Options {
            limits: store::Limits::uniform(if n % 3 == 0 { 3 } else { 1 << 24 }),
            ..Default::default()
        });
        for s in [&mut a, &mut b] {
            let mut names = vec!["g1", "c0", "t0", "gB"];
            for name in [
                "tX", "m1", "tm", "g2", "g7", "e1", "k1", "AN2", "AN3", "g4", "rw", "ng",
            ] {
                if draw() % 3 != 0 {
                    names.push(name)
                }
            }
            names.sort_by_cached_key(|_| draw());
            put(s, &w, &names);
        }
        put(&mut a, &w, &["n5"]);
        for (src, dst) in [(&a, &b), (&b, &a)] {
            let width = 1 + draw() as usize % 4;
            let share = [72, 4096, 1 << 20][draw() as usize % 3];
            let pool = Scratch::new(share, 1 << 25, Memory);
            let left = super::tests::capture(src, width);
            let right = super::tests::capture(dst, width);
            let reference = left.compare(&right).unwrap();
            let (tx, hint, rx) = compare(freeze(src, &pool), freeze(dst, &pool), width);
            let mut ids = Vec::new();
            for i in 0..tx.common.len {
                ids.push(scratch::id_at(tx.common.get(i).unwrap()))
            }
            assert_eq!(ids.into_iter().collect::<Frontier>(), reference.common);
            let scan = tx.cut.scan(&tx.common).unwrap();
            assert_eq!(scan.len, reference.residual.len());
            for (i, &(h, id)) in reference.residual.iter().enumerate() {
                assert_eq!(scan.get(i).unwrap(), source::ordered(h, id));
            }
            let bloom = match &hint {
                Body::Hint {
                    summary: Summary::Bloom(b),
                } => Some(b),
                Body::Hint {
                    summary: Summary::Exact,
                } => None,
                _ => unreachable!(),
            };
            let list = bloom.and_then(|b| match &b.exceptions {
                Exceptions::List(ids) => Some(ids.as_slice()),
                _ => None,
            });
            if bloom.is_some() {
                assert_eq!(list, right.pending.as_deref())
            }
            let oracle = left
                .ordered(&right, reference, list, |id| {
                    bloom.map(|b| {
                        !b.bitmap.0.is_empty()
                            && receiver::positions(&b.salt.0, id, b.bitmap.0.len())
                                .all(|i| source::bit(&b.bitmap, i))
                    })
                })
                .unwrap();
            let mut offers = tx
                .plan(&hint, &versions(&dst.reader()), width, 2 << 20)
                .unwrap();
            assert_eq!(offers.position(), oracle.position());
            assert_eq!((offers.slots.len, offers.bytes), oracle.totals());
            assert_eq!(
                source::bit(&offers.skipped, 2),
                oracle.skipped().contains(&2)
            );
            for page in oracle.pages() {
                let Body::Page { slots, mode, .. } = offers.page().unwrap() else {
                    panic!("missing page")
                };
                assert_eq!(mode == WireMode::Exact, page.mode == Mode::Exact);
                assert!(
                    slots
                        .iter()
                        .map(|s| (s.id, s.length as usize))
                        .eq(page.slots.iter().map(|s| (s.id, s.bytes)))
                );
            }
            assert!(matches!(offers.page().unwrap(), Body::End { .. }));
            drop((offers, rx, scan));
            assert_eq!((pool.usage().0, pool.usage().1), (0, 0));
        }
    }
}

#[test]
fn filtered_negative_marks_child() {
    use deve_model::wire::sync::{Bloom, Exceptions};
    let w = World::build();
    let (_da, mut a) = create(Options {
        simulated: &[2, 3],
        ..Default::default()
    });
    let (_db, mut b) = create(Options {
        simulated: &[3],
        ..Default::default()
    });
    for s in [&mut a, &mut b] {
        put(s, &w, &["g1", "c0", "t0"])
    }
    put(&mut a, &w, &["n5"]);
    let mut child = w.get("tX").op.clone();
    child.rules = 3;
    child.parents = [w.id("n5")].into();
    let body = deve_ledger::encode(&child);
    let id = deve_ledger::op_id(&body);
    let frame = deve_ledger::encode_frame(
        &body,
        &deve_ledger::sign_op(&crate::support::seed("D1"), &body),
    );
    a.deliver(&frame, &|| None).unwrap();
    let pool = Scratch::new(4096, 1 << 20, Memory);
    let (tx, _, _) = compare(freeze(&a, &pool), freeze(&b, &pool), 4);
    let salt = Bytes(vec![2; 16]);
    let mut bitmap = Bytes(vec![0; 100]);
    for d in [id, w.id("t0"), w.id("c0"), w.id("g1")] {
        for i in receiver::positions(&salt.0, d, 100) {
            bitmap.0[i / 8] |= 1 << (i % 8)
        }
    }
    let hint = Body::Hint {
        summary: Summary::Bloom(Bloom {
            salt,
            bitmap,
            count: 80,
            exceptions: Exceptions::List(vec![]),
        }),
    };
    let mut plan = tx.plan(&hint, &versions(&b.reader()), 4, 2 << 20).unwrap();
    let mut found = false;
    for _ in 0..plan.slots.len {
        if let Body::Page { slots, mode, .. } = plan.page().unwrap()
            && slots.iter().any(|s| s.id == id)
        {
            assert_eq!(mode, WireMode::Direct);
            found = true;
        }
    }
    assert!(found)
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
