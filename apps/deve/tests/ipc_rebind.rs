//! Recovery of a write made under a key other than the host's: the client binds
//! that key on each new connection before it asks anything about the write.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    faults::op_count,
    host::{Host, Raw, grant::grant, result, run},
    recovery::{
        Stopped, Unresolved, large_rejection, other_key, rebound, recover, relayed, resend, settle,
        signing,
    },
    streams::Watch,
    upload::Wire,
};
use deve_app::{device::DeviceKey, host::Point};
use deve_model::{
    OpId, SignerKey,
    json::{self, Incoming},
    request::RequestV1,
    session::proof_message,
    wire::*,
};
use std::sync::Arc;

fn op_of(frame: &[u8]) -> OpId {
    deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

fn entry(f: &Fixture, creating_key: SignerKey, n: u8, frames: &[&[u8]]) -> Call<'static> {
    Call::EntrySubmit(EntrySubmit {
        repo: f.repo,
        creating_key,
        request_id: [n; 16],
        digest: RequestV1::signed_entry(f.repo, frames).unwrap().digest(),
        frames: Frames::new(frames.iter().copied()).unwrap(),
    })
}

fn receipt(answer: WriteAnswer) -> Receipt {
    match answer.outcome {
        WriteOutcome::Receipt(receipt) => *receipt,
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// The host key's own write under request `n`: the record that must never be
/// taken for the other key's.
async fn own_record(f: &Fixture, host: &Host<'_>, n: u8) -> (OpId, Call<'static>) {
    let frame = grant(f.repo, f.key(), 60, [f.genesis()].into());
    let call = entry(f, f.key(), n, &[&frame]);
    let mut raw = host.connected().await.0;
    raw.call("w", &call).await;
    let text = raw.text().await;
    let Reply::EntrySubmit(answer) = result(&text, "w", Method::EntrySubmit) else {
        unreachable!()
    };
    assert_eq!(receipt(answer).state, ReceiptState::Committed);
    (op_of(&frame), call)
}

/// A connection bound to `device`'s key.
async fn bound(f: &Fixture, device: &DeviceKey, key: SignerKey) -> Raw {
    rebound(f, key, Some(&signing(device))).await.unwrap()
}

/// The error an unbound connection gets for `call`, which is looked up under
/// the host's key.
async fn unbound(host: &Host<'_>, call: &Call<'_>) -> String {
    let mut raw = host.connected().await.0;
    raw.call("u", call).await;
    let text = raw.text().await;
    match json::incoming(&text).unwrap() {
        Incoming::Error(_, error) => format!("{error:?}"),
        _ => text,
    }
}

#[test]
fn ipc_rebind_recovery() {
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let hooks = Arc::new(watch.clone());
        let host = f.start_with(|_, env| env.hooks = hooks);
        let (device, key) = other_key(&f);
        let (own_op, _) = own_record(&f, &host, 7).await;

        let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
        assert_ne!(op_of(&frame), own_op);
        let call = entry(&f, key, 7, &[&frame]);
        let write = Unresolved::call(key, &call);
        // The reply to the write under the other key is lost: none of it
        // reaches the client, which drops the connection.
        let (mut raw, relay, hello) = relayed(&f).await;
        let message = proof_message(hello.repo, &hello.challenge.0, key);
        let proof = SessionBind {
            key,
            signature: signing(&device)(&message),
        };
        raw.call("bind", &Call::SessionBind(proof)).await;
        result(&raw.text().await, "bind", Method::SessionBind);
        relay.cut(0);
        raw.call("w", &call).await;
        let written = relay.taken();
        drop(raw);
        let Reply::EntrySubmit(answer) = result(&written, "w", Method::EntrySubmit) else {
            unreachable!()
        };
        let original = receipt(answer);

        // Without the key, or with a proof the host refuses, the client stops
        // and nothing is asked about the write, under any key: each attempt
        // gives the host the one job of its `hello`.
        let asked = watch.count(Point::Queued);
        assert_eq!(recover(&f, &write, None).await.err(), Some(Stopped::NoKey));
        assert_eq!(watch.count(Point::Queued), asked + 1);
        let wrong = DeviceKey::open(&f.device).unwrap();
        let refused = recover(&f, &write, Some(&signing(&wrong))).await.err();
        assert!(
            matches!(refused, Some(Stopped::BindRefused(_))),
            "{refused:?}"
        );
        assert_eq!(watch.count(Point::Queued), asked + 2);

        // Under the host's key this ID is another request.
        let status = Call::RequestStatus(RequestStatus {
            request_id: write.id,
            digest: write.digest,
        });
        let text = unbound(&host, &status).await;
        let Reply::RequestStatus(found) = result(&text, "u", Method::RequestStatus) else {
            unreachable!()
        };
        assert_eq!(found.outcome, StatusOutcome::RequestConflict);

        let mut found = recover(&f, &write, Some(&signing(&device))).await.unwrap();
        assert!(found.step.answer.is_none(), "the write was durable");
        assert_eq!(*found.receipt(), original);
        assert_eq!(receipt(resend(&mut found.raw, &write).await), original);
        drop((found, host));
        // Genesis, the host key's own grant and the one of this write.
        assert_eq!(op_count(&f), 3);
    });
}

const OCCURRENCES: usize = 1025;

#[test]
fn ipc_rebind_detail() {
    run(async {
        let f = Fixture::initialized();
        let (device, key) = other_key(&f);
        let long = large_rejection(&f, key);
        let host = f.start();
        let (own_op, _) = own_record(&f, &host, 8).await;

        let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
        let op = op_of(&frame);
        let copies = vec![frame.as_slice(); OCCURRENCES];
        let request = RequestV1::signed_entry(f.repo, &copies).unwrap();
        let wire = Wire::new(key, [8; 16], &request);
        let mut raw = bound(&f, &device, key).await;
        let width = host.limits.wire.part_bytes as usize;
        let inline = receipt(raw.upload(&wire, width).await);
        assert_eq!(inline.op_count, OCCURRENCES as u64);
        assert_eq!(inline.ops.len(), 1024);
        // Disconnect after the inline page, with no write in flight.
        drop(raw);

        let write = Unresolved::upload(&wire, width);
        let found = recover(&f, &write, Some(&signing(&device))).await.unwrap();
        assert!(found.step.answer.is_none());
        assert_eq!(*found.receipt(), inline);
        let ops = found.step.settled.unwrap().ops;
        assert_eq!(ops.len(), OCCURRENCES);
        assert_eq!(ops[0], OpEntry { op, new: true });
        let repeat = OpEntry { op, new: false };
        assert!(ops[1..].iter().all(|entry| *entry == repeat));
        assert_ne!(op, own_op);

        // The host key's record under the same ID is another request, on every
        // method that names it.
        let detail = Call::RequestDetail(RequestDetail {
            request_id: wire.id,
            digest: wire.digest,
            fingerprint: inline.fingerprint,
            section: 1,
            page: 1,
        });
        assert!(unbound(&host, &detail).await.starts_with("RequestConflict"));

        // A receipt whose detail has pages of its own, under the other key.
        drop(found.raw);
        let (long_key, long_digest, detail_bytes) = long;
        let long_write = Unresolved {
            creating_key: long_key.creating_key,
            id: long_key.request_id,
            digest: long_digest,
            bytes: write.bytes,
        };
        let long = recover(&f, &long_write, Some(&signing(&device)))
            .await
            .unwrap();
        assert!(long.step.answer.is_none());
        assert!(long.receipt().detail.is_none());
        assert_eq!(long.step.settled.unwrap().detail, detail_bytes);
        drop(long.raw);

        // A receipt that no longer has the fingerprint the pages were asked
        // under: its pages are discarded and the status is asked again.
        let mut raw = bound(&f, &device, key).await;
        let mut stale = inline.clone();
        stale.fingerprint[0] ^= 1;
        let again = settle(&mut raw, &write, Some(stale)).await;
        assert!(matches!(again.status, Some(StatusOutcome::Receipt(_))));
        assert!(again.answer.is_none());
        let again = again.settled.unwrap();
        assert_eq!(again.receipt, inline);
        assert_eq!(again.ops, ops);
        drop((raw, host));
    });
}

#[test]
fn ipc_rebind_missing() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (device, key) = other_key(&f);
        own_record(&f, &host, 9).await;

        // 1,025 grants in a chain over 1,026 ops the host has not had, which
        // fills two pages of missing dependencies.
        let ids: Vec<_> = (1..=1026).map(OpId::from_u64).collect();
        let frames: Vec<_> = ids
            .windows(2)
            .rev()
            .map(|pair| grant(f.repo, f.key(), 2, pair.iter().copied().collect()))
            .collect();
        let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
        let wire = Wire::new(
            key,
            [9; 16],
            &RequestV1::signed_entry(f.repo, &frames).unwrap(),
        );
        let width = host.limits.wire.part_bytes as usize;
        let mut raw = bound(&f, &device, key).await;
        let WriteOutcome::Waiting(first) = raw.upload(&wire, width).await.outcome else {
            panic!("the write waits")
        };
        assert_eq!(first.count as usize, ids.len());
        assert_eq!(
            missing(&mut raw, &wire, first.judgment, 0).await,
            Ok(ids[..1024].to_vec())
        );
        // Disconnect between the pages, with no write in flight.
        drop(raw);

        // Bound again, the old judgment goes on while the host lives.
        let mut raw = bound(&f, &device, key).await;
        assert_eq!(
            missing(&mut raw, &wire, first.judgment, 1).await,
            Ok(ids[1024..].to_vec())
        );
        drop(raw);
        let old = Call::RequestMissing(RequestMissing {
            request_id: wire.id,
            digest: wire.digest,
            judgment: first.judgment,
            page: 1,
        });
        // The judgment is held for the other key: under the host's there is none.
        let under_host = unbound(&host, &old).await;
        assert!(
            under_host.starts_with("PageCursorInvalidWaitingExpired"),
            "{under_host}"
        );

        // The recovery resends a waiting write and pages the fresh judgment.
        let write = Unresolved::upload(&wire, width);
        let found = recover(&f, &write, Some(&signing(&device))).await.unwrap();
        assert_eq!(found.step.status, Some(StatusOutcome::Waiting));
        let WriteOutcome::Waiting(fresh) = found.step.answer.unwrap().outcome else {
            panic!("the write still waits")
        };
        assert_ne!(fresh.judgment, first.judgment);
        assert_eq!(fresh.count as usize, ids.len());
        let mut raw = found.raw;
        for (page, expected) in ids.chunks(1024).enumerate() {
            assert_eq!(
                missing(&mut raw, &wire, fresh.judgment, page as u32).await,
                Ok(expected.to_vec())
            );
        }
        assert_eq!(
            missing(&mut raw, &wire, first.judgment, 0).await,
            Err("PageCursorInvalidWaitingExpired(Empty)".to_owned())
        );
        drop((raw, host));
        // Nothing of the waiting write was admitted.
        assert_eq!(op_count(&f), 2);
    });
}

async fn missing(
    raw: &mut Raw,
    wire: &Wire,
    judgment: Judgment,
    page: u32,
) -> Result<Vec<OpId>, String> {
    let call = Call::RequestMissing(RequestMissing {
        request_id: wire.id,
        digest: wire.digest,
        judgment,
        page,
    });
    raw.call("m", &call).await;
    let text = raw.text().await;
    match json::incoming(&text).unwrap() {
        Incoming::Error(_, error) => Err(format!("{error:?}")),
        _ => {
            let Reply::RequestMissing(found) = result(&text, "m", Method::RequestMissing) else {
                unreachable!()
            };
            Ok(found.missing)
        }
    }
}
