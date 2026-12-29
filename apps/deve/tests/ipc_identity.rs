//! The identity seam over IPC gives the ledger's own answers (P6, "init and
//! the identity commands"; N9).
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;
use common::{
    Fixture, descriptor, deve,
    host::{
        grant::{grant_op, signed},
        run,
    },
    relay::{Fate, behind, method},
    spawned::Spawner,
    upload::short_messages,
};
use deve_app::{
    device::{DeviceKey, KeyStore},
    identity_ipc::{HostError, HostPlace, HostStore},
    identity_store::{CutError, Entry, IdentityStore, Opener, SeamCut, SeamError, SubmitError},
    init::{self, Initialized, Launch, Locations, Mode, Progress},
    root_file::{self, UnlockOptions},
    root_payload::RootPayload,
};
use deve_ledger::store::{
    Clock, ReceiptState, RequestStatus, Settlement, StoreError,
    codec::RequestKey,
    identity::{AuthorRead, Cut, Grants},
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Frontier, Op, OpId, Payload, Revocation, RevocationReason,
    SignerKey,
};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

const NOW: Clock<'static> = &|| Some(1);

fn place(f: &Fixture, exe: &Path) -> HostPlace {
    HostPlace {
        exe: exe.to_owned(),
        device_dir: f.device.clone(),
        runtime_dir: Some(f.run.clone()),
        until: None,
    }
}

/// The seam on the host that the test already runs: nothing is started.
fn seam(f: &Fixture) -> HostStore {
    place(f, deve()).open(&f.store, f.repo).unwrap()
}

fn key_of(n: u8) -> SignerKey {
    deve_ledger::public_key(&[n; 32])
}

fn actor(n: u8) -> ActorId {
    ActorId([n; 32])
}

fn id_of(op: &Op) -> OpId {
    deve_ledger::op_id(&deve_ledger::encode(op))
}

fn grant_to(f: &Fixture, n: u8, parents: &[OpId], key: SignerKey, actors: &[ActorId]) -> Op {
    let mut op = grant_op(f.repo, key, n, parents.iter().copied().collect());
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!("a grant")
    };
    grant.authors = actors
        .iter()
        .map(|&actor| AuthorEntry {
            actor,
            kind: ActorKind::Agent,
            // Long enough that a few dozen authors are over one small message.
            label: "l".repeat(100),
        })
        .collect();
    op
}

/// The same grant, with `actors` as external editors.
fn with_editors(op: Op, actors: &[ActorId]) -> Op {
    with_kind(op, ActorKind::ExternalEditor, actors)
}

/// The same grant, with `actors` of this kind.
fn with_kind(mut op: Op, kind: ActorKind, actors: &[ActorId]) -> Op {
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!("a grant")
    };
    for author in &mut grant.authors {
        if actors.contains(&author.actor) {
            author.kind = kind;
        }
    }
    op
}

fn revoke(f: &Fixture, n: u8, parents: &[OpId], grant: OpId) -> Op {
    let mut op = grant_op(f.repo, f.key(), n, parents.iter().copied().collect());
    op.payload = Payload::Revocation(Revocation {
        grant,
        reason: RevocationReason::Revoked,
    });
    op
}

fn entry(f: &Fixture, request: u8, op: &Op) -> Entry {
    let key = RequestKey {
        creating_key: f.key(),
        request_id: [request; 16],
    };
    Entry::new(f.repo, key, vec![signed(op)]).unwrap()
}

fn commit(store: &mut impl IdentityStore, e: &Entry) {
    match store.settle(e, NOW) {
        Ok(Settlement::Receipt(r)) if r.state == ReceiptState::Committed && e.matches(&r) => {}
        other => panic!("{other:?}"),
    }
}

/// Grants of every shape the author read tells apart, and what each query names.
struct Ledger {
    keys: Vec<SignerKey>,
    grants: Vec<OpId>,
    revocation: OpId,
    /// A cut before the revocations.
    earlier: Frontier,
}

fn build(f: &Fixture, store: &mut impl IdentityStore) -> Ledger {
    let genesis = f.genesis();
    let mut head = genesis;
    let mut grants = vec![genesis];
    let mut request = 10;
    let mut add = |store: &mut dyn FnMut(&Entry), op: &Op| {
        request += 1;
        store(&entry(f, request, op));
        id_of(op)
    };
    let mut send = |e: &Entry| commit(store, e);
    // One actor over two grants; two actors in one; a key that loses its only
    // grant; a key with one live and one twice-revoked grant; a wide grant; an
    // actor beside an external editor; one of two that is an external editor
    // too; the same alone; and one that only its entry as an editor is left of.
    for (n, key, actors, editors) in [
        (20, key_of(11), vec![actor(1)], vec![]),
        (21, key_of(11), vec![actor(1)], vec![]),
        (22, key_of(12), vec![actor(1), actor(2)], vec![]),
        (23, key_of(13), vec![actor(1)], vec![]),
        (24, key_of(14), vec![actor(1)], vec![]),
        (25, key_of(14), vec![actor(2)], vec![]),
        (26, key_of(16), (1..=40).map(actor).collect(), vec![]),
        (27, key_of(17), vec![actor(1), actor(2)], vec![actor(1)]),
        (28, key_of(18), vec![actor(1), actor(2)], vec![actor(1)]),
        (29, key_of(18), vec![actor(1)], vec![]),
        (33, key_of(19), vec![actor(1)], vec![]),
        (34, key_of(19), vec![actor(1)], vec![actor(1)]),
        (35, key_of(20), vec![actor(1)], vec![]),
        (36, key_of(20), vec![actor(1)], vec![actor(1)]),
    ] {
        let op = with_editors(grant_to(f, n, &[head], key, &actors), &editors);
        head = add(&mut send, &op);
        grants.push(head);
    }
    let earlier: Frontier = [head].into_iter().collect();
    let lost = add(&mut send, &revoke(f, 30, &[head], grants[4]));
    // Two revocations of one grant, neither past the other.
    let first = add(&mut send, &revoke(f, 31, &[lost], grants[6]));
    let _second = add(&mut send, &revoke(f, 32, &[lost], grants[6]));
    let _person = add(&mut send, &revoke(f, 37, &[lost], grants[13]));
    let keys = [11, 12, 13, 14, 15, 16, 17, 18, 19, 20]
        .into_iter()
        .map(key_of)
        .chain([f.key()])
        .collect();
    Ledger {
        keys,
        grants,
        revocation: first,
        earlier,
    }
}

type Answers = (Vec<AuthorRead>, Vec<SeamCut>);

fn answers(store: &impl IdentityStore, l: &Ledger) -> Answers {
    let authors = l.keys.iter().map(|&k| store.author(k).unwrap()).collect();
    let cuts: Vec<Cut> = vec![Cut::Tip, Cut::Frontier(l.earlier.clone())];
    let mut selections = vec![
        Grants::None,
        Grants::One(l.revocation),
        Grants::One(OpId([0xEE; 32])),
    ];
    selections.extend(l.grants.iter().map(|&g| Grants::One(g)));
    selections.extend(l.keys.iter().map(|&k| Grants::Key(k)));
    let cuts = cuts
        .iter()
        .flat_map(|at| selections.iter().map(move |&g| store.cut(at, g).unwrap()))
        .collect();
    (authors, cuts)
}

#[test]
fn the_seam_reads_the_ledgers_own_cuts_and_authors_however_the_rows_are_cut() {
    run(async {
        // Every row cut at every element, then pages of the default size.
        for units in [Some(1), None] {
            let f = Fixture::initialized();
            let host = f.start_with(move |config, _| {
                if let Some(units) = units {
                    config.reads.units.grants = units;
                }
            });
            let mut ipc = seam(&f);
            let ledger = build(&f, &mut ipc);
            let over_ipc = answers(&ipc, &ledger);
            ipc.close().unwrap();
            drop(host);

            let store = f.open();
            let direct = answers(&store, &ledger);
            store.close().unwrap();
            assert_eq!(over_ipc, direct, "units {units:?}");

            // The shapes are all there.
            let read = |has_grant, author: Option<ActorId>| AuthorRead { has_grant, author };
            assert_eq!(
                direct.0[..10],
                [
                    read(true, Some(actor(1))),
                    read(true, None),
                    read(false, None),
                    read(true, Some(actor(1))),
                    read(false, None),
                    read(true, None),
                    read(true, Some(actor(2))),
                    read(true, None),
                    read(true, Some(actor(1))),
                    read(true, None),
                ]
            );
            let twice = direct
                .1
                .iter()
                .flat_map(|cut| &cut.grants)
                .filter(|g| g.revocations.len() == 2)
                .count();
            assert!(twice > 0, "a grant with two revocations");
        }
    });
}

/// What happens once, between two pages of a listing.
type Between = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

#[test]
fn adopt_returns_the_devices_author_from_pages_of_one_row() {
    run(async {
        let mut f = Fixture::initialized();
        let genesis = f.genesis();
        f.device = f.base.path().join("device-b");
        DeviceKey::open_or_create(&f.device).unwrap();
        let between = Between::default();
        let due = between.clone();
        // Adopt reads through a relay, and the test writes to the host itself.
        let (front, _) = behind(&mut f, move |text| {
            // A page token: the first page is read, and has fixed the version.
            if method(text) == "identity.grants" && text.contains(r#""page":"#) {
                let act = due.lock().unwrap().take();
                act.into_iter().for_each(|act| act());
            }
            Fate::Pass
        });
        let _host = f.start_with(|config, _| config.reads.units.grants = 1);
        let mut ipc = seam(&f);
        // The repository's root file, as its owner's machine would hold it.
        let passphrase = || "public-ipc-adopt-test".to_owned().into();
        let root = f.base.path().join("root.age");
        let payload = RootPayload::from_seed(&[9; 32], [2; 16]);
        root_file::seal(&root, &payload.encode(), passphrase()).unwrap();
        let config = f.base.path().join("config");
        let device = f.device.clone();
        let adopt = || {
            let places = Locations {
                device: &device,
                config: &config,
                root: &root,
                store: &f.store,
            };
            let launch = Launch {
                exe: deve(),
                runtime_dir: Some(&front.run),
            };
            let mode = Mode::Adopt(f.repo);
            let mut ask = |_| Some(passphrase());
            let options = UnlockOptions::STANDARD;
            let out = init::init(
                &places,
                mode,
                &mut ask,
                options,
                launch,
                &Progress::default(),
            );
            let Ok(Initialized::Adopted { author, .. }) = out else {
                panic!("{out:?}")
            };
            author
        };
        let read = |has_grant, author: Option<ActorId>| AuthorRead { has_grant, author };

        // None of the grants names this device yet.
        assert_eq!(adopt(), read(false, None));
        let key = DeviceKey::open(&device).unwrap().public_key();
        // A live grant containing only external editors still names this
        // device. Neither a cut nor adopt may lose that grant on an empty
        // page of candidates. Its two entries are on separate pages.
        let two = [actor(3), actor(4)];
        let editors = with_editors(grant_to(&f, 58, &[genesis], key, &two), &two);
        commit(&mut ipc, &entry(&f, 58, &editors));
        let mut head = id_of(&editors);
        assert_eq!(adopt(), read(true, None));
        assert_eq!(
            ipc.cut(&Cut::Tip, Grants::Key(key)).unwrap().grants[0].id,
            head
        );

        let mixed = grant_to(&f, 59, &[head], key, &[actor(1), actor(3)]);
        let mixed = with_kind(with_editors(mixed, &two), ActorKind::Person, &[actor(1)]);
        commit(&mut ipc, &entry(&f, 59, &mixed));
        head = id_of(&mixed);
        assert_eq!(adopt(), read(true, Some(actor(1))));

        let mut grant = |ipc: &mut HostStore, n: u8, actors: &[ActorId]| {
            let op = grant_to(&f, n, &[head], key, actors);
            commit(ipc, &entry(&f, n, &op));
            head = id_of(&op);
            head
        };
        grant(&mut ipc, 60, &[actor(1)]);
        assert_eq!(adopt(), read(true, Some(actor(1))));
        grant(&mut ipc, 61, &[actor(1)]);
        assert_eq!(
            adopt(),
            read(true, Some(actor(1))),
            "one actor in three grants"
        );
        let second = grant(&mut ipc, 62, &[actor(2)]);
        assert_eq!(adopt(), read(true, None), "two actors");
        // Its revocation comes between two pages of the next adopt, which keeps
        // the version of its first page. Only a fresh read has the revocation,
        // a row, and so a page, of its own.
        let mut other = seam(&f);
        let late = entry(&f, 63, &revoke(&f, 63, &[second], second));
        *between.lock().unwrap() = Some(Box::new(move || commit(&mut other, &late)));
        assert_eq!(adopt(), read(true, None), "the version of the first page");
        assert!(between.lock().unwrap().is_none(), "no second page");
        assert_eq!(adopt(), read(true, Some(actor(1))));
        ipc.close().unwrap();
    });
}

#[test]
fn more_heads_than_a_message_names_are_registered_and_paged() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut ipc = seam(&f);
        let genesis = f.genesis();
        // Concurrent grants: every one is a governance head.
        let mut heads = Vec::new();
        for n in 0..70 {
            let op = grant_to(&f, 40 + n, &[genesis], key_of(20), &[actor(3)]);
            commit(&mut ipc, &entry(&f, 40 + n, &op));
            heads.push(id_of(&op));
        }
        let at = Cut::Frontier(heads.iter().copied().collect());
        let tip = ipc.cut(&Cut::Tip, Grants::None).unwrap();
        let named = ipc.cut(&at, Grants::Key(key_of(20))).unwrap();
        ipc.close().unwrap();
        drop(host);

        let store = f.open();
        assert_eq!(
            tip,
            IdentityStore::cut(&store, &Cut::Tip, Grants::None).unwrap()
        );
        assert_eq!(
            named,
            IdentityStore::cut(&store, &at, Grants::Key(key_of(20))).unwrap()
        );
        store.close().unwrap();
        assert_eq!(tip.heads.len(), 70);
        assert_eq!(named.grants.len(), 70);
    });
}

#[test]
fn every_settlement_comes_back_as_the_ledger_records_it() {
    run(async {
        let f = Fixture::initialized();
        // The smallest message a host takes: the wide grant goes up in parts.
        let host = f.start_with(|config, _| short_messages(&mut config.limits.wire));
        let mut ipc = seam(&f);
        let genesis = f.genesis();
        assert!(!ipc.empty().unwrap());

        let actors: Vec<ActorId> = (1..=2200u32)
            .map(|n| {
                let mut id = [0; 32];
                id[..4].copy_from_slice(&n.to_be_bytes());
                ActorId(id)
            })
            .collect();
        let wide = entry(&f, 50, &grant_to(&f, 50, &[genesis], key_of(30), &actors));
        assert!(wide.encoded_len() > 256 << 10);
        commit(&mut ipc, &wide);

        // Refused and recorded: a grant that no root key signed.
        let mut forged = grant_to(&f, 51, &[genesis], key_of(31), &[actor(1)]);
        forged.signer = key_of(8);
        let body = deve_ledger::encode(&forged);
        let frame = deve_ledger::encode_frame(&body, &deve_ledger::sign_op(&[8; 32], &body));
        let key = RequestKey {
            creating_key: f.key(),
            request_id: [51; 16],
        };
        let forged = Entry::new(f.repo, key, vec![frame]).unwrap();
        let Ok(Settlement::Receipt(rejected)) = ipc.settle(&forged, NOW) else {
            panic!("a recorded rejection")
        };
        assert!(
            matches!(rejected.state, ReceiptState::Rejected { .. }),
            "{rejected:?}"
        );

        // Refused with a code that carries a value: authors out of order.
        let unsorted = grant_to(&f, 56, &[genesis], key_of(34), &[actor(2), actor(1)]);
        let unsorted = entry(&f, 56, &unsorted);
        let Ok(Settlement::Receipt(malformed)) = ipc.settle(&unsorted, NOW) else {
            panic!("a recorded rejection")
        };
        assert!(
            matches!(&malformed.state, ReceiptState::Rejected { code, .. } if code.starts_with("Malformed")),
            "{malformed:?}"
        );

        // Waiting on a parent that nothing admitted.
        let ghost = OpId([0xEE; 32]);
        let waiting = entry(&f, 52, &grant_to(&f, 52, &[ghost], key_of(32), &[actor(1)]));
        assert_eq!(
            ipc.settle(&waiting, NOW).unwrap(),
            Settlement::Waiting {
                missing: vec![ghost]
            }
        );

        // The same request ID for another request.
        let other = entry(
            &f,
            50,
            &grant_to(&f, 53, &[genesis], key_of(33), &[actor(1)]),
        );
        assert_eq!(
            ipc.settle(&other, NOW).unwrap(),
            Settlement::RequestConflict
        );

        // A first grant on a ledger that has one.
        let first = entry(&f, 54, &grant_to(&f, 54, &[], f.key(), &[actor(1)]));
        assert!(matches!(
            ipc.settle(&first, NOW),
            Err(SubmitError::InitLedgerNotEmpty)
        ));

        let asked = [&wide, &forged, &waiting, &other, &first, &unsorted];
        let statuses: Vec<RequestStatus> = asked
            .iter()
            .map(|e| ipc.status(e.key(), e.digest()).unwrap())
            .collect();

        // Another device's request is not this session's to read or to send.
        let theirs = RequestKey {
            creating_key: key_of(9),
            request_id: [55; 16],
        };
        assert!(matches!(
            ipc.status(theirs, [0; 32]),
            Err(SeamError::Host(HostError::ForeignKey))
        ));
        let theirs = Entry::new(f.repo, theirs, wide.frames().to_vec()).unwrap();
        assert!(matches!(
            ipc.settle(&theirs, NOW),
            Err(SubmitError::Host(HostError::ForeignKey))
        ));
        assert!(matches!(
            ipc.cut(&Cut::Frontier([ghost].into_iter().collect()), Grants::None),
            Err(CutError::UnknownBase(None))
        ));
        ipc.close().unwrap();
        drop(host);

        let store = f.open();
        for (e, over_ipc) in asked.iter().zip(&statuses) {
            let direct = IdentityStore::status(&store, e.key(), e.digest()).unwrap();
            assert_eq!(*over_ipc, direct, "{:?}", e.key().request_id[0]);
        }
        store.close().unwrap();
        assert!(matches!(statuses[0], RequestStatus::Receipt(_)));
        assert_eq!(statuses[1], RequestStatus::Receipt(rejected));
        assert_eq!(statuses[2], RequestStatus::Waiting);
        assert_eq!(statuses[3], RequestStatus::RequestConflict);
        assert_eq!(statuses[4], RequestStatus::Unknown);
        assert_eq!(statuses[5], RequestStatus::Receipt(malformed));
    });
}

#[test]
fn a_host_is_started_for_a_store_that_is_there_or_is_to_be_made() {
    run(async {
        let f = Fixture::empty();
        let spawner = Spawner::new(f.base.path());
        // Nothing to open: the start refusal is the ledger's own error.
        assert!(matches!(
            place(&f, &spawner.exe).open(&f.store, f.repo),
            Err(SeamError::Store(StoreError::StoreMissing))
        ));
        let made = place(&f, &spawner.exe)
            .create(&f.store, &descriptor(), f.repo)
            .unwrap();
        assert!(made.empty().unwrap());
        assert_eq!(made.repo(), f.repo);
        made.close().unwrap();
        assert_eq!(
            spawner.pids().len(),
            1,
            "one listener answers both requests"
        );
    });
}
