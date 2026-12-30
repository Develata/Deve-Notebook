use super::*;
use deve_core::{CommitEvent, Node, ReadError, TextChange, ViewDelta};
use deve_ledger::Ledger;
use deve_ledger::store::{
    DeliveryBudget, RequestStatus, StoreError, ViewUpdateFault, ViewUpdatePoint,
    with_view_update_fault,
};
use deve_model::{ActorId, Target};
use proptest::prelude::*;
use std::collections::BTreeMap;

#[test]
fn anchor_check_time_is_for_the_last_settlement() {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    fn tick() -> Instant {
        static START: OnceLock<Instant> = OnceLock::new();
        static MS: AtomicU64 = AtomicU64::new(0);
        *START.get_or_init(Instant::now) + Duration::from_millis(MS.fetch_add(7, Ordering::Relaxed))
    }

    let w = World::build();
    let (_dir, mut e) = engine(0);
    bootstrap(&mut e, &w);
    assert_eq!(e.anchor_check_time(), None);
    e.time_anchor_checks(tick);
    for (n, name, expected) in [(1, "AN3", Some(Duration::from_millis(7))), (2, "c0", None)] {
        let bytes = frame(w.get(name));
        let inputs = [bytes.as_slice()];
        let digest = RequestV1::signed_entry(repo("R1"), &inputs)
            .unwrap()
            .digest();
        receipt(
            e.settle_entry(request(n), repo("R1"), digest, &inputs, CLOCK)
                .unwrap(),
        );
        assert_eq!(e.anchor_check_time(), expected);
    }
}

#[test]
fn views_no_visible_tree_change_advances_version() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    admit_names(&mut e, &w, &["g1", "c0"]);
    let stream = e.subscribe(MAIN, Scope::Tree).unwrap();
    let before = e.view_get(MAIN, &At::Tip, Scope::Tree, None, ALL).unwrap();
    let mut noop = w.get("c0").op.clone();
    noop.intent = IntentId::from_u64(1120);
    noop.parents = f(&w, ["c0"]);
    noop.auth_deps = Frontier::root();
    let Payload::Move(mv) = &mut noop.payload else {
        unreachable!()
    };
    mv.child = deve_model::NodeRef::Existing(id(&w, "c0"));
    let noop = signed(noop, "D1");
    let result = deliver(&mut e, &[&noop]);
    assert_eq!(result.responses, [Response::New(State::Admitted)]);
    let event = stream.try_recv().unwrap();
    admitted_event(&result, &event);
    let after = e.view_get(MAIN, &At::Tip, Scope::Tree, None, ALL).unwrap();
    assert_eq!(before.items, after.items);
    assert_eq!(after.version, [noop.id].into());
    assert_eq!(event.views[0].version, after.version);
    assert_eq!(event.views[0].delta, ViewDelta::Tree(Vec::new()));
}

fn history_height(ledger: &Ledger, id: OpId, cache: &mut BTreeMap<OpId, u64>) -> u64 {
    if let Some(&height) = cache.get(&id) {
        return height;
    }
    let op = ledger.op(&id).unwrap();
    let height = op
        .parents
        .iter()
        .chain(op.auth_deps.iter())
        .map(|&dependency| history_height(ledger, dependency, cache) + 1)
        .max()
        .unwrap_or(0);
    cache.insert(id, height);
    height
}

fn admitted_event(slice: &DeliverySlice, event: &CommitEvent) {
    let commit = slice.commit.as_ref().unwrap();
    assert_eq!(event.position, commit.position());
    assert_eq!(event.admissions, commit.admissions);
    assert!(!event.reset);
}

#[test]
fn views_lru_budget_proof_and_rebuild() {
    let w = World::build();
    let doc = Scope::Document(id(&w, "c0"));
    // The middle one holds one view and no two documents.
    for budget in [0, 6_200, u64::MAX] {
        let (_dir, mut e) = engine(budget);
        let wanted = [MAIN, branch("B"), branch("C")];
        assert!(e.test_cache_state(MAIN, Scope::Tree).is_some());
        admit_names(&mut e, &w, &["g1", "c0", "t0", "g2", "k1"]);
        for branch in wanted {
            e.view_get(branch, &At::Tip, doc, None, ALL).unwrap();
        }
        assert_eq!(e.test_cache_state(branch("C"), doc).is_some(), budget != 0);
        assert_eq!(e.test_cache_state(MAIN, doc).is_some(), budget == u64::MAX);
        assert_eq!(
            e.test_cache_state(branch("B"), doc).is_some(),
            budget == u64::MAX
        );
        e.view_get(branch("C"), &At::Tip, Scope::Tree, None, ALL)
            .unwrap();
        assert_eq!(
            e.test_cache_state(branch("C"), Scope::Tree).is_some(),
            budget != 0
        );
        assert!(e.test_cache_state(MAIN, Scope::Tree).is_some());
        let before = document(&mut e, MAIN, &At::Tip, id(&w, "c0"));
        e.rebuild_derived().unwrap();
        for branch in wanted {
            assert!(e.test_cache_state(branch, doc).is_none());
            assert!(e.test_cache_state(branch, Scope::Tree).is_none());
        }
        assert_eq!(document(&mut e, MAIN, &At::Tip, id(&w, "c0")), before);
    }
}

#[test]
fn views_stale_version_proof_is_rejected() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    let doc = id(&w, "c0");
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    assert_eq!(document(&mut e, MAIN, &At::Tip, doc).1.text, "ab");
    let stale = e.test_cache_state(MAIN, Scope::Document(doc)).unwrap();
    e.test_skip_next_commit_info();
    admit_names(&mut e, &w, &["tX"]);
    assert_eq!(
        e.test_cache_state(MAIN, Scope::Document(doc)).unwrap(),
        stale
    );
    e.take_view_work();
    let (version, page) = document(&mut e, MAIN, &At::Tip, doc);
    let (cold, _) = e
        .test_reader()
        .text_view(doc, &version, MAIN)
        .unwrap()
        .unwrap();
    assert_eq!(page.text, "Xab");
    assert_eq!(cold.text(), page.text);
    assert_eq!(
        char_ids(&page),
        [(w.id("tX"), 0), (w.id("t0"), 0), (w.id("t0"), 1)]
    );
    let work = e.take_view_work();
    assert_eq!(work.loads, 1);
    assert_eq!(work.hits, 0);
    assert_eq!(
        e.test_cache_state(MAIN, Scope::Document(doc)).unwrap().1,
        f(&w, ["tX"])
    );
}

#[test]
fn views_gap_drops_entries_and_reports_a_reset() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    let doc = Scope::Document(id(&w, "c0"));
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    let subscription = e.subscribe(MAIN, doc).unwrap();
    e.view_get(MAIN, &At::Tip, doc, None, ALL).unwrap();
    e.test_skip_next_commit_info();
    admit_names(&mut e, &w, &["tX"]);
    assert!(subscription.try_recv().is_err());
    admit_names(&mut e, &w, &["g7"]);
    let reset = subscription.try_recv().unwrap();
    assert!(reset.reset);
    assert!(reset.views.is_empty());
    assert_eq!(reset.admissions[0].id, w.id("g7"));
    assert!(e.test_cache_state(MAIN, doc).is_none());
    assert_eq!(document(&mut e, MAIN, &At::Tip, id(&w, "c0")).1.text, "Xab");
}

#[test]
fn views_delivery_eviction_drops_entries() {
    let w = World::build();
    let directory = tempfile::tempdir().unwrap();
    let options = Options {
        delivery: DeliveryBudget {
            row_bytes: 0,
            total_bytes: 0,
            max_age_ms: None,
        },
        ..Options::default()
    };
    let store = Store::create(directory.path(), &descriptor(), repo("R1"), options, CLOCK).unwrap();
    let mut e = view_engine(store, directory.path(), u64::MAX).unwrap();
    let view = Scope::Document(id(&w, "c0"));
    let sub = e.subscribe(MAIN, view).unwrap();
    e.view_get(MAIN, &At::Tip, view, None, ALL).unwrap();
    // A subscription to an unknown document cannot install an empty replica.
    assert!(e.test_cache_state(MAIN, view).is_none());
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    assert!(sub.try_recv().unwrap().reset);
    assert!(e.test_cache_state(MAIN, view).is_none());
    assert_eq!(document(&mut e, MAIN, &At::Tip, id(&w, "c0")).1.text, "ab");
}

#[test]
fn views_abbreviated_commit_updates_resident_views() {
    let w = World::build();
    let directory = tempfile::tempdir().unwrap();
    let options = Options {
        delivery: DeliveryBudget {
            row_bytes: 0,
            ..DeliveryBudget::default()
        },
        ..Options::default()
    };
    let store = Store::create(directory.path(), &descriptor(), repo("R1"), options, CLOCK).unwrap();
    let mut e = view_engine(store, directory.path(), u64::MAX).unwrap();
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    let doc = id(&w, "c0");
    let sub = e.subscribe(MAIN, Scope::Document(doc)).unwrap();
    let (before, _) = document(&mut e, MAIN, &At::Tip, doc);
    let previous = e.test_cache_state(MAIN, Scope::Tree).unwrap().0;
    e.take_view_work();
    let slice = deliver(&mut e, &[w.get("tX")]);
    admitted_event(&slice, &sub.try_recv().unwrap());
    assert!(e.test_reader().live_cut(previous, &[]).unwrap().is_err());
    assert_ne!(before, f(&w, ["tX"]));
    assert_eq!(document(&mut e, MAIN, &At::Tip, doc).1.text, "Xab");
    assert!(e.test_cache_state(MAIN, Scope::Tree).is_some());
    let work = e.take_view_work();
    assert_eq!((work.updates, work.loads, work.hits), (1, 0, 1));
}

#[test]
fn views_oversized_and_unknown_never_evict_other_entries() {
    let w = World::build();
    let small = id(&w, "m1");
    let large = id(&w, "c0");
    let mut op = w.get("tX").op.clone();
    op.payload = Payload::Insert {
        pos: 0,
        text: "x".repeat(200),
    };
    let op = signed(op, "D1");
    let start = |budget| {
        let (dir, mut e) = engine(budget);
        admit_names(&mut e, &w, &["g1", "c0", "m1", "t0"]);
        document(&mut e, MAIN, &At::Tip, small);
        (dir, e)
    };
    // One byte under what the large document charges.
    let budget = {
        let (_dir, mut e) = start(u64::MAX);
        admit(&mut e, &[&op]);
        document(&mut e, MAIN, &At::Tip, large);
        let charge = |doc| {
            let held = e.test_cache_charges().entries;
            let entry = held.iter().find(|c| c.scope == Scope::Document(doc));
            entry.unwrap().bytes.unwrap()
        };
        assert!(charge(small) < charge(large));
        charge(large) - 1
    };
    let (_dir, mut e) = start(budget);
    let unknown = NodeId([0x5a; 32]);
    assert!(document(&mut e, MAIN, &At::Tip, unknown).1.text.is_empty());
    assert!(e.test_cache_state(MAIN, Scope::Document(unknown)).is_none());
    admit(&mut e, &[&op]);
    let scope = Scope::Document(large);
    for _ in 0..2 {
        assert_eq!(document(&mut e, MAIN, &At::Tip, large).1.text.len(), 202);
        assert!(e.test_cache_state(MAIN, scope).is_none());
    }
    let _sub = e.subscribe(MAIN, scope).unwrap();
    document(&mut e, MAIN, &At::Tip, large);
    assert!(e.test_cache_state(MAIN, scope).is_none());
    e.take_view_work();
    document(&mut e, MAIN, &At::Tip, small);
    assert_eq!(e.take_view_work().hits, 1);
}

#[test]
fn views_historical_pages_share_budget_and_skip_commits() {
    let w = World::build();
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    for budget in [0, 5_200, u64::MAX] {
        let (_dir, mut e) = engine(budget);
        admit_names(&mut e, &w, &["g1", "c0", "t0", "tX"]);
        let first = e
            .view_get(MAIN, &At::Tip, scope, None, NonZeroUsize::MIN)
            .unwrap();
        admit_names(&mut e, &w, &["g7", "e1"]);
        e.take_view_work();
        let second = e
            .view_get(
                MAIN,
                &At::Tip,
                scope,
                first.next.as_ref(),
                NonZeroUsize::MIN,
            )
            .unwrap();
        assert_eq!(first.version, second.version);
        assert_eq!(e.take_view_work().loads, 1);
        assert_eq!(
            e.test_cache_state(MAIN, scope).is_some(),
            budget == u64::MAX
        );
        admit_names(&mut e, &w, &["e1b"]);
        let third = e
            .view_get(MAIN, &At::Tip, scope, second.next.as_ref(), ALL)
            .unwrap();
        assert_eq!(third.version, first.version);
        assert!(third.next.is_none());
        let mut text = String::new();
        for page in [first.items, second.items, third.items] {
            let SnapshotPage::Document(data) = page else {
                panic!()
            };
            text.push_str(&data.text);
        }
        assert_eq!(text, "Xab");
        assert_eq!(
            document(&mut e, MAIN, &At::Frontier(first.version), doc)
                .1
                .text,
            text
        );
        let work = e.take_view_work();
        assert_eq!(work.updates, u64::from(budget == u64::MAX));
        assert_eq!(work.hits, if budget == 0 { 0 } else { 2 });
        assert_eq!(work.loads, if budget == 0 { 2 } else { 0 });
        assert_eq!(document(&mut e, MAIN, &At::Tip, doc).1.text, "Xa");
    }
}

fn update_failure(point: ViewUpdatePoint, fault: ViewUpdateFault) {
    let w = World::build();
    let (directory, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    let doc = Scope::Document(id(&w, "c0"));
    let tree = e.subscribe(MAIN, Scope::Tree).unwrap();
    let text = e.subscribe(MAIN, doc).unwrap();
    e.view_get(MAIN, &At::Tip, doc, None, ALL).unwrap();
    let reader = e.test_reader();
    let ops = [w.get("c0"), w.get("t0")];
    e.take_view_work();
    let result = with_view_update_fault(point, fault, || {
        e.settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            Ok(plan(&ops, None))
        })
    });
    match fault {
        ViewUpdateFault::Io => assert!(
            matches!(result, Err(StoreError::Io(error)) if error.to_string() == "view update test fault")
        ),
        ViewUpdateFault::Corrupt => assert!(matches!(
            result,
            Err(StoreError::StoreCorrupt("view update test fault"))
        )),
        ViewUpdateFault::RedbCorrupt => assert!(matches!(result, Err(StoreError::Redb(_)))),
    }
    let completed = match point {
        ViewUpdatePoint::LiveCut => 0,
        ViewUpdatePoint::Entry(n) => n - 1,
    };
    assert_eq!(e.take_view_work().updates, completed as u64);
    assert!(tree.try_recv().is_err() && text.try_recv().is_err());
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
    assert!(matches!(
        e.view_get(MAIN, &At::Tip, doc, None, ALL),
        Err(ReadError::Store(StoreError::StoreStopped))
    ));
    assert!(matches!(
        e.settle_entry(request(2), repo("R1"), [2; 32], &[], CLOCK),
        Err(StoreError::StoreStopped)
    ));
    e.close().unwrap();

    let store = Store::open(directory.path(), repo("R1"), Options::default(), CLOCK).unwrap();
    let mut reopened = view_engine(store, directory.path(), 0).unwrap();
    let RequestStatus::Receipt(stored) = reopened.request_status(request(1), [1; 32]).unwrap()
    else {
        panic!("missing committed receipt")
    };
    let replay = reopened
        .settle_command::<Plan<'_>>(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            panic!("committed command was prepared again")
        })
        .unwrap();
    assert_eq!(command_receipt(replay), stored);
    assert_eq!(
        stored.inline_ops.iter().map(|op| op.id).collect::<Vec<_>>(),
        [w.id("c0"), w.id("t0")]
    );
    assert_eq!(
        document(&mut reopened, MAIN, &At::Tip, id(&w, "c0")).1.text,
        "ab"
    );
}

#[test]
fn views_second_update_io_stops_without_partial_events() {
    update_failure(ViewUpdatePoint::Entry(2), ViewUpdateFault::Io);
}

#[test]
fn views_second_update_corruption_stops_without_partial_events() {
    update_failure(ViewUpdatePoint::Entry(2), ViewUpdateFault::Corrupt);
}

#[test]
fn views_second_update_redb_corruption_stops_without_partial_events() {
    update_failure(ViewUpdatePoint::Entry(2), ViewUpdateFault::RedbCorrupt);
}

#[test]
fn views_post_commit_live_cut_io_stops_without_events_and_preserves_receipt() {
    // The subscribed document is not resident at commit, so its update reaches LiveCut.
    update_failure(ViewUpdatePoint::LiveCut, ViewUpdateFault::Io);
}

#[test]
fn views_events_exclude_failed_trial_waiting_receipts_duplicates_and_aliases() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    let doc = Scope::Document(id(&w, "c0"));
    let events = e.subscribe(MAIN, doc).unwrap();
    let tree = e.subscribe(MAIN, Scope::Tree).unwrap();
    let first = bootstrap(&mut e, &w);
    let init = events.try_recv().unwrap();
    assert_eq!(init.admissions[0].id, w.id("g1"));
    assert_eq!(tree.try_recv().unwrap(), init);
    let g = frame(w.get("g1"));
    assert_eq!(
        receipt(
            e.settle_entry(first.key, repo("R1"), first.digest, &[&g], CLOCK)
                .unwrap()
        ),
        first
    );
    assert!(events.try_recv().is_err() && tree.try_recv().is_err());
    let t = frame(w.get("t0"));
    let pending = [t.as_slice()];
    let digest = RequestV1::signed_entry(repo("R1"), &pending)
        .unwrap()
        .digest();
    assert!(matches!(
        e.settle_entry(request(2), repo("R1"), digest, &pending, CLOCK)
            .unwrap(),
        Settlement::Waiting { .. }
    ));
    assert!(events.try_recv().is_err() && tree.try_recv().is_err());
    assert!(deliver(&mut e, &[w.get("t0")]).commit.is_none());
    let ops = [w.get("c0"), w.get("t0")];
    let failed = e
        .settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            Ok(plan(&ops, Some(1)))
        })
        .unwrap();
    assert_eq!(
        failed,
        CommandSettlement::SignerFailed(DeviceSignError::SignRefused)
    );
    assert!(events.try_recv().is_err() && tree.try_recv().is_err());
    assert!(
        document(&mut e, MAIN, &At::Tip, id(&w, "c0"))
            .1
            .text
            .is_empty()
    );
    for (number, prepared) in [
        (3, Prepared::AlreadyAchieved),
        (
            4,
            Prepared::Alias(deve_ledger::store::AliasChange::Put {
                name: "proposal".into(),
                branch: branch("B"),
            }),
        ),
    ] {
        assert!(
            command_receipt(
                e.settle_command::<Plan<'_>>(
                    request(number),
                    repo("R1"),
                    [number; 32],
                    CLOCK,
                    |_| Ok(prepared)
                )
                .unwrap()
            )
            .inline_ops
            .is_empty()
        );
        if number == 4 {
            assert_eq!(
                e.branch_alias_resolve("proposal").unwrap(),
                Some(branch("B"))
            );
        }
        assert!(events.try_recv().is_err() && tree.try_recv().is_err());
    }
    let mut bad = w.get("t0").op.clone();
    bad.payload = Payload::Insert {
        pos: 9,
        text: "x".into(),
    };
    let bad = signed(bad, "D1");
    let rejected = [w.get("c0"), &bad];
    let result = e
        .settle_command(request(5), repo("R1"), [5; 32], CLOCK, |_| {
            Ok(plan(&rejected, None))
        })
        .unwrap();
    assert!(
        matches!(result, CommandSettlement::Settled { settlement: Settlement::Receipt(r), commit: None } if matches!(r.state, ReceiptState::Rejected { .. }))
    );
    assert!(events.try_recv().is_err() && tree.try_recv().is_err());

    let slice = deliver(&mut e, &[w.get("c0")]);
    let event = events.try_recv().unwrap();
    assert_eq!(tree.try_recv().unwrap(), event);
    admitted_event(&slice, &event);
    assert_eq!(
        event.admissions.iter().map(|op| op.id).collect::<Vec<_>>(),
        [w.id("c0"), w.id("t0")]
    );
    assert_eq!(document(&mut e, MAIN, &At::Tip, id(&w, "c0")).1.text, "ab");
    assert!(deliver(&mut e, &[w.get("t0")]).commit.is_none());
    assert!(events.try_recv().is_err() && tree.try_recv().is_err());
}

type Scalar = (OpId, u32, char, ActorId);

fn scalars(page: &DocumentPage) -> Vec<Scalar> {
    let ids = char_ids(page);
    assert_eq!(ids.len(), page.text.chars().count());
    ids.into_iter()
        .zip(page.text.chars())
        .zip(
            page.runs
                .iter()
                .flat_map(|run| std::iter::repeat_n(run.author, run.len as usize)),
        )
        .map(|(((id, offset), ch), author)| (id, offset, ch, author))
        .collect()
}

fn apply_text(client: &mut Vec<Scalar>, edits: &[TextChange]) {
    for edit in edits {
        match edit {
            TextChange::Insert { pos, run, text } => {
                assert_eq!(text.chars().count(), run.len as usize);
                let pos = *pos as usize;
                client.splice(
                    pos..pos,
                    text.chars()
                        .enumerate()
                        .map(|(offset, ch)| (run.op, run.offset + offset as u32, ch, run.author)),
                );
            }
            TextChange::Delete { pos, len } => {
                client.drain(*pos as usize..(*pos + *len) as usize);
            }
        }
    }
}

#[test]
fn peer_view_publication() {
    use deve_ledger::store::{PeerFrame, Pending};

    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    admit_names(&mut e, &w, &["g1", "c0"]);
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    let events = e.subscribe(MAIN, scope).unwrap();
    assert!(document(&mut e, MAIN, &At::Tip, doc).1.text.is_empty());

    let good = frame(w.get("t0"));
    let mut broken = good.clone();
    *broken.last_mut().unwrap() ^= 1;
    let mut invalid = w.get("t0").op.clone();
    invalid.payload = Payload::Insert {
        pos: 99,
        text: "x".into(),
    };
    let deferred = frame(&signed(invalid, "D1"));
    let frames = [broken, deferred, good];
    let input = frames.each_ref().map(|wire| PeerFrame {
        wire,
        received: None,
    });
    let mut deliver = |len| {
        e.deliver_peer_slice(
            &input[..len],
            Pending::default(),
            DeliverySliceLimits {
                time: Duration::MAX,
                ..Default::default()
            },
        )
        .unwrap()
    };

    let empty = deliver(2);
    assert!(matches!(
        empty.slots.as_slice(),
        [Some(Response::CopyRefused(_)), None]
    ));
    assert!(empty.commit.is_none());
    assert!(events.try_recv().is_err());
    let mixed = deliver(3);
    assert!(matches!(
        mixed.slots.as_slice(),
        [
            Some(Response::CopyRefused(_)),
            None,
            Some(Response::New(State::Admitted))
        ]
    ));
    let event = events.try_recv().unwrap();
    let commit = mixed.commit.unwrap();
    assert_eq!(event.position, commit.position());
    assert_eq!(event.admissions, commit.admissions);
    assert_eq!(event.admissions.len(), 1);
    assert_eq!(event.admissions[0].id, w.id("t0"));
    assert!(!event.reset);
    assert_eq!(event.views.len(), 1);
    assert_eq!(event.views[0].scope, scope);
    assert_eq!(event.views[0].version, [w.id("t0")].into());
    assert!(events.try_recv().is_err());
    assert_eq!(document(&mut e, MAIN, &At::Tip, doc).1.text, "ab");
}

fn assert_condition_v(
    e: &mut Engine,
    doc: DocId,
    branch: BranchId,
    ledger: &Ledger,
    text: &[Scalar],
    tree: &BTreeMap<NodeId, Node>,
) {
    let (version, doc_page) = document(e, branch, &At::Tip, doc);
    let cached = scalars(&doc_page);
    let oracle = ledger.snapshot();
    let expected: Vec<_> = oracle
        .docs
        .get(&doc)
        .into_iter()
        .flat_map(|doc| &doc.visible)
        .map(|ch| (ch.id.op, ch.id.offset, ch.value, ch.author))
        .collect();
    assert_eq!(cached, expected);
    assert_eq!(cached, text);
    let reader = e.test_reader();
    let cold = reader.text_view(doc, &version, branch).unwrap().unwrap().0;
    assert_eq!(cold.text(), doc_page.text);
    let cold_ids: Vec<_> = cold
        .visible_runs()
        .flat_map(|(id, offset, len)| (offset..offset + len).map(move |offset| (id, offset)))
        .collect();
    assert_eq!(char_ids(&doc_page), cold_ids);
    let history = e
        .history_list(branch, &At::Tip, doc, Default::default(), None, ALL)
        .unwrap();
    let mut heights = BTreeMap::new();
    let mut expected_history: Vec<_> = ledger
        .ops()
        .filter(|(id, state)| {
            *state == State::Admitted && ledger.op(id).unwrap().target == Target::Doc(doc)
        })
        .map(|(id, _)| (history_height(ledger, id, &mut heights), id))
        .collect();
    expected_history.sort_unstable();
    let actual_history: Vec<_> = history.items.iter().map(|row| row.position.key).collect();
    assert_eq!(actual_history, expected_history);
    let page = e
        .view_get(branch, &At::Tip, Scope::Tree, None, ALL)
        .unwrap();
    let SnapshotPage::Tree(items) = page.items else {
        panic!("tree page")
    };
    let cold_tree = reader
        .tree_view(&page.version, branch)
        .unwrap()
        .unwrap()
        .0
        .nodes();
    assert_eq!(cold_tree, oracle.tree.nodes);
    assert_eq!(items.len(), tree.len());
    for node in items {
        assert_eq!(tree[&node.id], node);
        assert_eq!(cold_tree[&node.id].name, node.name);
        assert_eq!(cold_tree[&node.id].parent, node.parent);
        assert_eq!(ledger.node_kind(&node.id), Some(node.kind));
    }
}

fn assert_document_pages(
    hot: &mut Engine,
    cold: &mut Engine,
    doc: DocId,
    tip: &Frontier,
    expected: &[Scalar],
) {
    let mut pages = Pages::new(expected.len());
    let mut cursor = None;
    let mut paged = Vec::new();
    let scope = Scope::Document(doc);
    let limit = NonZeroUsize::new(7).unwrap();
    loop {
        let next = hot
            .view_get(MAIN, &At::Tip, scope, cursor.as_ref(), limit)
            .unwrap();
        assert_eq!(
            next,
            cold.view_get(MAIN, &At::Tip, scope, cursor.as_ref(), limit)
                .unwrap()
        );
        assert_eq!(&next.version, tip);
        let SnapshotPage::Document(items) = next.items else {
            panic!("document page")
        };
        paged.extend(scalars(&items));
        pages.follow(next.next.as_ref());
        cursor = next.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(paged, expected);
}

#[test]
fn views_large_batch_preserves_all_ids_for_both_interests() {
    let w = World::build();
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    let mut parent = w.id("t0");
    let mut ops = Vec::new();
    for n in 0..90 {
        let mut op = w.get("tX").op.clone();
        op.parents = [parent].into();
        op.auth_deps = Frontier::root();
        op.intent = IntentId::from_u64(7000 + n);
        op.payload = if n % 3 == 2 {
            Payload::Delete { pos: 2, len: 2 }
        } else {
            Payload::Insert {
                pos: 1,
                text: "中🦀e\u{301}".into(),
            }
        };
        let op = signed(op, "D1");
        parent = op.id;
        ops.push(op);
    }
    let batch = ops.iter().collect::<Vec<_>>();
    let (_cold_dir, mut cold) = engine(0);
    admit_names(&mut cold, &w, &["g1", "c0", "t0"]);
    admit(&mut cold, &batch);
    let expected = document(&mut cold, MAIN, &At::Tip, doc).1;
    let mut minimum = None;
    // A tree-only listener still receives the document's change if its
    // replica is resident. Only direct interest maintains the rope.
    for (interest, below) in [
        (Scope::Tree, None),
        (scope, None),
        (scope, Some(0)),
        (scope, Some(1)),
    ] {
        // Charge the rebuilt viewer at the exact admission boundary
        // and again with one byte missing.
        let budget = below.map_or(u64::MAX, |n| minimum.unwrap() - n);
        let (_dir, mut e) = engine(budget);
        admit_names(&mut e, &w, &["g1", "c0", "t0"]);
        let listener = e.subscribe(MAIN, interest).unwrap();
        let mut client = scalars(&document(&mut e, MAIN, &At::Tip, doc).1);
        e.take_view_work();
        admit(&mut e, &batch);
        let event = listener.try_recv().unwrap();
        assert!(!event.reset);
        assert_eq!(event.admissions.len(), ops.len());
        let delta = event
            .views
            .iter()
            .find(|v| v.scope == scope && v.branch == MAIN)
            .unwrap();
        let ViewDelta::Text(edits) = &delta.delta else {
            panic!("document event")
        };
        apply_text(&mut client, edits);
        let resident = below != Some(1);
        assert_eq!(
            e.test_cache_state(MAIN, scope).map(|s| s.2),
            resident.then_some(interest == scope)
        );
        let charged = e.test_cache_charges().charged;
        if interest == scope && below.is_none() {
            minimum = Some(u64::try_from(charged).unwrap());
        }
        assert!(charged <= u128::from(budget));
        let (tip, page) = document(&mut e, MAIN, &At::Tip, doc);
        assert_eq!(tip, [parent].into());
        assert_eq!(page.text.chars().count(), 2 + 30 * 6);
        assert_eq!(client, scalars(&page));
        assert_eq!(page, expected);
        let work = e.take_view_work();
        assert_eq!(
            (work.updates, work.hits, work.loads),
            if resident { (1, 1, 0) } else { (1, 0, 1) }
        );
        assert_document_pages(&mut e, &mut cold, doc, &tip, &client);
    }
}

#[test]
fn views_undo_and_revert_restore_source_runs() {
    let w = World::build();
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    // Equal text from alternating authors. Keep the first scalar of the
    // last insert so a restoration starts at offset 1 and joins its left.
    let change = |parent: OpId, n: u64, author, payload| {
        let mut op = w.get("tX").op.clone();
        op.parents = [parent].into();
        op.intent = IntentId::from_u64(8000 + n);
        op.author = support::actor(author);
        op.payload = payload;
        signed(op, "D1")
    };
    // With two sources the viewer updates in place. With 32, restoration
    // before the trailing "b" exhausts the work budget of the three runs.
    for count in [2, 32] {
        let (_dir, mut hot) = engine(u64::MAX);
        let (_cold_dir, mut cold) = engine(0);
        let mut parent = w.id("t0");
        let mut inserts = Vec::new();
        for n in 0..count {
            let author = if n % 2 == 0 { "P" } else { "E" };
            let insert = change(
                parent,
                n,
                author,
                Payload::Insert {
                    pos: 1,
                    text: "中🦀e\u{301}".into(),
                },
            );
            parent = insert.id;
            inserts.push(insert);
        }
        let batch = inserts.iter().collect::<Vec<_>>();
        for e in [&mut hot, &mut cold] {
            admit_names(e, &w, &["g1", "c0", "t0"]);
            admit(e, &batch);
        }
        let listener = hot.subscribe(MAIN, scope).unwrap();
        // Each successive insert went before all its predecessors. Derive
        // the names directly from the signed inputs, independently of replay.
        let base = w.get("t0");
        let mut original = vec![(base.id, 0, 'a', base.op.author)];
        for insert in inserts.iter().rev() {
            for (offset, c) in "中🦀e\u{301}".chars().enumerate() {
                original.push((insert.id, offset as u32, c, insert.op.author));
            }
        }
        original.push((base.id, 1, 'b', base.op.author));
        assert_eq!(
            scalars(&document(&mut cold, MAIN, &At::Tip, doc).1),
            original
        );
        let mut client = scalars(&document(&mut hot, MAIN, &At::Tip, doc).1);
        assert_eq!(client, original);
        let kept = [original[0], original[1], *original.last().unwrap()];
        let delete = change(
            parent,
            40,
            "P",
            Payload::Delete {
                pos: 2,
                len: original.len() as u32 - 3,
            },
        );
        let undo = change(
            delete.id,
            41,
            "P",
            Payload::Undo {
                target: deve_model::IntentKey {
                    author: delete.op.author,
                    intent: delete.op.intent,
                },
            },
        );
        let revert = |id, n| change(id, n, "P", Payload::Revert { targets: vec![id] });
        let redo = revert(undo.id, 42);
        let restore = revert(redo.id, 43);
        for (op, restored) in [
            (&delete, false),
            (&undo, true),
            (&redo, false),
            (&restore, true),
        ] {
            hot.take_view_work();
            admit(&mut cold, &[op]);
            let slice = deliver(&mut hot, &[op]);
            assert_eq!(slice.responses, [Response::New(State::Admitted)]);
            let event = listener.try_recv().unwrap();
            admitted_event(&slice, &event);
            assert!(listener.try_recv().is_err());
            let [delta] = event.views.as_slice() else {
                panic!("one changed document")
            };
            assert_eq!((delta.branch, delta.scope), (MAIN, scope));
            assert_eq!(delta.version, [op.id].into());
            let ViewDelta::Text(edits) = &delta.delta else {
                panic!("document event")
            };
            if restored {
                assert!(edits.len() >= inserts.len());
            }
            apply_text(&mut client, edits);
            let expected = if restored { original.as_slice() } else { &kept };
            assert_eq!(client, expected);
            assert!(hot.test_cache_state(MAIN, scope).unwrap().2);
            assert_document_pages(&mut hot, &mut cold, doc, &delta.version, expected);
            let work = hot.take_view_work();
            assert_eq!((work.updates, work.loads), (1, 0));
        }
    }
}

#[test]
fn views_undo_uses_the_restored_length_for_the_next_delete() {
    let w = World::build();
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    let base = w.get("t0");
    let author = support::actor("E");
    let change = |parent: OpId, intent, payload| {
        let mut op = w.get("tX").op.clone();
        op.parents = [parent].into();
        op.author = author;
        op.intent = IntentId::from_u64(intent);
        op.payload = payload;
        signed(op, "D1")
    };
    // One intent turns "ab" into "b" followed by three Unicode scalars.
    // Undo restores the earlier 'a' first. Its following deletion then
    // ends at position 5, one past the length at the start of the event.
    let delete = change(base.id, 9000, Payload::Delete { pos: 0, len: 1 });
    let insert = change(
        delete.id,
        9000,
        Payload::Insert {
            pos: 1,
            text: "🦀e\u{301}".into(),
        },
    );
    let undo = change(
        insert.id,
        9001,
        Payload::Undo {
            target: deve_model::IntentKey {
                author,
                intent: insert.op.intent,
            },
        },
    );
    let (_dir, mut hot) = engine(u64::MAX);
    let (_cold_dir, mut cold) = engine(0);
    for e in [&mut hot, &mut cold] {
        admit_names(e, &w, &["g1", "c0", "t0"]);
        admit(e, &[&delete, &insert]);
    }
    let listener = hot.subscribe(MAIN, scope).unwrap();
    let mut client = scalars(&document(&mut hot, MAIN, &At::Tip, doc).1);
    let a = (base.id, 0, 'a', base.op.author);
    let b = (base.id, 1, 'b', base.op.author);
    assert_eq!(
        client,
        [
            b,
            (insert.id, 0, '🦀', author),
            (insert.id, 1, 'e', author),
            (insert.id, 2, '\u{301}', author),
        ]
    );
    admit(&mut cold, &[&undo]);
    let slice = deliver(&mut hot, &[&undo]);
    let event = listener.try_recv().unwrap();
    admitted_event(&slice, &event);
    let [delta] = event.views.as_slice() else {
        panic!("one changed document")
    };
    assert_eq!((delta.branch, delta.scope), (MAIN, scope));
    assert_eq!(delta.version, [undo.id].into());
    let ViewDelta::Text(edits) = &delta.delta else {
        panic!("document event")
    };
    // Check the witness still visits the intended intermediate state.
    assert!(matches!(
        edits.as_slice(),
        [
            TextChange::Insert { pos: 0, .. },
            TextChange::Delete { pos: 2, len: 3 }
        ]
    ));
    apply_text(&mut client, edits);
    assert_eq!(client, [a, b]);
    assert_document_pages(&mut hot, &mut cold, doc, &delta.version, &[a, b]);
}

#[test]
fn a_cold_subscription_stops_on_a_missing_admission_before_publication() {
    let w = World::build();
    let (_dir, mut e) = engine(0);
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    let b = branch("B");
    admit_names(&mut e, &w, &["g1", "c0", "t0", "tX"]);
    let on_b = |n, parent| {
        signed(
            Op {
                branch: b,
                intent: IntentId::from_u64(n),
                parents: [parent].into(),
                auth_deps: Frontier::root(),
                ..w.get("tX").op.clone()
            },
            "D1",
        )
    };
    let q = on_b(413, w.id("tX"));
    let other = on_b(414, w.id("t0"));
    admit(&mut e, &[&q]);
    let stream = e.subscribe(b, scope).unwrap();
    assert!(e.test_cache_state(b, scope).is_none());
    let at = e.delivery_position();
    let reader = e.test_reader();
    let group = (Target::Doc(doc), b);
    assert_eq!(
        reader
            .delivery_heads(at, &[group])
            .unwrap()
            .unwrap()
            .heads(),
        &[[q.id].into()]
    );
    // The covered MAIN head is not a dependency of the incoming edit.
    // Keep the test-only full-graph oracle out of the admission path.
    e.test_store().set_shadow_oracle(false);
    e.test_store()
        .test_edit_raw_row("ops", &w.id("tX").0, None)
        .unwrap();
    e.take_view_work();
    let result = e.deliver_product_slice(&[&frame(&other)], DeliverySliceLimits::default(), CLOCK);
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt("delivery admission"))),
        "{result:?}"
    );
    assert_eq!(e.take_view_work().loads, 0);
    assert_eq!(e.delivery_position(), at);
    assert!(stream.try_recv().is_err());
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn a_cold_subscription_keeps_the_main_head_seen_only_through_auth() {
    let w = World::build();
    let (_dir, mut e) = engine(0);
    let b = branch("B");
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    admit_names(&mut e, &w, &["g1", "c0", "t0", "tX"]);
    let main = w.get("tX");
    let on_b = |n, parents, auth_deps, payload| {
        signed(
            Op {
                branch: b,
                intent: IntentId::from_u64(n),
                parents,
                auth_deps,
                payload,
                ..main.op.clone()
            },
            "D1",
        )
    };
    let q = on_b(
        410,
        main.op.parents.clone(),
        [main.id].into(),
        main.op.payload.clone(),
    );
    admit(&mut e, &[&q]);
    let u = on_b(
        411,
        [main.id, q.id].into(),
        Frontier::root(),
        Payload::Undo {
            target: deve_model::IntentKey {
                author: main.op.author,
                intent: main.op.intent,
            },
        },
    );
    let r = on_b(
        412,
        [u.id].into(),
        Frontier::root(),
        Payload::Revert {
            targets: vec![u.id],
        },
    );

    // A missing entry forces the engine to reconstruct the prior view
    // from the raw heads at the previous delivery position.
    let stream = e.subscribe(b, scope).unwrap();
    let before = document(&mut e, b, &At::Tip, doc).1;
    assert_eq!(before.text, "XXab");
    let heads = |e: &Engine| {
        e.test_reader()
            .at_cut(|cut| cut.heads(Target::Doc(doc), b))
            .unwrap()
    };
    assert_eq!(heads(&e), [main.id, q.id].into());
    let mut client = scalars(&before);
    for (op, expected) in [(&u, "Xab"), (&r, "XXab")] {
        assert!(e.test_cache_state(b, scope).is_none());
        let prior = heads(&e);
        e.take_view_work();
        let slice = deliver(&mut e, &[op]);
        let work = e.take_view_work();
        // Replay at the same new cut, with the old R heads. The L closure
        // of q alone yields the same characters but needs fewer probes.
        let replay =
            |heads: &Frontier| e.test_reader().text_view(doc, heads, b).unwrap().unwrap().1;
        let reference = replay(&prior);
        if op.id == u.id {
            assert_ne!(reference.membership, replay(&[q.id].into()).membership);
        }
        assert_eq!(work.loads, 1);
        assert_eq!(work.membership, reference.membership);
        let event = stream.try_recv().unwrap();
        admitted_event(&slice, &event);
        let view = event
            .views
            .iter()
            .find(|v| v.branch == b && v.scope == scope)
            .unwrap();
        let ViewDelta::Text(edits) = &view.delta else {
            panic!("text delta")
        };
        apply_text(&mut client, edits);
        let (version, actual) = document(&mut e, b, &At::Tip, doc);
        assert_eq!(heads(&e), [op.id].into());
        assert_eq!(view.version, version);
        assert_eq!(actual.text, expected);
        assert_eq!(client, scalars(&actual));
        assert!(stream.try_recv().is_err());
        if op.id == u.id {
            assert_eq!(client[0].0, q.id);
        } else {
            assert_eq!(actual, before);
        }
    }
}

#[test]
fn views_three_branches_consume_one_commit_and_rope_edits() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0", "t0", "g2", "k1"]);
    let doc = id(&w, "c0");
    let branches = [MAIN, branch("B"), branch("C")];
    let streams = branches.map(|branch| e.subscribe(branch, Scope::Document(doc)).unwrap());
    let mut prior = branches.map(|branch| {
        let text = document(&mut e, branch, &At::Tip, doc).1;
        assert!(e.test_cache_state(branch, Scope::Document(doc)).unwrap().2);
        scalars(&text)
    });
    let mut unicode = w.get("tX").op.clone();
    unicode.payload = Payload::Insert {
        pos: 1,
        text: "🐍e\u{301}\r\n".to_owned(),
    };
    let unicode = signed(unicode, "D1");
    e.take_view_work();
    let slice = deliver(&mut e, &[&unicode]);
    let events = streams.each_ref().map(|stream| stream.try_recv().unwrap());
    assert!(std::sync::Arc::ptr_eq(&events[0], &events[2]));
    admitted_event(&slice, &events[0]);
    assert_eq!(e.take_view_work().updates, 3);
    for (index, branch) in branches.into_iter().enumerate() {
        let delta = events[0]
            .views
            .iter()
            .find(|view| view.branch == branch && view.scope == Scope::Document(doc))
            .unwrap();
        let ViewDelta::Text(edits) = &delta.delta else {
            panic!("text delta")
        };
        apply_text(&mut prior[index], edits);
        let (version, actual) = document(&mut e, branch, &At::Tip, doc);
        assert_eq!(delta.version, version);
        assert_eq!(prior[index], scalars(&actual));
        let (cold, _) = e
            .test_reader()
            .text_view(doc, &version, branch)
            .unwrap()
            .unwrap();
        assert_eq!(cold.text(), actual.text);
        let cold_ids: Vec<_> = cold
            .visible_runs()
            .flat_map(|(op, start, len)| (start..start + len).map(move |offset| (op, offset)))
            .collect();
        assert_eq!(cold_ids, char_ids(&actual));
        assert_eq!(
            document(&mut e, branch, &At::Frontier(version), doc).1,
            actual
        );
    }
    let no_effect = anchor(&w, 1102, MAIN, Frontier::root(), Frontier::root());
    let slice = deliver(&mut e, &[&no_effect]);
    let event = streams[0].try_recv().unwrap();
    admitted_event(&slice, &event);
    assert!(
        event
            .views
            .iter()
            .all(|view| view.delta == ViewDelta::Text(Vec::new()))
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn views_random_delivery_commit_condition_v(
        order in prop::collection::vec((0usize..11, any::<bool>()), 1..22)
    ) {
        let w = World::build();
        let mut c = w.get("tX").op.clone();
        c.branch = branch("C");
        c.payload = Payload::Insert { pos: 0, text: "🦀".to_owned() };
        let c = signed(c, "D1");
        let names = ["c0", "t0", "tX", "g2", "k1", "uP", "uA", "m1", "g7", "e1"];
        let pool: Vec<_> = names.iter().map(|name| w.get(name)).chain([&c]).collect();
        let branches = [MAIN, branch("B"), branch("C")];
        let doc = id(&w, "c0");
        for budget in [0, 5_200, u64::MAX] {
            let (_dir, mut e) = engine(budget);
            bootstrap(&mut e, &w);
            let streams = branches.map(|branch| {
                (e.subscribe(branch, Scope::Document(doc)).unwrap(), e.subscribe(branch, Scope::Tree).unwrap())
            });
            let gn = frame(w.get("g1"));
            let mut ledgers = branches.map(|_| {
                let mut ledger = Ledger::new(repo("R1"), &descriptor(), &[1]).unwrap();
                assert_eq!(ledger.deliver(&gn), Response::New(State::Admitted));
                ledger
            });
            let mut texts: [Vec<Scalar>; 3] = Default::default();
            let mut trees: [BTreeMap<NodeId, Node>; 3] = Default::default();
            let mut previous = branches.map(|_| Frontier::root());
            for (step, (index, command)) in order.iter().copied().chain((0..pool.len()).map(|i| (i, false))).enumerate() {
                let op = pool[index];
                let bytes = frame(op);
                for (branch, reference) in branches.into_iter().zip(&mut ledgers) {
                    if op.op.target == Target::Repository || deve_ledger::visible(&op.op, branch) {
                        reference.deliver(&bytes);
                    }
                }
                if command && op.op.target != Target::Repository
                    && op.op.parents.iter().chain(op.op.auth_deps.iter()).all(|id| {
                        e.test_reader().at_cut(|cut| cut.header(*id)).unwrap().is_some()
                    })
                {
                    let ops = [op];
                    let n = (step + 1) as u8;
                    e.settle_command(request(n), repo("R1"), [n; 32], CLOCK, |_| Ok(plan(&ops, None))).unwrap();
                } else {
                    deliver(&mut e, &[op]);
                }
                if let Ok(event) = streams[0].0.try_recv() {
                    assert!(!event.reset);
                    for (index, (text_stream, tree_stream)) in streams.iter().enumerate() {
                        if index != 0 { assert_eq!(text_stream.try_recv().unwrap(), event); }
                        assert_eq!(tree_stream.try_recv().unwrap(), event);
                        for view in event.views.iter().filter(|view| view.branch == branches[index]) {
                            match &view.delta {
                                ViewDelta::Text(edits) => apply_text(&mut texts[index], edits),
                                ViewDelta::Tree(edits) => for edit in edits {
                                    assert_eq!(trees[index].remove(&edit.id), edit.before);
                                    if let Some(after) = &edit.after { trees[index].insert(edit.id, after.clone()); }
                                }
                            }
                        }
                    }
                }
                for (index, branch) in branches.into_iter().enumerate() {
                    assert_condition_v(&mut e, doc, branch, &ledgers[index], &texts[index], &trees[index]);
                    let old = &previous[index];
                    let (cold, _) = e.test_reader().text_view(doc, old, branch).unwrap().unwrap();
                    let mut expected = Vec::new();
                    for (id, offset, len) in cold.visible_runs() {
                        let (author, chars) = cold.text_of(id, offset, len).unwrap();
                        expected.extend((offset..offset + len).zip(chars).map(|(i, ch)| (id, i, ch, author)));
                    }
                    let at = At::Frontier(old.clone());
                    for _ in 0..2 {
                        let (r, data) = document(&mut e, branch, &at, doc);
                        assert_eq!(&r, old);
                        assert_eq!(scalars(&data), expected);
                    }
                    previous[index] = document(&mut e, branch, &At::Tip, doc).0;
                }
            }
        }
    }
}
