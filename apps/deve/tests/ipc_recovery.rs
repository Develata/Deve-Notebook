//! Receipt and missing pages, and recovery of an open write on the Unix host.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    host::{Host, Raw, grant::grant, lookup, run, status, untouched},
    upload::Wire,
};
use deve_ledger::{
    State,
    store::codec::{
        self, Detail, Form, Outcome, Position, RequestKey, RequestRecord, TreePositions,
    },
};
use deve_model::{NodeId, OpId, code::Code, request::RequestV1, wire::*};
use deve_protocol::client::{Client, Response};
use std::fs;
use tokio::net::UnixStream;

fn op_id(frame: &[u8]) -> OpId {
    deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body)
}

fn signed_entry(f: &Fixture, frames: &[&[u8]]) -> Wire {
    Wire::new(
        f.key(),
        [2; 16],
        &RequestV1::signed_entry(f.repo, frames).unwrap(),
    )
}

fn committed(wire: &Wire, answer: WriteAnswer) -> Box<Receipt> {
    let WriteOutcome::Receipt(r) = answer.outcome else {
        panic!("expected a receipt, got {:?}", answer.outcome)
    };
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(r.creating_key, wire.key);
    assert_eq!(r.request_id, wire.id);
    assert_eq!(r.digest, wire.digest);
    r
}

// Signed-entry rejections have no detail. Seed a rejected command through
// the ledger's record writer, as in large_rejected_detail_is_paged_from_zero.
fn large_rejection(f: &Fixture) -> (RequestKey, Digest, Vec<u8>) {
    let key = RequestKey {
        creating_key: f.key(),
        request_id: [3; 16],
    };
    let detail = Detail::TreePositions(
        (1..=300)
            .map(|i| TreePositions {
                node: NodeId::from_u64(i),
                base: None,
                current: Some(Position {
                    parent: NodeId::ROOT,
                    name: "a".repeat(250),
                }),
            })
            .collect(),
    );
    let (_, bytes) = codec::encode_detail(&detail).unwrap();
    assert!(bytes.len() > 65_536);
    let record = RequestRecord {
        form: Form::Command,
        digest: [3; 32],
        outcome: Outcome::Rejected {
            code: "NameExists".into(),
            failing: None,
            detail,
        },
        received: None,
    };
    let mut store = f.open();
    store.write_test_record(key, &record).unwrap();
    store.close().unwrap();
    (key, record.digest, bytes)
}

fn cursor(r: &Receipt, section: u8, page: u64) -> RequestDetail {
    RequestDetail {
        request_id: r.request_id,
        digest: r.digest,
        fingerprint: r.fingerprint,
        section,
        page,
    }
}

async fn detail(peer: &mut Client<UnixStream>, d: RequestDetail) -> Result<DetailPage, Error<'_>> {
    match peer.call(&Call::RequestDetail(d)).await.unwrap() {
        Response::Result(Reply::RequestDetail(r)) => Ok(r.content),
        Response::Error(e) => Err(e),
        other => panic!("expected request.detail, got {other:?}"),
    }
}

fn no_such_page() -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: "page".into(),
        rule: ParamRule::NoSuchPage,
    })
}

const COPIES: usize = 45_000;

async fn check_pages(host: &Host<'_>, ops: &Receipt, op: OpId, rejected: &Receipt, bytes: &[u8]) {
    let (mut peer, _) = host.client().await;
    // Keep the original fingerprints for every continuation, even after restore.
    for (r, section) in [(ops, 1), (rejected, 2)] {
        let StatusOutcome::Receipt(found) = lookup(&mut peer, r.request_id, r.digest).await else {
            panic!("missing receipt")
        };
        assert_eq!(&*found, r);
        let mut stale = cursor(r, section, 1);
        stale.fingerprint[0] ^= 1;
        assert!(
            matches!(
                detail(&mut peer, stale).await,
                Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
            ),
            "section {section} accepted a stale fingerprint"
        );
    }

    assert_eq!(ops.op_count, COPIES as u64);
    assert_eq!(ops.ops.len(), 1024);
    assert_eq!(ops.ops[0], OpEntry { op, new: true });
    let repeat = OpEntry { op, new: false };
    assert!(ops.ops[1..].iter().all(|entry| entry == &repeat));
    // Page zero is inline only. The other 43 pages end with 968 copies.
    assert_eq!(
        detail(&mut peer, cursor(ops, 1, 0)).await,
        Err(no_such_page())
    );
    let mut count = ops.ops.len();
    for page in 1..44 {
        let content = detail(&mut peer, cursor(ops, 1, page)).await.unwrap();
        let DetailPage::Ops(entries) = content else {
            panic!("expected ops")
        };
        assert_eq!(entries.len(), (COPIES - count).min(1024), "page {page}");
        assert!(entries.iter().all(|entry| entry == &repeat), "page {page}");
        count += entries.len();
    }
    assert_eq!(count, COPIES);
    assert_eq!(
        detail(&mut peer, cursor(ops, 1, 44)).await,
        Err(no_such_page())
    );

    assert_eq!(rejected.detail_bytes, bytes.len() as u64);
    assert!(rejected.detail.is_none());
    for (page, expected) in bytes.chunks(65_536).enumerate() {
        let content = detail(&mut peer, cursor(rejected, 2, page as u64))
            .await
            .unwrap();
        let DetailPage::Detail(Bytes(actual)) = content else {
            panic!("expected detail")
        };
        assert_eq!(actual, expected, "detail page {page}");
    }
    let end = bytes.len().div_ceil(65_536) as u64;
    assert_eq!(
        detail(&mut peer, cursor(rejected, 2, end)).await,
        Err(no_such_page())
    );
}

/// Both receipts page identically after a matching restore and lose their cursors after rollback;
/// a re-judged entry keeps its fingerprint with the same content and changes it with other content.
#[test]
fn ipc_receipt_pages() {
    run(async {
        let f = Fixture::initialized();
        let ledger = f.store.join("ledger.redb");
        let before = f.base.path().join("before");
        let after = f.base.path().join("after");
        fs::copy(&ledger, &before).unwrap();

        let (key, digest, bytes) = large_rejection(&f);
        let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
        let op = op_id(&frame);
        let wire = signed_entry(&f, &vec![frame.as_slice(); COPIES]);
        let host = f.start();
        let (mut raw, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        assert!(wire.parts(width) > 1);
        let ops = committed(&wire, raw.upload(&wire, width).await);
        drop(raw);
        let StatusOutcome::Receipt(rejected) = status(&host, key.request_id, digest).await else {
            panic!("expected rejected receipt")
        };
        assert_eq!(
            rejected.state,
            ReceiptState::Rejected(Rejection {
                code: Code::NameExists,
                failing: None,
            })
        );
        check_pages(&host, &ops, op, &rejected, &bytes).await;
        drop(host);

        // Copy only closed stores. Replace the live file with the earlier
        // image first so the matching restore really has to recover both rows.
        fs::copy(&ledger, &after).unwrap();
        fs::copy(&before, &ledger).unwrap();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        for d in [cursor(&ops, 1, 1), cursor(&rejected, 2, 1)] {
            assert_eq!(
                detail(&mut peer, d).await,
                Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
            );
        }
        drop(peer);
        drop(host);

        fs::copy(&after, &ledger).unwrap();
        let host = f.start();
        check_pages(&host, &ops, op, &rejected, &bytes).await;
        drop(host);

        // A restore to the earlier image, then a resend that judges the entry
        // again (S2 section 1.5). The same content gives the same fingerprint.
        fs::copy(&before, &ledger).unwrap();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        assert_eq!(committed(&wire, raw.upload(&wire, width).await), ops);
        drop(raw);
        let (mut peer, _) = host.client().await;
        for page in [1, 43] {
            let content = detail(&mut peer, cursor(&ops, 1, page)).await;
            assert!(matches!(content, Ok(DetailPage::Ops(_))), "page {page}");
        }
        drop(peer);
        drop(host);

        // Other content: the grant is admitted first by another request, so
        // every occurrence of the resend is a duplicate and the fingerprint
        // moves. The old cursors never join the new receipt.
        fs::copy(&before, &ledger).unwrap();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let other = Wire::new(
            f.key(),
            [4; 16],
            &RequestV1::signed_entry(f.repo, &[frame.as_slice()]).unwrap(),
        );
        committed(&other, raw.upload(&other, width).await);
        let changed = committed(&wire, raw.upload(&wire, width).await);
        drop(raw);
        assert_ne!(changed.fingerprint, ops.fingerprint);
        assert!(changed.ops.iter().all(|entry| !entry.new));
        let (mut peer, _) = host.client().await;
        for page in [1, 43] {
            assert_eq!(
                detail(&mut peer, cursor(&ops, 1, page)).await,
                Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
            );
            let content = detail(&mut peer, cursor(&changed, 1, page)).await;
            assert!(matches!(content, Ok(DetailPage::Ops(_))), "page {page}");
        }
    });
}

/// One judgment lists the exact sorted union of overlapping missing parents across the page boundary.
#[test]
fn ipc_missing_pages() {
    run(async {
        let f = Fixture::initialized();
        let key = f.key();
        let ids: Vec<_> = (1..=1026).map(OpId::from_u64).collect();
        // Reverse the grants and share a parent between neighbours so neither
        // input order nor concatenating individual frontiers gives the answer.
        let frames: Vec<_> = ids
            .windows(2)
            .rev()
            .map(|pair| grant(f.repo, key, 2, pair.iter().copied().collect()))
            .collect();
        let wire = signed_entry(&f, &frames.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let host = f.start();
        let (mut raw, hello) = host.connected().await;
        let answer = raw.upload(&wire, hello.limits.part_bytes as usize).await;
        let WriteOutcome::Waiting(w) = answer.outcome else {
            panic!("expected waiting, got {answer:?}")
        };
        assert_eq!(w.count as usize, ids.len());
        drop(raw);

        let (mut peer, _) = host.client().await;
        assert_eq!(
            lookup(&mut peer, wire.id, wire.digest).await,
            StatusOutcome::Waiting
        );
        let missing = |page| {
            Call::RequestMissing(RequestMissing {
                request_id: wire.id,
                digest: wire.digest,
                judgment: w.judgment,
                page,
            })
        };
        for (page, expected) in ids.chunks(1024).enumerate() {
            let response = peer.call(&missing(page as u32)).await.unwrap();
            let Response::Result(Reply::RequestMissing(p)) = response else {
                panic!("expected missing page {page}, got {response:?}")
            };
            assert_eq!(p.missing, expected, "page {page}");
        }
        let Response::Error(e) = peer.call(&missing(2)).await.unwrap() else {
            panic!("unexpected third page")
        };
        assert_eq!(e, no_such_page());
    });
}

struct OpenWrite<'a> {
    host: Host<'a>,
    raw: Raw,
    wire: Wire,
    upload: u32,
    op: OpId,
}

impl<'a> OpenWrite<'a> {
    async fn start(f: &'a Fixture) -> Self {
        let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
        let wire = signed_entry(f, &[&frame]);
        // Split one real grant into two parts without padding the request.
        let host = f.start_with(|config, _| {
            let limits = &mut config.limits.wire;
            limits.part_bytes = 256;
            limits.request_bytes = limits.parts * limits.part_bytes;
        });
        let (mut raw, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        assert_eq!(wire.parts(width), 2);
        let begin = raw.begin(&wire, 2).await;
        assert_eq!(begin.received, 0);
        let upload = begin.upload_id;
        assert_eq!(raw.part(&wire, width, upload, 0).await, 1);
        Self {
            host,
            raw,
            wire,
            upload,
            op: op_id(&frame),
        }
    }

    async fn finish(mut self, f: &Fixture) {
        let width = self.host.limits.wire.part_bytes as usize;
        assert_eq!(self.raw.part(&self.wire, width, self.upload, 1).await, 2);
        let receipt = committed(&self.wire, self.raw.finish(&self.wire, self.upload).await);
        assert_eq!(receipt.op_count, 1);
        assert_eq!(
            receipt.ops,
            [OpEntry {
                op: self.op,
                new: true
            }]
        );
        drop(self.raw);
        assert_eq!(
            status(&self.host, self.wire.id, self.wire.digest).await,
            StatusOutcome::Receipt(receipt)
        );
        drop(self.host);
        let store = f.open();
        assert_eq!(store.table_rows("requests").unwrap().len(), 2);
        let ops = store.test_read().unwrap().ops().unwrap();
        assert_eq!(ops.len(), 2);
        assert!(ops.contains(&(f.genesis(), State::Admitted)));
        assert!(ops.contains(&(self.op, State::Admitted)));
        store.close().unwrap();
    }
}

/// Syntax errors and a depth of 128 leave the original upload intact for exactly one commit.
#[test]
fn ipc_parse_recovery() {
    run(async {
        let f = Fixture::initialized();
        let mut write = OpenWrite::start(&f).await;
        // Count the envelope itself and 127 arrays in a syntactically valid value.
        let nested = format!(
            r#"{{"jsonrpc":"2.0","id":"x","method":"repo.status","params":{}0{}}}"#,
            "[".repeat(127),
            "]".repeat(127)
        );
        for text in [r#"{"id":"x","#, &nested] {
            write.raw.send(text).await;
            write.raw.error(None, Error::ParseError(Empty {})).await;
        }
        write.finish(&f).await;
    });
}

/// All eight envelope refusals and an unknown method preserve the negotiated session and its write.
#[test]
fn ipc_envelope_recovery() {
    use InvalidRequestReason::*;
    run(async {
        let f = Fixture::initialized();
        let mut write = OpenWrite::start(&f).await;
        let raw = &mut write.raw;
        let invalid = |reason| Error::InvalidRequest(InvalidRequestDetail { reason });
        raw.frame_prefix(0x82, 2, b"{}").await;
        raw.error(None, invalid(Binary)).await;
        for (text, id, reason) in [
            ("[]", None, Batch),
            ("true", None, NotObject),
            (
                r#"{"jsonrpc":"2.0","id":"x","method":"repo.status","params":{},"params":{}}"#,
                None,
                Duplicate,
            ),
            (
                r#"{"jsonrpc":"2.0","id":"x","method":"repo.status","params":{},"extra":0}"#,
                Some("x"),
                Unknown,
            ),
            (
                r#"{"jsonrpc":"1.0","id":"x","method":"repo.status","params":{}}"#,
                Some("x"),
                Version,
            ),
            (
                r#"{"jsonrpc":"2.0","id":"x","method":1,"params":{}}"#,
                Some("x"),
                Method,
            ),
        ] {
            raw.send(text).await;
            raw.error(id, invalid(reason)).await;
        }
        raw.call("x", &common::host::hello()).await;
        raw.error(Some("x"), invalid(HelloRepeated)).await;
        raw.send(r#"{"jsonrpc":"2.0","id":"x","method":"unknown","params":{}}"#)
            .await;
        raw.error(Some("x"), Error::MethodNotFound(Empty {})).await;
        write.finish(&f).await;
    });
}

/// An oversized header alone forces MessageTooLarge and Close 1009, leaving no claim or effect.
#[test]
fn ipc_header_limit() {
    run(async {
        let f = Fixture::initialized();
        let OpenWrite {
            host,
            mut raw,
            wire,
            ..
        } = OpenWrite::start(&f).await;
        let limit = 2 << 20;
        assert_eq!(host.limits.wire.message_bytes, limit);
        // The zero-length array fixes the sent payload size at compile time.
        // Only reads follow on this socket, which remains writable until Close.
        let payload: &[u8; 0] = &[];
        raw.frame_prefix(0x81, limit as usize + 1, payload).await;
        tokio::time::timeout(
            common::WAIT / 2,
            raw.error(None, Error::MessageTooLarge(ByteLimit { limit })),
        )
        .await
        .expect("expected MessageTooLarge from the header alone");
        raw.close(1009, "MessageTooLarge").await;
        untouched(&f, host, wire.id, wire.digest).await;
    });
}
