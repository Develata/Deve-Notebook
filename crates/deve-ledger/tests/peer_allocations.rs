//! Count a replica clone by the full character chunk it must allocate.
#![cfg(all(feature = "store", feature = "testkit"))]

#[allow(dead_code)]
#[path = "common/allocations.rs"]
mod allocations;
mod common;
mod harness;
mod support;
use deve_ledger as reference_crate;
#[allow(dead_code)]
#[path = "p2d_fixture/group_f.rs"]
mod group_f;

use deve_ledger::store::{DeliverySliceLimits, Options, PeerFrame, Pending, Store};
use deve_ledger::{Response, State};
use harness::{descriptor, frame, insert, node, text_op};
use std::alloc::Layout;
use support::{World, repo};

#[test]
fn full_pool_admits_without_copying_the_replica() {
    let w = World::build();
    let dir = group_f::Directory::new();
    let mut s = Store::create(
        &dir.0,
        &descriptor(),
        repo("R1"),
        Options {
            replica_budget: u64::MAX,
            ..Default::default()
        },
        &|| None,
    )
    .unwrap();
    for name in ["g1", "c0"] {
        s.deliver(&frame(w.get(name)), &|| None).unwrap();
    }
    // One full EgWalker character chunk and a second with space for
    // all the edits. Calibrate against a real clone of this very text.
    let chunk = 4096;
    let seed = text_op(
        &w,
        "c0",
        insert(0, &"a".repeat(chunk + 1)),
        &[],
        &[w.id("c0")],
        7000,
    );
    s.deliver(&frame(&seed), &|| None).unwrap();
    let doc = node(&w, "c0");
    assert_eq!(s.test_hot()[0].0, doc);
    let layouts = [Layout::array::<char>(chunk).unwrap(); 2];
    let replica = s.test_load_text(doc).unwrap();
    let (copy, control) = allocations::with_layouts(layouts, || replica.clone());
    assert_eq!(control.allocations, 1);
    drop((copy, replica));

    let mut tip = seed.id;
    let edits: Vec<_> = (0..256)
        .map(|i| {
            let op = text_op(&w, "c0", insert(0, "b"), &[tip], &[], 7100 + i);
            tip = op.id;
            frame(&op)
        })
        .collect();
    let input: Vec<_> = edits
        .iter()
        .map(|wire| PeerFrame {
            wire,
            received: None,
        })
        .collect();
    let limits = DeliverySliceLimits {
        time: std::time::Duration::MAX,
        ..Default::default()
    };
    let (result, work) = allocations::with_layouts(layouts, || {
        s.deliver_peer_slice(&input, Pending::default(), limits, &|| None)
            .unwrap()
    });
    assert_eq!(
        result.slots,
        vec![Some(Response::New(State::Admitted)); 256]
    );
    assert_eq!(work.allocations, 0);
    s.test_check_hot().unwrap();
}
