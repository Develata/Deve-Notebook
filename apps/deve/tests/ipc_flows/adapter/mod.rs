//! The bound IPC checks run unchanged in name. Only the real client
//! builds commands and translates the wire. Decode its traffic separately.
mod formula;
mod queued;
mod task;

use super::{client::*, *};
use common::{
    host::lookup,
    relay::{self, Fate, Seen, behind, method},
};
use deve_editor::{
    Access, Action, Answer, Changes, EditId, Half, HostEvent, Name, NameRun, Pos, Request,
    Revision, RunId, Selection, StepId,
};
use deve_model::json::Scratch;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// A test captures the request before choosing when to deliver it.
#[derive(Debug)]
struct Edit {
    id: EditId,
    base: Revision,
    step: StepId,
    action: Action,
}

fn sent(requests: Vec<Request>) -> Edit {
    let mut sent = requests.into_iter().filter_map(|request| match request {
        Request::Submit {
            edit,
            base,
            step,
            action,
        } => Some(Edit {
            id: edit,
            base,
            step,
            action,
        }),
        Request::Backup(_) => None,
        other => panic!("unexpected {other:?}"),
    });
    let edit = sent.next().expect("a submission");
    assert!(sent.next().is_none());
    edit
}

fn names(op: OpId, offset: u32, len: u32) -> NameRun {
    NameRun::new(
        Name {
            run: RunId(op.0),
            offset,
        },
        len,
    )
    .unwrap()
}

fn writes(seen: &Seen, name: &str) -> Vec<String> {
    seen.messages()
        .into_iter()
        .filter(|s| method(s) == name)
        .collect()
}

fn intent(call: &CommandCall<'_>) -> IntentId {
    let Command::DocEdit {
        base, merge: true, ..
    } = call.command.command()
    else {
        panic!("expected a merge")
    };
    base.intent
}

/// No screen change is allowed before an answer, even if part of the
/// edit or another writer's change is already in a push.
async fn answer(w: &mut Window) -> (Answer, Changes) {
    for _ in 0..32 {
        let (e, step) = w.next().await;
        assert_eq!(w.editor.closed(), None);
        match e {
            HostEvent::Changed {
                answer: Some(a), ..
            }
            | HostEvent::Snapshot {
                answer: Some(a), ..
            } => return (a, step),
            _ => assert!(step.is_identity()),
        }
    }
    panic!("no answer");
}

fn submitted(w: &mut Window) -> Edit {
    let requests = w.editor.requests();
    let edit = sent(requests.clone());
    w.send(requests);
    edit
}

/// E1-B10. Whether the response has been delivered matters more than
/// whether the host has already committed the second batch.
#[derive(Clone, Copy, Debug)]
enum Order {
    Seen,
    CommittedButUnseen,
    AfterUndo,
}

#[test]
fn the_undo_base_decides_whether_an_abandoned_batch_is_covered() {
    run(async {
        for order in [Order::Seen, Order::CommittedButUnseen, Order::AfterUndo] {
            let mut f = Fixture::initialized();
            let edits = AtomicUsize::new(0);
            let after = matches!(order, Order::AfterUndo);
            // A real queued command cannot be overtaken on this socket.
            // Leave the second batch open without a receipt until a new
            // session retries it, after the undo has been answered.
            let (front, seen) = behind(&mut f, move |text| {
                if after && method(text) == "doc.edit" && edits.fetch_add(1, Ordering::SeqCst) == 1
                {
                    relay::answered(text, &Error::AuthorNotBound(Empty {}))
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let (mut reader, _) = host.client().await;
            let doc = make_doc(&f, &mut reader, "ab").await;
            let app = Shell::new(&front);
            let mut w = app.open(doc, 1, true).await;
            let mut observer = app.open(doc, 64, false).await;
            assert_eq!(w.view(), "ab");
            w.editor.insert(0, "c").unwrap();
            w.editor.insert(0, "d").unwrap();
            w.editor.end_step(0);
            let first = submitted(&mut w);
            let (a, _) = answer(&mut w).await;
            assert_eq!(a.edit, first.id);
            assert_eq!(w.editor.confirmed().text().to_string(), "abc");
            let late = w.editor.pending().next().unwrap();
            assert!(late.in_flight);
            assert_eq!(late.step, first.step);
            let id = late.edit;
            assert_ne!(id, first.id);
            if after {
                w.paused().await;
                assert_eq!(w.editor.access(), &Access::Paused("AuthorNotBound".into()));
            }
            w.editor.give_up(0);
            assert_eq!(w.view(), "abc");
            let requests = w.editor.requests();
            assert!(
                matches!(&requests[..], [Request::Abandon { edit }, Request::Backup(file)]
                if *edit == id && file.len() == 1 && file[0].perhaps)
            );
            w.send(requests);
            if after {
                w.settled("abc").await;
            } else {
                observer.settled("abcd").await;
                assert_eq!(document(&mut reader, At::Tip, doc).await.0, "abcd");
            }
            let covered = matches!(order, Order::Seen);
            if covered {
                w.settled("abcd").await;
            }
            assert!(w.editor.undo(0).unwrap());
            let undo = submitted(&mut w);
            assert_eq!(undo.action, Action::Undo(first.step));
            assert_eq!(undo.base, Revision(if covered { 2 } else { 1 }));
            let (a, _) = answer(&mut w).await;
            assert_eq!(a.edit, undo.id);
            if after {
                assert_eq!(w.view(), "ab");
                app.client.try_now();
                w.paused().await;
                app.allow(1);
                tokio::time::pause();
                tokio::time::advance(std::time::Duration::from_secs(11)).await;
                tokio::time::resume();
            }
            let expected = if covered { "ab" } else { "abd" };
            w.settled(expected).await;
            assert_eq!(
                document(&mut reader, At::Tip, doc).await.0,
                expected,
                "{order:?}"
            );
            assert_eq!(w.editor.drafts()[0].perhaps().unwrap().words()[0].come, "d");
            assert!(w.editor.redo(0).unwrap());
            let redo = submitted(&mut w);
            assert_eq!(redo.action, Action::Redo(undo.step));
            w.settled("abcd").await;
            assert_eq!(document(&mut reader, At::Tip, doc).await.0, "abcd");

            let messages = writes(&seen, "doc.edit");
            assert_eq!(messages.len(), if after { 3 } else { 2 });
            let (mut s0, mut s1) = (Scratch::default(), Scratch::default());
            let c = decode(&messages[0], &mut s0);
            let d = decode(&messages[1], &mut s1);
            assert_eq!(intent(&c), intent(&d));
            assert_ne!(c.request_id, d.request_id);
            if after {
                assert_eq!(d, decode(&messages[2], &mut Scratch::default()));
            }
            let cr = receipt(&mut reader, &c, 1).await;
            let dr = receipt(&mut reader, &d, 1).await;
            let commands = writes(&seen, "undo.intent");
            let mut scratch = Scratch::default();
            let sent = decode(&commands[0], &mut scratch);
            let Command::UndoIntent {
                base,
                target_intent,
                target_author,
            } = sent.command.command()
            else {
                panic!("expected undo")
            };
            assert_eq!(*target_intent, intent(&c));
            assert_eq!(*target_author, AUTHOR);
            let op = if covered { dr.ops[0].op } else { cr.ops[0].op };
            assert_eq!(base.base, [op].into());
            let ur = receipt(&mut reader, &sent, 1).await;
            let messages = writes(&seen, "redo.ops");
            let mut scratch = Scratch::default();
            let sent = decode(&messages[0], &mut scratch);
            let Command::RedoOps { targets, .. } = sent.command.command() else {
                panic!("expected redo")
            };
            assert_eq!(*targets, [ur.ops[0].op].into());
            receipt(&mut reader, &sent, 1).await;
            observer.close().await;
            w.close().await;
            app.stop().await;
        }
    });
}

#[test]
fn a_formula_command_keeps_the_other_authors_text_through_undo_redo_and_reopen() {
    run(formula::exercise());
}

#[test]
fn a_late_prefix_and_a_restored_suffix_survive_reopening_the_ledger() {
    run(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let (doc, runs, heads) = {
            let host = f.start();
            let (mut reader, _) = host.client().await;
            let doc = make_doc(&f, &mut reader, "").await;
            let app = Shell::new(&front);
            let mut w = app.open(doc, 3, true).await;
            w.type_step("hel");
            w.editor.insert(0, "lo").unwrap();
            w.editor.give_up(0);
            let draft = w.editor.drafts()[0].id();
            let requests = w.editor.requests();
            assert!(
                matches!(&requests[..], [Request::Abandon { .. }, Request::Backup(file)]
                if file.len() == 2 && file[0].perhaps && !file[1].perhaps)
            );
            w.send(requests);
            let (late, _) = w.next().await;
            assert!(matches!(late, HostEvent::Changed { answer: None, .. }));
            w.settled("hel").await;
            assert_eq!(document(&mut reader, At::Tip, doc).await.0, "hel");
            w.editor.put_back(0, draft, Half::Rest).unwrap();
            assert_eq!(w.view(), "hello");
            w.flush();
            w.settled("hello").await;
            assert_eq!(
                w.editor.drafts()[0].perhaps().unwrap().words()[0].come,
                "hel"
            );
            let (text, runs, heads) = document(&mut reader, At::Tip, doc).await;
            assert_eq!(text, "hello");
            assert_eq!(runs.len(), 2);
            let messages = writes(&seen, "doc.edit");
            assert_eq!(messages.len(), 2);
            for (message, run) in messages.iter().zip(&runs) {
                let mut scratch = Scratch::default();
                let cmd = decode(message, &mut scratch);
                let r = receipt(&mut reader, &cmd, 1).await;
                assert_eq!(run.0, r.ops[0].op);
            }
            w.close().await;
            app.stop().await;
            (doc, runs, heads)
        };
        let host = f.start();
        let (mut after, _) = host.client().await;
        let reopened = document(&mut after, At::Tip, doc).await;
        assert_eq!(reopened, ("hello".into(), runs, heads));
    });
}

#[test]
fn an_undo_resent_after_losing_the_reply_is_redone_by_its_returned_id() {
    run(async {
        let mut f = Fixture::initialized();
        let first = AtomicBool::new(true);
        let (front, seen) = behind(&mut f, move |text| {
            if method(text) == "undo.intent" && first.swap(false, Ordering::SeqCst) {
                Fate::Lose
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        let (mut reader, _) = host.client().await;
        let doc = make_doc(&f, &mut reader, "a").await;
        let app = Shell::new(&front);
        let mut w = app.open(doc, 64, true).await;
        w.type_step("乙🌱");
        let (result, _) = answer(&mut w).await;
        w.settled("a乙🌱").await;
        let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, w.view());
        assert_eq!(result.names, [names(runs[1].0, 0, 2)]);
        assert!(w.editor.undo(0).unwrap());
        let undo = submitted(&mut w);
        w.paused().await;
        assert_eq!(w.view(), "a乙🌱");

        // The application asks status on reconnect. Independently repeat
        // its exact captured call over a fresh socket, including the ID.
        let raw = writes(&seen, "undo.intent");
        let mut scratch = Scratch::default();
        let cmd = decode(&raw[0], &mut scratch);
        let lost = receipt(&mut reader, &cmd, 1).await;
        let (mut other, _) = host.client().await;
        let op = committed(other.call(&Call::Command(cmd.clone())).await.unwrap());
        assert_eq!(op, lost.ops[0].op);
        assert_eq!(receipt(&mut reader, &cmd, 1).await, lost);
        app.allow(1);
        w.settled("a").await;
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "a");
        assert!(w.editor.redo(0).unwrap());
        let redo = submitted(&mut w);
        assert_eq!(redo.action, Action::Redo(undo.step));
        w.settled("a乙🌱").await;
        let (text, restored, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(restored, runs);
        assert_eq!(w.view(), text);
        assert_eq!(writes(&seen, "request.status").len(), 1);
        let raw = writes(&seen, "redo.ops");
        let mut scratch = Scratch::default();
        let cmd = decode(&raw[0], &mut scratch);
        assert!(matches!(cmd.command.command(), Command::RedoOps{targets,..}
            if *targets == [op].into()));
        receipt(&mut reader, &cmd, 1).await;
        w.close().await;
        app.stop().await;
    });
}

#[test]
fn a_skipped_deletion_leaves_the_real_queued_insert_first_in_the_backup() {
    run(queued::exercise());
}

#[test]
fn a_lost_task_check_recovers_once_on_the_renamed_document() {
    run(task::exercise());
}
