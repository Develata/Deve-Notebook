//! Independent openings can have the same local edit number. Route
//! answers by their opening, even while an older one is shutting down.
use super::*;
use common::{
    relay::{Fate, behind, method},
    streams::read_text,
};
use deve_editor::{HostEvent, RunId};
use deve_model::json::Scratch;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Notify;

fn edit_intent(call: &CommandCall<'_>) -> IntentId {
    match call.command.command() {
        Command::DocEdit {
            base, merge: true, ..
        } => base.intent,
        _ => panic!("expected merge"),
    }
}

#[test]
fn identical_first_steps_in_two_windows_are_independent() {
    run(async {
        let mut f = Fixture::initialized();
        let (front, traffic) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut reader = peer(&host).await;
        let doc = make_doc(&f, &mut reader, "a").await;
        let app = Shell::new(&front);
        let mut one = app.open(doc, 64, true).await;
        let mut two = app.open(doc, 64, true).await;
        one.type_step("同");
        two.type_step("同");
        let (x, y) = (
            one.editor.pending().next().unwrap(),
            two.editor.pending().next().unwrap(),
        );
        assert_eq!((x.edit, x.step), (y.edit, y.step));
        one.settled("a同同").await;
        two.settled("a同同").await;
        let edits = traffic
            .messages()
            .into_iter()
            .filter(|s| method(s) == "doc.edit")
            .collect::<Vec<_>>();
        assert_eq!(edits.len(), 2);
        let (mut a, mut b) = (Scratch::default(), Scratch::default());
        let left = decode(&edits[0], &mut a);
        let right = decode(&edits[1], &mut b);
        assert_ne!(left.request_id, right.request_id);
        assert_ne!(edit_intent(&left), edit_intent(&right));
        let l = receipt(&mut reader, &left, 1).await.ops[0].op;
        let r = receipt(&mut reader, &right, 1).await.ops[0].op;
        assert_ne!(l, r);
        let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, "a同同");
        assert!(runs.iter().any(|run| run.0 == l) && runs.iter().any(|run| run.0 == r));

        assert!(one.editor.undo(0).unwrap());
        one.flush();
        one.settled("a同").await;
        two.settled("a同").await;
        let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, "a同");
        assert_eq!(runs.len(), 2);
        assert!(matches!(runs[1].0, op if op==l || op==r));
        one.close().await;
        two.close().await;
        app.stop().await;
    });
}

#[test]
fn putting_back_an_earlier_text_without_backups_cannot_leave_a_false_promise() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut reader = peer(&host).await;
        let doc = make_doc(&f, &mut reader, "a").await;
        let app = Shell::new(&f);
        app.allow(2); // Two more openings after the last window closed.
        let mut file = app.client.open(address(doc), true).unwrap();
        file.start().await.unwrap();
        // A prior draft that was never sent and has no request number.
        file.close(vec![deve_editor::Kept {
            edit: None,
            perhaps: false,
            words: vec![deve_editor::Swap {
                gone: String::new(),
                come: "竹".into(),
            }],
        }])
        .await
        .unwrap();

        let mut off = app.open(doc, 64, false).await;
        let old = off.editor.earlier();
        assert_eq!(old.len(), 1);
        assert!(!old[0].perhaps);
        off.editor.put_in(0, 0).unwrap();
        off.editor.end_step(0);
        off.flush();
        off.settled("a竹").await;
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "a竹");
        off.editor.insert(1, "private").unwrap();
        off.close().await;

        let again = app.open(doc, 64, true).await;
        assert_eq!(again.view(), "a竹");
        let earlier = again.editor.earlier();
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].words[0].come, "竹");
        assert!(
            earlier[0].perhaps,
            "already committed while backups were off"
        );
        again.close().await;
        app.stop().await;
    });
}

#[test]
fn close_before_the_first_tick_and_a_late_answer_do_not_cross_windows() {
    run(async {
        let mut f = Fixture::initialized();
        let arrived = Arc::new(Notify::new());
        let held = arrived.clone();
        let (release, gate) = mpsc::channel();
        let gate = Mutex::new(Some(gate));
        let (front, traffic) = behind(&mut f, move |text| {
            if method(text) == "doc.edit"
                && let Some(wait) = gate.lock().unwrap().take()
            {
                held.notify_one();
                wait.recv_timeout(common::WAIT).unwrap();
            }
            Fate::Pass
        });
        let host = f.start();
        let mut reader = peer(&host).await;
        let doc = make_doc(&f, &mut reader, "a").await;
        let app = Shell::new(&front);
        let mut old = app.open(doc, 64, true).await;
        let mut waiting = app.open(doc, 64, true).await;
        old.type_step("x");
        arrived.notified().await;
        let id = old.editor.pending().next().unwrap().edit;
        old.editor.insert(0, "tail").unwrap();
        assert!(old.editor.requests().is_empty());
        assert_eq!(old.view(), "axtail");
        waiting.type_step("y");
        assert_eq!(waiting.editor.pending().next().unwrap().edit, id);
        // No tick, no opportunity to read a reply.
        time::timeout(common::WAIT / 2, old.close()).await.unwrap();
        let file = app.files.saved(f.repo, address(doc)).unwrap();
        assert!(file.unreadable.is_empty());
        assert_eq!(
            file.texts
                .iter()
                .map(|k| k.words[0].come.as_str())
                .collect::<Vec<_>>(),
            ["x", "tail"]
        );
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "a");
        let mut reopened = app.client.open(address(doc), true).unwrap();
        release.send(()).unwrap();
        let mut answered = Vec::new();
        for _ in 0..16 {
            let (event, _) = waiting.next().await;
            if let HostEvent::Changed {
                answer: Some(a), ..
            }
            | HostEvent::Snapshot {
                answer: Some(a), ..
            } = event
            {
                assert_eq!(a.edit, id);
                assert_eq!(a.names.len(), 1);
                answered.push(a.names[0].first().run);
            }
            if waiting.editor.pending().next().is_none() && waiting.view().len() == 3 {
                break;
            }
        }
        let start = time::timeout(common::WAIT, reopened.start())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(start.earlier.len(), 1);
        assert_eq!(start.earlier[0].words[0].come, "tail");
        assert!(start.earlier[0].perhaps);
        let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
        assert!(text == "axy" || text == "ayx");
        assert_eq!(waiting.view(), text);
        let y = text.find('y').unwrap();
        assert_eq!(answered, [RunId(runs[y].0.0)]);
        assert_eq!(
            traffic
                .methods()
                .iter()
                .filter(|s| *s == "doc.edit")
                .count(),
            2
        );
        assert_eq!(app.attempts(), 1);
        // Do not discard the previous session's unsent text.
        reopened.close(start.earlier).await.unwrap();
        waiting.close().await;
        app.stop().await;
    });
}

#[test]
fn escaped_text_uses_parts_and_recovers_between_two_of_them() {
    run(async {
        let mut f = Fixture::initialized();
        let parts = AtomicUsize::new(0);
        let (front, traffic) = behind(&mut f, move |raw| {
            if method(raw) == "write.part" && parts.fetch_add(1, Ordering::SeqCst) == 1 {
                Fate::Cut
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        let mut reader = peer(&host).await;
        let doc = make_doc(&f, &mut reader, "").await;
        let app = Shell::new(&front);
        let mut w = app.open(doc, 1 << 20, true).await;
        // Less than 1 MiB of inserted text, more than 2 MiB as JSON.
        let typed = "\u{1}".repeat(350_000);
        w.type_step(&typed);
        w.paused().await;
        assert!(w.view() == typed);
        assert!(document(&mut reader, At::Tip, doc).await.0.is_empty());
        app.allow(1);
        w.settled(&typed).await;
        let wire = traffic.calls();
        let begins = wire
            .iter()
            .filter(|call| call["method"] == "write.begin")
            .collect::<Vec<_>>();
        assert_eq!(begins.len(), 2);
        assert_eq!(begins[0]["params"], begins[1]["params"]);
        let methods = traffic.methods();
        let path = methods
            .iter()
            .map(String::as_str)
            .filter(|s| s.starts_with("write.") || *s == "request.status")
            .collect::<Vec<_>>();
        assert_eq!(
            path,
            [
                "write.begin",
                "write.part",
                "write.part",
                "request.status",
                "write.begin",
                "write.part",
                "write.part",
                "write.finish"
            ]
        );
        let (saved, _) = read_text(&mut reader, node(doc), At::Tip).await;
        assert!(saved.string() == typed);
        assert!(w.editor.drafts().is_empty());
        assert_eq!(app.attempts(), 2);
        w.close().await;
        app.stop().await;
    });
}
