use epoch_model::durable::*;
#[test]
fn crash_each_record() {
    for w in 2..=3 {
        println!("{w} voters {:?}", explore(w))
    }
}
#[test]
fn storage_controls() {
    use Break::*;
    let before = Disk {
        votes: 3,
        archived: true,
        issued: true,
        published: true,
        written: true,
        ..Disk::default()
    };
    let ready = Disk {
        verified: true,
        append: true,
        ..before
    };
    let after = ready.step(2, None).unwrap();
    for (fault, source) in [
        (
            EarlySwitch,
            Disk {
                bad: true,
                ..before
            },
        ),
        (EarlyDelete, ready),
        (
            StaleSwitch,
            Disk {
                pinned: true,
                ..ready
            },
        ),
        (
            StaleBatch,
            Disk {
                fork: true,
                deleted: 1,
                ..after
            },
        ),
        (LoseTail, ready),
        (
            WholeSegment,
            Disk {
                mixed: true,
                ..after
            },
        ),
        (
            NoReceipt,
            Disk {
                archived: false,
                ..ready
            },
        ),
    ] {
        let broken = source.step(2, fault).unwrap().crash(fault);
        assert!(!source.valid_step(broken), "{fault:?}");
        if let Some(ok) = source.step(2, None) {
            assert!(source.valid_step(ok))
        }
    }
    let forked = Disk {
        fork: true,
        ..after
    };
    assert!(forked.crash(None).step(2, None).is_none());
    assert!(forked.crash(ForgetFork).step(2, None).is_some());
}
