use super::*;

#[test]
fn command_on_uninitialized_store() {
    let db = Db::new(&[]);
    let mut e = db.engine();
    for (n, name) in [
        "T1", "T2", "T3", "T4", "T5", "T7", "C6", "AC1", "UN1", "RD1", "AL1", "AL3",
    ]
    .iter()
    .enumerate()
    {
        let raw = unhex(vectors()["commands"][name]["request"].as_str().unwrap());
        let r = RequestV1::decode_command(&raw).unwrap();
        let k = req("D2", n as u8);
        assert_eq!(
            run(&mut e, k, &r),
            CommandSettlement::Settled {
                settlement: Settlement::NotInitialized,
                commit: None
            },
            "{name}"
        );
        e = db.reopen(e);
        absent(&e, k, &r);
    }
    e.close().unwrap();
    assert!(db.open().identity_empty().unwrap());
}

#[test]
fn entry_on_uninitialized_store() {
    let db = Db::new(&[]);
    let mut e = db.engine();
    let [g, t] = ["g1", "t0"].map(fixture);
    for frames in [vec![t.as_slice()], vec![&g, &t], vec![b"bad"]] {
        let k = req("K", 1);
        let r = RequestV1::signed_entry(repo("R1"), &frames).unwrap();
        let session = e.open_session(k.creating_key).unwrap();
        assert!(matches!(
            e.command(&session, k.request_id, &r),
            Err(CommandError::SignedEntry)
        ));
        assert_eq!(entry(&mut e, k, &frames), Settlement::NotInitialized);
        e = db.reopen(e);
        absent(&e, k, &r);
    }
    e.close().unwrap();
    assert!(db.open().identity_empty().unwrap());
}

#[test]
fn genesis_only_entry_settles() {
    let db = Db::new(&[]);
    let mut e = db.engine();
    let g = fixture("g1");
    let Settlement::Receipt(r) = entry(&mut e, req("K", 1), &[&g]) else {
        panic!("genesis")
    };
    assert_eq!(r.state, ReceiptState::Committed);
    e.close().unwrap();
    let s = db.open();
    assert!(s.initialized().unwrap());
    assert_eq!(s.state(&id(&g)).unwrap(), Some(State::Admitted));
    assert_eq!(
        s.request_status(r.key, r.digest).unwrap(),
        RequestStatus::Receipt(r)
    );
}
