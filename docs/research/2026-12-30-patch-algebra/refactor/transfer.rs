//! Production comparison and offering workers in process. No socket or handshake.
use crate::fixture::*;
use deve_core::{
    At, Engine, Scope,
    sync::{self, Frozen, MemoryShare, Offers, Receiver, Source, Spill, Tape},
};
use deve_model::{
    request::Command,
    wire::{
        Bytes,
        sync::{Body, Mode},
    },
};
use std::sync::Arc;

struct NoSpill;
impl Spill for NoSpill {
    fn open(&self) -> Result<Box<dyn Tape>, sync::Error> {
        Err(sync::Error::Limit)
    }
}

pub(super) fn plan(a: &Engine, b: &Engine, slots: usize) -> Offers {
    let freeze = |e: &Engine| {
        let pool = MemoryShare::new(4 << 20).follower(0, NoSpill);
        Arc::new(Frozen::capture(&e.test_reader(), &pool).unwrap())
    };
    let (x, y) = (freeze(a), freeze(b));
    let (mut rx, diff) = Receiver::start(y.clone(), &x.cut()).unwrap();
    let (mut tx, dir) = Source::start(x, &y.cut(), diff.as_ref(), 256).unwrap();
    let mut reply = rx.answer(&dir).unwrap();
    for _ in 0..128 {
        let step = tx.advance(reply.as_ref()).unwrap();
        if matches!(step, Body::Boundary { .. }) {
            let hint = rx.boundary(&step).unwrap();
            let mut versions = Bytes(vec![0; 8192]);
            versions.0[0] = 2;
            return tx.plan(&hint, &versions, slots, 2 << 20).unwrap();
        }
        reply = rx.answer(&step).unwrap();
    }
    panic!("no boundary")
}

pub(super) fn page(p: &mut Offers, b: &Engine, count: usize) -> Vec<Vec<u8>> {
    // Exact pages can offer known originals. Only the selected slots travel.
    for _ in 0..32 {
        let message = p.page().unwrap();
        let Body::Page { mode, slots, .. } = &message else {
            panic!("{message:?}")
        };
        let want = (*mode == Mode::Exact).then(|| sync::want(&b.test_reader(), &message).unwrap());
        let selected: Vec<_> = slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                let take = match &want {
                    Some(Body::Want { mask }) => mask.0[i / 8] & (1 << (i % 8)) != 0,
                    None => true,
                    _ => unreachable!(),
                };
                take.then_some(slot)
            })
            .collect();
        if selected.is_empty() {
            assert_eq!(p.part(want.as_ref(), 0).unwrap(), None);
            continue;
        }
        assert_eq!(selected.len(), count, "{message:?} {want:?}");
        let Some(Body::Part {
            bytes: Bytes(raw), ..
        }) = p.part(want.as_ref(), 0).unwrap()
        else {
            panic!("expected a nonempty page")
        };
        assert_eq!(p.part(want.as_ref(), 1).unwrap(), None);
        let mut bytes = raw.as_slice();
        let mut frames = vec![];
        for slot in selected {
            let (frame, tail) = bytes.split_at(slot.length as usize);
            assert_eq!(id(frame), slot.id);
            frames.push(frame.to_vec());
            bytes = tail;
        }
        assert!(bytes.is_empty());
        return frames;
    }
    panic!("no selected page")
}

#[derive(Debug, PartialEq)]
enum Route {
    Page,
    Slice,
    Reverse,
    Together,
}

fn roundtrip(route: Route) {
    let source = format!("source-{route:?}");
    let sink = format!("sink-{route:?}");
    let mut a = open(&source, true);
    let mut b = open(&sink, true);
    let (d, text) = create(&mut a, 100);
    let setup = page(&mut plan(&a, &b, 2), &b, 2);
    receive(&mut b, &setup, 2, false);
    assert_eq!(view(&mut b, d, MAIN, At::Tip), state(true, true));
    let mut old = vec![text];
    let mut bookmarks = Vec::new();
    let mut cmd = undo(base(110, [text]), 100);
    for (n, after) in [(3, false), (4, true)] {
        let stream = a.subscribe(MAIN, Scope::Document(d)).unwrap();
        let r = submit(&mut a, n, cmd);
        assert_eq!(r.op_count, 2);
        let ids = [r.inline_ops[0].id, r.inline_ops[1].id];
        let event = stream.try_recv().unwrap();
        assert_eq!(
            event.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
            ids
        );
        assert!(stream.try_recv().is_err());
        drop(stream);
        assert_eq!(view(&mut a, d, MAIN, At::Tip), state(after, after));
        let width = if route == Route::Page { 1 } else { 2 };
        let mut offers = plan(&a, &b, if width == 1 { 1 } else { 16 });
        let mut raw = page(&mut offers, &b, width);
        drop(offers);
        if route == Route::Reverse {
            raw.reverse();
        }
        if route == Route::Together {
            receive(&mut b, &raw, 2, false);
        } else {
            let stream = b.subscribe(MAIN, Scope::Document(d)).unwrap();
            receive(&mut b, &raw, 1, false);
            let first = id(&raw[0]);
            let i = ids.iter().position(|x| *x == first).unwrap();
            let partial = if i == 0 {
                state(after, !after)
            } else {
                state(!after, after)
            };
            let event = stream.try_recv().unwrap();
            assert_eq!(event.admissions.len(), 1);
            assert_eq!(event.admissions[0].id, first);
            assert!(stream.try_recv().is_err());
            drop(stream);
            assert_eq!(view(&mut b, d, MAIN, At::Tip), partial);
            b = reopen(b, &sink);
            assert_eq!(view(&mut b, d, MAIN, At::Tip), partial);
            receive(&mut b, &raw[..1], 1, true);
            assert_eq!(view(&mut b, d, MAIN, At::Tip), partial);
            // A fresh comparison, not a saved assumption about the interrupted transfer.
            let missing = page(&mut plan(&a, &b, 1), &b, 1);
            assert_eq!(id(&missing[0]), ids[1 - i]);
            receive(&mut b, &missing, 1, false);
            println!(
                "{route:?} after={} first={} durable={partial:?}",
                after,
                ["tree", "text"][i]
            );
        }
        b = reopen(b, &sink);
        assert_eq!(view(&mut b, d, MAIN, At::Tip), state(after, after));
        assert!(matches!(
            plan(&a, &b, 2).page().unwrap(),
            Body::End { slots: 0, .. }
        ));
        assert_eq!(
            view(&mut b, d, MAIN, At::Frontier(ids.into())),
            state(after, after)
        );
        // Keep the complete previous data version and select just one new control.
        for i in [0, 1] {
            let heads = old.iter().copied().chain([ids[i]]).collect();
            let heads = b
                .test_reader()
                .at_cut(|c| c.maximal_l(&heads))
                .unwrap()
                .unwrap();
            let expected = if i == 0 {
                state(after, !after)
            } else {
                state(!after, after)
            };
            assert_eq!(view(&mut b, d, MAIN, At::Frontier(heads.clone())), expected);
            if route == Route::Together {
                let k = bookmarks.len() as u8 + 10;
                let anchor = submit(
                    &mut b,
                    k,
                    Command::AnchorCreate {
                        base: base(u64::from(k), heads),
                        name: "partial",
                        message: "",
                    },
                );
                assert_eq!(anchor.op_count, 1);
                bookmarks.push((anchor.inline_ops[0].id, expected));
            }
        }
        old = ids.to_vec();
        cmd = redo(base(111, ids), &ids);
    }
    if route == Route::Together {
        assert_eq!(bookmarks.len(), 4);
        b = reopen(b, &sink);
        for (id, expected) in bookmarks {
            assert_eq!(view(&mut b, d, MAIN, At::Anchor(id)), expected);
        }
        assert_eq!(view(&mut b, d, MAIN, At::Tip), state(true, true));
    }
    a.close().unwrap();
    b.close().unwrap();
}

#[test]
fn split_offer() {
    roundtrip(Route::Page);
}
#[test]
fn split_inside_one_offer() {
    roundtrip(Route::Slice);
}
#[test]
fn reversed_intake() {
    roundtrip(Route::Reverse);
}
#[test]
fn single_transaction_still_allows_partial_history() {
    roundtrip(Route::Together);
}
