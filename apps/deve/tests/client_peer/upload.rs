//! Requests are bounded in canonical bytes, independently of the
//! envelope, the number of parts and the lifetime of a window.
use super::peer::*;
use crate::{paused, two_clicks};
use deve_client::Document;
use deve_editor::{EditId, Request};
use deve_model::{
    Frontier, IntentId, OpId,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
    wire::*,
};
use std::sync::atomic::Ordering;

async fn wide(test: &mut Test, count: u64) -> (Document, Peer) {
    let mut d = test.open();
    let mut p = test.connect().await;
    let open = p.pull().await;
    let ids: Vec<_> = (1..=count).map(OpId::from_u64).collect();
    p.opened(open, version(&ids));
    for (i, part) in ids.chunks(1024).enumerate() {
        let Job::Heads(t, r) = p.next().await else {
            panic!("missing heads")
        };
        assert_eq!(r.page, i as u32);
        p.answer(
            t,
            Ok(&Reply::FrontierHeads(FrontierHeadsResult {
                heads: part.to_vec(),
            })),
        );
    }
    d.start().await.unwrap();
    p.applied().await;
    (d, p)
}

#[test]
fn a_loss_between_two_parts_starts_with_status_and_the_same_material() {
    run(async {
        let mut test = Test::new();
        let (mut d, a) = wide(&mut test, 65).await;
        advance(0).await;
        // After begin and the first part, before the second.
        a.block.store(3, Ordering::SeqCst);
        submit(&mut d, 1, &"s".repeat(1 << 20));
        for _ in 0..128 {
            if a.block.load(Ordering::SeqCst) == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(a.block.load(Ordering::SeqCst), 1);
        assert!(a.jobs.is_empty());
        advance(10_000).await;
        paused(&mut d, "SlowAnswer");
        two_clicks(&mut test).await;
        let mut b = test.connect().await;
        let Job::Status(t, before) = b.next().await else {
            panic!("resumed without status")
        };
        b.answer(
            t,
            Ok(&Reply::RequestStatus(RequestStatusResult {
                outcome: StatusOutcome::Unknown,
            })),
        );
        let Job::Finish(t, q, size) = b.next().await else {
            panic!("missing finish")
        };
        assert_eq!(q, before);
        assert!(size > 1 << 20 && size < (1 << 20) + 4096);
        b.answer(t, Err(&Error::RequestConflict(Empty {})));
        b.resume().await;
        advance(0).await;
        paused(&mut d, "RequestConflict");
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

fn header() -> u64 {
    RequestV1::command(
        REPO,
        AUTHOR,
        Command::DocEdit {
            doc: DOC.doc,
            base: CommandBase {
                branch: DOC.branch,
                base: Frontier::root(),
                intent: IntentId([1; 16]),
            },
            merge: true,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 0,
                text: "",
            }]),
        },
    )
    .unwrap()
    .encoded_len()
}

#[test]
fn a_largest_upload_stays_charged_after_close_and_one_byte_more_never_leaves() {
    run(async {
        let mut test = Test::new();
        let n = ((16 << 20) - header() - 1) / 32;
        let (mut d, mut a) = wide(&mut test, n).await;
        let size = ((16 << 20) - header() - n * 32) as usize;
        submit(&mut d, 1, &"x".repeat(size + 1));
        advance(0).await;
        paused(&mut d, "RequestTooLarge");
        assert!(a.jobs.is_empty());
        d.send(Request::Abandon { edit: EditId(1) }).unwrap();
        crate::access(&mut d, deve_editor::Access::ReadWrite);
        submit(&mut d, 2, &"y".repeat(size));
        let Job::Finish(t, first, sent) = a.next().await else {
            panic!("largest request missing")
        };
        assert_eq!(sent, 16 << 20);
        a.answer(t, Err(&Error::RequestConflict(Empty {})));
        advance(0).await;
        paused(&mut d, "RequestConflict");
        d.close(vec![]).await.unwrap();
        advance(0).await;
        assert!(a.task.is_finished());
        let (mut b, p) = test.started().await;
        submit(&mut b, 1, "x");
        advance(0).await;
        paused(&mut b, "ClientRequestsFull");
        advance(60_000).await;
        assert!(p.jobs.is_empty());
        b.close(vec![]).await.unwrap();
        advance(0).await;
        // A stale byte counter alone would also block the second
        // window. Require the original material and its later release.
        let mut fresh = test.open();
        let mut replacement = test
            .host(deve_model::SignerKey([12; 32]), Some(AUTHOR), false)
            .await;
        replacement.snapshot().await;
        fresh.start().await.unwrap();
        replacement.applied().await;
        submit(&mut fresh, 1, "room again");
        let _new = replacement.command().await;
        let records = test.files.rejected().unwrap();
        assert_eq!(records.len(), 1);
        let bytes = std::fs::read(records[0].path()).unwrap();
        assert!(bytes.len() > 16 << 20);
        assert!(bytes[..128].windows(32).any(|w| w == first.digest));
        fresh.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn two_wide_writes_take_turns_without_stealing_the_assembly() {
    run(async {
        let mut test = Test::new();
        let (mut a, mut p) = wide(&mut test, 65).await;
        let mut b = test.open();
        let open = p.pull().await;
        let ids: Vec<_> = (1..=65).map(OpId::from_u64).collect();
        p.opened(open, version(&ids));
        let Job::Heads(t, _) = p.next().await else {
            panic!("missing heads")
        };
        p.answer(
            t,
            Ok(&Reply::FrontierHeads(FrontierHeadsResult { heads: ids })),
        );
        b.start().await.unwrap();
        p.applied().await;
        for d in [&mut a, &mut b] {
            submit(d, 1, &"q".repeat(1 << 19));
        }
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..2 {
            let Job::Finish(t, q, _) = p.next().await else {
                panic!("lost upload")
            };
            assert!(seen.insert(q.request_id));
            p.answer(t, Err(&Error::RequestConflict(Empty {})));
        }
        advance(0).await;
        for d in [&mut a, &mut b] {
            paused(d, "RequestConflict");
            d.close(vec![]).await.unwrap();
        }
        test.quiet();
        test.finish().await;
    })
}
