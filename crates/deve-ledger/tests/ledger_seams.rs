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
fn large_entry_grows_file_and_resend_returns_recorded_receipt() {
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

#[track_caller]
fn assert_probe_refusal<T>(fault: LockFault, run: impl FnOnce(Options<'_>) -> Result<T>) {
    let barriers = Rc::new(RefCell::new(Vec::new()));
    let seen = barriers.clone();
    let options = Options {
        lock_fault: Some(fault),
        ..Options::default()
    };
    let result = with_crash_observer(
        move |event| {
            if let CrashEvent::Barrier { site, phase, .. } = event
                && matches!(
                    site,
                    "lock_probe"
                        | "write"
                        | "header_with_magic"
                        | "header_without_magic"
                        | "set_len"
                )
            {
                seen.borrow_mut().push((site, phase));
            }
        },
        false,
        || run(options),
    );
    assert!(
        matches!(result, Err(StoreError::LocksUnsupported(_))),
        "{fault:?}"
    );
    assert_eq!(*barriers.borrow(), [("lock_probe", "before")], "{fault:?}");
}

#[test]
fn lock_probe_refuses_creation_before_writes() {
    for fault in [LockFault::Lock, LockFault::Unlock] {
        let dir = Directory::new();
        assert_probe_refusal(fault, |options| {
            Store::create(&dir.0, &descriptor(), repo("R1"), options, CLOCK)
        });
        for file in fs::read_dir(&dir.0).unwrap() {
            assert_eq!(file.unwrap().file_name(), ".ledger.redb.lock");
        }
    }
}

#[test]
fn lock_probe_refuses_open_before_writes() {
    let dir = Directory::new();
    create(&dir).close().unwrap();
    let bytes = || fs::read(dir.0.join("ledger.redb")).unwrap();
    let original = bytes();
    for fault in [LockFault::Lock, LockFault::Unlock] {
        assert_probe_refusal(fault, |options| {
            Store::open(&dir.0, repo("R1"), options, CLOCK)
        });
        assert!(bytes() == original);
    }
}

#[test]
fn lock_probe_refuses_recovery_before_writes() {
    let dir = Directory::new();
    create(&dir).close().unwrap();
    let bytes = || fs::read(dir.0.join("ledger.redb")).unwrap();
    let original = bytes();
    for fault in [LockFault::Lock, LockFault::Unlock] {
        assert_probe_refusal(fault, |options| {
            Store::recover_derived(&dir.0, repo("R1"), options)
        });
        assert!(bytes() == original);
    }
}

mod author {
    use super::*;
    use deve_ledger::store::identity::{AuthorGrants, AuthorRead, Cut, Grants};
    use deve_model::{ActorId, ActorKind, IntentId, Payload};
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    type Entries = Vec<(ActorId, ActorKind)>;

    /// Feeds the grants in this order, and compares every step with the set of
    /// the actors that a live grant names as anything but an external editor.
    fn check_order<'a>(rows: impl IntoIterator<Item = &'a (bool, Entries)>) -> AuthorRead {
        let mut grants = AuthorGrants::default();
        let mut live = false;
        let mut distinct = BTreeSet::new();
        for (revoked, entries) in rows {
            if !revoked {
                live = true;
                distinct.extend(
                    entries
                        .iter()
                        .filter(|(_, kind)| *kind != ActorKind::ExternalEditor)
                        .map(|(actor, _)| *actor),
                );
            }
            let stopped = grants.add(*revoked, entries.iter().copied()).is_break();
            assert_eq!(stopped, distinct.len() > 1);
            assert_eq!(
                grants.read(),
                AuthorRead {
                    has_grant: live,
                    author: (distinct.len() == 1).then(|| *distinct.first().unwrap()),
                }
            );
        }
        grants.read()
    }

    /// Mostly external editors, so that one other actor among them is common.
    fn entry() -> impl Strategy<Value = (ActorId, ActorKind)> {
        let kind = prop_oneof![
            6 => Just(ActorKind::ExternalEditor),
            1 => Just(ActorKind::Person),
            1 => Just(ActorKind::Agent),
            1 => Just(ActorKind::Plugin),
            1 => Just(ActorKind::Peer),
        ];
        ((1u8..5).prop_map(|id| ActorId([id; 32])), kind)
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]
        #[test]
        fn any_grant_order_matches_set(mut rows in prop::collection::vec(
            (any::<u32>(), (any::<bool>(), prop::collection::vec(entry(), 0..5))), 0..8
        )) {
            let expected = check_order(rows.iter().map(|row| &row.1));
            rows.sort_by_key(|row| row.0);
            prop_assert_eq!(check_order(rows.iter().map(|row| &row.1)), expected);
        }
    }

    /// Every sequence of at most four grants that name one or two of two
    /// actors, each as a person or as an external editor, revoked or not.
    #[test]
    fn every_short_history_matches_the_set() {
        let kinds = [ActorKind::Person, ActorKind::ExternalEditor];
        let one = |id| kinds.map(|kind| (ActorId([id; 32]), kind));
        let mut entries: Vec<Entries> = one(1).iter().chain(&one(2)).map(|&e| vec![e]).collect();
        for a in one(1) {
            entries.extend(one(2).map(|b| vec![a, b]));
        }
        let grants: Vec<(bool, Entries)> = [false, true]
            .into_iter()
            .flat_map(|revoked| entries.iter().map(move |e| (revoked, e.clone())))
            .collect();
        assert_eq!(grants.len(), 16);
        let mut histories = 0;
        for len in 0..=4u32 {
            for n in 0..16usize.pow(len) {
                check_order((0..len).map(|i| &grants[n / 16usize.pow(i) % 16]));
                histories += 1;
            }
        }
        assert_eq!(histories, 69_905);
    }

    #[test]
    fn empty_live_grant_counts_without_an_actor() {
        let mut grants = AuthorGrants::default();
        let person = |name| (support::actor(name), ActorKind::Person);
        assert!(grants.add(true, [person("B")]).is_continue());
        assert!(!grants.read().has_grant);
        assert!(grants.add(false, []).is_continue());
        assert_eq!(
            grants.read(),
            AuthorRead {
                has_grant: true,
                author: None
            }
        );
        assert!(grants.add(false, [person("A")]).is_continue());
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

    fn typed(w: &World, id: u64, actor: &str, kind: ActorKind) -> Signed {
        let mut op = grant(w, id, actor).op;
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.authors[0].kind = kind;
        g.authors[0].label = format!("label-{id}");
        harness::signed(op, "R")
    }

    #[test]
    fn only_external_editors_are_absent_from_the_default_binding() {
        let dir = Directory::new();
        let mut store = create(&dir);
        let w = World::build();
        let read = |s: &Store, k, live: bool, unique: Option<&str>| {
            assert_eq!(
                s.identity_author(key(k)).unwrap(),
                AuthorRead {
                    has_grant: live,
                    author: unique.map(support::actor),
                }
            );
        };
        // B5's original signed g1, including E and P. Its display data
        // and both entries remain available in the full identity read.
        deliver(&mut store, w.get("g1"));
        read(&store, "D1", true, Some("P"));
        read(&store, "K", false, None);
        let original = store
            .identity_cut(&Cut::Tip, Grants::Key(key("D1")))
            .unwrap();
        let Payload::Grant(g) = &w.get("g1").op.payload else {
            unreachable!()
        };
        assert_eq!(&original.grants[0].grant, g);

        let typed = |n, name, kind| typed(&w, n, name, kind);
        let e = typed(1100, "E", ActorKind::ExternalEditor);
        let agent = typed(1101, "A", ActorKind::Agent);
        let duplicate = typed(1102, "A", ActorKind::Agent);
        let plugin = typed(1103, "B", ActorKind::Plugin);
        let peer = typed(1104, "B", ActorKind::Peer);
        for (op, unique) in [
            (&e, None),
            (&agent, Some("A")),
            (&duplicate, Some("A")),
            (&plugin, None),
            (&revoke(&w, 1105, &plugin), Some("A")),
            (&peer, None),
            (&revoke(&w, 1106, &agent), None),
            (&revoke(&w, 1107, &duplicate), Some("B")),
            (&revoke(&w, 1108, &peer), None),
        ] {
            deliver(&mut store, op);
            read(&store, "K", true, unique);
        }
        deliver(&mut store, &revoke(&w, 1109, &e));
        read(&store, "K", false, None);
    }

    /// Each entry is judged by itself: an ID that is a person's in one live
    /// grant is not lost to an external editor's entry of the same ID in
    /// another, whichever comes first.
    #[test]
    fn an_actor_is_bound_by_its_entry_as_a_person_beside_one_as_an_editor() {
        let w = World::build();
        let person = typed(&w, 1200, "A", ActorKind::Person);
        let editor = typed(&w, 1201, "A", ActorKind::ExternalEditor);
        let other = typed(&w, 1202, "B", ActorKind::Person);
        let read = |author: Option<&str>| AuthorRead {
            has_grant: true,
            author: author.map(support::actor),
        };
        for order in [[&person, &editor], [&editor, &person]] {
            let dir = Directory::new();
            let mut store = create(&dir);
            deliver(&mut store, w.get("g1"));
            for op in order {
                deliver(&mut store, op);
            }
            assert_eq!(store.identity_author(key("K")).unwrap(), read(Some("A")));
            // The editor's entry does not take its ID out of the two persons.
            deliver(&mut store, &other);
            assert_eq!(store.identity_author(key("K")).unwrap(), read(None));
            deliver(&mut store, &revoke(&w, 1203, &other));
            assert_eq!(store.identity_author(key("K")).unwrap(), read(Some("A")));
            // The editor's entry alone binds nobody.
            deliver(&mut store, &revoke(&w, 1204, &person));
            assert_eq!(store.identity_author(key("K")).unwrap(), read(None));
        }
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
                        row.grant.authors.into_iter().map(|a| (a.actor, a.kind)),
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

mod timing {
    use super::*;
    use deve_ledger::store::{CommitInfo, StoreInspection, inspect_store_copy};
    use deve_model::{IntentId, OpId, Payload};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    const STEP: Duration = Duration::from_millis(7);
    thread_local! {
        static START: Instant = Instant::now();
        static READS: Cell<u32> = const { Cell::new(0) };
    }

    fn tick() -> Instant {
        let n = READS.get();
        READS.set(n + 1);
        START.with(|start| *start + STEP * n)
    }

    #[track_caller]
    fn check(store: &Store, count: u32, reads: u32) {
        assert_eq!(
            store.anchor_check_time(),
            (count > 0).then_some(STEP * count)
        );
        assert_eq!(READS.get(), reads);
    }

    fn anchor(w: &World, n: u64, parent: OpId) -> Signed {
        let mut op = w.get("AN3").op.clone();
        op.intent = IntentId::from_u64(n);
        op.auth_deps = [parent].into();
        let Payload::Anchor(a) = &mut op.payload else {
            unreachable!()
        };
        a.frontier = [parent].into();
        harness::signed(op, "D1")
    }

    fn committed(answer: &Settlement) {
        assert!(
            matches!(answer, Settlement::Receipt(r) if r.state == ReceiptState::Committed),
            "{answer:?}"
        );
    }

    #[derive(Debug, Eq, PartialEq)]
    struct Run {
        entries: Vec<Settlement>,
        woken: Option<CommitInfo>,
        commands: [CommandSettlement; 2],
        rows: StoreInspection,
    }

    fn run(enabled: bool) -> Run {
        let dir = Directory::new();
        let mut store = create(&dir);
        let w = World::build();
        let pin = store.repo();
        READS.set(0);
        if enabled {
            store.time_anchor_checks(tick);
        }
        let on = u32::from(enabled);
        check(&store, 0, 0);
        deliver(&mut store, w.get("g1"));
        let mut entries = Vec::new();
        let second = anchor(&w, 1001, w.id("t0"));
        let wires = [w.get("c0"), w.get("AN3"), w.get("t0"), &second].map(frame);
        let frames = wires.each_ref().map(Vec::as_slice);
        let first = store
            .settle_entry(request(1), pin, digest(&frames), &frames, CLOCK)
            .unwrap();
        committed(&first);
        check(&store, 2 * on, 4 * on);
        entries.push(first);

        // Even delivery of new anchors must leave the last settlement alone.
        deliver(&mut store, &anchor(&w, 1002, w.id("c0")));
        check(&store, 2 * on, 4 * on);
        let batch = frame(&anchor(&w, 1003, w.id("g1")));
        assert_eq!(
            store.deliver_batch(&[&batch], CLOCK).unwrap(),
            [Response::New(State::Admitted)]
        );
        check(&store, 2 * on, 4 * on);

        let wire = frame(w.get("tX"));
        let frames = [wire.as_slice()];
        let no_anchor = store
            .settle_signed_entry(request(2), pin, digest(&frames), &frames, CLOCK)
            .unwrap();
        committed(&no_anchor);
        check(&store, 0, 4 * on);
        entries.push(no_anchor);

        // The initial parked judgment runs no check. The later move wakes it.
        let parked = anchor(&w, 1004, w.id("m1"));
        let wires = [frame(&parked), frame(w.get("m1"))];
        let frames = wires.each_ref().map(Vec::as_slice);
        let (answer, woken) = store
            .settle_entry_with_commit(request(3), pin, digest(&frames), &frames, CLOCK)
            .unwrap();
        committed(&answer);
        assert_eq!(store.state(&parked.id).unwrap(), Some(State::Admitted));
        check(&store, on, 6 * on);
        entries.push(answer);
        let replay = store
            .settle_entry(request(3), pin, digest(&frames), &frames, CLOCK)
            .unwrap();
        assert_eq!(replay, entries[2]);
        check(&store, 0, 6 * on);
        entries.push(replay);

        let cmd = anchor(&w, 1005, w.id("tX"));
        let first = command(&mut store, &cmd).unwrap();
        assert_eq!(store.state(&cmd.id).unwrap(), Some(State::Admitted));
        check(&store, on, 8 * on);
        let resend = command(&mut store, &cmd).unwrap();
        assert_eq!(
            resend,
            CommandSettlement::Settled {
                settlement: recorded(&store, 9, [9; 32], &cmd),
                commit: None
            }
        );
        check(&store, 0, 8 * on);

        let rolled_back = anchor(&w, 1006, w.id("t0"));
        let wires = [frame(&rolled_back), frame(w.get("AN4"))];
        let frames = wires.each_ref().map(Vec::as_slice);
        let rejected = store
            .settle_signed_entry(request(4), pin, digest(&frames), &frames, CLOCK)
            .unwrap();
        assert!(
            matches!(&rejected, Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. }))
        );
        assert_eq!(store.state(&rolled_back.id).unwrap(), None);
        check(&store, 2 * on, 12 * on);
        entries.push(rejected);

        let mismatch = store
            .settle_entry_with_commit(request(5), repo("R2"), [0; 32], &[], CLOCK)
            .unwrap();
        assert_eq!(mismatch, (Settlement::RepositoryMismatch, None));
        check(&store, 0, 12 * on);
        store.close().unwrap();
        let rows = inspect_store_copy(&dir.0.join("ledger.redb"), pin).unwrap();
        Run {
            entries,
            woken,
            commands: [first, resend],
            rows,
        }
    }

    #[test]
    fn only_frontier_checks_are_timed_and_answers_and_rows_match() {
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn settlement_counts_a_previously_parked_anchor() {
        let dir = Directory::new();
        let mut store = create(&dir);
        let w = World::build();
        READS.set(0);
        store.time_anchor_checks(tick);
        deliver(&mut store, w.get("g1"));
        let parked = anchor(&w, 1001, w.id("c0"));
        assert_eq!(
            store.deliver(&frame(&parked), CLOCK).unwrap(),
            Response::New(State::Parked)
        );
        check(&store, 0, 0);
        let wire = frame(w.get("c0"));
        let frames = [wire.as_slice()];
        committed(
            &store
                .settle_signed_entry(request(1), store.repo(), digest(&frames), &frames, CLOCK)
                .unwrap(),
        );
        assert_eq!(store.state(&parked.id).unwrap(), Some(State::Admitted));
        check(&store, 1, 2);
    }
}
