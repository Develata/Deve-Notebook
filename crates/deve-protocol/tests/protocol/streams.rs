//! Subscriptions as the session alone keeps them: the host's pages are made up,
//! so only numbering, credit, acknowledgements and order are under test.
use super::*;
use deve_model::BranchId;

fn streams(subscriptions: u32, window_total_bytes: u64) -> S {
    let limits = HostLimits {
        subscriptions,
        window_max_bytes: 2048,
        window_total_bytes,
        ..limits()
    };
    ready(&Admission::new(limits).unwrap())
}
fn opening(window: u32) -> Value {
    json!({"branch":"00".repeat(16),"scope":"tree","window_bytes":window})
}
fn open(s: &mut S, window: u32) -> Value {
    local(s, "stream.open", opening(window))["result"].clone()
}
fn pulls(s: &mut S) -> Vec<Pull> {
    std::mem::take(&mut s.host_mut().pulls)
}
fn pulled(s: &mut S) -> Pull {
    let mut pulls = pulls(s);
    assert_eq!(pulls.len(), 1, "{pulls:?}");
    pulls.remove(0)
}
fn at(number: u64) -> Position {
    Position {
        generation: [1; 16],
        number,
        prefix: [2; 32],
    }
}
fn snapshot(number: u64) -> Cursor {
    Cursor::Snapshot {
        at: at(number),
        next: SnapshotNext::End,
        part: 0,
        staged: 0,
    }
}
fn live(number: u64) -> Cursor {
    Cursor::Live {
        at: at(number),
        change: 0,
        scalars: 0,
        part: 0,
        staged: 0,
    }
}
/// The host's page: `len` bytes, after which the stream stands at `next`.
fn give(s: &mut S, id: u32, len: usize, next: Cursor, installs: Option<u64>) {
    let text = "x".repeat(len);
    s.pages(
        id,
        [Page::Push {
            text,
            next,
            installs,
        }],
    );
}
fn sent(s: &mut S) -> usize {
    s.take_push().expect("a push").len()
}
fn pushed(s: &mut S) -> Value {
    serde_json::from_str(&s.take_push().expect("a push")).unwrap()
}
fn ack(s: &mut S, id: u32, consumed: u64, cursor: Option<u8>) -> Value {
    let mut params = json!({"subscription":id,"consumed_message":consumed.to_string()});
    if let Some(n) = cursor {
        params["applied_cursor"] = serde_json::from_str(&Bytes(vec![n]).to_json()).unwrap();
    }
    local(s, "stream.ack", params)
}
fn close(s: &mut S, id: u32) -> Value {
    local(s, "stream.close", json!({"subscription":id}))
}
fn ok(v: Value) {
    assert_eq!(v["result"], json!({}), "{v}");
}

#[test]
fn a_subscription_takes_a_slot_and_its_window_from_the_total() {
    let mut s = streams(2, 3000);
    // A window over the host's maximum is lowered to it.
    assert_eq!(
        open(&mut s, 5000),
        json!({"subscription":1,"window_bytes":2048})
    );
    let first = pulled(&mut s);
    assert_eq!(
        (first.cursor, first.message, first.room),
        (Cursor::Open, 1, 1024)
    );
    // It is not lowered to what is left of the total.
    refused(
        &mut s,
        "stream.open",
        opening(1024),
        "ResourceExhausted:Subscriptions",
    );
    ok(close(&mut s, 1));
    assert_eq!(open(&mut s, 1024)["subscription"], 2);
    assert_eq!(open(&mut s, 1500)["subscription"], 3);
    ok(close(&mut s, 3));
    assert_eq!(open(&mut s, 1024)["subscription"], 4);
    refused(
        &mut s,
        "stream.open",
        opening(1024),
        "ResourceExhausted:Subscriptions",
    );
    let detail = refused(&mut s, "stream.open", opening(1023), "InvalidParams");
    assert_eq!(detail, json!({"field":"window_bytes","rule":"Value"}));
    for method in ["stream.ack", "stream.close"] {
        for id in [0, 5] {
            let mut params = json!({"subscription":id});
            if method == "stream.ack" {
                params["consumed_message"] = json!("0");
            }
            let detail = refused(&mut s, method, params, "InvalidParams");
            assert_eq!(detail, json!({"field":"subscription","rule":"Value"}));
        }
    }
    // An ended subscription is not an unknown one.
    ok(close(&mut s, 3));
    ok(ack(&mut s, 3, 9, Some(9)));
}

#[test]
fn a_page_is_asked_for_once_and_sent_only_within_the_credit() {
    let mut s = streams(2, 4096);
    open(&mut s, 1500);
    assert_eq!(pulled(&mut s).message, 1);
    // Nothing more is asked while that page is being built.
    ok(ack(&mut s, 1, 0, None));
    assert!(pulls(&mut s).is_empty());
    give(&mut s, 1, 1000, snapshot(4), None);
    assert_eq!(s.host_mut().free, 1);
    // Nor while it waits for the transport.
    assert!(pulls(&mut s).is_empty());
    assert_eq!(sent(&mut s), 1000);
    let second = pulled(&mut s);
    assert_eq!((second.message, second.cursor), (2, snapshot(4)));
    // 500 bytes of credit remain: the page is dropped, and asked for again only
    // once it fits.
    give(&mut s, 1, 600, live(4), Some(4));
    assert!(s.take_push().is_none());
    assert!(pulls(&mut s).is_empty());
    let detail = error(ack(&mut s, 1, 2, None), "InvalidAck");
    assert_eq!(detail, json!({"sent":"1"}));
    ok(ack(&mut s, 1, 1, None));
    let again = pulled(&mut s);
    assert_eq!((again.message, again.cursor), (2, snapshot(4)));
    give(&mut s, 1, 600, live(4), Some(4));
    assert_eq!(sent(&mut s), 600);
    // A lower acknowledgement adds nothing and is no error.
    ok(ack(&mut s, 1, 0, None));
}

#[test]
fn a_window_that_is_full_asks_for_no_page() {
    let mut s = streams(1, 4096);
    open(&mut s, 1024);
    pulled(&mut s);
    give(&mut s, 1, 1024, live(4), Some(4));
    assert_eq!(sent(&mut s), 1024);
    assert!(pulls(&mut s).is_empty());
    s.tip(9);
    assert!(pulls(&mut s).is_empty());
    ok(ack(&mut s, 1, 1, None));
    assert_eq!(pulled(&mut s).cursor, live(4));
}

/// `reservation_bytes` counts the records of unacknowledged pushes by this.
#[test]
fn no_push_that_waits_for_an_ack_is_under_128_bytes() {
    let smallest = Push::StreamPart(StreamPart {
        subscription: 1,
        message: 1,
        part: 0,
        content: ChangeContent::Text(vec![TextChange::Delete(DeletePayload { pos: 0, len: 1 })]),
    });
    assert!(Outgoing::Push(&smallest).to_json().len() >= 128);
}

#[test]
fn an_applied_cursor_must_be_one_the_client_can_have_installed() {
    let mut s = streams(1, 4096);
    s.host_mut().live = [6, 7, 8, 9, 10]
        .map(|n| (Bytes(vec![n]), u64::from(n)))
        .to_vec();
    open(&mut s, 2048);
    pulled(&mut s);
    give(&mut s, 1, 100, snapshot(7), None);
    sent(&mut s);
    pulled(&mut s);
    give(&mut s, 1, 100, live(7), Some(7));
    sent(&mut s);
    // `snapshot.end` is not consumed yet.
    error(ack(&mut s, 1, 1, Some(7)), "InvalidAck");
    // A cursor that is no live one of this stream comes before the range.
    let detail = error(ack(&mut s, 1, 1, Some(5)), "InvalidParams");
    assert_eq!(detail, json!({"field":"applied_cursor","rule":"Token"}));
    error(ack(&mut s, 1, 2, Some(6)), "InvalidAck");
    ok(ack(&mut s, 1, 2, Some(7)));
    error(ack(&mut s, 1, 2, Some(8)), "InvalidAck");
    pulled(&mut s);
    give(&mut s, 1, 100, live(8), Some(8));
    sent(&mut s);
    ok(ack(&mut s, 1, 3, Some(8)));
    // An older cursor of the range adds nothing.
    ok(ack(&mut s, 1, 3, Some(7)));
    error(ack(&mut s, 1, 3, Some(9)), "InvalidAck");
    // One ack over two ends makes both commits installable.
    for commit in [9, 10] {
        pulled(&mut s);
        give(&mut s, 1, 100, live(commit), Some(commit));
        sent(&mut s);
    }
    error(ack(&mut s, 1, 4, Some(10)), "InvalidAck");
    ok(ack(&mut s, 1, 5, Some(10)));
    ok(ack(&mut s, 1, 5, Some(9)));
    error(ack(&mut s, 1, 5, Some(6)), "InvalidAck");
}

#[test]
fn one_snapshot_runs_at_a_time_and_live_streams_take_turns() {
    let mut s = streams(4, 8192);
    open(&mut s, 2048);
    assert_eq!(open(&mut s, 2048)["subscription"], 2);
    assert_eq!(open(&mut s, 2048)["subscription"], 3);
    // Only the first snapshot is asked for.
    assert_eq!(pulled(&mut s).subscription, 1);
    give(&mut s, 1, 10, snapshot(4), None);
    sent(&mut s);
    assert_eq!(pulled(&mut s).subscription, 1);
    // A waiting one closes without a push.
    ok(close(&mut s, 2));
    give(&mut s, 1, 10, live(4), Some(4));
    sent(&mut s);
    // The slot goes on to the third; it and the first take turns.
    let mut turns = Vec::new();
    for _ in 0..4 {
        let pull = pulled(&mut s);
        turns.push(pull.subscription);
        let next = if pull.subscription == 3 {
            snapshot(4)
        } else {
            live(4)
        };
        give(&mut s, pull.subscription, 10, next, None);
        sent(&mut s);
    }
    assert_eq!(turns, [3, 1, 3, 1]);
}

#[test]
fn a_subscription_that_ends_does_not_move_the_turns_of_the_others() {
    // The one that ends waited longest, waits, or was just asked for, and the
    // next turn is the first of those that are left.
    for (gone, next) in [(1, 2), (2, 1), (3, 1)] {
        let mut s = streams(4, 8192);
        for _ in 0..3 {
            open(&mut s, 2048);
        }
        // The first is asked for again: the others came behind it.
        for id in [1, 1, 2] {
            assert_eq!(pulled(&mut s).subscription, id);
            give(&mut s, id, 10, live(4), Some(4));
            sent(&mut s);
        }
        assert_eq!(pulled(&mut s).subscription, 3);
        ok(close(&mut s, gone));
        give(&mut s, 3, 10, live(4), Some(4));
        let _ = s.take_push();
        assert_eq!(pulled(&mut s).subscription, next, "{gone} ended");
    }
}

/// One stream is served, ends while its run is being built, and a new one is
/// opened meanwhile: the stream that was waiting is next, not the new one.
#[test]
fn a_stream_is_not_passed_over_for_one_that_came_later() {
    let mut s = streams(4, 8192);
    open(&mut s, 2048);
    open(&mut s, 2048);
    // Both snapshots, then turns until the second is the one asked for.
    let mut pull = pulled(&mut s);
    for _ in 0..4 {
        if pull.subscription == 2 && !matches!(pull.cursor, Cursor::Open) {
            break;
        }
        give(&mut s, pull.subscription, 10, live(4), Some(4));
        sent(&mut s);
        pull = pulled(&mut s);
    }
    assert_eq!(pull.subscription, 2);
    assert_eq!(open(&mut s, 2048)["subscription"], 3);
    ok(close(&mut s, 2));
    give(&mut s, 2, 10, live(4), Some(4));
    assert_eq!(pulled(&mut s).subscription, 1);
}

#[test]
fn a_reset_needs_no_credit_and_ends_the_subscription() {
    let mut s = streams(4, 8192);
    open(&mut s, 1024);
    pulled(&mut s);
    s.pages(
        1,
        [Page::Reset {
            code: ErrorCode::SnapshotTooLarge,
            limit: Some(77),
        }],
    );
    let reset = pushed(&mut s);
    assert_eq!(reset["method"], "stream.reset");
    assert_eq!(
        reset["params"],
        json!({"subscription":1,"message":"1","code":"SnapshotTooLarge","detail":{"limit":"77"}})
    );
    ok(ack(&mut s, 1, 1, None));
    ok(close(&mut s, 1));
    assert!(pulls(&mut s).is_empty());
    // A page no window of this subscription could take ends it too.
    open(&mut s, 1500);
    pulled(&mut s);
    give(&mut s, 2, 1025, live(4), Some(4));
    let reset = pushed(&mut s);
    assert_eq!(reset["params"]["code"], "CursorInvalid:Evicted");
    assert_eq!(reset["params"]["message"], "1");
}

#[test]
fn close_drops_the_queued_push_and_a_late_page() {
    let mut s = streams(4, 8192);
    open(&mut s, 2048);
    pulled(&mut s);
    give(&mut s, 1, 10, snapshot(4), None);
    ok(close(&mut s, 1));
    assert!(s.take_push().is_none());
    open(&mut s, 2048);
    assert_eq!(pulled(&mut s).subscription, 2);
    ok(close(&mut s, 2));
    let free = s.host_mut().free;
    give(&mut s, 2, 10, snapshot(4), None);
    // The page's slot is returned all the same.
    assert_eq!(s.host_mut().free, free + 1);
    assert!(s.take_push().is_none());
    assert!(pulls(&mut s).is_empty());
}

#[test]
fn a_resume_is_judged_by_the_host_and_then_waits_for_the_log() {
    let mut s = streams(1, 8192);
    let resume = json!({
        "branch":"00".repeat(16),"scope":"tree","cursor":serde_json::from_str::<Value>(&Bytes(vec![1]).to_json()).unwrap(),
        "frontier_fingerprint":"00".repeat(32),"window_bytes":1500,
    });
    let judged = |number| {
        Ok(Resumed {
            branch: BranchId([0; 16]),
            scope: Scope::Tree,
            window_bytes: 1500,
            from: at(number),
        })
    };
    let ask = |s: &mut S| {
        send(s, &msg("r", "stream.resume", resume.clone()));
        let job = s.host_mut().jobs.pop();
        job.unwrap_or_else(|| panic!("the host judges it: {:?}", s.take_reply()))
    };
    let t = ask(&mut s);
    s.resumed(t, Err(Box::new(Error::CursorInvalidAheadOfHead(Empty {}))))
        .unwrap();
    error(reply(&mut s), "CursorInvalid:AheadOfHead");
    let t = ask(&mut s);
    s.resumed(t, judged(3)).unwrap();
    assert_eq!(
        reply(&mut s)["result"],
        json!({"subscription":1,"window_bytes":1500})
    );
    assert_eq!(pulled(&mut s).cursor, live(3));
    s.pages(1, [Page::Tip(3)]);
    assert!(pulls(&mut s).is_empty());
    s.tip(3);
    assert!(pulls(&mut s).is_empty());
    s.tip(4);
    assert_eq!(pulled(&mut s).cursor, live(3));
    // The limit is checked after the cursor.
    let t = ask(&mut s);
    s.resumed(t, judged(3)).unwrap();
    error(reply(&mut s), "ResourceExhausted:Subscriptions");
}

/// What the engine judged before the cause comes ahead of it among the
/// completions, so a resume succeeds, and none of its pushes starts: neither one
/// the run already brought nor one that comes after the cause.
#[test]
fn a_resume_ahead_of_the_cause_succeeds_and_no_run_is_queued_after_it() {
    let mut s = streams(4, 8000);
    let resume = json!({
        "branch":"00".repeat(16),"scope":"tree","cursor":serde_json::from_str::<Value>(&Bytes(vec![1]).to_json()).unwrap(),
        "frontier_fingerprint":"00".repeat(32),"window_bytes":1500,
    });
    send(&mut s, &msg("r", "stream.resume", resume));
    let t = s.host_mut().jobs.pop().expect("the host judges it");
    let judged = Resumed {
        branch: BranchId([0; 16]),
        scope: Scope::Tree,
        window_bytes: 1500,
        from: at(3),
    };
    s.resumed(t, Ok(judged)).unwrap();
    assert_eq!(reply(&mut s)["result"]["subscription"], 1);
    pulled(&mut s);
    s.fail(ErrorCode::StoreIo);
    let free = s.host_mut().free;
    give(&mut s, 1, 100, live(4), None);
    assert_eq!(s.host_mut().free, free + 1);
    assert_eq!(s.take_push(), None);
    assert!(pulls(&mut s).is_empty());
}

/// A made-up host of one stream: its pushes by place, each with its length and
/// whether it installs a commit, then the tip or a reset.
#[derive(Debug)]
struct Made {
    pushes: Vec<(usize, bool)>,
    reset: bool,
}

impl Made {
    /// The pages of a run of `length` that goes on at `cursor`, whatever the
    /// pull allows: the session holds its own bounds.
    fn run(&self, cursor: Cursor, length: usize) -> Vec<Page> {
        let from = match cursor {
            Cursor::Open => 0,
            Cursor::Live { at, .. } => at.number,
            other => panic!("{other:?}"),
        };
        let mut pages = Vec::new();
        for place in from..from + length as u64 {
            let Some(&(len, installs)) = self.pushes.get(place as usize) else {
                pages.push(if self.reset {
                    Page::Reset {
                        code: ErrorCode::CursorInvalidEvicted,
                        limit: None,
                    }
                } else {
                    Page::Tip(0)
                });
                break;
            };
            pages.push(Page::Push {
                text: format!("{place:08}{}", "x".repeat(len - 8)),
                next: live(place + 1),
                installs: installs.then_some(place + 1),
            });
        }
        pages
    }
}

fn runs_of(run_pushes: u32, window: u32) -> S {
    let limits = HostLimits {
        run_pushes,
        window_max_bytes: 2048,
        ..limits()
    };
    let mut s = ready(&Admission::new(limits).unwrap());
    open(&mut s, window);
    s
}

/// Every push the client gets: the host's runs have the lengths of `runs` in
/// turn, and the client acknowledges all it has after the pushes `acks` names,
/// and whenever nothing moves. Each run is held to its two bounds on the way.
fn delivered(
    made: &Made,
    window: u32,
    run_pushes: u32,
    runs: &[usize],
    acks: &[bool],
) -> Vec<String> {
    let mut s = runs_of(run_pushes, window);
    let mut got: Vec<String> = Vec::new();
    let mut waited = false;
    for step in 0.. {
        assert!(step < 1000, "a runaway");
        let mut pulls = pulls(&mut s);
        let Some(pull) = pulls.pop() else {
            // Nothing is asked for: the window is full, or the stream is done.
            if std::mem::replace(&mut waited, true) {
                return got;
            }
            if !got.is_empty() {
                // An ended subscription takes the ack all the same.
                ok(ack(&mut s, 1, got.len() as u64, None));
            }
            continue;
        };
        assert!(pulls.is_empty(), "one run at a time");
        assert_eq!(pull.message, got.len() as u64 + 1);
        assert_eq!(pull.pushes, run_pushes);
        assert!(pull.bytes <= 1024.min(window as usize));
        s.pages(1, made.run(pull.cursor, runs[step % runs.len()]));
        let (mut bytes, mut count) = (0, 0);
        while let Some(text) = s.take_push() {
            waited = false;
            if !text.starts_with('{') {
                bytes += text.len();
                count += 1;
            }
            got.push(text);
            if acks[got.len() % acks.len()] {
                ok(ack(&mut s, 1, got.len() as u64, None));
            }
        }
        assert!(bytes <= 1024 && count <= run_pushes, "{bytes} in {count}");
    }
    unreachable!()
}

proptest::proptest! {
    /// For any lengths of the host's runs, the pushes are those of one at a
    /// time, whatever the window and the acknowledgements cut out of them.
    #[test]
    fn a_run_of_any_length_sends_what_one_at_a_time_sends(
        pushes in proptest::collection::vec(
            (proptest::prop_oneof![8usize..100, 8usize..1000], proptest::bool::ANY),
            0..40,
        ),
        reset in proptest::bool::ANY,
        window in 1024u32..=2048,
        run_pushes in 1u32..8,
        runs in proptest::collection::vec(1usize..12, 1..8),
        acks in proptest::collection::vec(proptest::bool::weighted(0.3), 1..8),
    ) {
        let made = Made { pushes, reset };
        let one = delivered(&made, window, 1, &[1], &acks);
        proptest::prop_assert_eq!(one.len(), made.pushes.len() + usize::from(made.reset));
        let run = delivered(&made, window, run_pushes, &runs, &acks);
        proptest::prop_assert_eq!(one, run);
    }
}

#[test]
fn a_run_is_taken_as_far_as_its_bounds_and_the_credit_go() {
    let hundreds = Made {
        pushes: vec![(100, false); 10],
        reset: false,
    };
    // The count.
    let mut s = runs_of(4, 2048);
    let first = pulled(&mut s);
    assert_eq!((first.pushes, first.bytes), (4, 1024));
    s.pages(1, hundreds.run(first.cursor, 10));
    for _ in 0..4 {
        sent(&mut s);
    }
    assert!(s.take_push().is_none());
    let next = pulled(&mut s);
    assert_eq!((next.cursor, next.message), (live(4), 5));
    // One message in all.
    let large = Made {
        pushes: vec![(400, false); 10],
        reset: false,
    };
    let mut s = runs_of(64, 2048);
    let first = pulled(&mut s);
    s.pages(1, large.run(first.cursor, 10));
    assert_eq!((sent(&mut s), sent(&mut s)), (400, 400));
    assert!(s.take_push().is_none());
    assert_eq!(pulled(&mut s).cursor, live(2));
    // The credit: the third does not fit what is left, and is asked for again
    // once it does.
    let mut s = runs_of(64, 1024);
    let first = pulled(&mut s);
    assert_eq!(first.bytes, 1024);
    s.pages(1, large.run(first.cursor, 10));
    assert_eq!((sent(&mut s), sent(&mut s)), (400, 400));
    assert!(pulls(&mut s).is_empty());
    ok(ack(&mut s, 1, 1, None));
    let next = pulled(&mut s);
    assert_eq!((next.cursor, next.message, next.bytes), (live(2), 3, 624));
}

#[test]
fn a_close_or_a_halt_inside_a_run() {
    let made = Made {
        pushes: vec![(100, false); 3],
        reset: false,
    };
    // Closed while two pushes wait: they are not sent, and until then they
    // cannot be acknowledged.
    let mut s = runs_of(64, 2048);
    let pull = pulled(&mut s);
    s.pages(1, made.run(pull.cursor, 10));
    sent(&mut s);
    let detail = error(ack(&mut s, 1, 2, None), "InvalidAck");
    assert_eq!(detail, json!({"sent":"1"}));
    ok(ack(&mut s, 1, 1, None));
    ok(close(&mut s, 1));
    assert!(s.take_push().is_none());
    assert!(pulls(&mut s).is_empty());
    // Closed while the host builds the run: all of it is dropped.
    let mut s = runs_of(64, 2048);
    let pull = pulled(&mut s);
    ok(close(&mut s, 1));
    s.pages(1, made.run(pull.cursor, 10));
    assert!(s.take_push().is_none());
    // Halted while the host builds the run: what comes is sent, and nothing
    // more is asked for.
    let more = Made {
        pushes: vec![(100, false); 10],
        reset: false,
    };
    let mut s = runs_of(2, 2048);
    let pull = pulled(&mut s);
    s.halt();
    s.pages(1, more.run(pull.cursor, 10));
    sent(&mut s);
    sent(&mut s);
    assert!(s.take_push().is_none());
    assert!(pulls(&mut s).is_empty());
}

/// From a fatal cause on, no message is taken, nothing is asked for and
/// nothing that was queued starts.
#[test]
fn a_failure_stops_every_call_and_every_push() {
    let mut s = streams(4, 8000);
    open(&mut s, 2048);
    pulled(&mut s);
    give(&mut s, 1, 100, snapshot(1), None);
    assert!(pulls(&mut s).is_empty());
    s.fail(ErrorCode::CounterOverflow);
    assert_eq!(s.cause(), Some(ErrorCode::CounterOverflow));
    assert_eq!(s.take_push(), None);
    assert!(!s.can_read());
    assert!(matches!(
        s.receive(0, Input::Text("{}")),
        Err(SessionError::Paused)
    ));
    assert!(s.host_mut().jobs.is_empty() && s.take_close().is_none());
    // A commit wakes a stream that has credit, and asks for nothing now.
    s.tip(9);
    assert!(pulls(&mut s).is_empty());
}
