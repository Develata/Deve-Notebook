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
