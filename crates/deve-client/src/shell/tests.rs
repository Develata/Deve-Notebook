use super::*;
use crate::{backup::example, files::tests::Scratch};
use deve_editor::{Action, Changes, Names, Pos, Revision, Splice, StepId, Text};
use deve_model::{OpId, request::Command, wire::Call};
use std::{
    sync::mpsc,
    task::{Context, Poll, Wake, Waker},
    time::Duration,
};

/// No executor in the client crate. These futures wait only for local
/// notifications, each tied to one of finitely many actions in a test.
pub(crate) fn complete<F: Future>(future: F) -> F::Output {
    struct Signal(mpsc::Sender<()>);
    impl Wake for Signal {
        fn wake(self: Arc<Self>) {
            let _ = self.0.send(());
        }
    }
    let (tx, rx) = mpsc::channel();
    let waker = Waker::from(Arc::new(Signal(tx)));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(future);
    for _ in 0..64 {
        if let Poll::Ready(out) = f.as_mut().poll(&mut cx) {
            return out;
        }
        rx.recv_timeout(Duration::from_secs(15)).unwrap();
    }
    panic!("unbounded notification loop")
}

fn setup(tmp: &Scratch) -> (Client, Driver) {
    let b = example();
    client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap()
}

pub(crate) fn begin(client: &Client, backups: bool) -> Document {
    let mut doc = client.open(example().address, backups).unwrap();
    // The real driver waits for the disk claim before starting.
    complete(doc.port.ready.notified());
    doc.port.disk.opening().unwrap().unwrap();
    let p = Point::after(None, vec![OpId([0; 32])], [7; 32], Bytes(vec![1]), 0).unwrap();
    doc.port.access(
        Some(Peer {
            key: example().key,
            author: Some(ActorId([8; 32])),
        }),
        Access::ReadWrite,
    );
    doc.port
        .start(Start::new(p.revision, Text::default(), Names::default()), p);
    let start = complete(doc.start()).unwrap();
    assert_eq!(start.access, Access::ReadWrite);
    assert_eq!(start.backups, backups);
    doc
}

#[test]
fn shutdown_keeps_the_editors_last_backup() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let start = Start::new(Revision(0), Text::default(), Names::default());
    let mut editor = deve_editor::Editor::open(start, 0).unwrap();
    editor.insert(0, "typed").unwrap();
    assert!(editor.requests().is_empty());
    client.shutdown();
    assert!(matches!(doc.send(edit(1)), Err(ClientError::Order)));
    let event = complete(doc.next()).unwrap();
    assert!(matches!(&event, HostEvent::Closed { code } if code.as_str() == "ClientShutdown"));
    editor.take(0, event);
    let requests = editor.requests();
    assert!(matches!(requests.as_slice(), [Request::Backup(_)]));
    for request in requests {
        doc.send(request).unwrap();
    }
    complete(doc.close(editor.backup())).unwrap();
    complete(driver.hub.drained());
    let b = example();
    let (_, roots) = driver.hub.files.claim(b.repo, b.address).unwrap();
    assert_eq!(roots[0].entries[0].text.words[0].come, "typed");
}

#[test]
fn shutdown_close_cannot_succeed_on_a_broken_disk() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let held = Scratch::new();
    std::fs::rename(&tmp.0, &held.0).unwrap();
    client.shutdown();
    let text = example().entries.remove(0).text;
    assert!(matches!(
        complete(doc.close(vec![text])),
        Err(ClientError::Files(_))
    ));
    assert!(!doc.retired);
    drop(doc);
    complete(driver.hub.drained());
}

#[test]
fn close_rejects_text_without_a_writable_window() {
    let tmp = Scratch::new();
    let (client, _driver) = setup(&tmp);
    for backups in [false, true] {
        let mut doc = begin(&client, backups);
        let live = Arc::new(Wakes::default());
        assert!(poll(&mut doc, &live).is_pending());
        if backups {
            complete(doc.close(vec![])).unwrap();
        }
        let text = example().entries.remove(0).text;
        assert!(matches!(
            complete(doc.close(vec![text])),
            Err(ClientError::Order)
        ));
        assert_eq!(live.0.load(Ordering::Relaxed), u64::from(!backups));
        complete(doc.close(vec![])).unwrap();
    }
}

#[test]
fn stopped_below_fence_returns_the_bytes_and_releases_the_lane() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let held = Scratch::new();
    std::fs::rename(&tmp.0, &held.0).unwrap();
    doc.send(Request::Backup(vec![example().entries.remove(0).text]))
        .unwrap();
    doc.send(edit(1)).unwrap();
    let ticket = doc.ids.request(EditId(1)).unwrap();
    let mut deck = crate::connection::Deck::default();
    let hub = &driver.hub;
    assert!(deck.collect(hub, doc.peer));
    assert!(hub.orders.lock().unwrap().charged() > 0);
    let disk = doc.port.disk.clone();
    drop(doc);
    complete(async {
        while !disk.status().stopped {
            hub.wake.notified().await;
        }
    });
    assert!(disk.status().failed.is_some());
    assert!(!deck.collect(hub, None));
    assert_eq!(hub.orders.lock().unwrap().charged(), 0);
    assert!(ticket.sent.get().is_none());
}

#[test]
fn first_close_after_repair_reports_its_own_write() {
    for shutdown in [false, true] {
        let tmp = Scratch::new();
        let (client, driver) = setup(&tmp);
        let mut doc = begin(&client, true);
        let held = Scratch::new();
        std::fs::rename(&tmp.0, &held.0).unwrap();
        if shutdown {
            client.shutdown();
            assert!(matches!(
                complete(doc.next()),
                Some(HostEvent::Closed { .. })
            ));
        }
        let text = example().entries.remove(0).text;
        doc.send(Request::Backup(vec![text.clone()])).unwrap();
        assert!(matches!(
            complete(doc.close(vec![text.clone()])),
            Err(ClientError::Files(_))
        ));
        assert!(!doc.retired);
        std::fs::rename(&held.0, &tmp.0).unwrap();
        complete(doc.close(vec![text.clone()])).unwrap();
        let b = example();
        let (_, roots) = driver.hub.files.claim(b.repo, b.address).unwrap();
        assert_eq!(roots[0].entries[0].text, text);
    }
}

#[derive(Default)]
struct Wakes(AtomicU64);

impl Wake for Wakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn poll(doc: &mut Document, count: &Arc<Wakes>) -> Poll<Option<HostEvent>> {
    let waker = Waker::from(count.clone());
    doc.poll_next(&mut Context::from_waker(&waker))
}

fn changed() -> HostEvent {
    HostEvent::Changed {
        from: Revision(0),
        to: Revision(1),
        changes: Changes::identity(0),
        answer: None,
    }
}

#[test]
fn a_failed_digest_rewrite_after_close_keeps_the_in_flight_warning() {
    use crate::backup::Found;
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let start = Start::new(Revision(0), Text::default(), Names::default());
    let mut editor = deve_editor::Editor::open(start, 0).unwrap();
    editor.insert(0, "sent").unwrap();
    editor.end_step(0);
    editor.insert(1, "queued").unwrap();
    for request in editor.requests() {
        doc.send(request).unwrap();
    }
    let item = driver
        .hub
        .orders
        .lock()
        .unwrap()
        .ready
        .pop_front()
        .unwrap()
        .freeze();
    let work = item.work;
    let disk = Arc::downgrade(&item.disk);
    *item.disk.before_write.lock().unwrap() = Some(Box::new(move |file| {
        // Send after the final text was prepared, before it reaches disk.
        if work.ticket.sent.set(work.frozen.identity()).is_ok() {
            disk.upgrade().unwrap().sent();
            Ok(())
        } else {
            assert_eq!(
                file.entries[0].request,
                Some((work.ticket.id, Some(work.frozen.identity().1)))
            );
            Err(io::ErrorKind::StorageFull.into())
        }
    }));
    let result = complete(doc.close(editor.backup()));
    let status = item.disk.status();
    assert!(status.stopped);
    assert_eq!((status.durable, status.attempted), (1, 2));
    assert_eq!(status.failed, Some(io::ErrorKind::StorageFull));
    let b = example();
    let (_, mut roots) = driver.hub.files.claim(b.repo, b.address).unwrap();
    let file = roots.pop().unwrap();
    assert_eq!(file.checks(&b.store, b.key).next().unwrap().digest, [0; 32]);
    for answer in [Found::Unknown, Found::Conflict] {
        let mut answers = [answer, Found::Unknown].into_iter();
        let kept = file.clone().restore(&b.store, b.key, &mut answers).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].words[0].come, "sent");
        assert!(kept[0].perhaps);
        assert_eq!(kept[1].words[0].come, "queued");
        // A conflict leaves the queued text as the first unknown.
        assert_eq!(kept[1].perhaps, answer == Found::Conflict);
    }
    result.unwrap();
}

#[test]
fn failed_close_wakes_the_last_poller_and_retry_retires_quietly() {
    let tmp = Scratch::new();
    let (client, _driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let stale = Arc::new(Wakes::default());
    let live = Arc::new(Wakes::default());
    assert!(poll(&mut doc, &stale).is_pending());
    assert!(poll(&mut doc, &live).is_pending());
    let held = Scratch::new();
    std::fs::rename(&tmp.0, &held.0).unwrap();
    let text = example().entries.remove(0).text;
    assert!(matches!(
        complete(doc.close(vec![text.clone()])),
        Err(ClientError::Files(_))
    ));
    assert_eq!(stale.0.load(Ordering::Relaxed), 0);
    assert_eq!(live.0.swap(0, Ordering::Relaxed), 1);
    assert!(matches!(
        poll(&mut doc, &live),
        Poll::Ready(Some(HostEvent::Access(Access::Paused(code)))) if code.as_str() == "ClientIo"
    ));
    std::fs::rename(&held.0, &tmp.0).unwrap();
    doc.send(Request::Backup(vec![text.clone()])).unwrap();
    assert!(matches!(
        complete(doc.next()),
        Some(HostEvent::Access(Access::ReadWrite))
    ));
    assert!(poll(&mut doc, &live).is_pending());
    complete(doc.close(vec![text])).unwrap();
    assert_eq!(live.0.load(Ordering::Relaxed), 0);
}

#[test]
fn cancelling_close_returns_the_wake_to_the_shell() {
    let tmp = Scratch::new();
    let (client, _driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let live = Arc::new(Wakes::default());
    assert!(poll(&mut doc, &live).is_pending());
    let (release, held) = mpsc::channel();
    *doc.port.disk.before_write.lock().unwrap() = Some(Box::new(move |_| {
        held.recv_timeout(Duration::from_secs(15))
            .map_err(io::Error::other)
    }));
    {
        let mut close = std::pin::pin!(doc.close(vec![]));
        assert!(
            close
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }
    release.send(()).unwrap();
    assert_eq!(live.0.swap(0, Ordering::Relaxed), 1);
    assert!(!doc.retired);
    release.send(()).unwrap();
    complete(doc.close(vec![])).unwrap();
}

#[test]
fn poll_next_replaces_the_waker_and_wakes_once_for_each_kind() {
    let tmp = Scratch::new();
    let (client, _driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let stale = Arc::new(Wakes::default());
    let live = Arc::new(Wakes::default());
    for event in [
        HostEvent::Access(Access::ReadOnly("read".into())),
        changed(),
        HostEvent::Snapshot {
            revision: Revision(2),
            text: Text::default(),
            names: Names::default(),
            answer: None,
        },
        HostEvent::Refused {
            edit: EditId(1),
            code: "no".into(),
            then: deve_editor::Then::Draft,
        },
        HostEvent::Unknown {
            edit: EditId(2),
            code: "lost".into(),
        },
        HostEvent::Closed {
            code: "done".into(),
        },
    ] {
        assert!(poll(&mut doc, &stale).is_pending());
        assert!(poll(&mut doc, &live).is_pending());
        let kind = std::mem::discriminant(&event);
        match event {
            HostEvent::Access(access) => doc.port.access(None, access),
            HostEvent::Closed { code } => doc.port.end(code),
            e => {
                if let HostEvent::Refused { edit, .. } | HostEvent::Unknown { edit, .. } = &e {
                    doc.port.track(Some(*edit));
                    doc.port.inner.lock().unwrap().waiting = None;
                }
                doc.port.push(Message::new(e, None, 0));
            }
        }
        assert_eq!(stale.0.load(Ordering::Relaxed), 0);
        assert_eq!(live.0.swap(0, Ordering::Relaxed), 1);
        let Poll::Ready(Some(e)) = poll(&mut doc, &live) else {
            panic!()
        };
        assert_eq!(std::mem::discriminant(&e), kind);
    }
    assert!(matches!(poll(&mut doc, &live), Poll::Ready(None)));
    complete(doc.close(vec![])).unwrap();
}

#[test]
fn poll_next_allows_send_and_shares_order_with_try_next() {
    let tmp = Scratch::new();
    let (client, _driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let live = Arc::new(Wakes::default());
    assert!(poll(&mut doc, &live).is_pending());
    doc.send(edit(1)).unwrap();
    assert!(poll(&mut doc, &live).is_pending());
    live.0.store(0, Ordering::Relaxed);
    doc.port.push(Message::new(changed(), None, 0));
    doc.port.push(Message::new(
        HostEvent::Unknown {
            edit: EditId(1),
            code: "lost".into(),
        },
        None,
        0,
    ));
    doc.port.access(None, Access::Paused("pause".into()));
    assert_eq!(live.0.load(Ordering::Relaxed), 1);
    assert!(matches!(doc.try_next(), Some(HostEvent::Access(_))));
    assert!(matches!(
        poll(&mut doc, &live),
        Poll::Ready(Some(HostEvent::Changed { .. }))
    ));
    assert!(matches!(doc.try_next(), Some(HostEvent::Unknown { .. })));
    assert!(poll(&mut doc, &live).is_pending());
    assert_eq!(live.0.load(Ordering::Relaxed), 1);
    doc.port.access(None, Access::ReadWrite);
    assert_eq!(live.0.load(Ordering::Relaxed), 2);
    assert!(matches!(
        doc.try_next(),
        Some(HostEvent::Access(Access::ReadWrite))
    ));
    assert!(poll(&mut doc, &live).is_pending());
    complete(doc.close(vec![])).unwrap();
    assert!(matches!(poll(&mut doc, &live), Poll::Ready(None)));
}

pub(crate) fn edit(n: u64) -> Request {
    Request::Submit {
        edit: EditId(n),
        step: StepId(n),
        base: Revision(0),
        action: Action::Splices(vec![Splice {
            at: Pos(0),
            len: 0,
            text: "字".into(),
        }]),
    }
}

#[test]
fn newest_access_and_only_the_taken_base() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, false);
    let next = Point::after(
        doc.point.as_deref(),
        vec![OpId([1; 32])],
        [8; 32],
        Bytes(vec![2]),
        0,
    )
    .unwrap();
    doc.port.push(Message::new(
        HostEvent::Changed {
            from: Revision(0),
            to: Revision(1),
            changes: Changes::identity(0),
            answer: None,
        },
        Some(next),
        0,
    ));
    for _ in 0..500 {
        doc.port.access(None, Access::Paused("waiting".into()));
        doc.port.access(None, Access::ReadWrite);
    }
    let references = Arc::strong_count(doc.point.as_ref().unwrap());
    doc.send(edit(1)).unwrap();
    // Submission hands the driver a shared base, with no construction
    // of a frontier or hashing of a potentially 16 MiB request here.
    assert_eq!(
        Arc::strong_count(doc.point.as_ref().unwrap()),
        references + 1
    );
    assert!(doc.send(edit(2)).is_err());
    let item = driver.hub.orders.lock().unwrap().ready.pop_front().unwrap();
    let item = item.freeze();
    assert_eq!(Arc::strong_count(doc.point.as_ref().unwrap()), references);
    let Call::Command(call) = item.work.frozen.direct() else {
        panic!()
    };
    let Command::DocEdit { base, .. } = call.command.command() else {
        panic!()
    };
    assert!(base.base.contains(&OpId([0; 32])));
    assert!(!base.base.contains(&OpId([1; 32])));
    assert!(matches!(doc.try_next(), Some(HostEvent::Changed { .. })));
    assert!(doc.try_next().is_none());
    doc.send(Request::Abandon { edit: EditId(1) }).unwrap();
    assert!(matches!(doc.send(edit(2)), Err(ClientError::Order)));
    assert!(doc.send(Request::Backup(vec![])).is_err());
    client.try_now();
    assert_eq!(driver.hub.clicks(), 1);
    client.shutdown();
    assert!(matches!(
        complete(doc.next()),
        Some(HostEvent::Closed { .. })
    ));
    assert!(complete(doc.next()).is_none());
    complete(doc.close(vec![])).unwrap();
    complete(driver.hub.drained());
    complete(driver.records.stop()).unwrap();
}

#[test]
fn a_closed_opening_cannot_receive_an_answer_or_let_go_of_its_request() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut first = begin(&client, true);
    let mut also = begin(&client, false);
    let mut other = [begin(&client, false), begin(&client, false)];
    assert!(matches!(
        client.open(example().address, true),
        Err(ClientError::Limit)
    ));
    let old = first.port.clone();
    let mut kept = example().entries.pop().unwrap().text;
    kept.edit = Some(EditId(1));
    first.send(Request::Backup(vec![kept.clone()])).unwrap();
    first.send(edit(1)).unwrap();
    also.send(edit(1)).unwrap();
    complete(first.close(vec![kept])).unwrap();
    let mut orders = driver.hub.orders.lock().unwrap();
    assert_eq!(orders.ready.len(), 2);
    assert_eq!(orders.ready[0].fence, 1);
    assert_eq!(orders.ready[0].disk.status().durable, 2);
    let ready = std::mem::take(&mut orders.ready);
    drop(orders);
    let mut items = ready.into_iter().map(Item::freeze);
    let id = items.next().unwrap().work.ticket.id;
    assert_ne!(id, items.next().unwrap().work.ticket.id);
    let mut again = begin(&client, false);
    assert_ne!(old.id, again.port.id);
    old.push(Message::new(
        HostEvent::Unknown {
            edit: EditId(1),
            code: "late".into(),
        },
        None,
        0,
    ));
    assert!(old.inner.lock().unwrap().queue.pop().is_none());
    assert!(first.try_next().is_none());
    assert!(again.try_next().is_none());
    assert!(also.try_next().is_none());
    complete(again.close(vec![])).unwrap();
    let b = example();
    let (_, roots) = driver.hub.files.claim(b.repo, b.address).unwrap();
    assert_eq!(roots[0].entries[0].request, Some((id, None)));
    complete(also.close(vec![])).unwrap();
    for doc in &mut other {
        complete(doc.close(vec![])).unwrap();
    }
    assert!(driver.hub.live().is_empty());
    complete(driver.records.stop()).unwrap();
}

#[test]
fn a_failed_start_and_a_resync_are_both_observable() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut failed = client.open(example().address, true).unwrap();
    failed
        .port
        .failed(FileError::Unreadable(tmp.0.join("backup")));
    assert!(matches!(
        complete(failed.start()),
        Err(ClientError::Files(FileError::Unreadable(_)))
    ));
    assert!(matches!(
        complete(failed.start()),
        Err(ClientError::Closed(_))
    ));
    complete(failed.close(vec![])).unwrap();
    let mut doc = begin(&client, false);
    doc.send(edit(1)).unwrap();
    doc.send(Request::Resync {
        edit: Some(EditId(1)),
    })
    .unwrap();
    assert_eq!(doc.port.resync(), Some(Some(EditId(1))));
    assert_eq!(doc.port.resync(), None);
    doc.port.push(Message::new(
        HostEvent::Unknown {
            edit: EditId(1),
            code: "key".into(),
        },
        None,
        8 << 20,
    ));
    assert!(doc.port.full());
    assert!(matches!(doc.try_next(), Some(HostEvent::Unknown { .. })));
    assert!(!doc.port.full());
    assert!(doc.port.request().is_none());
    complete(doc.close(vec![])).unwrap();
    complete(driver.records.stop()).unwrap();
}

#[test]
fn the_shell_can_give_up_an_edit_while_the_end_is_still_queued() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    doc.port.end("SnapshotTooLarge".into());
    // No event has reached the shell since the last ReadWrite.
    for n in 1..=2 {
        doc.send(edit(n)).unwrap();
        doc.send(Request::Abandon { edit: EditId(n) }).unwrap();
    }
    assert!(driver.hub.orders.lock().unwrap().ready.is_empty());
    assert!(matches!(
        complete(doc.next()),
        Some(HostEvent::Closed { .. })
    ));
    assert!(matches!(doc.send(edit(3)), Err(ClientError::Order)));
    complete(doc.close(vec![])).unwrap();
    complete(driver.records.stop()).unwrap();
}

#[test]
fn a_local_limit_pauses_only_this_edit_until_abandon() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, true);
    let mut other = begin(&client, false);
    let heads = (0..524_288).map(OpId::from_u64).collect();
    doc.point = Point::after(None, heads, [7; 32], Bytes(vec![]), 0);
    doc.send(edit(1)).unwrap();
    assert!(
        matches!(doc.try_next(),Some(HostEvent::Access(Access::Paused(c))) if c.as_str()=="RequestTooLarge")
    );
    assert!(driver.hub.orders.lock().unwrap().ready.is_empty());
    assert!(other.try_next().is_none());
    assert!(doc.send(Request::Abandon { edit: EditId(2) }).is_err());
    doc.send(Request::Abandon { edit: EditId(1) }).unwrap();
    assert!(matches!(
        doc.try_next(),
        Some(HostEvent::Access(Access::ReadWrite))
    ));
    complete(doc.close(vec![])).unwrap();
    complete(other.close(vec![])).unwrap();
    complete(driver.records.stop()).unwrap();
}

#[test]
fn a_session_without_backups_releases_abandoned_tickets_after_settlement() {
    let tmp = Scratch::new();
    let (client, driver) = setup(&tmp);
    let mut doc = begin(&client, false);
    for n in 1..=8 {
        doc.send(edit(n)).unwrap();
        let item = driver
            .hub
            .orders
            .lock()
            .unwrap()
            .ready
            .pop_front()
            .unwrap()
            .freeze();
        let ticket = Arc::downgrade(&item.work.ticket);
        if n % 2 == 0 {
            doc.send(Request::Abandon { edit: EditId(n) }).unwrap();
        } else {
            doc.port.push(Message::new(
                HostEvent::Unknown {
                    edit: EditId(n),
                    code: "key".into(),
                },
                None,
                0,
            ));
            assert!(matches!(doc.try_next(), Some(HostEvent::Unknown { .. })));
        }
        assert!(ticket.upgrade().is_some());
        driver.hub.orders.lock().unwrap().settle(item.work);
        assert!(ticket.upgrade().is_none(), "stale request {n}");
    }
    complete(doc.close(vec![])).unwrap();
    complete(driver.records.stop()).unwrap();
}

#[test]
fn opening_waits_change_once_and_close_releases_every_stage() {
    use crate::connection::opening::Opening;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    let _entered = rt.enter();
    for stop in 0..4 {
        let tmp = Scratch::new();
        let (client, driver) = setup(&tmp);
        let b = example();
        driver
            .hub
            .files
            .claim(b.repo, b.address)
            .unwrap()
            .0
            .save(&b)
            .unwrap();
        let mut doc = client.open(b.address, true).unwrap();
        let port = doc.port.clone();
        let wake = Arc::new(Wakes::default());
        let stale = Arc::new(Wakes::default());
        let poll = |doc: &mut Document, count: &Arc<Wakes>| {
            doc.poll_start(&mut Context::from_waker(&count.clone().into()))
        };
        let pending = |doc: &mut Document, reason: Waiting, n| {
            assert_eq!(doc.waiting(), Some(reason));
            assert!(poll(doc, &stale).is_pending());
            assert!(poll(doc, &wake).is_pending());
            assert_eq!(wake.0.load(Ordering::Relaxed), n);
            assert_eq!(stale.0.load(Ordering::Relaxed), 0);
        };
        pending(&mut doc, Waiting::Host("Connecting".into()), 0);
        complete(port.ready.notified());
        port.access(None, Access::Paused("Busy".into()));
        pending(&mut doc, Waiting::Host("Busy".into()), 1);
        port.access(None, Access::Paused("Busy".into()));
        complete(port.ready.notified()); // the access change above
        let mut opening = Opening::default();
        let ready = |o: &mut Opening| o.ready(&port, b.repo, &b.store, b.key);
        if stop >= 1 {
            let (tx, rx) = mpsc::channel();
            *port.disk.before_write.lock().unwrap() = Some(Box::new(move |_| {
                rx.recv_timeout(Duration::from_secs(10)).unwrap();
                Ok(())
            }));
            assert!(!ready(&mut opening));
            pending(&mut doc, Waiting::Disk, 2);
            assert!(!ready(&mut opening));
            assert_eq!(wake.0.load(Ordering::Relaxed), 2);
            tx.send(()).unwrap();
            complete(port.ready.notified());
        }
        if stop >= 2 {
            assert!(ready(&mut opening));
            pending(&mut doc, Waiting::Text, 3);
        }
        if stop == 3 {
            let point =
                Point::after(None, vec![OpId([0; 32])], [7; 32], Bytes(vec![1]), 0).unwrap();
            port.start(
                Start::new(point.revision, Text::default(), Names::default()),
                point,
            );
            assert_eq!(doc.waiting(), None);
            assert_eq!(wake.0.load(Ordering::Relaxed), 4);
            assert!(matches!(poll(&mut doc, &wake), Poll::Ready(Ok(_))));
            assert!(matches!(complete(doc.start()), Err(ClientError::Order)));
        } else {
            complete(doc.close(vec![])).unwrap();
            assert_eq!(driver.hub.places.available_permits(), WINDOWS);
            assert_eq!(
                driver.hub.files.claim(b.repo, b.address).unwrap().1.len(),
                1
            );
        }
    }
}
