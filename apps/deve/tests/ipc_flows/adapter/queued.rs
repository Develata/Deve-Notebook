//! A skipped deletion never owns the first uncertain slot in a backup.
//! Queue the next write, disconnect its real client, then let the scheduler
//! answer an independent request.status before taking that write.
use super::*;
use common::{WAIT, host::result};
use deve_app::host::{Hooks, Point};
use std::sync::{Arc, Mutex, mpsc};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

struct Hold {
    events: UnboundedSender<Point>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl Hooks for Hold {
    fn reached(&self, point: Point) {
        if matches!(point, Point::Status | Point::Queued | Point::Disconnected) {
            let _ = self.events.send(point);
        }
        if point == Point::Status {
            let _ = self.release.lock().unwrap().recv_timeout(WAIT);
        }
    }
}

async fn until(events: &mut UnboundedReceiver<Point>, point: Point) {
    for _ in 0..128 {
        if events.recv().await.unwrap() == point {
            return;
        }
    }
    panic!("missed {point:?}");
}

pub(super) async fn exercise() {
    let mut f = Fixture::initialized();
    let edits = AtomicUsize::new(0);
    let seen = Arc::new(Notify::new());
    let ready = seen.clone();
    let (front, traffic) = behind(&mut f, move |s| {
        if method(s) == "doc.edit" && edits.fetch_add(1, Ordering::SeqCst) == 1 {
            ready.notify_one();
        }
        Fate::Pass
    });
    let (events, mut points) = unbounded_channel();
    let (release, wait) = mpsc::channel();
    let host = f.start_with(|_, e| {
        e.hooks = Arc::new(Hold {
            events,
            release: Mutex::new(wait),
        })
    });
    let (mut reader, _) = host.client().await;
    let doc = make_doc(&f, &mut reader, "a").await;
    let (_, _, heads) = document(&mut reader, At::Tip, doc).await;
    let at = *heads.iter().next().unwrap();

    // The writer takes one job per connection in ring order. These
    // three follow one another, with the socket client last.
    let (mut blocker, _) = host.connected().await;
    let (mut recovery, _) = host.connected().await;
    let app = Shell::new(&front);
    let mut w = app.open(doc, 16, true).await;
    w.editor.select(0, Selection::caret(Pos(0)));
    w.editor.insert(0, "p").unwrap();
    w.editor.end_step(0);
    let first = w.editor.requests();
    let edit = sent(first.clone());
    w.editor.delete(0, Pos(1), Pos(2)).unwrap();
    w.editor.insert(0, "b").unwrap();
    w.editor.end_step(0);
    w.editor.tick(1000);
    let old = w.editor.requests();
    assert!(matches!(&old[..], [Request::Backup(file)] if file.len() == 3));

    splice(&f, &mut reader, 3, node(doc), at, (0, 1), "").await;
    w.send(first);
    w.send(old);
    w.now = 1100;
    let mut next = Vec::new();
    for _ in 0..16 {
        let (event, _) = w.take().await;
        if let HostEvent::Changed {
            answer: Some(a), ..
        } = event
        {
            assert_eq!(a.edit, edit.id);
            next = w.editor.requests();
            break;
        }
        w.flush();
    }
    assert_eq!(w.editor.confirmed().text().to_string(), "p");
    assert_eq!(document(&mut reader, At::Tip, doc).await.0, "p");
    let [Request::Backup(file), Request::Submit { edit, .. }] = &next[..] else {
        panic!("the replacement file must go before the submission: {next:?}")
    };
    assert_eq!(file.len(), 1);
    assert_eq!(file[0].edit, Some(*edit));
    assert_eq!(file[0].words[0].come, "b");

    blocker.call("hold", &Call::RepoStatus(Empty {})).await;
    until(&mut points, Point::Status).await;
    w.send(next);
    seen.notified().await;
    let saved = app.files.saved(f.repo, address(doc)).unwrap();
    assert!(saved.unreadable.is_empty());
    assert_eq!(saved.texts.len(), 1);
    assert_eq!(saved.texts[0].words[0].come, "b");
    let raw = writes(&traffic, "doc.edit");
    assert_eq!(raw.len(), 2);
    let mut scratch = Scratch::default();
    let cmd = decode(&raw[1], &mut scratch);
    let (request_id, digest) = (cmd.request_id, cmd.digest);
    until(&mut points, Point::Queued).await;
    w.close().await;
    app.stop().await;
    until(&mut points, Point::Disconnected).await;
    let status = Call::RequestStatus(RequestStatus { request_id, digest });
    recovery.call("recover", &status).await;
    until(&mut points, Point::Queued).await;
    release.send(()).unwrap();
    let text = recovery.text().await;
    let Reply::RequestStatus(found) = result(&text, "recover", status.method()) else {
        panic!("expected status")
    };
    assert_eq!(found.outcome, StatusOutcome::Unknown);
    let StatusOutcome::Receipt(receipt) = lookup(&mut reader, request_id, digest).await else {
        panic!("the write should outlive its client")
    };
    assert_eq!(receipt.state, ReceiptState::Committed);
    let (after, runs, _) = document(&mut reader, At::Tip, doc).await;
    assert_eq!(after, "pb");
    assert_eq!(runs.last().unwrap().0, receipt.ops[0].op);
    // With the late receipt the persisted insertion must disappear.
    let again = Shell::new(&front);
    let w = again.open(doc, 16, true).await;
    assert_eq!(w.view(), "pb");
    assert!(w.editor.earlier().is_empty());
    w.close().await;
    again.stop().await;
}
