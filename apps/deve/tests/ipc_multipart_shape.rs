//! Multipart boundaries, repeats and disposal through the Unix host.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    host::{
        Host, Raw,
        grant::{grant, grant_op, signed},
        result, run, status, untouched,
    },
    upload::{Wire, base64},
};
use deve_ledger::{
    State,
    store::{self, codec},
};
use deve_model::{ActorId, ActorKind, AuthorEntry, OpId, Payload, request::RequestV1, wire::*};

fn entry(f: &Fixture, frame: &[u8], copies: usize) -> (Wire, OpId) {
    let frames = vec![frame; copies];
    let request = RequestV1::signed_entry(f.repo, &frames).unwrap();
    let op = deve_ledger::op_id(deve_ledger::parse_frame(frame).unwrap().body);
    (Wire::new(f.key(), [2; 16], &request), op)
}

async fn refused(raw: &mut Raw, call: &Call<'_>, expected: Error<'_>) {
    raw.call("refuse", call).await;
    raw.error(Some("refuse"), expected).await;
}

async fn refused_begin(extra: u64, expected: Error<'_>) {
    let f = Fixture::initialized();
    let host = f.start();
    let (mut raw, hello) = host.connected().await;
    let limits = hello.limits;
    assert_eq!(limits.request_bytes, 16 << 20);
    assert_eq!(limits.part_bytes, 256 << 10);
    assert_eq!(limits.parts, 64);
    let (wire, _) = entry(&f, &grant(f.repo, f.key(), 2, [f.genesis()].into()), 1);
    let Call::WriteBegin(mut begin) = wire.begin(limits.parts + 1) else {
        unreachable!()
    };
    begin.total_bytes = u64::from(limits.request_bytes) + extra;
    refused(&mut raw, &Call::WriteBegin(begin), expected).await;
    untouched(&f, host, wire.id, wire.digest).await;
}

// The byte limit wins even when the extra byte needs a 65th part.
#[test]
fn ipc_multipart_limit() {
    run(refused_begin(
        1,
        Error::RequestTooLarge(ByteLimit { limit: 16 << 20 }),
    ));
}

// Keep the total legal so that declaring 65 parts fails specifically on part_count.
#[test]
fn ipc_multipart_too_many() {
    run(refused_begin(
        0,
        Error::InvalidParams(InvalidParamsDetail {
            field: "part_count".into(),
            rule: ParamRule::Value,
        }),
    ));
}

// S2 §1.5 counts occurrences in the receipt but only the first stores an op.
async fn one_effect(
    f: &Fixture,
    host: Host<'_>,
    wire: &Wire,
    answer: WriteAnswer,
    op: OpId,
    copies: usize,
) {
    let WriteOutcome::Receipt(r) = answer.outcome else {
        panic!("expected a receipt, got {:?}", answer.outcome)
    };
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(
        (r.creating_key, r.request_id, r.digest),
        (wire.key, wire.id, wire.digest)
    );
    assert_eq!(r.op_count, copies as u64);
    assert_eq!(r.ops.len(), copies);
    for (i, item) in r.ops.iter().enumerate() {
        assert_eq!((item.op, item.new), (op, i == 0), "occurrence {i}");
    }
    assert_eq!(
        status(&host, wire.id, wire.digest).await,
        StatusOutcome::Receipt(r)
    );
    drop(host);

    let store = f.open();
    assert_eq!(store.table_rows("requests").unwrap().len(), 2);
    let key = codec::RequestKey {
        creating_key: wire.key,
        request_id: wire.id,
    };
    let store::RequestStatus::Receipt(saved) = store.request_status(key, wire.digest).unwrap()
    else {
        panic!("no receipt after reopen")
    };
    assert_eq!(saved.state, codec::ReceiptState::Committed);
    assert_eq!(saved.op_count, copies as u64);
    let ops = store.test_read().unwrap().ops().unwrap();
    assert_eq!(ops.len(), 2);
    assert!(ops.contains(&(f.genesis(), State::Admitted)));
    assert!(ops.contains(&(op, State::Admitted)));
    store.close().unwrap();
}

// A full 64-part signed entry settles once, with all occurrences and one new grant.
#[test]
fn ipc_multipart_max_size() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, hello) = host.connected().await;
        let width = hello.limits.part_bytes as usize;
        let limit = hello.limits.request_bytes as usize;

        // The 39-byte entry header leaves exactly 157 × 106861 bytes at 16 MiB.
        // Fill each length-prefixed frame with ordered authors, as in ipc_largest_legal_op.
        const COPIES: usize = 157;
        let mut op = grant_op(f.repo, f.key(), 2, [f.genesis()].into());
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.authors.clear();
        let room = (limit - 39) / COPIES - 4 - signed(&op).len();
        let count = room.div_ceil(37 + deve_ledger::MAX_LABEL_LEN);
        let labels = room - count * 37; // actor, kind and label length
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.authors = (0..count)
            .map(|i| AuthorEntry {
                actor: ActorId::from_u64(i as u64 + 1),
                kind: ActorKind::Person,
                label: "a".repeat(labels / count + usize::from(i < labels % count)),
            })
            .collect();
        let (wire, id) = entry(&f, &signed(&op), COPIES);
        assert_eq!(wire.bytes.len(), 16 << 20);
        assert_eq!(wire.parts(width), 64);
        let answer = raw.upload(&wire, width).await;
        one_effect(&f, host, &wire, answer, id, COPIES).await;
    });
}

// Lower the part and request limits together so a single grant spans two parts.
const WIDTH: usize = 256;
fn two_parts(f: &Fixture) -> (Host<'_>, Wire, OpId) {
    let host = f.start_with(|config, _| {
        let limits = &mut config.limits.wire;
        limits.part_bytes = WIDTH as u32;
        limits.request_bytes = limits.parts * limits.part_bytes;
    });
    let (wire, op) = entry(f, &grant(f.repo, f.key(), 2, [f.genesis()].into()), 1);
    assert_eq!(wire.parts(WIDTH), 2);
    (host, wire, op)
}

async fn first_part(raw: &mut Raw, wire: &Wire) -> u32 {
    let upload = raw.begin(wire, wire.parts(WIDTH)).await;
    assert_eq!(upload.received, 0);
    assert_eq!(raw.part(wire, WIDTH, upload.upload_id, 0).await, 1);
    upload.upload_id
}

async fn gone(raw: &mut Raw, wire: &Wire, upload: u32) {
    let data = wire.chunk(WIDTH, 0);
    refused(
        raw,
        &wire.part(upload, 0, &data),
        Error::UnknownUpload(Empty {}),
    )
    .await;
}

// Finishing without the last part reports Incomplete and leaves no settlement.
#[test]
fn ipc_multipart_last_missing() {
    run(async {
        let f = Fixture::initialized();
        let (host, wire, _) = two_parts(&f);
        let (mut raw, _) = host.connected().await;
        let upload = first_part(&mut raw, &wire).await;
        refused(
            &mut raw,
            &wire.finish(upload),
            Error::AssemblyBrokenIncomplete(Empty {}),
        )
        .await;
        untouched(&f, host, wire.id, wire.digest).await;
    });
}

// One extra byte in the last part destroys the upload before it can settle.
#[test]
fn ipc_multipart_total_plus_one() {
    run(async {
        let f = Fixture::initialized();
        let (host, wire, _) = two_parts(&f);
        let (mut raw, _) = host.connected().await;
        let upload = first_part(&mut raw, &wire).await;
        let mut last = wire.bytes[WIDTH..].to_vec();
        last.push(0);
        assert!(last.len() <= WIDTH);
        refused(
            &mut raw,
            &wire.part(upload, 1, &base64(&last)),
            Error::AssemblyBrokenPartTooLarge(Empty {}),
        )
        .await;
        gone(&mut raw, &wire, upload).await;
        untouched(&f, host, wire.id, wire.digest).await;
    });
}

// Replaying part zero still acknowledges one held part and produces one effect.
#[test]
fn ipc_multipart_repeat() {
    run(async {
        let f = Fixture::initialized();
        let (host, wire, op) = two_parts(&f);
        let (mut raw, _) = host.connected().await;
        let upload = first_part(&mut raw, &wire).await;
        assert_eq!(raw.part(&wire, WIDTH, upload, 0).await, 1);
        assert_eq!(raw.part(&wire, WIDTH, upload, 1).await, 2);
        let answer = raw.finish(&wire, upload).await;
        one_effect(&f, host, &wire, answer, op, 1).await;
    });
}

// A same-length repeat with one flipped bit destroys the upload without a claim.
#[test]
fn ipc_multipart_changed_repeat() {
    run(async {
        let f = Fixture::initialized();
        let (host, wire, _) = two_parts(&f);
        let (mut raw, _) = host.connected().await;
        let upload = first_part(&mut raw, &wire).await;
        let mut changed = wire.bytes[..WIDTH].to_vec();
        changed[0] ^= 1;
        refused(
            &mut raw,
            &wire.part(upload, 0, &base64(&changed)),
            Error::AssemblyBrokenPartChanged(Empty {}),
        )
        .await;
        gone(&mut raw, &wire, upload).await;
        untouched(&f, host, wire.id, wire.digest).await;
    });
}

// Abort discards the held part and allows the same request to start over and commit once.
#[test]
fn ipc_abort_write() {
    run(async {
        let f = Fixture::initialized();
        let (host, wire, op) = two_parts(&f);
        let (mut raw, _) = host.connected().await;
        let upload = first_part(&mut raw, &wire).await;
        raw.call("abort", &wire.abort(upload)).await;
        assert_eq!(
            result(&raw.text().await, "abort", Method::WriteAbort),
            Reply::WriteAbort(Empty {})
        );
        refused(
            &mut raw,
            &wire.finish(upload),
            Error::UnknownUpload(Empty {}),
        )
        .await;
        assert_eq!(
            status(&host, wire.id, wire.digest).await,
            StatusOutcome::Unknown
        );
        let answer = raw.upload(&wire, WIDTH).await;
        one_effect(&f, host, &wire, answer, op, 1).await;
    });
}

async fn broken(
    host: &Host<'_>,
    raw: &mut Raw,
    wire: &Wire,
    upload: u32,
    call: &Call<'_>,
    expected: Error<'_>,
) {
    refused(raw, call, expected).await;
    gone(raw, wire, upload).await;
    assert_eq!(
        status(host, wire.id, wire.digest).await,
        StatusOutcome::Unknown
    );
}

// Each gap, changed identity or noncanonical encoding destroys a fresh upload without a claim.
#[test]
fn ipc_multipart_broken() {
    run(async {
        let f = Fixture::initialized();
        let (host, wire, _) = two_parts(&f);
        let (mut raw, _) = host.connected().await;
        let count = wire.parts(WIDTH);
        let data = wire.chunk(WIDTH, 0);

        // Skip zero, then test the upper bound separately with no skipped index.
        for (held, index) in [(0, 1), (count, count)] {
            let upload = raw.begin(&wire, count).await.upload_id;
            for i in 0..held {
                assert_eq!(raw.part(&wire, WIDTH, upload, i).await, i + 1);
            }
            broken(
                &host,
                &mut raw,
                &wire,
                upload,
                &wire.part(upload, index, &data),
                Error::AssemblyBrokenGap(Empty {}),
            )
            .await;
        }

        // Every post-begin method checks all three fields of the original identity.
        let [mut key, mut id, mut digest] = [wire.clone(), wire.clone(), wire.clone()];
        key.key.0[0] ^= 1;
        id.id[0] ^= 1;
        digest.digest[0] ^= 1;
        for changed in [key, id, digest] {
            for method in [Method::WritePart, Method::WriteFinish, Method::WriteAbort] {
                let upload = raw.begin(&wire, count).await.upload_id;
                let call = match method {
                    Method::WritePart => changed.part(upload, 0, &data),
                    Method::WriteFinish => changed.finish(upload),
                    Method::WriteAbort => changed.abort(upload),
                    _ => unreachable!(),
                };
                broken(
                    &host,
                    &mut raw,
                    &wire,
                    upload,
                    &call,
                    Error::AssemblyBrokenIdentityChanged(Empty {}),
                )
                .await;
            }
        }

        // Canonical AA== with missing padding, a non-alphabet byte or a set pad bit.
        for bad in ["AA", "A!==", "AB=="] {
            let upload = raw.begin(&wire, count).await.upload_id;
            broken(
                &host,
                &mut raw,
                &wire,
                upload,
                &wire.part(upload, 0, bad),
                Error::AssemblyBrokenInvalidBase64(Empty {}),
            )
            .await;
        }
        untouched(&f, host, wire.id, wire.digest).await;
    });
}
