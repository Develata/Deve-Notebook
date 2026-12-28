use super::*;
use deve_core::sync::{Receiver, Source, want};
use deve_ledger::{Descriptor, encode_frame};
use deve_model::{
    json::Encode,
    wire::{
        Bytes,
        sync::{Body, EndPoint::*, ITEMS, MESSAGE, Mode, PART, Push, WINDOW},
    },
};
use deve_protocol::sync::Lane;
#[path = "../../../../../../crates/deve-ledger/tests/common/mod.rs"]
mod common;
#[path = "../../../../../../crates/deve-ledger/tests/support/mod.rs"]
mod support;

fn store() -> (tempfile::TempDir, Store) {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(
        d.path(),
        &Descriptor {
            root_key: support::key("R"),
            nonce: [0; 16],
        },
        support::repo("R1"),
        Default::default(),
        &|| Some(42),
    )
    .unwrap();
    (d, s)
}

struct Link {
    ends: [Lane<Witness>; 2],
    sent: [u64; 2],
}
impl Link {
    fn send(&mut self, body: Body, reply: Option<u64>) -> Body {
        let i = usize::from(reply.is_some());
        self.sent[i] += 1;
        let p = Push::Data {
            binding: [8; 32],
            lane: Dialler,
            m: self.sent[i],
            reply,
            body,
        };
        let by = [Dialler, Acceptor];
        let parsed = Push::parse(&p.to_json()).unwrap();
        assert_eq!(p, parsed);
        assert!(self.ends[i].send(&by[i], &p).unwrap());
        self.ends[1 - i].receive(&by[i], &parsed).unwrap();
        let credit = self.ends[1 - i].credit(&by[1 - i]).unwrap();
        assert!(self.ends[1 - i].send(&by[1 - i], &credit).unwrap());
        self.ends[i]
            .receive(&by[1 - i], &Push::parse(&credit.to_json()).unwrap())
            .unwrap();
        let Push::Data { body, .. } = parsed else {
            unreachable!()
        };
        body
    }
    fn reply(&mut self, b: Body) -> Body {
        self.send(b, Some(self.sent[0]))
    }
}

#[test]
fn encoded_lane_and_reconnect() {
    let w = support::World::build();
    let (da, mut a) = store();
    let (db, mut b) = store();
    for (s, names) in [
        (&mut a, &["g1", "c0", "t0", "tX"][..]),
        (&mut b, &["g1", "tX"][..]),
    ] {
        for n in names {
            let x = w.get(n);
            s.deliver(&encode_frame(&x.body, &x.signature), &|| Some(42))
                .unwrap();
        }
    }
    let pools = [(&a, &da), (&b, &db)].map(|(s, d)| {
        deve_core::sync::MemoryShare::new(72).follower(
            1 << 24,
            Files::prepare(s, &d.path().join("runs"), 0, |r| assert_eq!(r.unwrap(), 0)).unwrap(),
        )
    });
    for stop in 0..=5 {
        let [x, y] = [&a, &b].map(|s| {
            let p = if std::ptr::eq(s, &a) {
                &pools[0]
            } else {
                &pools[1]
            };
            assert_eq!(p.usage(), (0, 0, 72.min(p.usage().2)));
            Arc::new(Frozen::capture(&s.reader(), p).unwrap())
        });
        let repo = support::repo("R1");
        let mut wire = Link {
            sent: [0; 2],
            ends: [(&x, &pools[0]), (&y, &pools[1])].map(|(cut, p)| {
                let w = Witness::new(cut, p);
                Lane::new([8; 32], Dialler, repo, w)
            }),
        };
        let mut v = Bytes(vec![0; 8192]);
        v.0[0] = 2;
        wire.send(
            Body::Hello {
                repo,
                versions: v.clone(),
                message: MESSAGE as u32,
                part: PART as u32,
                items: ITEMS as u32,
                window: WINDOW as u32,
            },
            None,
        );
        let cut = wire.send(x.cut(), None);
        let (mut rx, diff) = Receiver::start(y.clone(), &cut).unwrap();
        let diff = diff.map(|b| wire.reply(b));
        let (mut tx, dir) = Source::start(x.clone(), &y.cut(), diff.as_ref(), 1).unwrap();
        let mut reply = rx.answer(&wire.send(dir, None)).unwrap();
        let mut hint = None;
        for _ in 0..32 {
            let msg = wire.send(tx.advance(reply.as_ref()).unwrap(), None);
            if matches!(msg, Body::Boundary { .. }) {
                hint = Some(wire.reply(rx.boundary(&msg).unwrap()));
                break;
            }
            reply = rx.answer(&msg).unwrap().map(|b| wire.reply(b));
        }
        let mut plan = tx.plan(&hint.unwrap(), &v, 1, WINDOW).unwrap();
        let Body::Plan {
            position,
            pages,
            slots,
            ..
        } = wire.send(plan.declaration().unwrap(), None)
        else {
            unreachable!()
        };
        if stop == 0 {
            continue;
        }
        for index in 0..pages.min(stop) {
            let page = wire.send(plan.page().unwrap(), None);
            let m = wire.sent[0];
            let selection = matches!(
                page,
                Body::Page {
                    mode: Mode::Exact,
                    ..
                }
            )
            .then(|| wire.reply(want(&b.reader(), &page).unwrap()));
            let mut frame = Vec::new();
            for i in 0..=32 {
                let Some(part) = plan.part(selection.as_ref(), i).unwrap() else {
                    break;
                };
                let Body::Part { bytes, .. } = wire.send(part, None) else {
                    unreachable!()
                };
                frame.extend(bytes.0);
            }
            if !frame.is_empty() {
                b.deliver(&frame, &|| Some(42)).unwrap();
            }
            let Body::Page { slots, .. } = page else {
                unreachable!()
            };
            assert!(b.state(&slots[0].id).unwrap().is_some());
            wire.send(Body::Recorded { page: index }, Some(m));
        }
        if stop < pages {
            continue;
        }
        wire.send(plan.page().unwrap(), None);
        let gap = rx.head_gap().unwrap();
        assert!(!gap);
        wire.reply(Body::Done {
            position,
            states: Bytes(vec![u8::from(slots != 0)]),
            head_gap: Some(gap),
        });
        assert!(wire.ends.iter().all(|l| l.between_units()));
    }
    assert_eq!(a.ops().unwrap(), b.ops().unwrap());
}

fn many_documents(n: usize, share: usize) {
    use deve_ledger::{Response, State, encode, op_id, sign_op};
    use deve_model::{IntentId, NodeId, Payload, Target};
    let w = support::World::build();
    let (d, mut a) = store();
    let (e, mut b) = store();
    a.set_shadow_oracle(false);
    b.set_shadow_oracle(false);
    let grant = w.get("g1");
    a.deliver(&encode_frame(&grant.body, &grant.signature), &|| None)
        .unwrap();
    b.deliver(&encode_frame(&grant.body, &grant.signature), &|| None)
        .unwrap();
    let changed = n / 3;
    let depth = if n > 1000 { 9 } else { 2 };
    let missing = changed * depth;
    let mut parent = None;
    for start in (0..n).step_by(20) {
        let mut frames = Vec::new();
        let mut shared = Vec::new();
        for i in start..(start + 20).min(n) {
            let mut make = |mut op: deve_model::Op, j: u64| {
                op.intent = IntentId::from_u64(1000 + i as u64 * 16 + j);
                let body = encode(&op);
                frames.push(encode_frame(&body, &sign_op(&support::seed("D1"), &body)));
                op_id(&body)
            };
            let mut create = w.get("c0").op.clone();
            create.parents = parent.into_iter().collect();
            let Payload::Move(m) = &mut create.payload else {
                unreachable!()
            };
            m.name = format!("{i}.md");
            let doc = make(create, 0);
            parent = Some(doc);
            let mut text = w.get("t0").op.clone();
            text.target = Target::Doc(NodeId(doc.0));
            text.auth_deps = [doc].into();
            let mut root = make(text, 1);
            for j in 0..depth {
                let mut edit = w.get("tX").op.clone();
                edit.target = Target::Doc(NodeId(doc.0));
                edit.parents = [root].into();
                root = make(edit, 2 + j as u64);
            }
            let base = frames.len() - depth - 2;
            let end = if i < changed { base + 2 } else { frames.len() };
            shared.extend(base..end);
        }
        let kept = shared
            .iter()
            .map(|&i: &usize| frames[i].as_slice())
            .collect::<Vec<_>>();
        assert!(
            b.deliver_batch(&kept, &|| None)
                .unwrap()
                .iter()
                .all(|r| *r == Response::New(State::Admitted))
        );
        let replies = a
            .deliver_batch(
                &frames.iter().map(Vec::as_slice).collect::<Vec<_>>(),
                &|| None,
            )
            .unwrap();
        for r in replies {
            assert_eq!(r, Response::New(State::Admitted))
        }
    }
    let pool = deve_core::sync::MemoryShare::new(share).follower(
        512 << 20,
        Files::prepare(&a, &d.path().join("runs"), 0, |r| assert_eq!(r.unwrap(), 0)).unwrap(),
    );
    let sink = deve_core::sync::MemoryShare::new(share).follower(
        512 << 20,
        Files::prepare(&b, &e.path().join("runs"), 0, |r| assert_eq!(r.unwrap(), 0)).unwrap(),
    );
    let x = Arc::new(Frozen::capture(&a.reader(), &pool).unwrap());
    let y = Arc::new(Frozen::capture(&b.reader(), &sink).unwrap());

    let repo = support::repo("R1");
    let mut wire = Link {
        sent: [0; 2],
        ends: [(&x, &pool), (&y, &sink)]
            .map(|(cut, p)| Lane::new([8; 32], Dialler, repo, Witness::new(cut, p))),
    };
    let mut versions = Bytes(vec![0; 8192]);
    versions.0[0] = 2;
    wire.send(
        Body::Hello {
            repo,
            versions: versions.clone(),
            message: MESSAGE as u32,
            part: PART as u32,
            items: ITEMS as u32,
            window: WINDOW as u32,
        },
        None,
    );
    let cut = wire.send(x.cut(), None);
    let (mut rx, diff) = Receiver::start(y.clone(), &cut).unwrap();
    let diff = diff.map(|b| wire.reply(b));
    let (mut tx, dir) = Source::start(x.clone(), &y.cut(), diff.as_ref(), 256).unwrap();
    let mut reply = rx.answer(&wire.send(dir, None)).unwrap();
    let mut hint = None;
    let total = n * (2 + depth) + 1;
    for _ in 0..=total {
        let msg = wire.send(tx.advance(reply.as_ref()).unwrap(), None);
        if let Body::Boundary { probes, .. } = msg {
            assert!(probes > 0);
            hint = Some(wire.reply(rx.boundary(&msg).unwrap()));
            break;
        }
        reply = rx.answer(&msg).unwrap().map(|b| wire.reply(b));
    }
    let mut plan = tx.plan(&hint.unwrap(), &versions, 256, WINDOW).unwrap();
    let Body::Plan {
        pages,
        slots,
        bytes,
        position,
        ..
    } = wire.send(plan.declaration().unwrap(), None)
    else {
        unreachable!()
    };
    assert!((missing..=total).contains(&(slots as usize)));
    assert!(pool.usage().1 > 0);
    let grant = wire.sent[0];
    let mut count = 0;
    let mut delivered = 0;
    assert!(pages <= total as u64);
    for index in 0..pages {
        if bytes > PART as u64 {
            wire.send(Body::Ready { index }, Some(grant));
        }
        let page = wire.send(plan.page().unwrap(), None);
        let number = wire.sent[0];
        let Body::Page { slots, mode, .. } = &page else {
            unreachable!()
        };
        let request = (*mode == Mode::Exact).then(|| wire.reply(want(&b.reader(), &page).unwrap()));
        let mut data = Vec::new();
        for i in 0..=(WINDOW / PART) as u64 {
            let Some(part) = plan.part(request.as_ref(), i).unwrap() else {
                break;
            };
            let Body::Part { bytes, .. } = wire.send(part, None) else {
                unreachable!()
            };
            data.extend(bytes.0);
        }
        let mut frames = Vec::new();
        let mut rest = data.as_slice();
        for (i, slot) in slots.iter().enumerate() {
            if let Some(Body::Want { mask }) = &request
                && mask.0[i / 8] & (1 << (i % 8)) == 0
            {
                continue;
            }
            let (frame, tail) = rest.split_at(slot.length as usize);
            assert_eq!(
                op_id(deve_ledger::parse_frame(frame).unwrap().body),
                slot.id
            );
            frames.push(frame);
            rest = tail;
        }
        assert!(rest.is_empty());
        if !frames.is_empty() {
            for response in b.deliver_batch(&frames, &|| None).unwrap() {
                match response {
                    Response::New(State::Admitted) => delivered += 1,
                    Response::Duplicate(_) => {}
                    other => panic!("{other:?}"),
                }
            }
        }
        count += slots.len();
        wire.send(Body::Recorded { page: index }, Some(number));
    }
    assert_eq!(count as u64, slots);
    assert_eq!(delivered, missing);
    assert_eq!(
        wire.send(plan.page().unwrap(), None),
        Body::End { pages, slots }
    );
    assert!(!rx.head_gap().unwrap());
    wire.reply(Body::Done {
        position,
        states: Bytes(vec![1]),
        head_gap: Some(false),
    });
    assert!(wire.ends.iter().all(|l| l.between_units()));
    drop((wire, plan, rx, x, y));
    for p in [pool, sink] {
        let (ram, disk, peak) = p.usage();
        assert_eq!((ram, disk), (0, 0));
        assert!(peak <= share);
        println!("{n} documents, {count} offers, peak run RAM {peak}");
    }
}
#[test]
fn directory_spills() {
    many_documents(260, 4096)
}

#[test]
#[ignore = "release only, exceeds both old comparison ceilings"]
fn beyond_both_ceilings() {
    many_documents(35_001, 4 << 20)
}

#[test]
fn witness_resets_only_at_a_new_plan() {
    use deve_protocol::sync::Scratch as _;
    let (_dir, s) = store();
    let pool = deve_core::sync::MemoryShare::new(72)
        .follower(1 << 20, Files::sweep(&_dir.path().join("runs")).unwrap());
    let cut = Arc::new(Frozen::capture(&s.reader(), &pool).unwrap());
    let mut w = Witness::new(&cut, &pool);
    let id = OpId([3; 32]);
    for scope in [None, Some(0), Some(2)] {
        w.insert(scope, id).unwrap();
        assert_eq!(w.insert(scope, id), Err(Abort::Protocol));
    }
    assert_eq!(pool.usage().1, 0);
}
