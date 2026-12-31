use super::{bridge::Writer, *};
use crate::{
    DeviceSignError, DeviceSigner, Engine,
    support::{World, actor, key, repo, seed},
};
use deve_ledger::{
    Descriptor, encode, encode_frame, sign_op,
    store::{Store, folder::*},
};
use deve_model::{
    Caps, Frontier, IntentId, NodeId, Op, Payload, Revocation, RevocationReason, SignerKey,
};
use tempfile::TempDir;

pub(super) struct Device;
impl DeviceSigner for Device {
    fn public_key(&self) -> SignerKey {
        key("D1")
    }
    fn sign_op_body(&self, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&seed("D1"), body))
    }
}

pub(super) fn engine(dir: &TempDir) -> Engine {
    configured(
        dir,
        deve_ledger::store::Options {
            a3_counting: true,
            ..Default::default()
        },
        2_000_000,
    )
}

pub(super) fn configured(
    dir: &TempDir,
    options: deve_ledger::store::Options<'_>,
    views: u64,
) -> Engine {
    let store = Store::create(
        dir.path(),
        &Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        options,
        &|| None,
    )
    .unwrap();
    Engine::new(
        store,
        dir.path(),
        views,
        Box::new(Device),
        Box::new(|| Some(1_000)),
    )
    .unwrap()
}

pub(super) fn fixture() -> (TempDir, Engine, World) {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = engine(&dir);
    let w = World::build();
    admit(&mut engine, &w.get("g1").op, "R");
    (dir, engine, w)
}

pub(super) fn admit(engine: &mut Engine, op: &Op, signer: &str) {
    let body = encode(op);
    let bytes = encode_frame(&body, &sign_op(&seed(signer), &body));
    let slice = engine
        .deliver_product_slice(&[&bytes], Default::default(), &|| None)
        .unwrap();
    assert!(
        matches!(
            slice.responses[0],
            deve_ledger::Response::New(deve_ledger::State::Admitted)
        ),
        "{:?}",
        slice.responses
    );
}

#[test]
fn folder_grant_is_at_the_writer_cut() {
    let (_dir, mut engine, w) = fixture();
    assert_eq!(
        engine.open_session(key("D1")).unwrap().author(),
        Some(actor("P"))
    );
    assert_eq!(jobs::author(&mut engine, None).unwrap(), actor("E"));
    assert_eq!(
        jobs::author(&mut engine, Some(actor("P")))
            .unwrap_err()
            .code(),
        Code::FolderAuthorMissing
    );
    engine.clock = Box::new(|| None);
    assert_eq!(jobs::author(&mut engine, None).unwrap(), actor("E"));
    let mut revoke = w.get("g1").op.clone();
    revoke.intent = IntentId::from_u64(2010);
    revoke.parents = Frontier::from([w.id("g1")]);
    revoke.payload = Payload::Revocation(Revocation {
        grant: w.id("g1"),
        reason: RevocationReason::Revoked,
    });
    admit(&mut engine, &revoke, "R");
    assert_eq!(
        jobs::author(&mut engine, None).unwrap_err().code(),
        Code::FolderAuthorMissing
    );
    for i in 0..4 {
        let mut op = w.get("g1").op.clone();
        op.intent = IntentId::from_u64(2011 + i);
        let Payload::Grant(ref mut grant) = op.payload else {
            unreachable!()
        };
        match i {
            0 => grant.caps = Caps(Caps::TEXT),
            1 => grant.proposals = deve_model::ProposalScope::None,
            2 => grant.main = false,
            _ => grant.lease_term = 2,
        }
        admit(&mut engine, &op, "R");
        assert_eq!(
            jobs::author(&mut engine, None).unwrap_err().code(),
            if i == 3 {
                Code::ClockUnavailable
            } else {
                Code::FolderAuthorMissing
            }
        );
    }
    engine.clock = Box::new(|| Some(1_999));
    assert_eq!(jobs::author(&mut engine, None).unwrap(), actor("E"));
    engine.clock = Box::new(|| Some(2_000));
    assert_eq!(
        jobs::author(&mut engine, None).unwrap_err().code(),
        Code::FolderAuthorMissing
    );
}

pub(super) fn notices(connection: &Connection) -> Vec<bridge::Touched> {
    let mut notices = Vec::new();
    connection.drain(|n| notices.push(n));
    notices
}

pub(super) fn single_notice(connection: &Connection) -> bridge::Touched {
    let mut batch = notices(connection);
    assert_eq!(batch.len(), 1, "{batch:?}");
    batch.pop().unwrap()
}

#[test]
fn touched_tree_documents_and_queue_overflow() {
    let (_dir, mut engine, w) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let doc = NodeId(w.id("c0").0);
    admit(&mut engine, &w.get("c0").op, "D1");
    let touch = single_notice(&connection);
    assert_eq!(touch.tree, [doc]);
    assert!(!touch.all);
    admit(&mut engine, &w.get("t0").op, "D1");
    assert_eq!(single_notice(&connection).docs.as_ref(), [doc]);
    for n in 0..20 {
        let mut op = w.get("t0").op.clone();
        op.intent = IntentId::from_u64(3100 + n);
        admit(&mut engine, &op, "D1");
    }
    let batch = notices(&connection);
    assert_eq!(batch.len(), 17);
    for change in &batch[..16] {
        assert!(!change.all);
        assert_eq!(change.docs.as_ref(), [doc]);
    }
    assert!(batch[16].all);
    assert!(notices(&connection).is_empty());
}

#[test]
fn stale_binding_and_forget_confirmation_drop_the_whole_job() {
    let (_dir, mut engine, _) = fixture();
    let id = [4; 16];
    let row = Folder {
        attached: true,
        path: b"/notes".to_vec(),
        root: FileId {
            inode: 4,
            birth: None,
        },
        strategy: Strategy::Exchange,
        can_ask: true,
        identity: true,
        author: actor("E"),
        halt: None,
        answer: Answer::None,
        run: [2; 16],
        next: None,
    };
    jobs::replace(&mut engine, id, None, row.clone(), true).unwrap();
    assert!(matches!(
        jobs::replace(&mut engine, id, None, row.clone(), true),
        Err(Error::Stale)
    ));
    assert_eq!(
        jobs::forget(&mut engine, &[id], id, true, false)
            .unwrap_err()
            .code(),
        Code::FolderAlreadyAttached
    );
    let node = NodeId::from_u64(3);
    jobs::local(&mut engine, move |_, _, changes, _, _| {
        changes.set((id, node), &Publish::RemoveDir)?;
        Ok(Write::Rows(Ok(())))
    })
    .unwrap();
    assert_eq!(jobs::detach(&mut engine).unwrap(), id);
    assert!(matches!(
        jobs::replace(&mut engine, id, Some(row.clone()), row, false),
        Err(Error::Stale)
    ));
    assert_eq!(
        jobs::forget(&mut engine, &[], id, false, false)
            .unwrap_err()
            .code(),
        Code::NeedsConfirmation
    );
    let read = |e: &Engine| {
        e.reader()
            .folder(|view| view.get::<Publish>((id, node)))
            .unwrap()
    };
    assert!(read(&engine).is_some());
    jobs::forget(&mut engine, &[], id, true, false).unwrap();
    assert!(read(&engine).is_none());
}

#[test]
fn bridge_stops_on_drain_and_never_waits_for_the_folder() {
    let (_dir, mut engine, _) = fixture();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut connection = engine
        .connect_folder(move |job| tx.try_send(job).is_ok())
        .unwrap();
    std::thread::scope(|scope| {
        let request = scope.spawn(|| jobs::author(&mut connection, None));
        let job = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        job.run(&mut engine).unwrap();
        assert_eq!(request.join().unwrap().unwrap(), actor("E"));
    });
    drop(rx);
    assert!(matches!(
        jobs::author(&mut connection, None),
        Err(Error::Store(_))
    ));
}

#[test]
fn forget_works_after_an_interrupted_or_incompatible_local_row() {
    let (_dir, mut engine, _) = fixture();
    let id = [6; 16];
    let row = Folder {
        attached: false,
        path: b"/local".to_vec(),
        root: FileId {
            inode: 6,
            birth: None,
        },
        strategy: Strategy::TwoRenames,
        can_ask: false,
        identity: false,
        author: actor("E"),
        halt: None,
        answer: Answer::None,
        run: [7; 16],
        next: None,
    };
    jobs::replace(&mut engine, id, None, row.clone(), true).unwrap();
    jobs::replace(&mut engine, [8; 16], None, row.clone(), true).unwrap();
    jobs::local(&mut engine, move |_, _, changes, _, _| {
        changes.set((id, NodeId::from_u64(1)), &Publish::RemoveDir)?;
        Ok(Write::Rows(Ok(())))
    })
    .unwrap();
    engine
        .store
        .test_edit_raw_row("folder", &id, Some(&[2]))
        .unwrap();
    engine
        .store
        .test_edit_raw_row("folder_files", &[&id[..], &[3; 32]].concat(), Some(&[]))
        .unwrap();
    engine
        .store
        .test_edit_raw_row("folder_old", &[&id[..], &[5; 16]].concat(), Some(&[1]))
        .unwrap();
    assert_eq!(
        jobs::forget(&mut engine, &[], id, false, false)
            .unwrap_err()
            .code(),
        Code::NeedsConfirmation
    );
    jobs::forget(&mut engine, &[], id, true, false).unwrap();
    assert_eq!(
        engine
            .reader()
            .folder(|v| v.get::<Folder>([8; 16]))
            .unwrap(),
        Some(row)
    );
    assert_eq!(
        engine.reader().folder(|v| v.get::<Folder>(id)).unwrap(),
        None
    );
    engine.store.test_audit_primary().unwrap();
}

#[test]
fn a_local_decode_failure_crosses_the_bridge_without_stopping_the_writer() {
    use deve_ledger::store::StoreError;
    let (_dir, mut engine, _) = fixture();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut connection = engine
        .connect_folder(move |job| tx.try_send(job).is_ok())
        .unwrap();
    std::thread::scope(|scope| {
        let response = scope.spawn(|| {
            let result = super::bridge::Writer::run(&mut connection, |_| {
                Err::<(), _>(StoreError::FolderCorrupt("fixture"))
            });
            assert!(matches!(result, Err(StoreError::FolderCorrupt("fixture"))));
        });
        rx.recv_timeout(std::time::Duration::from_secs(20))
            .unwrap()
            .run(&mut engine)
            .unwrap();
        response.join().unwrap();
    });
    assert_eq!(jobs::author(&mut engine, None).unwrap(), actor("E"));
}

#[test]
fn attach_checks_the_grant_before_io_and_again_on_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let mut no_grant = engine(&dir);
    let fs = files::faults::Faults::new();
    assert!(matches!(
        binding::Bound::attach(&fs, &mut no_grant, |_| {}),
        Err(Error::MissingAuthor {device,author: None}) if device == no_grant.signer.public_key()
    ));
    use super::files::Files;
    assert!(fs.list(std::path::Path::new("")).unwrap().is_empty());

    let (_dir, mut engine, _) = fixture();
    let mut fs = files::faults::Faults::new();
    fs.cannot_ask = true;
    let bound = binding::Bound::attach(&fs, &mut engine, |_| {}).unwrap();
    let other = files::faults::Faults::new();
    assert_eq!(
        binding::Bound::attach(&other, &mut engine, |_| {})
            .err()
            .unwrap()
            .code()
            .name(),
        "FolderAlreadyAttached"
    );
    assert!(other.list(std::path::Path::new("")).unwrap().is_empty());
    let mut row = bound.row.clone();
    let id = bound.id;
    assert_eq!(
        jobs::replace(&mut engine, [0; 16], None, row.clone(), true)
            .unwrap_err()
            .code()
            .name(),
        "FolderAlreadyAttached"
    );
    assert_eq!(
        jobs::forget(&mut engine, &[id], id, true, false)
            .unwrap_err()
            .code()
            .name(),
        "FolderAlreadyAttached"
    );
    jobs::detach(&mut engine).unwrap();
    row.author = actor("P");
    let previous = engine.reader().folder(|v| v.get::<Folder>(id)).unwrap();
    assert!(matches!(
        jobs::replace(&mut engine, id, previous, row, true),
        Err(Error::Code(Code::FolderAuthorMissing))
    ));
    assert!(engine.reader().folder(View::attached).unwrap().is_none());
}

#[test]
fn a_changed_grant_reaches_the_worker() {
    let (_dir, mut engine, world) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let mut revoke = world.get("g1").op.clone();
    revoke.intent = IntentId::from_u64(9511);
    revoke.parents = Frontier::from([world.id("g1")]);
    revoke.payload = Payload::Revocation(Revocation {
        grant: world.id("g1"),
        reason: RevocationReason::Revoked,
    });
    admit(&mut engine, &revoke, "R");
    let grants = single_notice(&connection);
    assert!(!grants.all && grants.grants && grants.tree.is_empty() && grants.docs.is_empty());
}

fn proposal(world: &World) -> deve_ledger::store::CommitInfo {
    use deve_ledger::store::{Admission, CommitInfo};
    use deve_model::{BranchId, Target};
    CommitInfo {
        generation: [1; 16],
        number: 7,
        fingerprint: [3; 32],
        admissions: vec![Admission {
            id: world.id("t0"),
            target: Target::Doc(NodeId(world.id("c0").0)),
            branch: BranchId([6; 16]),
        }],
    }
}

#[test]
fn a_refilling_channel_yields_to_the_folder_after_one_turn() {
    let (_dir, mut engine, w) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let notify = engine.folder.as_ref().unwrap();
    let mut commit = proposal(&w);
    commit.admissions[0].branch = deve_model::BranchId::MAIN;
    commit.admissions[0].target = deve_model::Target::Repository;
    notify.send(&commit, false, None);
    let mut count = 0;
    connection.drain(|msg| {
        assert!(msg.grants && !msg.all);
        count += 1;
        assert!(count <= 16);
        notify.send(&commit, false, None);
    });
    assert_eq!(count, 16);
    assert!(single_notice(&connection).grants);
    assert!(notices(&connection).is_empty());
}

#[test]
fn overflow_during_a_turn_preserves_the_next_queued_notice() {
    let (_dir, mut engine, w) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let notify = engine.folder.as_ref().unwrap();
    let mut commit = proposal(&w);
    commit.admissions[0].branch = deve_model::BranchId::MAIN;
    commit.admissions[0].target = deve_model::Target::Tree;
    let send = |n| notify.send(&commit, false, Some(vec![NodeId::from_u64(n)]));
    for n in 1..=16 {
        send(n);
    }
    let mut count = 0;
    let mut scans = 0;
    connection.drain(|change| {
        if change.all {
            assert_eq!(count, 16);
            scans += 1;
        } else {
            count += 1;
            assert_eq!(change.tree, [NodeId::from_u64(count)]);
            if count == 1 {
                send(17);
                send(18);
            }
        }
    });
    assert_eq!((count, scans), (16, 1));
    send(19);
    let batch = notices(&connection);
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].tree, [NodeId::from_u64(17)]);
    assert_eq!(batch[1].tree, [NodeId::from_u64(19)]);
}

#[test]
fn folder_notices_count_distinct_main_documents() {
    use deve_ledger::store::Admission;
    use deve_model::{BranchId, OpId, Target};
    let (_dir, mut engine, w) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let notify = engine.folder.as_ref().unwrap();
    let mut commit = proposal(&w);
    // A non-MAIN admission and many ops on just one MAIN document.
    let mut serial = 0;
    let mut op = |target| {
        serial += 1;
        Admission {
            id: OpId::from_u64(serial),
            branch: BranchId::MAIN,
            target,
        }
    };
    let doc = |n| Target::Doc(NodeId::from_u64(n));
    commit.admissions.extend((0..1024).map(|_| op(doc(512))));
    notify.send(&commit, false, None);
    let notice = single_notice(&connection);
    assert_eq!(notice.docs.as_ref(), [NodeId::from_u64(512)]);
    assert!(!notice.all);

    // Interleave a repeat of the first document with the other 511.
    for i in (1..512).rev() {
        commit.admissions.push(op(doc(i)));
        commit.admissions.push(op(doc(512)));
    }
    commit.admissions.push(op(doc(1)));
    commit.admissions.push(op(Target::Repository));
    notify.send(&commit, false, None);
    let notice = single_notice(&connection);
    assert!(notice.grants && !notice.all);
    let mut expected: Vec<_> = (1..=512).map(NodeId::from_u64).collect();
    expected.sort_unstable();
    assert_eq!(notice.docs.as_ref(), expected);

    commit.admissions.push(op(doc(513)));
    notify.send(&commit, false, None);
    let overflow = single_notice(&connection);
    assert!(overflow.all && overflow.docs.is_empty());
}

#[test]
fn folder_tree_notices_distinguish_empty_unknown_and_full() {
    use deve_ledger::store::TreeBefore;
    use deve_model::{BranchId, Target};
    let (_dir, mut engine, w) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let notify = engine.folder.as_ref().unwrap();
    let mut commit = proposal(&w);
    commit.admissions[0].branch = BranchId::MAIN;
    commit.admissions[0].target = Target::Tree;
    let mut changes = TreeBefore::new();
    notify.send(&commit, false, notify.tree_ids(&changes));
    assert!(notices(&connection).is_empty());
    notify.send(&commit, false, None);
    assert!(single_notice(&connection).all);

    // The 512 IDs are a combined limit over changed nodes and documents.
    for i in 1..=512 {
        changes.insert(NodeId::from_u64(i), None);
    }
    notify.send(&commit, false, notify.tree_ids(&changes));
    let full = single_notice(&connection);
    assert!(!full.all);
    assert!(full.tree.iter().eq(changes.keys()));

    // A node may change again before the folder drains its queue.
    let [a, b, c] = [1, 2, 3].map(NodeId::from_u64);
    for pair in [[b, c], [a, b]] {
        let batch = TreeBefore::from(pair.map(|id| (id, None)));
        notify.send(&commit, false, notify.tree_ids(&batch));
    }
    let batch = notices(&connection);
    assert_eq!(batch.len(), 2);
    assert!(!batch[0].all && !batch[1].all);
    assert_eq!(batch[0].tree, [b, c]);
    assert_eq!(batch[1].tree, [a, b]);

    let mut doc = commit.admissions[0];
    doc.target = Target::Doc(NodeId::from_u64(513));
    commit.admissions.push(doc);
    notify.send(&commit, false, notify.tree_ids(&changes));
    assert!(single_notice(&connection).all);
    changes.insert(NodeId::from_u64(513), None);
    assert!(notify.tree_ids(&changes).is_none());
}

#[test]
fn a_failure_after_the_tree_update_sends_no_folder_notice() {
    use crate::{Scope, StreamLimit, StreamStep};
    use deve_ledger::store::StoreError;
    use deve_model::BranchId;
    let (_dir, mut engine, w) = fixture();
    admit(&mut engine, &w.get("c0").op, "D1");
    let scope = Scope::Document(NodeId(w.id("c0").0));
    let listener = engine.subscribe(BranchId::MAIN, scope).unwrap();
    let connection = engine.connect_folder(|_| false).unwrap();
    let (before, _) = engine.stream_open(BranchId::MAIN, scope).unwrap();
    let limit = StreamLimit {
        changes: 1,
        text_bytes: 16,
    };
    let tip = engine
        .stream_page(
            BranchId::MAIN,
            scope,
            before,
            Default::default(),
            limit,
            &mut |_| panic!("at tip"),
        )
        .unwrap();
    assert!(matches!(tip, StreamStep::Tip));
    // Fail while keeping the step, after both views succeeded.
    engine.test_spoil_next_record();
    let [tree, text] = ["m1", "t0"].map(|name| {
        let op = w.get(name);
        encode_frame(&op.body, &op.signature)
    });
    let result = engine.deliver_product_slice(&[&tree, &text], Default::default(), &|| None);
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt("stream run"))),
        "{result:?}"
    );
    assert_eq!(engine.delivery_position(), before);
    assert!(notices(&connection).is_empty());
    assert!(listener.try_recv().is_err());
}

#[test]
fn proposal_commits_are_not_main_notices() {
    let (_dir, mut engine, world) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let commit = proposal(&world);
    let notify = engine.folder.as_ref().unwrap();
    notify.send(&commit, false, None);
    assert!(notices(&connection).is_empty());
}

#[test]
fn reset_wakes_the_worker_even_without_a_main_admission() {
    let (_dir, mut engine, world) = fixture();
    let connection = engine.connect_folder(|_| false).unwrap();
    let commit = proposal(&world);
    let notify = engine.folder.as_ref().unwrap();
    notify.send(&commit, true, None);
    assert!(single_notice(&connection).all);
    assert!(notices(&connection).is_empty());
}

#[test]
fn a_new_ledger_rejection_retains_its_name() {
    let (_dir, mut engine, _) = fixture();
    let err = jobs::finish::<()>(&mut engine, Outcome::Rejected("LaterReason".into()))
        .unwrap()
        .unwrap_err();
    assert!(err.to_string().contains("LaterReason"), "{err}");
    assert_ne!(err.code(), Code::FolderIo);
}

#[test]
fn only_the_live_worker_can_submit_jobs() {
    let (_dir, mut engine, _) = fixture();
    let first = engine.connect_folder(|_| false).unwrap();
    assert!(engine.connect_folder(|_| false).is_none());
    drop(first);
    assert!(engine.connect_folder(|_| false).is_some());
}
