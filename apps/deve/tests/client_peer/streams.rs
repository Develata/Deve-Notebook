use super::peer::*;
use crate::{ended, paused};
use deve_client::ClientError;
use deve_editor::{Access, HostEvent, Request, Revision};
use deve_model::{OpId, wire::*};
use deve_protocol::server::{Completion, Page, Pull, Ticket};

fn reset(p: &Peer, open: Pull, code: ErrorCode) {
    let limit = (code == ErrorCode::SnapshotTooLarge).then_some(32 << 20);
    p.send(Completion::Pages(
        open.subscription,
        vec![Page::Reset { code, limit }],
    ));
}

async fn heads(p: &mut Peer, n: u32) -> Ticket {
    let Job::Heads(t, q) = p.next().await else {
        panic!("frontier.heads expected")
    };
    assert_eq!((q.page, q.frontier_ref), (n, [8; 16]));
    t
}

#[test]
fn four_windows_can_expire_page_and_reopen_without_a_fifth_window() {
    run(async {
        let mut test = Test::new();
        let (mut a, mut p) = test.started().await;
        let mut others = vec![];
        for _ in 0..3 {
            let mut d = test.open();
            p.snapshot().await;
            d.start().await.unwrap();
            p.applied().await;
            others.push(d);
        }
        assert!(matches!(
            test.client.open(DOC, false),
            Err(ClientError::Limit)
        ));
        let ids: Vec<_> = (1..=1025).map(OpId::from_u64).collect();
        a.send(Request::Resync { edit: None }).unwrap();
        for delay in [100, 200] {
            let opening = p.pull().await;
            p.opened(opening, version(&ids));
            let t = heads(&mut p, 0).await;
            p.answer(t, Err(&Error::FrontierRefExpired(Empty {})));
            advance(0).await;
            advance(delay - 1).await;
            assert!(
                p.jobs.is_empty(),
                "an expired version was installed or retried without backoff"
            );
            assert!(a.try_next().is_none());
            advance(1).await;
        }
        let opening = p.pull().await;
        p.opened(opening, version(&ids));
        let t = heads(&mut p, 0).await;
        // A page of the same snapshot cannot jump another window's call.
        submit(&mut others[0], 1, "x");
        p.answer(
            t,
            Ok(&Reply::FrontierHeads(FrontierHeadsResult {
                heads: ids[..1024].to_vec(),
            })),
        );
        let (t, _) = p.command().await;
        p.answer(t, Err(&Error::RequestConflict(Empty {})));
        let t = heads(&mut p, 1).await;
        assert!(a.try_next().is_none());
        p.answer(
            t,
            Ok(&Reply::FrontierHeads(FrontierHeadsResult {
                heads: ids[1024..].to_vec(),
            })),
        );
        assert!(matches!(
            a.next().await,
            Some(HostEvent::Snapshot {
                revision: Revision(1),
                ..
            })
        ));
        p.applied().await;
        paused(&mut others[0], "RequestConflict");
        test.quiet();
        for d in &mut others {
            d.close(vec![]).await.unwrap();
        }
        a.close(vec![]).await.unwrap();
        test.finish().await;
    })
}

#[test]
fn a_slow_command_in_another_window_suspends_a_snapshot_deadline() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        let mut other = test.open();
        p.snapshot().await;
        other.start().await.unwrap();
        p.applied().await;
        d.send(Request::Resync { edit: None }).unwrap();
        p.pull().await;
        advance(12_000).await;
        submit(&mut other, 1, "slow");
        let (t, _) = p.command().await;
        advance(10_000).await;
        paused(&mut d, "SlowAnswer");
        advance(60_000).await;
        p.answer(t, Err(&Error::RequestConflict(Empty {})));
        advance(0).await;
        crate::access(&mut d, Access::ReadWrite);
        advance(7_999).await;
        assert!(d.try_next().is_none());
        advance(1).await;
        ended(&mut d, "SnapshotTimeout").await;
        test.quiet();
        d.close(vec![]).await.unwrap();
        other.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn settling_has_backoff_but_no_snapshot_deadline() {
    run(async {
        let mut test = Test::new();
        let mut d = test.open();
        let mut p = test.connect().await;
        for delay in [0, 100, 200, 400, 800, 1600, 3200, 6400, 10000, 10000, 10000] {
            let opening = p.pull().await;
            reset(&p, opening, ErrorCode::CursorInvalidEvicted);
            advance(0).await;
            if delay > 0 {
                advance(delay - 1).await;
                assert!(p.jobs.is_empty(), "immediate repeat");
                advance(1).await;
            }
            assert_eq!(p.jobs.len(), 1);
        }
        p.snapshot().await;
        assert_eq!(d.start().await.unwrap().access, Access::ReadWrite);
        p.applied().await;
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn snapshot_time_counts_resets_but_stops_for_a_lack_of_versions() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        d.send(Request::Resync { edit: None }).unwrap();
        let first = p.pull().await;
        advance(12_000).await;
        reset(&p, first, ErrorCode::ResourceExhaustedVersions);
        advance(0).await;
        paused(&mut d, "ResourceExhausted:Versions");
        advance(99).await;
        assert!(p.jobs.is_empty());
        advance(50_000).await;
        let second = p.pull().await;
        advance(0).await;
        crate::access(&mut d, Access::ReadWrite);
        advance(10_000).await;
        reset(&p, second, ErrorCode::CursorInvalidEvicted);
        advance(0).await;
        advance(7999).await;
        assert!(d.try_next().is_none());
        advance(1).await;
        ended(&mut d, "SnapshotTimeout").await;
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_second_oversize_snapshot_ends_only_that_document() {
    run(async {
        let mut test = Test::new();
        let (mut first, mut p) = test.started().await;
        let mut other = test.open();
        for _ in 0..2 {
            let opening = p.pull().await;
            reset(&p, opening, ErrorCode::SnapshotTooLarge);
        }
        assert!(
            matches!(other.start().await,Err(ClientError::Closed(c)) if c.as_str()=="SnapshotTooLarge")
        );
        assert!(first.try_next().is_none());
        first.send(Request::Resync { edit: None }).unwrap();
        p.snapshot().await;
        p.applied().await;
        assert!(matches!(
            first.next().await,
            Some(HostEvent::Snapshot { .. })
        ));
        other.close(vec![]).await.unwrap();
        first.close(vec![]).await.unwrap();
        test.finish().await;
    })
}
