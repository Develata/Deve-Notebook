//! Checks at the editor boundary. The independent socket only reads
//! the store or acts as the competing writer.
use super::*;
use common::{
    host::lookup,
    relay::{Fate, behind, method},
};
use deve_editor::{HostEvent, Then};
use deve_model::{Revocation, RevocationReason, json::Scratch};
use std::sync::atomic::{AtomicBool, Ordering};

fn projects(text: &str, onto: &str) -> String {
    text.chars().filter(|&c| onto.contains(c)).collect()
}

/// Every character in this paragraph has a distinct spelling. A
/// comparison with each earlier screen detects even a temporary reorder.
async fn converge(w: &mut Window, seen: &mut Vec<String>, expected: &str) {
    for _ in 0..32 {
        let now = w.view();
        assert!(
            now.chars()
                .all(|c| "base甲乙🌱x".contains(c) && now.matches(c).count() == 1)
        );
        for old in seen.iter() {
            assert_eq!(projects(&now, old), projects(old, &now), "{old} to {now}");
        }
        assert_eq!(w.editor.closed(), None);
        assert!(w.editor.drafts().is_empty());
        seen.push(now.clone());
        if now.chars().count() == expected.chars().count()
            && w.editor.pending().next().is_none()
            && now == w.editor.confirmed().text().to_string()
        {
            assert_eq!(projects(&now, expected), now);
            return;
        }
        w.next().await;
    }
    panic!("the two screens never converged");
}

#[test]
fn editor_adapter_concurrent_typing() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut reader = peer(&host).await;
        let doc = make_doc(&f, &mut reader, "base").await;
        let app = Shell::new(&f);
        let mut a = app.open(doc, 64, true).await;
        let mut b = app.open(doc, 64, true).await;
        let mut left = vec![a.view()];
        let mut right = vec![b.view()];
        // Neither shell has taken a host event when both edits leave.
        a.type_step("甲乙");
        b.type_step("🌱x");
        assert_eq!(a.view(), "base甲乙");
        assert_eq!(b.view(), "base🌱x");
        let mut original = None;
        for stage in 0..3 {
            let expected = if stage == 1 {
                "base🌱x"
            } else {
                "base甲乙🌱x"
            };
            match stage {
                1 => assert!(a.editor.undo(0).unwrap()),
                2 => assert!(a.editor.redo(0).unwrap()),
                _ => {}
            }
            a.flush();
            converge(&mut a, &mut left, expected).await;
            converge(&mut b, &mut right, expected).await;
            let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
            assert_eq!(a.view(), text);
            assert_eq!(b.view(), text);
            assert_eq!(projects(&text, "base🌱x"), "base🌱x");
            if stage == 0 {
                original = Some((text, runs));
            } else if stage == 2 {
                assert_eq!(Some((text, runs)), original);
            }
        }
        assert_eq!(app.attempts(), 1);
        a.close().await;
        b.close().await;
        app.stop().await;
    });
}

#[test]
fn editor_adapter_lost_answer() {
    run(async {
        for durable in [false, true] {
            let mut f = Fixture::initialized();
            let first = AtomicBool::new(true);
            let (front, seen) = behind(&mut f, move |raw| {
                if method(raw) == "doc.edit" && first.swap(false, Ordering::SeqCst) {
                    if durable { Fate::Lose } else { Fate::Cut }
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let mut reader = peer(&host).await;
            let doc = make_doc(&f, &mut reader, "a").await;
            let app = Shell::new(&front);
            let mut w = app.open(doc, 64, true).await;
            w.type_step("乙🌱");
            assert_eq!(w.view(), "a乙🌱");
            let mut cut = false;
            for _ in 0..24 {
                let (_, change) = w.next().await;
                assert_eq!(w.view(), "a乙🌱");
                assert!(change.is_identity());
                assert!(w.editor.drafts().is_empty());
                if !cut && matches!(w.editor.access(), Access::Paused(_)) {
                    let prior = document(&mut reader, At::Tip, doc).await;
                    assert_eq!(prior.0, if durable { "a乙🌱" } else { "a" });
                    app.allow(1);
                    cut = true;
                }
                if w.editor.pending().next().is_none() && w.editor.access() == &Access::ReadWrite {
                    break;
                }
            }
            assert!(cut && w.editor.pending().next().is_none());
            assert_eq!(app.attempts(), 2);
            let calls = seen.messages();
            let writes = calls
                .iter()
                .filter(|s| method(s) == "doc.edit")
                .collect::<Vec<_>>();
            assert_eq!(writes.len(), if durable { 1 } else { 2 });
            let mut scratch = Scratch::default();
            let sent = decode(writes[0], &mut scratch);
            if !durable {
                assert_eq!(sent, decode(writes[1], &mut Scratch::default()));
            }
            let receipt = receipt(&mut reader, &sent, 1).await;
            let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
            assert_eq!(text, w.view());
            assert_eq!(runs[1], (receipt.ops[0].op, 0, 2, AUTHOR));
            let methods = seen.methods();
            let status = methods.iter().position(|m| m == "request.status").unwrap();
            let start = methods.iter().rposition(|m| m == "stream.resume").unwrap();
            assert!(status < start);
            w.close().await;
            app.stop().await;
        }
    });
}

#[test]
fn editor_adapter_refused_keeps_text() {
    run(async {
        for revoke in [true, false] {
            let mut f = Fixture::initialized();
            let (front, traffic) = behind(&mut f, |_| Fate::Pass);
            let host = f.start();
            let mut reader = peer(&host).await;
            let doc = make_doc(&f, &mut reader, "a").await;
            let app = Shell::new(&front);
            // The rejected record has no dependency on the backup option.
            let mut w = app.open(doc, 64, !revoke).await;
            let initial = document(&mut reader, At::Tip, doc).await;
            let reason = if revoke {
                let mut op = grant_op(f.repo, f.key(), 3, [f.genesis()].into());
                op.payload = Payload::Revocation(Revocation {
                    grant: f.genesis(),
                    reason: RevocationReason::Revoked,
                });
                committed(
                    reader
                        .call(&Call::EntrySubmit(f.entry(3, &signed(&op))))
                        .await
                        .unwrap(),
                );
                "SigningRefused:Revoked"
            } else {
                send(
                    &f,
                    &mut reader,
                    3,
                    Command::TreeDelete {
                        node: node(doc),
                        base: base(3, &[doc]),
                    },
                )
                .await;
                "BaseConflict:MovedToTrash"
            };
            let before = document(&mut reader, At::Tip, doc).await;
            assert_eq!((&before.0, &before.1), (&initial.0, &initial.1));
            assert!(app.files.rejected().unwrap().is_empty());
            w.type_step("字");
            w.type_step(" kept");
            assert_eq!(w.view(), "a字 kept");
            for _ in 0..8 {
                let (e, _) = w.next().await;
                if let HostEvent::Refused { code, then, .. } = e {
                    assert_eq!(code.as_str(), reason);
                    assert_eq!(then, Then::Draft);
                    assert_eq!(app.files.rejected().unwrap().len(), 1);
                    break;
                }
            }
            assert_eq!(w.view(), "a");
            let [draft] = w.editor.drafts() else {
                panic!("one draft for both edits")
            };
            assert_eq!(draft.reason(), &Reason::Refused(reason.into()));
            assert!(draft.perhaps().is_none());
            assert_eq!(draft.rest().unwrap().words()[0].come, "字 kept");
            assert!(w.editor.pending().next().is_none());
            assert_eq!(document(&mut reader, At::Tip, doc).await, before);
            let messages = traffic.messages();
            let mut edits = messages.iter().filter(|s| method(s) == "doc.edit");
            let mut scratch = Scratch::default();
            let sent = decode(edits.next().unwrap(), &mut scratch);
            assert!(edits.next().is_none());
            let StatusOutcome::Receipt(r) = lookup(&mut reader, sent.request_id, sent.digest).await
            else {
                panic!("refusal must be durable")
            };
            assert!(
                matches!(r.state, ReceiptState::Rejected(ref error) if error.code.name() == reason)
            );
            w.close().await;
            let saved = app.files.saved(f.repo, address(doc)).unwrap();
            assert_eq!(saved.texts.is_empty(), revoke);
            let files = app.files.clone();
            app.stop().await;
            let records = files.rejected().unwrap();
            assert_eq!(records.len(), 1);
            let bytes = std::fs::read(records[0].path()).unwrap();
            assert!(bytes.windows(16).any(|b| b == sent.request_id));
            assert!(bytes.windows(32).any(|b| b == sent.digest));
            files.dispose(&records[0]).unwrap();
            assert!(files.rejected().unwrap().is_empty());
        }
    });
}
