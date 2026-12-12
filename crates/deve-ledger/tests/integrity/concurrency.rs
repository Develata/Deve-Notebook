use super::checks::stopped;
use crate::fixture::{first_doc, hot_options, open, request, seed, start};
use crate::harness::frame;
use crate::persistent::{Directory, NO_TIME};
use crate::support::{World, repo};
use deve_ledger::store::{
    CrashEvent, MetricsReader, Settlement, Store, StoreError, with_crash_observer,
};
use deve_ledger::{Response, State};
use deve_model::Target;
use redb::{ReadableDatabase, ReadableTable};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

fn recv<T>(rx: &Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(15))
        .expect("barrier timed out")
}

fn barrier(event: CrashEvent, name: &str, point: &str) -> bool {
    matches!(event, CrashEvent::Barrier { site, phase, .. } if site == name && phase == point)
}

#[test]
fn integrity_metrics_reader_overlaps_uncommitted_writer() {
    fn require_send_sync<T: Send + Sync>() {}
    require_send_sync::<MetricsReader>();
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let reader = store.metrics_reader();
    let doc = first_doc(&world);
    let wire = frame(world.get("tX"));
    let (entered, in_txn) = mpsc::channel();
    let (resume, go) = mpsc::channel();
    let writer = thread::spawn(move || {
        let answer = with_crash_observer(
            move |event| {
                if barrier(event, "apply", "after") {
                    entered.send(()).unwrap();
                    recv(&go);
                }
            },
            false,
            || store.deliver(&wire, NO_TIME),
        )
        .unwrap();
        assert_eq!(answer, Response::New(State::Admitted));
        store
    });
    recv(&in_txn);
    assert_eq!(reader.text(doc).unwrap().as_deref(), Some("ab"));
    resume.send(()).unwrap();
    let store = writer.join().unwrap();
    assert_eq!(reader.text(doc).unwrap().as_deref(), Some("Xab"));
    store.close().unwrap();
    stopped(reader.text(doc));
    open(&dir, hot_options(0)).close().unwrap();
    Store::recover_derived(&dir.0, repo("R1"), hot_options(0)).unwrap();
    stopped(reader.text(doc));
}

#[test]
fn integrity_metrics_stop_preserves_an_in_flight_store_read() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0", "m1", "tm"]);
    let damaged = first_doc(&world);
    let intact = crate::harness::node(&world, "m1");
    store.test_remove_log(Target::Doc(damaged), 0).unwrap();
    let reader = store.metrics_reader();
    let (entered, in_txn) = mpsc::channel();
    let (resume, go) = mpsc::channel();
    thread::scope(|scope| {
        let read = scope.spawn(|| {
            with_crash_observer(
                move |event| {
                    if barrier(event, "store_read", "snapshot") {
                        entered.send(()).unwrap();
                        recv(&go);
                    }
                },
                false,
                || store.text(&intact),
            )
        });
        recv(&in_txn);
        assert!(matches!(
            reader.text(damaged),
            Err(StoreError::StoreCorrupt(_))
        ));
        resume.send(()).unwrap();
        assert_eq!(read.join().unwrap().unwrap().as_deref(), Some("z"));
    });
    stopped(store.text(&intact));
}

fn close_waits(point: &'static str, drop_store: bool) {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(0));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let reader = store.metrics_reader();
    let later = store.metrics_reader();
    let doc = first_doc(&world);
    let (inside, entered) = mpsc::channel();
    let (resume, release_read) = mpsc::channel();
    let read = thread::spawn(move || {
        with_crash_observer(
            move |event| {
                if barrier(event, "metrics_read", point) {
                    inside.send(()).unwrap();
                    recv(&release_read);
                }
            },
            false,
            || reader.text(doc),
        )
    });
    recv(&entered);
    let (starting, started) = mpsc::channel();
    let (closed, gate_closed) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let close = thread::spawn(move || {
        starting.send(()).unwrap();
        with_crash_observer(
            move |event| {
                if barrier(event, "metrics_close", "closed") {
                    closed.send(()).unwrap();
                }
            },
            false,
            || {
                if drop_store {
                    drop(store);
                } else {
                    store.close().unwrap();
                }
            },
        );
        done.send(()).unwrap();
    });
    recv(&started);
    if point == "snapshot" {
        recv(&gate_closed);
        stopped(later.text(doc));
    } else {
        // A read inside admission holds the very lock that marks close.
        assert!(gate_closed.recv_timeout(Duration::from_millis(40)).is_err());
    }
    assert!(finished.try_recv().is_err());
    resume.send(()).unwrap();
    assert_eq!(read.join().unwrap().unwrap().as_deref(), Some("ab"));
    recv(&finished);
    close.join().unwrap();
    open(&dir, hot_options(0)).close().unwrap();
    stopped(later.text(doc));
}

#[test]
fn integrity_metrics_close_waits_for_snapshot() {
    close_waits("snapshot", false);
}

#[test]
fn integrity_metrics_close_serializes_reader_admission() {
    close_waits("admission", false);
}

#[test]
fn integrity_metrics_drop_drains_readers_and_releases_file() {
    close_waits("snapshot", true);
}

fn reader_stops_writer(settlement: bool) {
    let dir = Directory::new();
    let world = World::build();
    let options = hot_options(u64::MAX);
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0", "m1", "tm"]);
    let doc = first_doc(&world);
    store.test_remove_log(Target::Doc(doc), 0).unwrap();
    let reader = store.metrics_reader();
    let (at_commit, blocked) = mpsc::channel();
    let (resume, go) = mpsc::channel();
    let op = crate::fixture::doc_edit(
        &world,
        crate::harness::node(&world, "m1"),
        crate::harness::insert(0, "b"),
        &[world.id("tm")],
        &[],
        1000,
    );
    let id = op.id;
    let wire = frame(&op);
    let writer = thread::spawn(move || {
        with_crash_observer(
            move |event| {
                if barrier(event, "commit", "after") {
                    at_commit.send(()).unwrap();
                    recv(&go);
                }
            },
            false,
            || {
                if settlement {
                    assert!(matches!(
                        store.settle_signed_entry(
                            request(2),
                            repo("R1"),
                            [2; 32],
                            &[&wire],
                            NO_TIME
                        ),
                        Ok(Settlement::Receipt(_))
                    ));
                } else {
                    assert_eq!(
                        store.deliver(&wire, NO_TIME).unwrap(),
                        Response::New(State::Admitted)
                    );
                }
            },
        );
        store
    });
    recv(&blocked);
    assert!(matches!(reader.text(doc), Err(StoreError::StoreCorrupt(_))));
    resume.send(()).unwrap();
    let mut store = writer.join().unwrap();
    stopped(store.state(&id));
    stopped(store.deliver(&[], NO_TIME));
    assert!(store.test_hot().is_empty());
    stopped(reader.text(doc));
    // Inspect the durable write on the isolated fixture after close.
    store.close().unwrap();
    let db = redb::Database::open(dir.0.join("ledger.redb")).unwrap();
    let txn = db.begin_read().unwrap();
    assert!(
        txn.open_table(redb::TableDefinition::<&[u8], &[u8]>::new("ops"))
            .unwrap()
            .get(id.0.as_slice())
            .unwrap()
            .is_some()
    );
}

#[test]
fn integrity_metrics_stop_survives_delivery_return() {
    reader_stops_writer(false);
}

#[test]
fn integrity_metrics_stop_survives_settlement_return() {
    reader_stops_writer(true);
}
