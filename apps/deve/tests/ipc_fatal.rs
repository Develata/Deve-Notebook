//! A store that stops the host: who is told what, how soon the host is gone,
//! and what the next one answers (P6, "Failures"; C30).
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    faults::*,
    host::{Host, Raw, lookup, run},
    reads::committed,
    streams::*,
};
use deve_app::host::Point;
use deve_ledger::store::{
    RequestStatus, StoreError, ViewUpdateFault, ViewUpdatePoint,
    codec::{RequestKey, Section},
    with_commit_failure, with_view_update_fault,
};
use deve_model::{BranchId, wire::*};
use deve_protocol::client::Response;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// What a subscriber had before two more commits, and after them.
struct Damaged {
    before: Prepared,
    after: Prepared,
}

/// Two commits after `before`'s cursor, the delivery row of the first damaged:
/// only a resume from that cursor reads it, and the store opens.
async fn damaged(f: &Fixture) -> Damaged {
    let before = prepare(f).await;
    let host = f.start();
    let mut scene = Scene {
        f,
        peer: peer(&host).await,
        n: 300,
        doc: before.doc,
        head: before.head,
    };
    let op = scene.prepend("x ").await;
    let head = scene.prepend("y ").await;
    let follower = Follower::open(peer(&host).await, scene.scope()).await;
    let after = Prepared {
        doc: before.doc,
        head,
        held: follower.held,
        cursor: follower.cursor,
        fingerprint: follower.fingerprint,
    };
    drop(follower.peer);
    drop(scene);
    drop(host);
    damage_delivery(f, op);
    Damaged { before, after }
}

/// Resume from before the damaged row: the host finds it and stops.
async fn corrupt(host: &Host<'_>, at: &Prepared) {
    let mut other = peer(host).await;
    let call = resume(at.scope(), at.cursor.clone(), at.fingerprint);
    subscribe(&mut other, &call).await;
    let end = tokio::time::timeout(common::WAIT, other.next_event());
    assert!(end.await.expect("the connection ends").is_err());
}

#[test]
fn ipc_fatal_idle_subscriber() {
    run(async {
        let f = Fixture::initialized();
        let Damaged { before, after } = damaged(&f).await;
        let host = f.start();
        // Writable, its first snapshot read, and no call open.
        let (mut idle, _) = host.connected().await;
        raw_open(&mut idle, "s", after.scope(), WINDOW).await;
        until_push(&mut idle, "snapshot.end").await;
        corrupt(&host, &before).await;
        idle.close(1011, "StoreCorrupt").await;
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::StoreCorrupt(_)), "{error:?}");
    });
}

/// A step a commit records that names characters its view does not hold is
/// corruption found after the commit: the write is answered `StoreCorrupt`,
/// `StoreCorrupt` is what the host stops with, and the commit stands.
#[test]
fn ipc_recorded_step_corruption_stop() {
    run(async {
        let f = Fixture::initialized();
        let prepared = prepare(&f).await;
        let host = f.start_with(|_, env| {
            env.tune_engine = Some(Box::new(|engine| engine.test_spoil_next_record()));
        });
        let (mut idle, _) = host.connected().await;
        let mut follower = Follower::open(peer(&host).await, prepared.scope()).await;
        let mut writer = peer(&host).await;
        let mut head = prepared.head;
        // The first commit after a page of the stream records a step: the
        // second write at the latest.
        let mut refused = None;
        for n in 0..2 {
            let call = splice_call(&f, 200 + n, prepared.doc, head, &[(0, 0, "new ")]);
            let response = writer.call(&call).await.unwrap();
            if let Response::Error(error) = &response {
                let outcome = Some(FatalOutcome::Unknown);
                let corrupt = Error::StoreCorrupt(FatalDetail { outcome });
                assert_eq!(*error, corrupt);
                refused = Some(request(&call));
                break;
            }
            head = committed(response);
            follower.commit().await;
        }
        let (id, digest) = refused.expect("no write recorded a step");
        idle.close(1011, "StoreCorrupt").await;
        let error = stopped_by(host);
        assert!(
            matches!(error, StoreError::StoreCorrupt("stream run")),
            "{error:?}"
        );

        let host = f.start();
        let found = lookup(&mut peer(&host).await, id, digest).await;
        assert!(matches!(found, StatusOutcome::Receipt(_)), "{found:?}");
    });
}

/// The opcode and length of each whole frame in `bytes`, and whether one is
/// cut short.
fn frames(mut bytes: &[u8]) -> (Vec<(u8, usize)>, bool) {
    let mut whole = Vec::new();
    while !bytes.is_empty() {
        let (header, length) = match bytes.get(1) {
            Some(n @ 0..=125) => (2, u64::from(*n)),
            Some(126) if bytes.len() >= 4 => {
                (4, u64::from(u16::from_be_bytes([bytes[2], bytes[3]])))
            }
            Some(127) if bytes.len() >= 10 => {
                (10, u64::from_be_bytes(bytes[2..10].try_into().unwrap()))
            }
            _ => return (whole, true),
        };
        let end = header + usize::try_from(length).unwrap();
        if bytes.len() < end {
            return (whole, true);
        }
        whole.push((bytes[0] & 0x0f, end));
        bytes = &bytes[end..];
    }
    (whole, false)
}

/// After the cause no push that still waits may start (P6, "Failures"): a
/// subscriber that has not read its run gets what was already being sent, and
/// the Close.
#[test]
fn ipc_fatal_drops_queued_pushes() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut scene = Scene::new(&f, peer(&host).await).await;
        // Six bytes a scalar on the wire: a run of parts far over what a
        // socket holds.
        scene.prepend(&"\u{1}".repeat(300_000)).await;
        let (doc, head, scope) = (scene.doc, scene.head, scene.scope());
        drop(scene);
        drop(host);
        let watch = Watch::default();
        let host = f.start_with(|config, env| {
            config.drain = Duration::from_secs(10);
            env.hooks = Arc::new(watch.clone());
            env.engine_scope = Some(Box::new(|run| with_commit_failure(run)));
        });
        let (mut subscriber, _) = host.connected().await;
        raw_open(&mut subscriber, "open", scope, WINDOW).await;
        // It reads nothing more: the whole run waits in the host.
        watch.settled(Point::Page(0)).await;
        let call = splice_call(&f, 300, doc, head, &[(0, 0, "x")]);
        let mut writer = peer(&host).await;
        let failed = writer.call(&call).await.unwrap();
        assert!(
            matches!(failed, Response::Error(Error::StoreIo(_))),
            "{failed:?}"
        );
        let (frames, cut) = frames(&subscriber.rest().await);
        assert!(!cut);
        assert_eq!(frames.last().map(|f| f.0), Some(8), "no Close");
        let sent: usize = frames.iter().filter(|f| f.0 == 1).map(|f| f.1).sum();
        // What the socket held and the part it was taking: 8 KiB of socket on
        // macOS, some 200 KiB on Linux, and a part of 100 KiB. The run that
        // waited is some 1 MiB.
        assert!((1..512 << 10).contains(&sent), "{sent} bytes of pushes");
        stopped_by(host);
    });
}

#[test]
fn ipc_fatal_blocked_subscriber() {
    run(async {
        let f = Fixture::initialized();
        let Damaged { before, after } = damaged(&f).await;
        // Only the fatal deadline can drop the subscriber.
        let watch = Watch::default();
        let host = f.start_with(|config, env| {
            config.drain = Duration::from_secs(1);
            config.limits.write_ms = 600_000;
            env.hooks = Arc::new(watch.clone());
        });
        let (mut subscriber, _) = host.connected().await;
        let call = resume(after.scope(), after.cursor.clone(), after.fingerprint);
        subscriber.call("s", &call).await;
        common::host::result(&subscriber.text().await, "s", Method::StreamResume);
        // A commit far larger than the socket holds.
        let large = "z".repeat(600_000);
        let call = splice_call(&f, 400, after.doc, after.head, &[(0, 0, &large)]);
        let head = committed(peer(&host).await.call(&call).await.unwrap());
        // It stops inside the first push, with a write it has no answer to: the
        // engine has committed it, and the answer waits behind the push.
        let mut received = subscriber.bytes(64).await;
        let mine = splice_call(&f, 401, after.doc, head, &[(0, 0, "mine ")]);
        let answers = watch.count(Point::Answer(0));
        subscriber.call("w", &mine).await;
        watch.until(Point::Answer(0), answers + 1).await;
        let stopping = Instant::now();
        corrupt(&host, &before).await;
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::StoreCorrupt(_)), "{error:?}");
        // Far past the configured second, for a loaded machine. With no
        // deadline the host would wait out `write_ms`.
        assert!(
            stopping.elapsed() < Duration::from_secs(8),
            "past the deadline"
        );
        received.extend(subscriber.rest().await);
        let (frames, cut) = frames(&received);
        assert!(
            frames.iter().all(|f| f.0 != 8),
            "a Close reached a blocked writer"
        );
        assert!(cut || received.len() < large.len(), "all of it was sent");

        assert!(
            !String::from_utf8_lossy(&received).contains(r#""id":"w""#),
            "the write was answered"
        );

        // The same client, on the next host: its write by its status, then its
        // stream from the last cursor it installed.
        let host = f.start();
        let (id, digest) = request(&mine);
        let mut back = peer(&host).await;
        let found = lookup(&mut back, id, digest).await;
        assert!(matches!(found, StatusOutcome::Receipt(_)), "{found:?}");
        let mut held = after.held;
        let call = resume(before.scope(), after.cursor, after.fingerprint);
        subscribe(&mut back, &call).await;
        for _ in 0..2 {
            let commit = installable(&mut back).await;
            held.apply(&commit.content);
            install(&mut back, &commit).await;
        }
        quiet(&mut back).await;
        let (read, _) = read_text(&mut back, before.doc, At::Tip).await;
        assert_eq!(held, read);
        assert_eq!(read.string(), format!("mine {large}y x base"));
    });
}

/// Hold the engine thread in a status call, queue `first` and then `second`
/// behind it, each on its own connection, and let go.
async fn queued(host: &Host<'_>, watch: &Watch, first: &Call<'_>, second: &Call<'_>) -> (Raw, Raw) {
    let (mut a, _) = host.connected().await;
    let (mut b, _) = host.connected().await;
    let (mut held, _) = host.connected().await;
    let release = watch.hold(Point::Status);
    held.call("x", &Call::RepoStatus(Empty {})).await;
    watch.until(Point::Status, 1).await;
    let queued = watch.count(Point::Queued);
    a.call("a", first).await;
    watch.until(Point::Queued, queued + 1).await;
    b.call("b", second).await;
    watch.until(Point::Queued, queued + 2).await;
    release.send(()).unwrap();
    held.text().await;
    (a, b)
}

fn get(doc: deve_model::NodeId) -> Call<'static> {
    Call::ViewGet(ViewGet {
        branch: BranchId::MAIN,
        scope: Scope::Doc(doc),
        at: At::Tip,
        page: None,
    })
}

/// Break every row of a table the rebuild makes anew.
fn break_derived(f: &Fixture, table: &str) {
    let mut store = f.open();
    let rows = store.table_rows(table).unwrap();
    assert!(!rows.is_empty(), "{table}");
    for (key, _) in &rows {
        store.test_edit_raw_row(table, key, Some(&[0xff])).unwrap();
    }
    store.close().unwrap();
}

#[test]
fn ipc_corruption_stop() {
    run(async {
        let f = Fixture::initialized();
        let prepared = prepare(&f).await;
        let host = f.start();
        let (whole, version) = read_text(&mut peer(&host).await, prepared.doc, At::Tip).await;
        drop(host);
        break_derived(&f, "heights");

        let watch = Watch::default();
        let host = f.start_with(|_, env| env.hooks = Arc::new(watch.clone()));
        let write = prepared.write(&f, "new ");
        let (mut reader, mut writer) = queued(&host, &watch, &get(prepared.doc), &write).await;
        // The read is told and gets nothing of the document; the write behind
        // it is not tried.
        let fatal = Error::StoreCorrupt(FatalDetail { outcome: None });
        reader.error(Some("a"), fatal).await;
        reader.close(1011, "StoreCorrupt").await;
        let stopped = Error::StoreStopped(StopCause {
            cause: ErrorCode::StoreCorrupt,
        });
        writer.error(Some("b"), stopped).await;
        writer.close(1011, "StoreCorrupt").await;
        watch.told_before_answer(&[1, 2], 1);
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::StoreCorrupt(_)), "{error:?}");
        assert_eq!(recorded(&f, &write), RequestStatus::Unknown);

        // The documented path: rebuild the derived tables, start, read again.
        deve_app::host::recover(&f.store, f.repo).unwrap();
        let host = f.start();
        let mut back = peer(&host).await;
        let (read, again) = read_text(&mut back, prepared.doc, At::Tip).await;
        assert_eq!((read, again.fingerprint), (whole, version.fingerprint));
    });
}

/// Corruption that redb itself finds, in a read: the caller, the call queued
/// behind it and both Closes name it as corruption this crate finds.
#[test]
fn ipc_redb_corruption_stop() {
    run(async {
        let f = Fixture::initialized();
        let prepared = prepare(&f).await;
        let watch = Watch::default();
        let host = f.start_with(|_, env| {
            env.hooks = Arc::new(watch.clone());
            env.engine_scope = Some(Box::new(|run| {
                let fault = ViewUpdateFault::RedbCorrupt;
                with_view_update_fault(ViewUpdatePoint::LiveCut, fault, run)
            }));
        });
        let read = resume(
            prepared.scope(),
            prepared.cursor.clone(),
            prepared.fingerprint,
        );
        let write = prepared.write(&f, "new ");
        let (mut reader, mut writer) = queued(&host, &watch, &read, &write).await;
        let fatal = Error::StoreCorrupt(FatalDetail { outcome: None });
        reader.error(Some("a"), fatal).await;
        reader.close(1011, "StoreCorrupt").await;
        let stopped = Error::StoreStopped(StopCause {
            cause: ErrorCode::StoreCorrupt,
        });
        writer.error(Some("b"), stopped).await;
        writer.close(1011, "StoreCorrupt").await;
        watch.told_before_answer(&[1, 2], 1);
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::Redb(_)), "{error:?}");
        assert_eq!(recorded(&f, &write), RequestStatus::Unknown);
    });
}

#[test]
fn ipc_damaged_page_stops_host() {
    use std::fs;
    use std::os::unix::fs::FileExt;
    run(async {
        let f = Fixture::initialized();
        let before = prepare(&f).await;
        let sent = before.write(&f, "accepted ");
        let (request_id, digest) = request(&sent);
        let host = f.start();
        let head = committed(peer(&host).await.call(&sent).await.unwrap());
        let expected = lookup(&mut peer(&host).await, request_id, digest).await;
        assert!(matches!(expected, StatusOutcome::Receipt(_)));
        drop(host);

        // Damage the actual stored receipt, without a redb transaction.
        // A read that trusts the page will report a request conflict.
        let ledger = f.store.join("ledger.redb");
        let bytes = fs::read(&ledger).unwrap();
        let offsets: Vec<_> = bytes
            .windows(digest.len())
            .enumerate()
            .filter_map(|(i, b)| (b == digest).then_some(i as u64))
            .collect();
        assert!(!offsets.is_empty());
        let set = |byte| {
            let file = fs::File::options().write(true).open(&ledger).unwrap();
            for offset in &offsets {
                file.write_all_at(&[byte], *offset).unwrap();
            }
            file.sync_all().unwrap();
        };
        let watch = Watch::default();
        let host = f.start_cold(|_, env| env.hooks = Arc::new(watch.clone()));
        set(digest[0] ^ 1);
        let read = Call::RequestStatus(deve_model::wire::RequestStatus { request_id, digest });
        let write = splice_call(&f, 201, before.doc, head, &[(0, 0, "queued ")]);
        let (mut reader, mut writer) = queued(&host, &watch, &read, &write).await;
        reader
            .error(
                Some("a"),
                Error::StoreCorrupt(FatalDetail { outcome: None }),
            )
            .await;
        reader.close(1011, "StoreCorrupt").await;
        writer
            .error(
                Some("b"),
                Error::StoreStopped(StopCause {
                    cause: ErrorCode::StoreCorrupt,
                }),
            )
            .await;
        writer.close(1011, "StoreCorrupt").await;
        watch.told_before_answer(&[1, 2], 1);
        assert!(matches!(
            stopped_by(host),
            StoreError::StoreCorrupt("changed ledger block")
        ));
        // D138. The host left what it had expected to read. Before that a
        // full check at the next start could choose an older commit.
        assert!(f.store.join("ledger.sums").is_file());

        // Undo only the injected bit. Restoring a backup here would hide
        // an unwanted commit of the call that waited behind the read.
        set(digest[0]);
        assert_eq!(recorded(&f, &write), RequestStatus::Unknown);
        let host = f.start();
        assert_eq!(
            lookup(&mut peer(&host).await, request_id, digest).await,
            expected
        );
    });
}

#[test]
fn ipc_read_io_stop() {
    run(async {
        let f = Fixture::initialized();
        let prepared = prepare(&f).await;
        let watch = Watch::default();
        let host = f.start_with(|_, env| {
            env.hooks = Arc::new(watch.clone());
            // The stream's resume is the first read that takes a live cut.
            env.engine_scope = Some(Box::new(|run| {
                with_view_update_fault(ViewUpdatePoint::LiveCut, ViewUpdateFault::Io, run)
            }));
        });
        let read = resume(
            prepared.scope(),
            prepared.cursor.clone(),
            prepared.fingerprint,
        );
        let write = prepared.write(&f, "new ");
        let (mut reader, mut writer) = queued(&host, &watch, &read, &write).await;
        let fatal = Error::StoreIo(FatalDetail { outcome: None });
        reader.error(Some("a"), fatal).await;
        reader.close(1011, "StoreIo").await;
        let stopped = Error::StoreStopped(StopCause {
            cause: ErrorCode::StoreIo,
        });
        writer.error(Some("b"), stopped).await;
        writer.close(1011, "StoreIo").await;
        watch.told_before_answer(&[1, 2], 1);
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::Io(_)), "{error:?}");

        let host = f.start();
        let (id, digest) = request(&write);
        let found = lookup(&mut peer(&host).await, id, digest).await;
        assert_eq!(found, StatusOutcome::Unknown);
    });
}

/// Put the commit counter at its maximum, with the delivery row it then ends
/// at, so that the store still opens.
fn counter_at_maximum(f: &Fixture) {
    // A row's first byte is its layout's version.
    let versioned = |n: u64| [&[1][..], &n.to_be_bytes()].concat();
    let mut store = f.open();
    let (_, tip) = store.table_rows("delivery").unwrap().pop().unwrap();
    store
        .test_edit_raw_row("delivery", &(u64::MAX - 1).to_be_bytes(), Some(&tip))
        .unwrap();
    store
        .test_edit_raw_row("counters", b"next_commit", Some(&versioned(u64::MAX)))
        .unwrap();
    store.close().unwrap();
}

#[test]
fn ipc_counter_overflow_stop() {
    run(async {
        let f = Fixture::initialized();
        prepare(&f).await;
        counter_at_maximum(&f);
        let ops = op_count(&f);
        let entry = Call::EntrySubmit(common::host::entry(&f, 7));
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        raw.call("w", &entry).await;
        raw.error(Some("w"), Error::CounterOverflow(unknown()))
            .await;
        raw.close(1011, "CounterOverflow").await;
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::CounterOverflow), "{error:?}");
        assert_eq!(recorded(&f, &entry), RequestStatus::Unknown);
        assert_eq!(op_count(&f), ops);
    });
}

/// The receipt of `call`, however many pages its ops take.
fn receipt(outcome: StatusOutcome) -> Box<Receipt> {
    let StatusOutcome::Receipt(found) = outcome else {
        panic!("a receipt, got {outcome:?}")
    };
    found
}

#[test]
fn ipc_next_base_corrupt_page() {
    run(async {
        let f = Fixture::initialized();
        let prepared = prepare(&f).await;
        // Over a thousand ops in one command: its receipt has a second page.
        let splices = vec![(0, 0, "a"); 1_100];
        let call = splice_call(&f, 500, prepared.doc, prepared.head, &splices);
        let (id, digest) = request(&call);
        let host = f.start();
        committed(peer(&host).await.call(&call).await.unwrap());
        let whole = receipt(lookup(&mut peer(&host).await, id, digest).await);
        assert!(
            whole.op_count > whole.ops.len() as u64,
            "{}",
            whole.op_count
        );
        drop(host);
        // Page zero is the receipt's inline part; page one is only the next
        // base's to read.
        let page = RequestKey {
            creating_key: f.key(),
            request_id: id,
        }
        .chunk_key(Section::Ops, 1);
        let mut store = f.open();
        let pages = store.table_rows("request_chunks").unwrap();
        assert!(pages.iter().any(|(key, _)| key[..] == page));
        store
            .test_edit_raw_row("request_chunks", &page, None)
            .unwrap();
        store.close().unwrap();

        let host = f.start();
        let found = receipt(lookup(&mut peer(&host).await, id, digest).await);
        assert_eq!(found, whole, "status answers from the inline page");
        let (mut raw, _) = host.connected().await;
        raw.call("w", &call).await;
        raw.error(Some("w"), Error::StoreCorrupt(unknown())).await;
        raw.close(1011, "StoreCorrupt").await;
        let error = stopped_by(host);
        assert!(matches!(error, StoreError::StoreCorrupt(_)), "{error:?}");
    });
}
