//! A refusal must be recoverable outside the editor, including after
//! an abandoned request and a change of the signing key.
use super::peer::*;
use crate::paused;
use deve_client::Document;
use deve_editor::{EditId, HostEvent, Request, Then};
use deve_model::{SignerKey, code::Code, wire::*};
use std::fs;

fn refusal(q: &RequestStatus, stamp: u8, bytes: u64) -> Receipt {
    Receipt {
        repo: REPO,
        creating_key: KEY,
        request_id: q.request_id,
        digest: q.digest,
        state: ReceiptState::Rejected(Rejection {
            code: Code::TooManyChanges,
            failing: None,
        }),
        op_count: 0,
        ops: vec![],
        detail_tag: Code::TooManyChanges.detail_tag().unwrap(),
        detail_bytes: bytes,
        fingerprint: [stamp; 32],
        detail: (bytes <= 65536).then(|| Bytes(vec![stamp; bytes as usize])),
    }
}

fn reply(q: &RequestStatus, bytes: u64) -> Reply<'static> {
    Reply::Command(WriteAnswer {
        outcome: WriteOutcome::Receipt(Box::new(refusal(q, 7, bytes))),
        next_base: None,
    })
}

async fn refused(d: &mut Document) {
    let answer = d.next().await;
    assert!(
        matches!(&answer,Some(HostEvent::Refused{edit:EditId(1),code,then:Then::Draft}) if code.as_str()=="TooManyChanges"),
        "{answer:?}"
    );
}

fn published(test: &Test, q: &RequestStatus) -> Vec<u8> {
    let records = test.files.rejected().unwrap();
    assert_eq!(records.len(), 1);
    let bytes = fs::read(records[0].path()).unwrap();
    assert!(bytes.windows(16).any(|a| a == q.request_id));
    assert!(bytes.windows(32).any(|a| a == q.digest));
    assert!(bytes.windows(32).any(|a| a == KEY.0));
    bytes
}

#[test]
fn contradictory_answers_keep_the_text_and_the_other_window() {
    run(async {
        let mut test = Test::new();
        let (mut other, mut p) = test.started().await;
        let mut d = test.client.open(DOC, true).unwrap();
        p.snapshot().await;
        let mut editor = deve_editor::Editor::open(d.start().await.unwrap(), 0).unwrap();
        p.applied().await;
        editor.insert(0, "keep me").unwrap();
        editor.end_step(0);
        for request in editor.requests() {
            d.send(request).unwrap();
        }
        let (t, mut q) = p.command().await;
        q.digest[0] ^= 1;
        p.answer(t, Ok(&reply(&q, 0)));
        let event = d.next().await.unwrap();
        assert!(matches!(event, HostEvent::Unknown { .. }), "{event:?}");
        editor.take(1, event);
        for request in editor.requests() {
            d.send(request).unwrap();
        }
        let texts = editor.backup();
        assert!(texts[0].perhaps);
        assert_eq!(texts[0].words[0].come, "keep me");
        d.close(texts).await.unwrap();
        assert_eq!(
            test.files.saved(REPO, DOC).unwrap().texts[0].words[0].come,
            "keep me"
        );
        submit(&mut other, 1, "other");
        let (t, q) = p.command().await;
        assert!(test.files.rejected().unwrap().is_empty());
        p.answer(t, Ok(&reply(&q, 0)));
        refused(&mut other).await;
        other.close(vec![]).await.unwrap();
        test.quiet();
        test.finish().await;
    });
}

#[test]
fn contradictory_detail_page_is_not_a_disk_failure() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        submit(&mut d, 1, "text");
        let (t, q) = p.command().await;
        p.answer(t, Ok(&reply(&q, 65540)));
        let Job::Detail(t, _) = p.next().await else {
            panic!()
        };
        p.answer(
            t,
            Ok(&Reply::RequestDetail(RequestDetailResult {
                content: DetailPage::Detail(Bytes(vec![7; 2])),
            })),
        );
        assert!(matches!(d.next().await, Some(HostEvent::Unknown { .. })));
        assert!(test.files.rejected().unwrap().is_empty());
        assert!(!p.task.is_finished());
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_changed_receipt_restarts_with_status_and_leaves_no_mixed_record() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        submit(&mut d, 1, "declined");
        let (t, q) = p.command().await;
        p.answer(t, Ok(&reply(&q, 65540)));
        for stamp in [7, 9] {
            for page in 0..2 {
                let Job::Detail(t, r) = p.next().await else {
                    panic!("request.detail missing")
                };
                assert_eq!(
                    r,
                    RequestDetail {
                        request_id: q.request_id,
                        digest: q.digest,
                        fingerprint: [stamp; 32],
                        section: 2,
                        page
                    }
                );
                assert!(d.try_next().is_none());
                assert!(test.files.rejected().unwrap().is_empty());
                if stamp == 7 && page == 1 {
                    p.answer(t, Err(&Error::PageCursorInvalidReceiptChanged(Empty {})));
                    let t = p.status(&q).await;
                    let receipt = refusal(&q, 9, 65540);
                    p.answer(
                        t,
                        Ok(&Reply::RequestStatus(RequestStatusResult {
                            outcome: StatusOutcome::Receipt(Box::new(receipt)),
                        })),
                    );
                } else {
                    let bytes = Bytes(vec![stamp; if page == 0 { 65536 } else { 4 }]);
                    p.answer(
                        t,
                        Ok(&Reply::RequestDetail(RequestDetailResult {
                            content: DetailPage::Detail(bytes),
                        })),
                    );
                }
            }
        }
        refused(&mut d).await;
        let contents = published(&test, &q);
        let end = contents.len() - 32;
        assert_eq!(&contents[end - 65_540..end], vec![9; 65_540]);
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_detail_conflict_also_needs_a_record_after_a_change_of_key() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut a) = test.started().await;
        submit(&mut d, 1, "old");
        let (t, q) = a.command().await;
        a.answer(t, Ok(&reply(&q, 65537)));
        let Job::Detail(t, _) = a.next().await else {
            panic!("expected detail")
        };
        a.answer(t, Err(&Error::RequestConflict(Empty {})));
        advance(0).await;
        paused(&mut d, "RequestConflict");
        a.task.abort();
        advance(0).await;
        advance(100).await;
        let mut b = test.host(SignerKey([33; 32]), Some(AUTHOR), false).await;
        b.resume().await;
        let bytes = published(&test, &q);
        assert_eq!(bytes[bytes.len() - 33], 2);
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn an_unstable_receipt_cannot_make_a_tight_retry_loop() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut a) = test.started().await;
        submit(&mut d, 1, "old");
        let (t, q) = a.command().await;
        a.answer(t, Ok(&reply(&q, 65537)));
        for delay in [0, 100, 200] {
            let Job::Detail(t, _) = a.next().await else {
                panic!("expected detail")
            };
            a.answer(t, Err(&Error::PageCursorInvalidReceiptChanged(Empty {})));
            advance(0).await;
            if delay != 0 {
                advance(delay - 1).await;
                assert!(a.jobs.is_empty(), "a changed receipt retried without delay");
                advance(1).await;
            }
            let t = a.status(&q).await;
            let receipt = refusal(&q, 9, 65537);
            a.answer(
                t,
                Ok(&Reply::RequestStatus(RequestStatusResult {
                    outcome: StatusOutcome::Receipt(Box::new(receipt)),
                })),
            );
        }
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_conflict_is_recorded_before_unknown_even_after_abandon_and_close() {
    for abandon in [false, true] {
        run(async {
            let mut test = Test::new();
            let (mut d, mut a) = test.started().await;
            submit(&mut d, 1, "conflicted text");
            let (t, q) = a.command().await;
            a.answer(t, Err(&Error::RequestConflict(Empty {})));
            advance(0).await;
            paused(&mut d, "RequestConflict");
            assert!(test.files.rejected().unwrap().is_empty());
            if abandon {
                d.send(Request::Abandon { edit: EditId(1) }).unwrap();
                d.close(vec![]).await.unwrap();
                advance(0).await;
                d = test.open();
            } else {
                a.task.abort();
                advance(0).await;
                advance(100).await;
            }
            let mut b = test.host(SignerKey([33; 32]), Some(AUTHOR), false).await;
            if abandon {
                b.snapshot().await;
                d.start().await.unwrap();
                b.applied().await;
                assert!(d.try_next().is_none());
            } else {
                b.resume().await;
                let mut found = false;
                for _ in 0..4 {
                    match d.next().await {
                        Some(HostEvent::Unknown {
                            edit: EditId(1),
                            code,
                        }) => {
                            assert_eq!(code.as_str(), "HostKeyChanged");
                            found = true;
                            break;
                        }
                        Some(HostEvent::Access(_)) => {}
                        other => panic!("expected Unknown, got {other:?}"),
                    }
                }
                assert!(found);
            }
            let bytes = published(&test, &q);
            assert_eq!(bytes[bytes.len() - 33], 2);
            assert!(bytes.windows(15).any(|t| t == b"conflicted text"));
            assert!(b.jobs.is_empty());
            d.close(vec![]).await.unwrap();
            test.finish().await;
        })
    }
}

#[test]
fn giving_up_never_cancels_a_call_or_blocks_a_later_edit() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        submit(&mut d, 1, "first");
        let (t, q) = p.command().await;
        d.send(Request::Abandon { edit: EditId(1) }).unwrap();
        submit(&mut d, 2, "second");
        advance(0).await;
        assert!(p.jobs.is_empty());
        p.answer(t, Err(&Error::ClockUnavailable(Empty {})));
        let (t, q2) = p.command().await;
        assert_ne!(q2.request_id, q.request_id);
        p.answer(t, Err(&Error::RequestConflict(Empty {})));
        advance(0).await;
        paused(&mut d, "RequestConflict");
        advance(100).await;
        let (t, again) = p.command().await;
        assert_eq!(again, q);
        p.answer(t, Ok(&reply(&q, 1)));
        // The refusal for 1 must be durable even though no editor wants it.
        d.send(Request::Abandon { edit: EditId(2) }).unwrap();
        submit(&mut d, 3, "third");
        let (t, q3) = p.command().await;
        published(&test, &q);
        p.answer(t, Ok(&reply(&q3, 1)));
        for turn in 0..2 {
            match d.next().await {
                Some(HostEvent::Access(_)) if turn == 0 => continue,
                Some(HostEvent::Refused {
                    edit: EditId(3), ..
                }) => break,
                other => panic!("late answer {other:?}"),
            }
        }
        assert_eq!(test.files.rejected().unwrap().len(), 2);
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_loss_before_the_rejection_uses_the_recorded_answer() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut a) = test.started().await;
        submit(&mut d, 1, "refused offline");
        let (_, q) = a.command().await;
        a.task.abort();
        advance(0).await;
        advance(100).await;
        let mut b = test.connect().await;
        let t = b.status(&q).await;
        let receipt = refusal(&q, 6, 2);
        b.answer(
            t,
            Ok(&Reply::RequestStatus(RequestStatusResult {
                outcome: StatusOutcome::Receipt(Box::new(receipt)),
            })),
        );
        b.resume().await;
        advance(0).await;
        refused(&mut d).await;
        published(&test, &q);
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}
