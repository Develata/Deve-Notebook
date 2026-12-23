//! Hosts killed at named points of a write, and what the client's recovery and
//! an independent read find after them; also after a restored backup.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, descriptor,
    doomed::{Barrier, Doomed, arm},
    faults::{Prepared, op_count, peer, prepare, recorded},
    host::{
        Host, Raw, grant::grant, grant::grant_op, grant::signed, raw_to, result, run, run_within,
    },
    reads::Peer,
    recovery::{Unresolved, recover, recover_stream, relayed, resend, resumed, status},
    streams::{read_text, splice_call},
};
use deve_ledger::store::RequestStatus;
use deve_model::{OpId, Payload, code::Code, request::RequestV1, wire::*};
use std::{fs, path::Path, time::Duration};

#[test]
#[ignore = "the host process of the kill rows"]
fn killed_host_child() {
    common::doomed::child();
}

/// Where the reply to a write is lost.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lost {
    BeforeCommit,
    /// Durable, and no reply byte sent.
    AfterCommit,
    /// The client has had the first bytes of the reply.
    InTheReply,
}

const LOST: [Lost; 3] = [Lost::BeforeCommit, Lost::AfterCommit, Lost::InTheReply];
const PREFIX: usize = 16;

/// Send `call` to a host in its own process and kill the host at `point`.
/// After a partial reply, gives the whole reply the host had written.
async fn lose(f: &Fixture, call: &Call<'_>, point: Lost) -> Option<String> {
    let (barrier, word) = match point {
        Lost::BeforeCommit => (Barrier::BeforeCommit, "commit before BeforeCommit"),
        Lost::AfterCommit => (Barrier::AfterCommit, "commit after Published"),
        Lost::InTheReply => {
            let host = Doomed::start(f, Barrier::Never);
            let (mut raw, relay, _) = relayed(f).await;
            relay.cut(PREFIX);
            raw.call("w", call).await;
            let written = relay.taken();
            drop(host);
            assert_eq!(raw.rest().await.len(), PREFIX);
            return Some(written);
        }
    };
    let host = Doomed::start(f, barrier);
    let mut raw = raw_to(f).await;
    arm(f);
    raw.call("w", call).await;
    assert_eq!(host.said(), word);
    drop(host);
    assert!(raw.rest().await.is_empty(), "no reply byte");
    None
}

/// The receipt in the reply `text` to the write `call`.
fn written(text: &str, call: &Call<'_>) -> Receipt {
    match result(text, "w", call.method()) {
        Reply::Command(answer) | Reply::EntrySubmit(answer) => receipt(answer),
        other => panic!("not the answer to a write: {other:?}"),
    }
}

fn receipt(answer: WriteAnswer) -> Receipt {
    match answer.outcome {
        WriteOutcome::Receipt(receipt) => *receipt,
        other => panic!("expected a receipt, got {other:?}"),
    }
}

async fn ask(raw: &mut Raw, call: &Call<'_>) -> WriteOutcome {
    raw.call("w", call).await;
    match result(&raw.text().await, "w", call.method()) {
        Reply::Command(answer) | Reply::EntrySubmit(answer) => answer.outcome,
        other => panic!("not the answer to a write: {other:?}"),
    }
}

/// A command of two splices on the prepared text, so of more than one op.
fn edit(f: &Fixture, prepared: &Prepared) -> Call<'static> {
    splice_call(
        f,
        200,
        prepared.doc,
        prepared.head,
        &[(0, 0, "new "), (4, 0, "!")],
    )
}

const BASE: &str = "base";
const EDITED: &str = "new base!";

/// What a new host answers about a write before anything is resent. After a
/// kill that host is the first to open the store the killed one left, so the
/// direct reads of the store come after it.
async fn found_by(host: &Host<'_>, write: &Unresolved<'_>) -> StatusOutcome {
    status(&mut host.connected().await.0, write).await
}

async fn text(peer: &mut Peer, prepared: &Prepared) -> String {
    read_text(peer, prepared.doc, At::Tip).await.0.string()
}

fn op_of(frame: &[u8]) -> OpId {
    deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

/// One `entry.submit` of the frames, under the fixture's host key.
fn entry(f: &Fixture, n: u8, frames: &[&[u8]]) -> Call<'static> {
    Call::EntrySubmit(EntrySubmit {
        repo: f.repo,
        creating_key: f.key(),
        request_id: [n; 16],
        digest: RequestV1::signed_entry(f.repo, frames).unwrap().digest(),
        frames: Frames::new(frames.iter().copied()).unwrap(),
    })
}

/// A write of two grants that waits for a third, and the write of that one.
fn waiting_write(f: &Fixture) -> (Call<'static>, Call<'static>) {
    let key = f.key();
    let dependency = grant(f.repo, key, 2, [f.genesis()].into());
    let first = grant(f.repo, key, 3, [op_of(&dependency)].into());
    let second = grant(f.repo, key, 4, [op_of(&first)].into());
    (entry(f, 9, &[&first, &second]), entry(f, 8, &[&dependency]))
}

/// The waiting write, recorded as a claim, with its dependency delivered and no
/// host running.
async fn claimed(f: &Fixture) -> Call<'static> {
    let (claim, dependency) = waiting_write(f);
    let host = f.start();
    let mut raw = host.connected().await.0;
    assert!(matches!(
        ask(&mut raw, &claim).await,
        WriteOutcome::Waiting(_)
    ));
    assert!(matches!(
        ask(&mut raw, &dependency).await,
        WriteOutcome::Receipt(_)
    ));
    claim
}

#[test]
fn ipc_resend() {
    run(async {
        for point in LOST {
            let f = Fixture::initialized();
            let prepared = prepare(&f).await;
            let call = edit(&f, &prepared);
            let before = op_count(&f);
            let original = lose(&f, &call, point).await;
            let durable = point != Lost::BeforeCommit;
            let shown = if durable { EDITED } else { BASE };
            let write = Unresolved::call(f.key(), &call);

            // What a new host shows before any resend: the status, the view
            // and the event stream.
            let host = f.start();
            let first = found_by(&host, &write).await;
            match &first {
                StatusOutcome::Unknown => assert!(!durable),
                StatusOutcome::Receipt(_) => assert!(durable),
                other => panic!("{point:?}: {other:?}"),
            }
            assert_eq!(text(&mut peer(&host).await, &prepared).await, shown);
            assert_eq!(
                resumed(&f, &prepared, usize::from(durable)).await,
                (shown.to_owned(), usize::from(durable))
            );
            drop(host);
            // The closed store says the same.
            assert_eq!(op_count(&f) > before, durable, "{point:?}");
            match recorded(&f, &call) {
                RequestStatus::Unknown => assert!(!durable),
                RequestStatus::Receipt(_) => assert!(durable),
                other => panic!("{point:?}: {other:?}"),
            }

            // The client's recovery, in its four steps.
            let host = f.start();
            let (mut found, stream) = recover_stream(&f, &write, None, &prepared, 1)
                .await
                .unwrap();
            assert_eq!(stream, (EDITED.to_owned(), 1));
            assert_eq!(found.step.answer.is_none(), durable, "{point:?}");
            let settled = found.receipt().clone();
            if let StatusOutcome::Receipt(first) = first {
                assert_eq!(*first, settled);
            }
            assert_eq!(settled.state, ReceiptState::Committed);
            assert!(settled.op_count > 1, "a command of several ops");
            assert_eq!(receipt(resend(&mut found.raw, &write).await), settled);
            if let Some(original) = original {
                assert_eq!(written(&original, &call), settled);
            }
            assert_eq!(text(&mut peer(&host).await, &prepared).await, EDITED);
            drop((found, host));
            assert_eq!(op_count(&f), before + settled.op_count as usize);
        }
    });
}

#[test]
fn ipc_waiting_resend() {
    run(async {
        for point in LOST {
            let f = Fixture::initialized();
            let claim = claimed(&f).await;
            let before = op_count(&f);
            assert_eq!(recorded(&f, &claim), RequestStatus::Waiting);

            let original = lose(&f, &claim, point).await;
            let durable = point != Lost::BeforeCommit;
            let write = Unresolved::call(f.key(), &claim);
            let host = f.start();
            let first = found_by(&host, &write).await;
            match &first {
                StatusOutcome::Waiting => assert!(!durable),
                StatusOutcome::Receipt(_) => assert!(durable),
                other => panic!("{point:?}: {other:?}"),
            }
            drop(host);
            assert_eq!(op_count(&f), before + if durable { 2 } else { 0 });
            match recorded(&f, &claim) {
                RequestStatus::Waiting => assert!(!durable),
                RequestStatus::Receipt(_) => assert!(durable),
                other => panic!("{point:?}: {other:?}"),
            }

            let host = f.start();
            let mut found = recover(&f, &write, None).await.unwrap();
            // A claim alone holds no receipt: it is judged afresh.
            assert_eq!(found.step.status.as_ref(), Some(&first));
            assert_eq!(found.step.answer.is_none(), durable, "{point:?}");
            let settled = found.receipt().clone();
            assert_eq!(settled.state, ReceiptState::Committed);
            assert_eq!(settled.op_count, 2);
            assert!(settled.ops.iter().all(|entry| entry.new));
            if let StatusOutcome::Receipt(first) = first {
                assert_eq!(*first, settled);
            }
            assert_eq!(receipt(resend(&mut found.raw, &write).await), settled);
            if let Some(original) = original {
                assert_eq!(written(&original, &claim), settled);
            }
            drop((found, host));
            assert_eq!(op_count(&f), before + 2);
        }
    });
}

/// The two requests whose commit call the host is killed inside of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Swept {
    /// A new command: before its commit there is nothing of it.
    Command,
    /// A waiting entry whose dependency has come: before its commit, the claim.
    Claim,
}

/// Kill a host at each barrier of one commit call in turn, from its start to its
/// return, and see the old state or the whole transaction each time.
async fn sweep(swept: Swept) {
    let (mut old, mut new) = (0, 0);
    for step in 0.. {
        assert!(step < 200, "the commit call has an end");
        let f = Fixture::initialized();
        let (call, prepared) = match swept {
            Swept::Command => {
                let prepared = prepare(&f).await;
                (edit(&f, &prepared), Some(prepared))
            }
            Swept::Claim => (claimed(&f).await, None),
        };
        let before = op_count(&f);
        let host = Doomed::start(&f, Barrier::Inside(step));
        let mut raw = raw_to(&f).await;
        arm(&f);
        raw.call("w", &call).await;
        let said = host.said();
        drop(host);
        assert!(raw.rest().await.is_empty(), "no reply byte");
        if step == 0 {
            assert_eq!(said, "commit before BeforeCommit");
        }

        // The whole transaction or none of it, first as a new host shows it:
        // the request's status and, for the command, the view and the events.
        let write = Unresolved::call(f.key(), &call);
        let host = f.start();
        let whole = match found_by(&host, &write).await {
            StatusOutcome::Unknown if swept == Swept::Command => false,
            StatusOutcome::Waiting if swept == Swept::Claim => false,
            StatusOutcome::Receipt(_) => true,
            other => panic!("{swept:?} {said}: {other:?}"),
        };
        if let Some(prepared) = &prepared {
            let shown = if whole { EDITED } else { BASE };
            let read = text(&mut peer(&host).await, prepared).await;
            assert_eq!(read, shown, "{said}");
            let stream = resumed(&f, prepared, usize::from(whole)).await;
            assert_eq!(stream, (shown.to_owned(), usize::from(whole)), "{said}");
        }
        drop(host);
        // Then the closed store: the ops and the record agree.
        let added = op_count(&f) - before;
        assert_eq!(added > 0, whole, "{swept:?} {said}");
        assert_eq!(
            matches!(recorded(&f, &call), RequestStatus::Receipt(_)),
            whole,
            "{swept:?} {said}"
        );
        let host = f.start();

        // And the resend settles to one effect.
        let found = recover(&f, &write, None).await.unwrap();
        let count = found.receipt().op_count as usize;
        assert!(count > 1);
        if whole {
            assert_eq!(added, count, "{swept:?} {said}");
            new += 1;
        } else {
            old += 1;
        }
        drop((found, host));
        assert_eq!(op_count(&f), before + count);
        if said == "commit after Published" {
            assert!(whole);
            break;
        }
    }
    assert!(old > 0 && new > 1, "{swept:?}: old {old}, new {new}");
    eprintln!("{swept:?}: killed inside the commit call, {old} times old, {new} times new");
}

#[test]
fn ipc_commit_atomicity() {
    // A host process for every barrier of two commits.
    run_within(Duration::from_secs(300), async {
        sweep(Swept::Command).await;
        sweep(Swept::Claim).await;
    });
}

#[test]
fn ipc_rejected_resend() {
    run(async {
        for point in [Lost::AfterCommit, Lost::InTheReply] {
            let f = Fixture::initialized();
            let good = grant(f.repo, f.key(), 3, [f.genesis()].into());
            let mut bad = grant_op(f.repo, f.key(), 4, [f.genesis()].into());
            let Payload::Grant(g) = &mut bad.payload else {
                unreachable!()
            };
            g.grantee = descriptor().root_key;
            let call = entry(&f, 9, &[&good, &signed(&bad)]);
            let before = op_count(&f);
            let original = lose(&f, &call, point).await;
            let write = Unresolved::call(f.key(), &call);
            let host = f.start();
            assert!(matches!(
                found_by(&host, &write).await,
                StatusOutcome::Receipt(_)
            ));
            drop(host);
            assert_eq!(op_count(&f), before, "a rejected request admits nothing");
            assert!(matches!(recorded(&f, &call), RequestStatus::Receipt(_)));

            let host = f.start();
            let mut found = recover(&f, &write, None).await.unwrap();
            assert!(found.step.answer.is_none());
            let rejected = found.receipt().clone();
            assert!(matches!(
                rejected.state,
                ReceiptState::Rejected(Rejection {
                    code: Code::MalformedGrantee,
                    failing: Some(FailingOp { index: 1, .. }),
                })
            ));
            assert_eq!(receipt(resend(&mut found.raw, &write).await), rejected);
            if let Some(original) = original {
                assert_eq!(written(&original, &call), rejected);
            }
            // An op of the rejected request is still out: it does not wait, and
            // it was never admitted although nothing was wrong with it.
            let dependent = entry(&f, 10, &[&grant(f.repo, f.key(), 5, [op_of(&good)].into())]);
            let outcome = ask(&mut found.raw, &dependent).await;
            let WriteOutcome::Receipt(judged) = outcome else {
                panic!("{outcome:?}")
            };
            assert!(
                matches!(
                    judged.state,
                    ReceiptState::Rejected(Rejection {
                        code: Code::DependsOnRejectedRequest,
                        ..
                    })
                ),
                "{:?}",
                judged.state
            );
            drop((found, host));
            assert_eq!(op_count(&f), before);
        }
    });
}

/// A copy of a store no host holds.
fn copy_store(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    fs::set_permissions(to, fs::metadata(from).unwrap().permissions()).unwrap();
}

#[test]
fn ipc_restore_request_status() {
    run(async {
        let f = Fixture::initialized();
        let prepared = prepare(&f).await;
        let (claim, dependency) = waiting_write(&f);
        let terminal = entry(&f, 7, &[&grant(f.repo, f.key(), 7, [f.genesis()].into())]);
        let fresh = edit(&f, &prepared);
        let claim_write = Unresolved::call(f.key(), &claim);
        let terminal_write = Unresolved::call(f.key(), &terminal);
        let fresh_write = Unresolved::call(f.key(), &fresh);

        let host = f.start();
        let mut raw = host.connected().await.0;
        assert!(matches!(
            ask(&mut raw, &claim).await,
            WriteOutcome::Waiting(_)
        ));
        let WriteOutcome::Receipt(recorded_receipt) = ask(&mut raw, &terminal).await else {
            panic!("the terminal write settles")
        };
        drop((raw, host));
        let backup = f.base.path().join("backup");
        copy_store(&f.store, &backup);
        let before = op_count(&f);

        // After the backup: the new command, the dependency and the claim settle.
        let host = f.start();
        let mut raw = host.connected().await.0;
        for call in [&fresh, &dependency, &claim] {
            assert!(matches!(
                ask(&mut raw, call).await,
                WriteOutcome::Receipt(_)
            ));
        }
        drop((raw, host));

        // Restore: move the store aside and put the copy at its path.
        fs::rename(&f.store, f.base.path().join("replaced")).unwrap();
        fs::rename(&backup, &f.store).unwrap();
        assert_eq!(op_count(&f), before);
        let host = f.start();

        // Unknown: no record, so the resend settles it, once.
        let mut found = recover(&f, &fresh_write, None).await.unwrap();
        assert_eq!(found.step.status, Some(StatusOutcome::Unknown));
        let settled = found.receipt().clone();
        assert_eq!(settled.state, ReceiptState::Committed);
        assert_eq!(receipt(resend(&mut found.raw, &fresh_write).await), settled);
        drop(found);
        // Terminal: the backup's receipt.
        let mut found = recover(&f, &terminal_write, None).await.unwrap();
        assert_eq!(*found.receipt(), *recorded_receipt);
        assert!(found.step.answer.is_none());
        assert_eq!(
            receipt(resend(&mut found.raw, &terminal_write).await),
            *recorded_receipt
        );
        drop(found);
        // Waiting: the claim alone, its dependency gone with what came later.
        let found = recover(&f, &claim_write, None).await.unwrap();
        assert_eq!(found.step.status, Some(StatusOutcome::Waiting));
        assert!(matches!(
            found.step.answer.unwrap().outcome,
            WriteOutcome::Waiting(_)
        ));
        let mut raw = raw_to(&f).await;
        assert!(matches!(
            ask(&mut raw, &dependency).await,
            WriteOutcome::Receipt(_)
        ));
        let found = recover(&f, &claim_write, None).await.unwrap();
        assert_eq!(found.step.status, Some(StatusOutcome::Waiting));
        assert_eq!(found.receipt().op_count, 2);
        drop((raw, found));

        assert_eq!(text(&mut peer(&host).await, &prepared).await, EDITED);
        assert_eq!(resumed(&f, &prepared, 1).await.0, EDITED);
        drop(host);
        assert_eq!(op_count(&f), before + settled.op_count as usize + 1 + 2);
    });
}
