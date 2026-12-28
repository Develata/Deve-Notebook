use super::scratch::tests::Memory;
use super::tests::{create, put};
use super::*;
use crate::support::World;
use deve_ledger::store::{Options, Store};
use deve_model::wire::sync::Body;

fn freeze(s: &Store, pool: &Scratch) -> Arc<Frozen> {
    Arc::new(Frozen::capture(&s.reader(), pool).unwrap())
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
    let d = x
        .walk(&tx.cut.difference(&tx.common).unwrap(), 100)
        .unwrap()
        .unwrap();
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
    let stopped = Scratch::new(72, 1 << 20, Memory);
    stopped.cancel();
    assert!(matches!(Frozen::capture(&r, &stopped), Err(Error::Reset)));
    a.test_remove_log(Target::Repository, 0).unwrap();
    assert!(matches!(
        Frozen::capture(&r, &s),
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
    let scan = x.scan(&tx.cut.difference(&tx.common).unwrap()).unwrap();
    let walk = x
        .walk(&tx.cut.difference(&tx.common).unwrap(), 100)
        .unwrap()
        .unwrap();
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
                ids.push(frozen::name(tx.common.get(i).unwrap()))
            }
            assert_eq!(ids.into_iter().collect::<Frontier>(), reference.common);
            let scan = tx
                .cut
                .scan(&tx.cut.difference(&tx.common).unwrap())
                .unwrap();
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
            assert_eq!(offers.position().unwrap(), oracle.position());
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

fn finish(mut plan: Offers) -> Follow {
    for _ in 0..=plan.slots.len {
        if matches!(plan.page().unwrap(), Body::End { .. }) {
            return plan.follow().unwrap();
        }
    }
    panic!("missing End")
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
    let start = finish(tx.plan(&hint, &v, 2, 2 << 20).unwrap());
    assert!(start.batch(&v).unwrap().is_none());
    put(&mut a, &w, &["g1"]);
    put(&mut a, &w, &["c0", "t0", "tX"]);
    put(&mut a, &w, &["n5"]);
    let first = start.batch(&v).unwrap().unwrap();
    assert_eq!(first.position().unwrap().number, 1);
    assert_eq!(first.slots.len, 1);
    let mut second = finish(first).batch(&v).unwrap().unwrap();
    assert_eq!(second.position().unwrap().number, 2);
    assert!(matches!(
        second.declaration().unwrap(),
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
    let last = finish(second).batch(&v).unwrap().unwrap();
    assert_eq!(last.position().unwrap().number, 3);
    assert_eq!(last.skipped.0[0], 4);
    assert_eq!(last.slots.len, 0);
    let tail = finish(last);
    assert!(tail.batch(&v).unwrap().is_none());
    a.close().unwrap();
    assert!(matches!(
        tail.batch(&v),
        Err(Error::Store(StoreError::StoreStopped))
    ));
}

#[test]
fn every_scratch_access_or_cancel() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    #[derive(Clone)]
    struct Fail(Arc<AtomicUsize>, usize);
    impl Fail {
        fn step(&self) -> Result<()> {
            if self.0.fetch_add(1, Relaxed) == self.1 {
                return Err(std::io::Error::other("injected").into());
            }
            Ok(())
        }
    }
    struct Data(Fail, Vec<Block>);
    impl Spill for Fail {
        fn open(&self) -> Result<Box<dyn Tape>> {
            self.step()?;
            Ok(Box::new(Data(self.clone(), vec![])))
        }
    }
    impl Tape for Data {
        fn read(&self, i: usize) -> Result<Block> {
            self.0.step()?;
            Ok(self.1[i])
        }
        fn append(&mut self, b: &Block) -> Result<()> {
            self.0.step()?;
            self.1.push(*b);
            Ok(())
        }
    }
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0"]);
    let run = |pool: &Scratch, stop: usize| -> Result<bool> {
        let x = Arc::new(Frozen::capture(&a.reader(), pool)?);
        let y = Arc::new(Frozen::capture(&b.reader(), pool)?);
        let (mut rx, diff) = Receiver::start(y.clone(), &x.cut())?;
        let (mut tx, dir) = Source::start(x, &y.cut(), diff.as_ref(), 1)?;
        let mut answer = rx.answer(&dir)?;
        for n in 0..24 {
            if n == stop {
                return Ok(false);
            }
            let msg = tx.advance(answer.as_ref())?;
            if matches!(msg, Body::Boundary { .. }) {
                let hint = rx.boundary(&msg)?;
                let mut offers = tx.plan(&hint, &versions(&b.reader()), 1, 2 << 20)?;
                for i in 0..=2 {
                    if n + 1 + i == stop {
                        return Ok(false);
                    }
                    match offers.page()? {
                        Body::Page { .. } => assert!(offers.part(None, 0)?.is_some()),
                        Body::End { slots: 2, .. } => return Ok(true),
                        _ => panic!("wrong offer"),
                    }
                }
                break;
            }
            answer = rx.answer(&msg)?;
        }
        panic!("no checked end")
    };
    let count = Arc::new(AtomicUsize::new(0));
    let good = Scratch::new(0, 1 << 22, Fail(count.clone(), usize::MAX));
    assert!(run(&good, usize::MAX).unwrap());
    let steps = count.load(Relaxed);
    assert!((1..2048).contains(&steps));
    for fail in 0..steps {
        let pool = Scratch::new(0, 1 << 22, Fail(Arc::default(), fail));
        assert!(
            matches!(run(&pool, usize::MAX), Err(Error::Reset)),
            "failure {fail}"
        );
        assert_eq!(pool.usage(), (0, 0, 0));
    }
    for n in 0..12 {
        if run(&good, n).unwrap() {
            break;
        }
        assert_eq!(good.usage(), (0, 0, 0));
    }
    assert!(run(&good, usize::MAX).unwrap());
}
#[test]
fn invalid_pages_and_directory_are_terminal() {
    let w = World::build();
    let (_a, mut a) = create(Default::default());
    let (_b, b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let s = Scratch::new(4096, 1 << 20, Memory);
    let x = freeze(&a, &s);
    let y = freeze(&b, &s);
    let (mut rx, _) = Receiver::start(y.clone(), &x.cut()).unwrap();
    let (mut tx, dir) = Source::start(x.clone(), &y.cut(), None, 1).unwrap();
    rx.answer(&dir).unwrap();
    let mut page = tx.advance(None).unwrap();
    let Body::Heads { offset, .. } = &mut page else {
        unreachable!()
    };
    *offset = 1;
    assert!(matches!(rx.answer(&page), Err(Error::Invalid)));
    assert!(matches!(
        tx.advance(Some(&Body::Have {
            mask: Bytes(vec![128])
        })),
        Err(Error::Invalid)
    ));
    let (mut rx, _) = Receiver::start(y.clone(), &x.cut()).unwrap();
    assert!(matches!(
        rx.answer(&Body::Dir {
            targets: 0,
            heads: 0
        }),
        Err(Error::Invalid)
    ));
    let (mut rx, _) = Receiver::start(y, &x.cut()).unwrap();
    assert!(matches!(
        rx.boundary(&Body::Boundary {
            rounds: 0,
            probes: 0
        }),
        Err(Error::Invalid)
    ));
}

#[test]
fn round_damage_reaches_stop_gate() {
    let w = World::build();
    let (_a, mut a) = create(Default::default());
    let (_b, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0", "t0"]);
    let s = Scratch::new(72, 1 << 20, Memory);
    let x = freeze(&a, &s);
    let y = freeze(&b, &s);
    let (mut rx, _) = Receiver::start(y.clone(), &x.cut()).unwrap();
    let (mut tx, dir) = Source::start(x, &y.cut(), None, 1).unwrap();
    let mut reply = rx.answer(&dir).unwrap();
    for _ in 0..8 {
        let msg = tx.advance(reply.as_ref()).unwrap();
        if matches!(msg, Body::Probe { .. }) {
            b.test_edit_raw_row("ops", &w.id("t0").0, Some(&[0]))
                .unwrap();
            assert!(matches!(
                rx.answer(&msg),
                Err(Error::Store(StoreError::StoreCorrupt(_)))
            ));
            assert!(matches!(
                y.contains(w.id("g1")),
                Err(Error::Store(StoreError::StoreStopped))
            ));
            return;
        }
        reply = rx.answer(&msg).unwrap();
    }
    panic!("no probe")
}

#[test]
fn one_position_across_delivery_slices() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, b) = create(Default::default());
    let pool = Scratch::new(4096, 1 << 24, Memory);
    let (tx, hint, _) = compare(freeze(&a, &pool), freeze(&b, &pool), 256);
    let v = versions(&b.reader());
    let zero = tx.cut.position;
    let start = finish(tx.plan(&hint, &v, 256, 2 << 20).unwrap());
    a.set_shadow_oracle(false);
    let mut frames = Vec::new();
    for i in 0..257 {
        let mut op = w.get("AN3").op.clone();
        op.intent = deve_model::IntentId::from_u64(1000 + i);
        op.auth_deps = [w.id("g1")].into();
        let body = deve_ledger::encode(&op);
        frames.push(deve_ledger::encode_frame(
            &body,
            &deve_ledger::sign_op(&crate::support::seed("D1"), &body),
        ));
    }
    // Two parking batches, then one grant wakes all 257 in one commit.
    for group in frames.chunks(256) {
        a.deliver_batch(
            &group.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            &|| None,
        )
        .unwrap();
    }
    assert_eq!(freeze(&a, &pool).pending.len, 257);
    put(&mut a, &w, &["g1"]);
    let p = start.batch(&v).unwrap().unwrap();
    assert_eq!(p.position().unwrap().number, 1);
    assert!(matches!(
        p.declaration().unwrap(),
        Body::Plan {
            pages: 2,
            slots: 258,
            ..
        }
    ));
    let old = a.reader().delivery_commit(zero).unwrap().unwrap().unwrap();
    for (i, entry) in old.admissions.iter().enumerate() {
        assert_eq!(scratch::id_at(p.slots.get(i).unwrap()), entry.id);
    }
    assert!(finish(p).batch(&v).unwrap().is_none());
}

#[test]
fn wide_fork_counts_and_digests() {
    let w = World::build();
    let (_d, mut a) = create(Default::default());
    a.set_shadow_oracle(false);
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let mut frames = Vec::new();
    for i in 0..258 {
        let mut op = w.get("tX").op.clone();
        op.intent = deve_model::IntentId::from_u64(1100 + i);
        let body = deve_ledger::encode(&op);
        frames.push(deve_ledger::encode_frame(
            &body,
            &deve_ledger::sign_op(&crate::support::seed("D1"), &body),
        ));
    }
    let pool = Scratch::new(4096, 1 << 24, Memory);
    for batch in frames[..257].chunks(256) {
        a.deliver_batch(
            &batch.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            &|| None,
        )
        .unwrap();
    }
    let y = freeze(&a, &pool);
    a.deliver(&frames[257], &|| None).unwrap();
    let x = freeze(&a, &pool);
    let mut ids = IdSet::new(&pool);
    assert!(
        x.contains(frozen::name(x.heads.get(x.heads.len - 1).unwrap()))
            .unwrap()
    );
    let mut bad = x.cut();
    let Body::Cut {
        digests: Some(d), ..
    } = &mut bad
    else {
        unreachable!()
    };
    let group = frozen::target(x.heads.get(x.heads.len - 1).unwrap())[1] as usize;
    d[group][0] ^= 1;
    let (mut receiver, _) = Receiver::start(y.clone(), &bad).unwrap();
    let (_, mask) = Receiver::start(y.clone(), &x.cut()).unwrap();
    let (mut sender, dir) = Source::start(x.clone(), &y.cut(), mask.as_ref(), 256).unwrap();
    let mut reply = receiver.answer(&dir).unwrap();
    let mut rejected = false;
    for _ in 0..16 {
        let msg = sender.advance(reply.as_ref()).unwrap();
        if matches!(msg, Body::Boundary { .. }) {
            rejected = matches!(receiver.boundary(&msg), Err(Error::Invalid));
            break;
        }
        reply = receiver.answer(&msg).unwrap();
    }
    assert!(rejected);
    let (digest, n) = x.groups[0];
    let mut wrong = digest;
    wrong[0] ^= 1;
    assert!(matches!(x.infer(0, wrong, &mut ids), Err(Error::Invalid)));
    assert_eq!(x.infer(0, digest, &mut ids).unwrap(), n);
    assert!(n > 0);
    assert!(matches!(x.infer(0, digest, &mut ids), Err(Error::Invalid)));
    let last = deve_ledger::op_id(deve_ledger::parse_frame(&frames[257]).unwrap().body);
    frozen::LOOKUPS.set(0);
    for _ in 0..2 {
        assert!(!y.contains(last).unwrap())
    }
    let reads = frozen::LOOKUPS.get();
    println!("two misses over 257 heads: {reads} primary, op and trie reads");
    assert!(reads > 0);
    let (_, diff) = Receiver::start(y.clone(), &x.cut()).unwrap();
    let (mut tx, dir) = Source::start(x.clone(), &y.cut(), diff.as_ref(), 256).unwrap();
    assert_eq!(
        dir,
        Body::Dir {
            targets: 1,
            heads: 258
        }
    );
    assert!(
        matches!(tx.advance(None).unwrap(),Body::Heads{ids,total:258,offset:0,..} if ids.len()==256)
    );
    assert!(matches!(
        Source::start(
            x.clone(),
            &y.cut(),
            Some(&Body::Diff {
                mask: Bytes(vec![0; 32])
            }),
            256
        ),
        Err(Error::Invalid)
    ));
    let (tx, hint, _) = compare(x.clone(), x.clone(), 256);
    assert_eq!(
        hint,
        Body::Hint {
            summary: Summary::Exact
        }
    );
    assert_eq!(tx.common.len, x.heads.len);
}

#[test]
fn failed_halves_stay_closed() {
    let w = World::build();
    let (_a, mut a) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let s = Scratch::new(0, 1 << 24, Memory);
    let x = freeze(&a, &s);
    let (mut tx, dir) = Source::start(x.clone(), &x.cut(), None, 1).unwrap();
    let (mut rx, _) = Receiver::start(x.clone(), &x.cut()).unwrap();
    assert!(matches!(rx.answer(&x.cut()), Err(Error::Invalid)));
    assert!(matches!(rx.answer(&dir), Err(Error::Invalid)));
    assert!(matches!(tx.advance(Some(&dir)), Err(Error::Invalid)));
    assert!(matches!(tx.advance(None), Err(Error::Invalid)));
}

#[test]
fn walk_limit_and_parts_cross_authorization_edges() {
    use deve_ledger::{encode, encode_frame, op_id, sign_op};
    use deve_model::{IntentId, Payload};
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, b) = create(Default::default());
    put(&mut a, &w, &["g1"]);
    let g = w.get("g1");
    let mut frames = vec![encode_frame(&g.body, &g.signature)];
    let mut last = g.id;
    for i in 0..64 {
        let mut op = w.get("AN3").op.clone();
        op.intent = IntentId::from_u64(999 + i);
        op.auth_deps = [last].into();
        let Payload::Anchor(anchor) = &mut op.payload else {
            unreachable!()
        };
        anchor.message = "a".repeat(1024);
        let body = encode(&op);
        last = op_id(&body);
        frames.push(encode_frame(
            &body,
            &sign_op(&crate::support::seed("D1"), &body),
        ));
    }
    a.deliver_batch(
        &frames[1..].iter().map(Vec::as_slice).collect::<Vec<_>>(),
        &|| None,
    )
    .unwrap();
    let pool = Scratch::new(1 << 20, 1 << 24, Memory);
    let x = freeze(&a, &pool);
    let y = freeze(&b, &pool);
    let (tx, hint, rx) = compare(x.clone(), y, 256);
    assert!(rx.head_gap().unwrap());
    let diff = x.difference(&tx.common).unwrap();
    assert!(x.walk(&diff, 1).unwrap().is_none());
    assert_eq!(x.walk(&diff, 100).unwrap().unwrap().len, 65);
    let mut plan = tx
        .plan(&hint, &versions(&b.reader()), 256, 2 << 20)
        .unwrap();
    assert!(matches!(
        plan.page().unwrap(),
        Body::Page {
            mode: WireMode::Direct,
            ..
        }
    ));
    let mut received = vec![];
    for i in 0..=2 {
        if let Some(Body::Part { bytes, .. }) = plan.part(None, i).unwrap() {
            received.extend(bytes.0)
        }
    }
    assert_eq!(received, frames.concat());
}

#[test]
fn positive_probe_and_pending_in_hint() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0", "t0", "k1"]);
    let s = Scratch::new(4096, 1 << 24, Memory);
    let (tx, hint, _) = compare(freeze(&a, &s), freeze(&b, &s), 1);
    assert!((0..tx.common.len).any(|i| frozen::name(tx.common.get(i).unwrap()) == w.id("t0")));
    let Body::Hint {
        summary: Summary::Bloom(h),
    } = hint
    else {
        panic!()
    };
    assert_eq!(h.count, 1);
    assert!(
        receiver::positions(&h.salt.0, w.id("k1"), h.bitmap.0.len())
            .all(|i| source::bit(&h.bitmap, i))
    );
}

#[test]
fn empty_peer_and_repeated_heads() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0"]);
    let s = Scratch::new(4096, 1 << 20, Memory);
    let x = freeze(&a, &s);
    let y = freeze(&b, &s);
    let (mut tx, dir) = Source::start(x.clone(), &y.cut(), None, 1).unwrap();
    let (mut rx, _) = Receiver::start(y, &x.cut()).unwrap();
    rx.answer(&dir).unwrap();
    rx.answer(&tx.advance(None).unwrap()).unwrap();
    assert!(matches!(
        tx.advance(Some(&Body::Have {
            mask: Bytes(vec![1])
        })),
        Err(Error::Invalid)
    ));
    let repeated = Body::Heads {
        target: Bytes(key(Target::Tree).to_vec()),
        total: 1,
        offset: 0,
        ids: vec![w.id("g1")],
    };
    assert!(matches!(rx.answer(&repeated), Err(Error::Invalid)));
}

#[test]
fn no_follow_until_end() {
    let (_dir, a) = create(Default::default());
    let s = Scratch::new(4096, 1 << 20, Memory);
    let cut = freeze(&a, &s);
    let plan = || Offers::new(&a.reader(), &s, cut.position, 256, 2 << 20).unwrap();
    assert!(matches!(plan().follow(), Err(Error::Invalid)));
    let mut offer = plan();
    assert!(matches!(offer.page(), Ok(Body::End { .. })));
    assert!(matches!(offer.page(), Err(Error::Invalid)));
    assert!(matches!(offer.follow(), Err(Error::Invalid)));
}

#[test]
fn denial_below_positive_stops_plan() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let s = Scratch::new(4096, 1 << 22, Memory);
    let x = freeze(&a, &s);
    let (mut tx, _) = Source::start(x.clone(), &x.cut(), None, 1).unwrap();
    let mut reply = None;
    for _ in 0..16 {
        let msg = tx.advance(reply.as_ref()).unwrap();
        let (Body::Heads { ids, .. } | Body::Probe { ids, .. }) = msg else {
            assert!(matches!(msg, Body::Boundary { .. }));
            assert!(matches!(
                tx.plan(
                    &Body::Hint {
                        summary: Summary::Exact
                    },
                    &versions(&a.reader()),
                    256,
                    2 << 20
                ),
                Err(Error::Invalid)
            ));
            return;
        };
        reply = Some(Body::Have {
            mask: receiver::mask(ids.len(), |i| Ok(ids[i] != w.id("c0"))).unwrap(),
        });
    }
    panic!("no boundary")
}

#[test]
fn substituted_target_checked_immediately_or_at_gap() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let s = Scratch::new(4096, 1 << 22, Memory);
    let empty = freeze(&a, &s);
    put(&mut a, &w, &["g1"]);
    let full = freeze(&a, &s);
    let dir = Body::Dir {
        targets: 1,
        heads: 1,
    };
    let wrong = Body::Heads {
        target: Bytes(key(Target::Tree).to_vec()),
        total: 1,
        offset: 0,
        ids: vec![w.id("g1")],
    };
    let (mut rx, _) = Receiver::start(full.clone(), &full.cut()).unwrap();
    rx.answer(&dir).unwrap();
    assert!(matches!(rx.answer(&wrong), Err(Error::Invalid)));
    let (_db, mut b) = create(Default::default());
    let (mut rx, _) = Receiver::start(freeze(&b, &s), &full.cut()).unwrap();
    rx.answer(&dir).unwrap();
    rx.answer(&wrong).unwrap();
    rx.boundary(&Body::Boundary {
        rounds: 0,
        probes: 0,
    })
    .unwrap();
    assert!(rx.head_gap().unwrap());
    put(&mut b, &w, &["g1"]);
    assert!(matches!(rx.head_gap(), Err(Error::Invalid)));
    assert!(!empty.contains(w.id("g1")).unwrap());
}
