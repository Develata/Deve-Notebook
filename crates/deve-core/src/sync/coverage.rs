use super::scratch::tests::Memory;
use super::tests::{create, put};
use super::*;
use crate::support::{World, seed};
use deve_ledger::store::Store;
use deve_ledger::{encode, encode_frame, op_id, sign_op};
use deve_model::wire::{Bytes, sync::Body};
use deve_model::{IntentId, NodeId, Payload};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

type Hook = Arc<dyn Fn(usize) + Send + Sync>;
#[derive(Clone)]
struct Counting(Arc<AtomicUsize>, Hook);
struct Counted(Counting, Vec<Block>);
impl Counting {
    fn step(&self) {
        (self.1)(self.0.fetch_add(1, SeqCst));
    }
}
impl Spill for Counting {
    fn open(&self) -> Result<Box<dyn Tape>> {
        self.step();
        Ok(Box::new(Counted(self.clone(), vec![])))
    }
}
impl Tape for Counted {
    fn append(&mut self, b: &Block) -> Result<()> {
        self.0.step();
        self.1.push(*b);
        Ok(())
    }
    fn read(&self, i: usize) -> Result<Block> {
        self.0.step();
        Ok(self.1[i])
    }
}

#[test]
fn position_cannot_pass_an_unoffered_edit() {
    let w = World::build();
    let (_a, mut a) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let reader = a.reader();
    let before = reader.at_cut(|v| v.delivery_position()).unwrap();
    let store = Mutex::new(a);
    let x = w.get("tX");
    let frame = encode_frame(&x.body, &x.signature);
    let spill = Counting(
        Arc::default(),
        Arc::new(move |i| {
            if i == 0 {
                store.lock().unwrap().deliver(&frame, &|| None).unwrap();
            }
        }),
    );
    let pool = Scratch::new(0, 1 << 22, spill);
    let cut = Frozen::capture(&reader, &pool).unwrap();
    assert!(!cut.contains(w.id("tX")).unwrap());
    assert_eq!(cut.position, before);
    assert_eq!(
        reader.at_cut(|v| v.delivery_position()).unwrap().number,
        before.number + 1
    );
}

/// n documents of one text root each, in both stores, plus one edit at a.
fn twins(w: &World, n: usize, a: &mut Store, b: &mut Store) {
    a.set_shadow_oracle(false);
    b.set_shadow_oracle(false);
    put(a, w, &["g1"]);
    put(b, w, &["g1"]);
    let mut parent = None;
    let mut last = None;
    for start in (0..n).step_by(100) {
        let mut frames = Vec::new();
        for i in start..(start + 100).min(n) {
            let mut make = |mut op: deve_model::Op, j: u64| {
                op.intent = IntentId::from_u64(1000 + i as u64 * 3 + j);
                let body = encode(&op);
                frames.push(encode_frame(&body, &sign_op(&seed("D1"), &body)));
                op_id(&body)
            };
            let mut c = w.get("c0").op.clone();
            c.parents = parent.into_iter().collect();
            let Payload::Move(m) = &mut c.payload else {
                unreachable!()
            };
            m.name = format!("{i}.md");
            let doc = make(c, 0);
            parent = Some(doc);
            let mut t = w.get("t0").op.clone();
            t.target = Target::Doc(NodeId(doc.0));
            t.auth_deps = [doc].into();
            last = Some((doc, make(t, 1)));
        }
        let raw = frames.iter().map(Vec::as_slice).collect::<Vec<_>>();
        a.deliver_batch(&raw, &|| None).unwrap();
        b.deliver_batch(&raw, &|| None).unwrap();
    }
    let (doc, root) = last.unwrap();
    let mut e = w.get("tX").op.clone();
    e.target = Target::Doc(NodeId(doc.0));
    e.parents = [root].into();
    e.intent = IntentId::from_u64(7);
    let body = encode(&e);
    let r = a
        .deliver(&encode_frame(&body, &sign_op(&seed("D1"), &body)), &|| None)
        .unwrap();
    assert!(matches!(
        r,
        deve_ledger::Response::New(deve_ledger::State::Admitted)
    ));
}

fn reset() {
    let _ = Reader::take_sync_row_reads();
    frozen::LOOKUPS.set(0);
}
fn counts() -> (u64, u64) {
    (Reader::take_sync_row_reads() as u64, frozen::LOOKUPS.get())
}

/// One missing edit. How much do the single steps cost?
#[test]
fn one_edit_among_many_equal_documents() {
    let w = World::build();
    let mut samples = Vec::new();
    for n in [300, 600, 1200] {
        let (_a, mut a) = create(Default::default());
        let (_b, mut b) = create(Default::default());
        twins(&w, n, &mut a, &mut b);
        let pool = Scratch::new(4 << 20, 512 << 20, Memory);
        let cap = |s: &Store| Arc::new(Frozen::capture(&s.reader(), &pool).unwrap());
        let (x, y) = (cap(&a), cap(&b));
        let (mut rx, diff) = Receiver::start(y.clone(), &x.cut()).unwrap();
        let (mut tx, dir) = Source::start(x.clone(), &y.cut(), diff.as_ref(), 256).unwrap();
        let mut reply = rx.answer(&dir).unwrap();
        reset();
        let mut hint = None;
        for _ in 0..(n + 32) {
            let msg = tx.advance(reply.as_ref()).unwrap();
            if matches!(msg, Body::Boundary { .. }) {
                println!("n={n} search (sync, reach) {:?}", counts());
                reset();
                hint = Some(rx.boundary(&msg).unwrap());
                let reads = counts();
                samples.push((n, reads));
                println!("n={n} hint   (sync, reach) {:?}", reads);
                break;
            }
            reply = rx.answer(&msg).unwrap();
        }
        let mut v = Bytes(vec![0; 8192]);
        v.0[0] = 2;
        reset();
        let plan = tx.plan(&hint.unwrap(), &v, 256, 2 << 20).unwrap();
        let reads = counts();
        samples.push((n, reads));
        println!("n={n} plan   (sync, reach) {:?}", reads);
        let Body::Plan { slots, .. } = plan.declaration().unwrap() else {
            unreachable!()
        };
        assert_eq!(slots, 1);
        let left = super::tests::capture(&a, 256);
        let right = super::tests::capture(&b, 256);
        assert_eq!(left.compare(&right).unwrap().residual.len(), 1);
    }
    assert_eq!(samples.len(), 6);
    for (n, (rows, reach)) in samples {
        assert!(rows + reach < 16 * n as u64, "{n}: {rows}+{reach}");
    }
}

#[test]
fn another_document_can_cover_a_head() {
    let w = World::build();
    let (_dir, mut a) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let mut create = w.get("c0").op.clone();
    create.intent = IntentId::from_u64(9999);
    let Payload::Move(m) = &mut create.payload else {
        unreachable!()
    };
    m.name = "other.md".into();
    let mut publish = |op: &deve_model::Op| {
        let body = encode(op);
        let frame = encode_frame(&body, &sign_op(&seed("D1"), &body));
        assert_eq!(
            a.deliver(&frame, &|| None).unwrap(),
            deve_ledger::Response::New(deve_ledger::State::Admitted)
        );
        op_id(&body)
    };
    let doc = publish(&create);
    let mut text = w.get("t0").op.clone();
    text.target = Target::Doc(NodeId(doc.0));
    text.auth_deps = [doc, w.id("t0")].into();
    let other = publish(&text);
    let s = Scratch::new(72, 1 << 24, Memory);
    let cut = Frozen::capture(&a.reader(), &s).unwrap();
    let mut k = s.run();
    k.push(frozen::head(key(text.target), other)).unwrap();
    let diff = cut.difference(&k).unwrap();
    assert_eq!(cut.walk(&diff, 100).unwrap().unwrap().len, 0);
    assert_eq!(cut.scan(&diff).unwrap().len, 0);
    s.cancel();
    assert!(matches!(cut.difference(&k), Err(Error::Reset)));
}

#[test]
fn cancel_during_capture() {
    let w = World::build();
    let (_a, mut a) = create(Default::default());
    let (_b, mut b) = create(Default::default());
    twins(&w, 300, &mut a, &mut b);
    let capture = |at| {
        let steps = Arc::new(AtomicUsize::new(0));
        let pool = Arc::new_cyclic(|weak: &std::sync::Weak<Scratch>| {
            let weak = weak.clone();
            let spill = Counting(
                steps.clone(),
                Arc::new(move |i| {
                    if i == at {
                        weak.upgrade().unwrap().cancel()
                    }
                }),
            );
            Scratch::new(4096, 1 << 26, spill)
        });
        let cut = Frozen::capture(&a.reader(), &pool);
        if at != usize::MAX {
            assert!(matches!(cut, Err(Error::Reset)))
        } else {
            assert!(cut.is_ok())
        }
        drop(cut);
        assert_eq!((pool.usage().0, pool.usage().1), (0, 0));
        steps.load(SeqCst)
    };
    let full = capture(usize::MAX);
    let worst = (0..full)
        .step_by((full / 97).max(1))
        .map(|at| capture(at) - at)
        .max()
        .unwrap();
    println!("capture {full} worst {worst}");
    assert!(worst <= 256);
    a.reader().at_cut(|v| v.delivery_position()).unwrap();
}
