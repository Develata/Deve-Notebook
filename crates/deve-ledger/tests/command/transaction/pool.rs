use super::*;
use deve_ledger::store::Pending;

fn scan(store: &Store) -> Pending {
    let rows = store.table_rows("pending_frames").unwrap();
    Pending {
        rows: rows.len() as u64,
        bytes: rows.iter().map(|(_, v)| v.len() as u64 - 1).sum(),
    }
}

#[test]
fn command_pool() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0"]);
    let t0 = world.get("t0");
    let wake = text_op(&world, "c0", insert(0, "W"), &[t0.id], &[], 2605);
    let bad = text_op(&world, "c0", insert(99, "late"), &[t0.id], &[], 2606);
    store.deliver(&frame(&wake), CLOCK).unwrap();
    let one = scan(&store);
    assert_eq!(one.rows, 1);
    assert_eq!(store.pending_usage().unwrap(), one);
    let count = Cell::new(0);

    // A refused trial had admitted the parent and woken the waiter.
    verify_rejection(
        command(&mut store, 1, prepare_plan(&[t0, &bad], &count)).unwrap(),
        "OutOfRange",
        Some(Failing {
            index: 1,
            op: Some(bad.id),
        }),
    );
    assert_eq!(scan(&store), one);
    assert_eq!(
        store.pending_usage().unwrap(),
        one,
        "after a refused command"
    );
    let frames = [t0, &bad];
    let Prepared::Plan { mut plan, detail } = prepare_plan(&frames, &count) else {
        unreachable!()
    };
    plan.fail = Some((1, DeviceSignError::SignRefused));
    assert_eq!(
        command(&mut store, 2, Prepared::Plan { plan, detail }).unwrap(),
        CommandSettlement::SignerFailed(DeviceSignError::SignRefused)
    );
    assert_eq!(scan(&store), one);
    assert_eq!(
        store.pending_usage().unwrap(),
        one,
        "after a signer failure"
    );
    assert_eq!(
        command_receipt(command(&mut store, 3, prepare_plan(&[t0], &count)).unwrap()).state,
        ReceiptState::Committed
    );
    assert_eq!(scan(&store), Pending::default());
    assert_eq!(
        store.pending_usage().unwrap(),
        Pending::default(),
        "after a command that wakes"
    );
}

#[derive(Debug, Clone, Copy)]
enum Path {
    Peer,
    Delivery,
    Settlement,
    Command,
}

#[test]
fn rights_signals() {
    use deve_ledger::store::{DeliverySliceLimits, PeerFrame};
    use std::sync::Arc;

    let world = World::build();
    for path in [Path::Peer, Path::Delivery, Path::Settlement, Path::Command] {
        for wake in [false, true] {
            let (_db, mut store) = Database::create();
            deliver(&mut store, &world, &["g1", "c0"]);
            let seen = Arc::new(AtomicUsize::new(0));
            let n = seen.clone();
            store.watch_rights(move || {
                n.fetch_add(1, Ordering::SeqCst);
            });
            if wake {
                assert_eq!(
                    store.deliver(&frame(world.get("r1")), CLOCK).unwrap(),
                    Response::New(State::Parked)
                );
                assert_eq!(seen.swap(0, Ordering::SeqCst), 1);
            }
            for (number, name) in [(1, "t0"), (2, "g2"), (3, "r1")] {
                if wake && name == "r1" {
                    break;
                }
                let op = world.get(name);
                let wire = frame(op);
                match path {
                    Path::Peer => {
                        let slice = store
                            .deliver_peer_slice(
                                &[PeerFrame {
                                    wire: &wire,
                                    received: None,
                                }],
                                Pending::default(),
                                DeliverySliceLimits::default(),
                                CLOCK,
                            )
                            .unwrap();
                        assert_eq!(slice.slots, [Some(Response::New(State::Admitted))]);
                    }
                    Path::Delivery => assert_eq!(
                        store.deliver(&wire, CLOCK).unwrap(),
                        Response::New(State::Admitted)
                    ),
                    Path::Settlement => {
                        let frames = [wire.as_slice()];
                        committed(
                            store
                                .settle_signed_entry(
                                    request("D1", number),
                                    repo("R1"),
                                    digest(&frames),
                                    &frames,
                                    CLOCK,
                                )
                                .unwrap(),
                        );
                    }
                    Path::Command => {
                        let answer =
                            command(&mut store, number, prepare_plan(&[op], &Cell::new(0)))
                                .unwrap();
                        assert_eq!(command_receipt(answer).state, ReceiptState::Committed);
                    }
                }
                assert_eq!(
                    seen.swap(0, Ordering::SeqCst),
                    usize::from(name != "t0"),
                    "{path:?} {name} wake={wake}"
                );
            }
            assert_eq!(store.state(&world.id("r1")).unwrap(), Some(State::Admitted));
            assert_eq!(
                store.waiting_revocations(world.id("g2")).unwrap(),
                Some(vec![])
            );
        }
    }
}
