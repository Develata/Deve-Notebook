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
    ends: [(Lane<Witness>, Release); 2],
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
        assert!(self.ends[i].0.send(&by[i], &p).unwrap());
        self.ends[1 - i].0.receive(&by[i], &parsed).unwrap();
        let credit = self.ends[1 - i].0.credit(&by[1 - i]).unwrap();
        assert!(self.ends[1 - i].0.send(&by[1 - i], &credit).unwrap());
        self.ends[i]
            .0
            .receive(&by[1 - i], &Push::parse(&credit.to_json()).unwrap())
            .unwrap();
        let Push::Data { body, .. } = parsed else {
            unreachable!()
        };
        if matches!(body, Body::Boundary { .. } | Body::End { .. }) {
            for (_, release) in &self.ends {
                release.clear()
            }
        }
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
        Scratch::new(
            72,
            1 << 24,
            Files::prepare(s, &d.path().join("runs")).unwrap(),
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
            Arc::new(Frozen::capture(&s.reader(), p, &false.into()).unwrap())
        });
        let repo = support::repo("R1");
        let mut wire = Link {
            sent: [0; 2],
            ends: [(&x, &pools[0]), (&y, &pools[1])].map(|(cut, p)| {
                let (w, r) = Witness::new(cut, p);
                (Lane::new([8; 32], Dialler, repo, w), r)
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
        } = wire.send(plan.declaration(), None)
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
        assert!(wire.ends.iter().all(|(l, _)| l.between_units()));
    }
    assert_eq!(a.ops().unwrap(), b.ops().unwrap());
}
