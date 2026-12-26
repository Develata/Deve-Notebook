//! Paused-clock coverage at the application's dependency boundary.
#![cfg(unix)]

mod client_peer {
    mod backup;
    mod delivery;
    pub mod peer;
    mod records;
    mod streams;
    mod upload;
}
use client_peer::peer::*;
use deve_client::Document;
use deve_editor::{Access, HostEvent};
use deve_model::wire::*;
fn access(d: &mut Document, expected: Access) {
    let got = d.try_next();
    let Some(HostEvent::Access(actual)) = got else {
        panic!("expected access {expected:?}, got {got:?}")
    };
    assert_eq!(actual, expected);
}

#[test]
fn a_slow_answer_pauses_every_window_without_reconnecting() {
    run(async {
        let mut test = Test::new();
        let (mut a, mut peer) = test.started().await;
        let mut b = test.open();
        peer.snapshot().await;
        b.start().await.unwrap();
        peer.applied().await;
        submit(&mut a, 1, "x");
        let (t, _) = peer.command().await;
        advance(9999).await;
        assert!(a.try_next().is_none());
        test.client.try_now();
        advance(1).await;
        for d in [&mut a, &mut b] {
            access(d, Access::Paused("SlowAnswer".into()));
        }
        advance(60_000).await;
        test.quiet();
        peer.answer(t, Err(&Error::RequestConflict(Empty {})));
        advance(0).await;
        access(&mut a, Access::Paused("RequestConflict".into()));
        access(&mut b, Access::ReadWrite);
        a.close(vec![]).await.unwrap();
        b.close(vec![]).await.unwrap();
        test.finish().await;
    })
}

use deve_client::{Attempt, ConnectError};
use deve_protocol::server::Completion;
use std::sync::atomic::Ordering;

fn paused(d: &mut Document, code: &str) {
    access(d, Access::Paused(code.into()));
}

async fn two_clicks(test: &mut Test) {
    test.client.try_now();
    advance(0).await;
    advance(3000).await;
    test.client.try_now();
    advance(6999).await;
    test.quiet();
    advance(1).await;
    assert_eq!(test.attempts.len(), 1);
}

#[test]
fn overdue_command_drops_once_and_status_precedes_resume() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut a) = test.started().await;
        submit(&mut d, 1, "a");
        let (_, q) = a.command().await;
        advance(10_000).await;
        paused(&mut d, "SlowAnswer");
        two_clicks(&mut test).await;
        let mut b = test.connect().await;
        let t = b.status(&q).await;
        b.answer(
            t,
            Ok(&Reply::RequestStatus(RequestStatusResult {
                outcome: StatusOutcome::Unknown,
            })),
        );
        let (t, replay) = b.command().await;
        assert_eq!(replay, q);
        b.answer(t, Err(&Error::RequestConflict(Empty {})));
        b.resume().await;
        advance(0).await;
        paused(&mut d, "RequestConflict");
        test.quiet();
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_read_only_window_can_try_for_an_author_without_a_write() {
    run(async {
        let mut test = Test::new();
        let mut d = test.open();
        let mut old = test.host(KEY, None, false).await;
        old.snapshot().await;
        assert_eq!(
            d.start().await.unwrap().access,
            Access::ReadOnly("AuthorNotBound".into())
        );
        old.applied().await;
        advance(0).await;
        two_clicks(&mut test).await;
        let mut new = test.connect().await;
        new.resume().await;
        advance(0).await;
        access(&mut d, Access::ReadWrite);
        submit(&mut d, 1, "now signed");
        new.command().await;
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

use deve_client::ClientError;

async fn fail(test: &mut Test, damaged: bool, error: ConnectError) {
    let offer = test.attempts.recv().await.unwrap();
    assert!(
        offer
            .send(Attempt {
                damaged,
                result: Err(error)
            })
            .is_ok()
    );
    advance(0).await;
}

async fn ended(d: &mut Document, code: &str) {
    for _ in 0..4 {
        match d.next().await.unwrap() {
            HostEvent::Closed { code: got } => {
                assert_eq!(got.as_str(), code);
                assert!(d.next().await.is_none());
                return;
            }
            HostEvent::Access(_) => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
    panic!("missing Closed");
}

#[test]
fn a_successful_recovery_can_have_heard_the_same_dying_host() {
    for first in 0..3 {
        for success in [true, false] {
            run(async {
                let mut test = Test::new();
                let mut d = test.open();
                if first == 0 {
                    fail(&mut test, true, ConnectError::Later("StoreCorrupt".into())).await;
                } else {
                    let mut a = test.host(KEY, Some(AUTHOR), first == 1).await;
                    a.snapshot().await;
                    d.start().await.unwrap();
                    a.applied().await;
                    a.send(Completion::Close(Some(if first == 1 {
                        ErrorCode::StoreIo
                    } else {
                        ErrorCode::StoreCorrupt
                    })));
                    advance(0).await;
                }
                advance(100).await;
                fail(&mut test, false, ConnectError::Later("HTTP503".into())).await;
                advance(199).await;
                test.quiet();
                advance(1).await;
                if success {
                    let mut new = test.host(KEY, None, true).await;
                    if first == 0 {
                        new.snapshot().await;
                        let start = d.start().await.unwrap();
                        assert_eq!(start.access, Access::ReadOnly("AuthorNotBound".into()));
                        new.applied().await;
                    } else {
                        new.resume().await;
                        advance(0).await;
                        access(&mut d, Access::ReadOnly("AuthorNotBound".into()));
                    }
                    new.send(Completion::Close(Some(ErrorCode::StoreCorrupt)));
                } else {
                    fail(&mut test, true, ConnectError::Later("retry".into())).await;
                }
                if first == 0 && !success {
                    assert!(
                        matches!(d.start().await,Err(ClientError::Closed(c)) if c.as_str()=="StoreCorrupt")
                    );
                } else {
                    ended(&mut d, "StoreCorrupt").await;
                }
                advance(60_000).await;
                test.quiet();
                assert!(matches!(
                    test.client.open(DOC, false),
                    Err(ClientError::Closed(_))
                ));
                d.close(vec![]).await.unwrap();
                test.finish().await;
            });
        }
    }
}

#[test]
fn quick_losses_wait_and_only_ten_seconds_up_reset_the_delays() {
    run(async {
        let mut test = Test::new();
        let mut d = test.open();
        for delay in [100, 200, 400, 800] {
            let mut p = test.connect().await;
            p.pull().await;
            p.task.abort();
            advance(0).await;
            advance(delay - 1).await;
            test.quiet();
            advance(1).await;
            assert_eq!(test.attempts.len(), 1);
        }
        let mut p = test.connect().await;
        p.snapshot().await;
        d.start().await.unwrap();
        p.applied().await;
        advance(9_999).await;
        p.task.abort();
        advance(0).await;
        advance(1599).await;
        test.quiet();
        test.client.try_now();
        let mut p = test.connect().await;
        p.resume().await;
        advance(0).await;
        advance(10_000).await;
        p.task.abort();
        advance(0).await;
        assert_eq!(test.attempts.len(), 1);
        fail(&mut test, false, ConnectError::Later("HTTP503".into())).await;
        advance(99).await;
        test.quiet();
        advance(1).await;
        fail(
            &mut test,
            false,
            ConnectError::Final("IncompatibleClient".into()),
        )
        .await;
        ended(&mut d, "IncompatibleClient").await;
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn closing_idle_or_permanently_blocked_windows_gives_up_the_connection() {
    for blocked in [false, true] {
        run(async {
            let mut test = Test::new();
            let (mut d, mut a) = test.started().await;
            if blocked {
                submit(&mut d, 1, "x");
                let (t, _) = a.command().await;
                a.answer(t, Err(&Error::RequestConflict(Empty {})));
                advance(0).await;
                paused(&mut d, "RequestConflict");
            }
            d.close(vec![]).await.unwrap();
            advance(0).await;
            assert!(a.task.is_finished());
            advance(60_000).await;
            test.quiet();
            test.finish().await;
        })
    }
}

#[test]
fn overdue_part_and_install_ack_have_the_same_click_rule() {
    for call in [1, 2] {
        run(async {
            let mut test = Test::new();
            let (mut first, mut a) = test.started().await;
            let mut d = test.open();
            let p = a.pull().await;
            a.block.store(call + 1, Ordering::SeqCst);
            a.opened(p, version(&[]));
            advance(0).await;
            assert_eq!(a.block.load(Ordering::SeqCst), 1);
            advance(10_000).await;
            paused(&mut first, "SlowAnswer");
            if call == 2 {
                a.applied().await;
            } else {
                assert!(a.jobs.is_empty());
            }
            two_clicks(&mut test).await;
            let mut b = test.connect().await;
            for _ in 0..2 {
                match b.next().await {
                    Job::Resume(t, q) => {
                        assert_eq!(q.cursor.0, [1]);
                        b.resume_at(t, q);
                    }
                    Job::Pull(p) if call == 1 => b.opened(p, version(&[])),
                    _ => panic!("only a queued snapshot may resume"),
                }
            }
            first.close(vec![]).await.unwrap();
            d.close(vec![]).await.unwrap();
            test.finish().await;
        });
    }
}

#[test]
fn close_and_shutdown_never_wait_for_a_silent_host() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        submit(&mut d, 1, "a");
        let _held = p.command().await;
        d.close(vec![]).await.unwrap();
        advance(50_000).await;
        test.quiet();
        assert!(!p.task.is_finished());
        test.finish().await;
    });
}

#[test]
fn temporary_pauses_allow_clicks_but_author_waits_for_a_new_session() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut a) = test.started().await;
        let mut b = test.open();
        a.snapshot().await;
        b.start().await.unwrap();
        a.applied().await;
        submit(&mut d, 1, "x");
        let (t, q) = a.command().await;
        a.answer(t, Err(&Error::ClockUnavailable(Empty {})));
        advance(0).await;
        paused(&mut d, "ClockUnavailable");
        advance(99).await;
        assert!(a.jobs.is_empty());
        advance(1).await;
        let (t, q2) = a.command().await;
        assert_eq!(q, q2);
        a.answer(t, Err(&Error::SignRefused(Empty {})));
        advance(10).await;
        paused(&mut d, "SignRefused");
        assert!(a.jobs.is_empty());
        test.client.try_now();
        let (t, q3) = a.command().await;
        assert_eq!(q, q3);
        a.answer(t, Err(&Error::AuthorNotBound(Empty {})));
        advance(0).await;
        paused(&mut d, "AuthorNotBound");
        advance(60_000).await;
        assert!(a.jobs.is_empty());
        submit(&mut b, 1, "y");
        let (t, _) = a.command().await;
        test.client.try_now();
        advance(1_000).await;
        assert!(!a.task.is_finished(), "a click dropped a call in time");
        a.answer(
            t,
            Err(&Error::DigestMismatch(ComputedDigest { computed: [0; 32] })),
        );
        advance(0).await;
        advance(9_999).await;
        test.quiet();
        advance(1).await;
        assert_eq!(test.attempts.len(), 1);
        let mut p = test.connect().await;
        let mut status = false;
        for _ in 0..3 {
            match p.next().await {
                Job::Status(t, r) => {
                    assert_eq!(r, q);
                    p.answer(
                        t,
                        Ok(&Reply::RequestStatus(RequestStatusResult {
                            outcome: StatusOutcome::RequestConflict,
                        })),
                    );
                    status = true;
                }
                Job::Resume(t, q) => p.resume_at(t, q),
                _ => panic!("unexpected resend"),
            }
        }
        assert!(status);
        d.close(vec![]).await.unwrap();
        b.close(vec![]).await.unwrap();
        test.finish().await;
    });
}
