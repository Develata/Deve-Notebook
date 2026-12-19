use super::*;
use crate::identity_store::SubmitError;
use deve_core::{CommandAnswer, DeviceSigner, Engine};
use deve_ledger::store::CommandSettlement;
use deve_model::request::{Command, CommandBase, RequestV1};

#[test]
fn waiting_entry_leaves_no_claim_then_init_succeeds() {
    fixtures(2, 1);
    let dir = TempDir::new().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir(&paths.store).unwrap();
    let r = root(1);
    let mut s = db(&paths.store, &r);
    let waiting = move_frame(s.repo(), 2, person(), OpId::from_u64(99), &[], 3);
    let entry = Entry::new(s.repo(), key(2, 1), vec![waiting]).unwrap();
    let answer = s.settle(&entry, NOW).unwrap();
    s.close().unwrap();
    let s = open(&paths.store, &r);
    assert_eq!(
        s.status(entry.key(), entry.digest()).unwrap(),
        RequestStatus::Unknown
    );
    assert!(s.identity_empty().unwrap());
    assert_eq!(answer, Settlement::NotInitialized);
    s.close().unwrap();
    let (_, grant, _) = created(paths.create().unwrap());
    assert_eq!(
        open(&paths.store, &r).state(&grant).unwrap(),
        Some(State::Admitted)
    );
}

#[test]
fn adopted_empty_store_and_device_signer() {
    fixtures(2, 1);
    let dir = TempDir::new().unwrap();
    let paths = Paths::new(dir.path());
    // Freeze a valid first request without submitting it.
    let mut refuse = |_| Err(crate::init::CardRefused);
    assert!(matches!(
        paths.run(Mode::Create {
            person: None,
            device: None,
            presenter: &mut refuse
        }),
        Err(InitError::Card(_))
    ));
    let mut adopted = Paths::new(dir.path());
    adopted.config = dir.path().join("adopted");
    let pin = paths.pin();
    let Initialized::Adopted { author, device, .. } = adopted.run(Mode::Adopt(pin)).unwrap() else {
        panic!("adopt")
    };
    assert!(!author.has_grant);
    let mut s = open(&paths.store, &root(1));
    let entry = Entry::new(
        pin,
        key(2, 5),
        vec![move_frame(pin, 2, person(), OpId::from_u64(1), &[], 11)],
    )
    .unwrap();
    assert_eq!(s.settle(&entry, NOW).unwrap(), Settlement::NotInitialized);
    s.close().unwrap();
    let s = open(&paths.store, &root(1));
    assert!(s.identity_empty().unwrap());
    let signer = DeviceKey::open(&paths.dev).unwrap();
    assert_eq!(DeviceSigner::public_key(&signer), device);
    let mut engine =
        Engine::new(s, &paths.store, 0, Box::new(signer), Box::new(|| Some(100))).unwrap();
    let request = RequestV1::command(
        pin,
        person(),
        Command::DocCreate {
            parent: NodeId::ROOT,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: Frontier::root(),
                intent: IntentId::from_u64(8),
            },
            name: "doc",
        },
    )
    .unwrap();
    let id = [3; 16];
    let session = engine.open_session(device).unwrap();
    assert_eq!(session.author(), None);
    assert!(matches!(
        engine.command(&session, id, &request).unwrap(),
        CommandAnswer::Settled(CommandSettlement::Settled {
            settlement: Settlement::NotInitialized,
            commit: None
        })
    ));
    engine.close().unwrap();
    let mut s = open(&paths.store, &root(1));
    assert!(s.identity_empty().unwrap());
    submit(&mut s, 2, 1, vec![first(&root(1), 2, 1)]);
    s.close().unwrap();
    let signer = DeviceKey::open(&paths.dev).unwrap();
    let mut engine = Engine::new(
        open(&paths.store, &root(1)),
        &paths.store,
        0,
        Box::new(signer),
        Box::new(|| Some(100)),
    )
    .unwrap();
    let session = engine.open_session(device).unwrap();
    assert_eq!(session.author(), Some(person()));
    let CommandAnswer::Settled(CommandSettlement::Settled { settlement, .. }) =
        engine.command(&session, id, &request).unwrap()
    else {
        panic!("command")
    };
    let op = committed(settlement).inline_ops[0].id;
    engine.close().unwrap();
    let s = open(&paths.store, &root(1));
    deve_ledger::verify_op(
        &s.kept_body(&op).unwrap().unwrap(),
        &device,
        &s.kept_signature(&op).unwrap().unwrap(),
    )
    .unwrap();
}

#[test]
fn rejected_genesis_does_not_block_another_configuration() {
    let dir = TempDir::new().unwrap();
    let r = root(1);
    let mut s = db(dir.path(), &r);
    let mut invalid = deve_ledger::decode_body(parse_frame(&first(&r, 2, 1)).unwrap().body)
        .unwrap()
        .op;
    let Payload::Grant(g) = &mut invalid.payload else {
        unreachable!()
    };
    g.grantee = r.public_key();
    let bad = Entry::new(s.repo(), key(2, 1), vec![frame(&invalid, 1)]).unwrap();
    let Settlement::Receipt(rejected) = s.settle(&bad, NOW).unwrap() else {
        panic!("receipt")
    };
    assert!(
        matches!(&rejected.state, ReceiptState::Rejected {code, ..} if code == "Malformed{grantee}")
    );
    s.close().unwrap();
    let mut s = open(dir.path(), &r);
    assert!(s.empty().unwrap());
    assert_eq!(
        s.status(bad.key(), bad.digest()).unwrap(),
        RequestStatus::Receipt(rejected.clone())
    );
    let good = first(&r, 5, 2);
    submit(&mut s, 5, 2, vec![good.clone()]);
    s.close().unwrap();
    let mut s = open(dir.path(), &r);
    assert_eq!(s.state(&id(&good)).unwrap(), Some(State::Admitted));
    assert_eq!(s.settle(&bad, NOW).unwrap(), Settlement::Receipt(rejected));
    let other = Entry::new(s.repo(), key(2, 3), vec![first(&r, 2, 3)]).unwrap();
    assert!(matches!(
        s.settle(&other, NOW),
        Err(SubmitError::InitLedgerNotEmpty)
    ));
    s.close().unwrap();
    assert_eq!(
        open(dir.path(), &r)
            .status(other.key(), other.digest())
            .unwrap(),
        RequestStatus::Unknown
    );
}
