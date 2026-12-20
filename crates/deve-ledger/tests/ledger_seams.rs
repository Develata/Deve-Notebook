//! P6 ledger contracts shared with the host and client.
#![cfg(all(feature = "store", feature = "testkit"))]

mod common;
mod harness;
mod support;

use deve_ledger as reference_crate;
#[allow(dead_code)]
#[path = "p2d_fixture/group_f.rs"]
mod group_f;

use deve_ledger::store::codec::{Detail, ReceiptOp, RequestKey};
use deve_ledger::store::{
    Clock, CommandSettlement, CrashCut, CrashEvent, DeviceSignError, FramePlan, LockFault, Options,
    Prepared, ReceiptState, RequestStatus, Result, Settlement, SettlementFault, Store, StoreError,
    with_crash_observer,
};
use deve_ledger::{Response, State};
use deve_model::{Op, request::RequestV1};
use group_f::Directory;
use harness::{descriptor, frame};
use std::{cell::RefCell, fs, rc::Rc};
use support::{Signed, World, key, repo};

const CLOCK: Clock<'static> = &|| Some(42);

fn create(dir: &Directory) -> Store {
    let options = Options {
        entropy: |out| {
            out.fill(7);
            Ok(())
        },
        ..Options::default()
    };
    Store::create(&dir.0, &descriptor(), repo("R1"), options, CLOCK).unwrap()
}

fn request(n: u8) -> RequestKey {
    RequestKey {
        creating_key: key("D1"),
        request_id: [n; 16],
    }
}

fn deliver(store: &mut Store, op: &Signed) {
    assert_eq!(
        store.deliver(&frame(op), CLOCK).unwrap(),
        Response::New(State::Admitted)
    );
}

impl FramePlan for &Signed {
    fn frame_count(&self) -> usize {
        1
    }
    fn body(&self, index: usize) -> Result<Op> {
        assert_eq!(index, 0);
        Ok(self.op.clone())
    }
    fn sign(
        &mut self,
        index: usize,
        body: &[u8],
    ) -> std::result::Result<[u8; 64], DeviceSignError> {
        assert_eq!(index, 0);
        assert_eq!(body, self.body);
        Ok(self.signature)
    }
}

fn command(store: &mut Store, op: &Signed) -> Result<CommandSettlement> {
    store.settle_command(request(9), repo("R1"), [9; 32], CLOCK, |_| {
        Ok(Prepared::Plan {
            plan: op,
            detail: Detail::None.into(),
        })
    })
}

fn reopen_after_error<T: std::fmt::Debug>(
    dir: &Directory,
    store: Store,
    result: Result<T>,
) -> Store {
    assert!(
        matches!(
            result,
            Err(StoreError::Commit(redb::CommitError::Storage(
                redb::StorageError::Io(_)
            )))
        ),
        "{result:?}"
    );
    assert!(matches!(store.ops(), Err(StoreError::StoreStopped)));
    drop(store);
    Store::open(&dir.0, repo("R1"), Options::default(), CLOCK).unwrap()
}

fn recorded(store: &Store, n: u8, digest: [u8; 32], op: &Signed) -> Settlement {
    let RequestStatus::Receipt(receipt) = store.request_status(request(n), digest).unwrap() else {
        panic!("missing receipt");
    };
    assert_eq!(receipt.state, ReceiptState::Committed);
    assert_eq!(
        receipt.inline_ops,
        [ReceiptOp {
            id: op.id,
            new: true
        }]
    );
    assert_eq!(store.state(&op.id).unwrap(), Some(State::Admitted));
    Settlement::Receipt(receipt)
}

fn assert_counts(store: &Store, admissions: usize) {
    assert_eq!(store.table_rows("dag_log").unwrap().len(), admissions);
    assert_eq!(store.table_rows("requests").unwrap().len(), 1);
}

fn digest(frames: &[&[u8]]) -> [u8; 32] {
    RequestV1::signed_entry(repo("R1"), frames)
        .unwrap()
        .digest()
}

#[test]
fn published_entry_survives_file_growth() {
    let dir = Directory::new();
    let mut store = create(&dir);
    let w = World::build();
    deliver(&mut store, w.get("g1"));
    deliver(&mut store, w.get("c0"));
    let edit = harness::text_op(
        &w,
        "c0",
        harness::insert(0, &"x".repeat(128 * 1024)),
        &[],
        &[w.id("c0")],
        1001,
    );
    let wire = frame(&edit);
    let frames = &[wire.as_slice()];
    let digest = digest(frames);
    let settle = |store: &mut Store| {
        store.settle_signed_entry(request(1), store.repo(), digest, frames, CLOCK)
    };
    let len = || fs::metadata(dir.0.join("ledger.redb")).unwrap().len();
    let before = len();
    store.fail_settlement_at(SettlementFault::PublishedCommit);
    let result = std::thread::scope(|scope| scope.spawn(|| settle(&mut store)).join().unwrap());
    assert!(len() > before);
    let mut store = reopen_after_error(&dir, store, result);
    let answer = recorded(&store, 1, digest, &edit);
    assert_eq!(settle(&mut store).unwrap(), answer);
    assert_counts(&store, 3);
}

#[test]
fn published_command_survives_preliminary_flush() {
    let dir = Directory::new();
    let mut store = create(&dir);
    let w = World::build();
    deliver(&mut store, w.get("g1"));
    let doc = w.get("c0");
    let cuts = Rc::new(RefCell::new(Vec::new()));
    let seen = cuts.clone();
    store.fail_settlement_at(SettlementFault::PublishedCommit);
    let result = with_crash_observer(
        move |event| {
            if let CrashEvent::Barrier {
                site: "sync_data",
                phase: "after",
                cut,
                ..
            } = event
            {
                seen.borrow_mut().push(cut);
            }
        },
        true,
        || command(&mut store, doc),
    );
    assert!(
        cuts.borrow()
            .windows(2)
            .any(|pair| pair == [CrashCut::DuringCommit, CrashCut::Published]),
        "{cuts:?}"
    );
    let mut store = reopen_after_error(&dir, store, result);
    let settlement = recorded(&store, 9, [9; 32], doc);
    assert_eq!(
        command(&mut store, doc).unwrap(),
        CommandSettlement::Settled {
            settlement,
            commit: None
        }
    );
    assert_counts(&store, 2);
}

#[test]
fn published_waiting_claim_is_live_once() {
    let dir = Directory::new();
    let mut store = create(&dir);
    let w = World::build();
    deliver(&mut store, w.get("g1"));
    let wire = frame(w.get("t0"));
    let frames = &[wire.as_slice()];
    let digest = digest(frames);
    let settle =
        |store: &mut Store| store.settle_entry(request(2), store.repo(), digest, frames, CLOCK);
    store.fail_settlement_at(SettlementFault::PublishedCommit);
    let result = settle(&mut store);
    let mut store = reopen_after_error(&dir, store, result);
    assert_eq!(
        store.request_status(request(2), digest).unwrap(),
        RequestStatus::Waiting
    );
    assert_eq!(store.state(&w.id("t0")).unwrap(), None);
    let claim = store.table_rows("requests").unwrap();
    assert_eq!(claim.len(), 1);
    assert_eq!(
        settle(&mut store).unwrap(),
        Settlement::Waiting {
            missing: vec![w.id("c0")]
        }
    );
    assert_eq!(store.table_rows("requests").unwrap(), claim);
    deliver(&mut store, w.get("c0"));
    let answer = settle(&mut store).unwrap();
    assert_eq!(answer, recorded(&store, 2, digest, w.get("t0")));
    assert_eq!(settle(&mut store).unwrap(), answer);
    assert_counts(&store, 3);
}

#[test]
fn lock_probe_refuses_creation_without_publication() {
    for fault in [LockFault::Lock, LockFault::Unlock] {
        let dir = Directory::new();
        let options = Options {
            lock_fault: Some(fault),
            ..Options::default()
        };
        assert!(matches!(
            Store::create(&dir.0, &descriptor(), repo("R1"), options, CLOCK),
            Err(StoreError::LocksUnsupported(_))
        ));
        for file in fs::read_dir(&dir.0).unwrap() {
            assert_eq!(file.unwrap().file_name(), ".ledger.redb.lock");
        }
    }
}

#[test]
fn lock_probe_refuses_open_and_recovery_before_writes() {
    let dir = Directory::new();
    create(&dir).close().unwrap();
    let bytes = || fs::read(dir.0.join("ledger.redb")).unwrap();
    let original = bytes();
    for fault in [LockFault::Lock, LockFault::Unlock] {
        let options = Options {
            lock_fault: Some(fault),
            ..Options::default()
        };
        assert!(matches!(
            Store::open(&dir.0, repo("R1"), options, CLOCK),
            Err(StoreError::LocksUnsupported(_))
        ));
        assert!(bytes() == original);
        assert!(matches!(
            Store::recover_derived(&dir.0, repo("R1"), options),
            Err(StoreError::LocksUnsupported(_))
        ));
        assert!(bytes() == original);
    }
}

mod author {
    use super::*;
    use deve_ledger::store::identity::{AuthorGrants, AuthorRead, Cut, Grants};
    use deve_model::{ActorId, IntentId, Payload};
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    fn check_order(rows: &[(u32, bool, Vec<u8>)]) -> AuthorRead {
        let mut grants = AuthorGrants::default();
        let mut live = 0;
        let mut distinct = BTreeSet::new();
        for (_, revoked, ids) in rows {
            let actors = ids.iter().map(|id| ActorId([*id; 32]));
            if !revoked {
                live += 1;
                distinct.extend(actors.clone());
            }
            assert_eq!(grants.add(*revoked, actors).is_break(), distinct.len() > 1);
            assert_eq!(
                grants.read(),
                AuthorRead {
                    has_grant: live > 0,
                    author: (distinct.len() == 1).then(|| *distinct.first().unwrap()),
                }
            );
        }
        grants.read()
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]
        #[test]
        fn any_grant_order_matches_set(mut rows in prop::collection::vec(
            (any::<u32>(), any::<bool>(), prop::collection::vec(1u8..5, 0..5)), 0..20
        )) {
            let expected = check_order(&rows);
            rows.sort_by_key(|row| row.0);
            prop_assert_eq!(check_order(&rows), expected);
        }
    }

    #[test]
    fn empty_live_grant_counts_without_an_actor() {
        let mut grants = AuthorGrants::default();
        assert!(grants.add(true, [support::actor("B")]).is_continue());
        assert!(!grants.read().has_grant);
        assert!(grants.add(false, []).is_continue());
        assert_eq!(
            grants.read(),
            AuthorRead {
                has_grant: true,
                author: None
            }
        );
        assert!(grants.add(false, [support::actor("A")]).is_continue());
        assert_eq!(grants.read().author, Some(support::actor("A")));
    }

    fn grant(w: &World, id: u64, actor: &str) -> Signed {
        let mut op = w.get("g2").op.clone();
        op.intent = IntentId::from_u64(id);
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.authors[0].actor = support::actor(actor);
        g.lease_term = 1;
        harness::signed(op, "R")
    }

    fn revoke(w: &World, id: u64, grant: &Signed) -> Signed {
        let mut op = w.get("r1").op.clone();
        op.intent = IntentId::from_u64(id);
        op.parents = [grant.id].into();
        let Payload::Revocation(r) = &mut op.payload else {
            unreachable!()
        };
        r.grant = grant.id;
        harness::signed(op, "R")
    }

    #[test]
    fn tip_and_accumulator_agree_through_revocations() {
        let dir = Directory::new();
        let mut store = create(&dir);
        let w = World::build();
        let a = grant(&w, 1001, "A");
        let again = grant(&w, 1002, "A");
        let b = grant(&w, 1003, "B");
        let other = grant(&w, 1004, "B");
        let check = |store: &Store, live: bool, unique: Option<&str>| {
            let k = key("K");
            let rows = store
                .identity_cut(&Cut::Tip, Grants::Key(k))
                .unwrap()
                .grants;
            let mut grants = AuthorGrants::default();
            for row in rows {
                if grants
                    .add(
                        !row.revocations.is_empty(),
                        row.grant.authors.into_iter().map(|a| a.actor),
                    )
                    .is_break()
                {
                    break;
                }
            }
            assert_eq!(
                grants.read(),
                AuthorRead {
                    has_grant: live,
                    author: unique.map(support::actor)
                }
            );
            assert_eq!(store.identity_author(k).unwrap(), grants.read());
        };
        deliver(&mut store, w.get("g1")); // unrelated key
        check(&store, false, None);
        for (op, live, actor) in [
            (&a, true, Some("A")),
            (&again, true, Some("A")),
            (&b, true, None),
            (&revoke(&w, 1005, &b), true, Some("A")),
            (&other, true, None),
            (&revoke(&w, 1006, &a), true, None),
            (&revoke(&w, 1007, &again), true, Some("B")),
            (&revoke(&w, 1008, &other), false, None),
        ] {
            deliver(&mut store, op);
            check(&store, live, actor);
        }
    }

    #[test]
    fn skips_revoked_bodies_and_stops_before_later_rows() {
        let dir = Directory::new();
        let mut store = create(&dir);
        let w = World::build();
        let revoked = w.get("g2");
        deliver(&mut store, revoked);
        deliver(&mut store, w.get("r1"));
        let k = key("K");
        // A revoked body is never needed, even when it is the only grant.
        store.test_edit_raw_row("ops", &revoked.id.0, None).unwrap();
        assert!(!store.identity_author(k).unwrap().has_grant);
        deliver(&mut store, &grant(&w, 1001, "A"));
        deliver(&mut store, &grant(&w, 1002, "B"));
        // An invalid index key sorts after the two decisive grant IDs.
        let mut invalid = k.0.to_vec();
        invalid.extend_from_slice(&[0xff; 33]);
        store
            .test_edit_raw_row("grants_by_grantee", &invalid, Some(&[]))
            .unwrap();
        assert_eq!(
            store.identity_author(k).unwrap(),
            AuthorRead {
                has_grant: true,
                author: None
            }
        );
    }
}
