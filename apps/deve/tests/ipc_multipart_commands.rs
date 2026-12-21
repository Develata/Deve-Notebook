//! H16 command refusals and H15's widest signed entry over the Unix socket.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    host::{Host, grant::AUTHOR, run, status},
    upload::Wire,
};
use deve_app::host::{Hooks, Point};
use deve_ledger::store::{self, codec::RequestKey};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId,
    code::{Code, InvalidParamsReason},
    request::{Command, CommandBase, RequestV1, request_digest},
    wire::*,
};
use serde_json::Value;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{Arc, OnceLock},
};

const P5: &str = include_str!("../../../docs/research/2026-12-15-p5-vectors/vectors.json");

fn request_bytes(vector: &Value) -> Vec<u8> {
    let hex = vector["request"].as_str().unwrap();
    let len = vector["request_len"].as_u64().unwrap() as usize;
    assert_eq!(hex.len(), 2 * len);
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn invalid(field: &'static str, rule: ParamRule) -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: field.into(),
        rule,
    })
}

// P5 gives the binary failures a generic row-1 verdict. Its decoder column
// identifies the precise field and rule in the wire spec's write.finish table.
fn decode_error(vector: &Value) -> Error<'static> {
    let expected = vector["expected"].as_str().unwrap();
    let decoder = vector["decoder"].as_str().unwrap();
    if decoder == "method_version is not 1" {
        assert_eq!(
            expected,
            "decode error (row 1): the catalog accepts method_version 1 only"
        );
        return invalid("request.method_version", ParamRule::Value);
    }
    assert_eq!(expected, "decode error (row 1)");
    match decoder {
        "option tag" => invalid("request.expected", ParamRule::Variant),
        "trailing bytes" => invalid("request", ParamRule::Trailing),
        "length overflow" => invalid("request", ParamRule::Length),
        "set out of order or repeated" => invalid("request", ParamRule::Order),
        "invalid UTF-8" => invalid("request", ParamRule::Utf8),
        _ => panic!("unknown P5 decoder failure {decoder}"),
    }
}

fn argument_error(vector: &Value) -> Error<'static> {
    use InvalidParamsReason::*;
    let expected = vector["expected"].as_str().unwrap();
    match expected.strip_suffix(", unrecorded (row 1)").unwrap() {
        "InvalidParams (ReservedNode) on node" => {
            invalid("request.node", ParamRule::Field(ReservedNode))
        }
        "InvalidParams (InvalidName) on name" => {
            invalid("request.name", ParamRule::Field(InvalidName))
        }
        "InvalidParams (MessageTooLong) on message" => {
            invalid("request.message", ParamRule::Field(MessageTooLong))
        }
        "AliasReserved" => Error::AliasReserved(Empty {}),
        "SplicesOutOfOrder" => Error::SplicesOutOfOrder(SpliceIndex { index: 1 }),
        _ => panic!("unknown P5 verdict {expected}"),
    }
}

async fn commit_create(f: &Fixture, host: &Host<'_>, id: RequestId) {
    let name = format!("doc-{}", id[0]);
    let command = Command::DocCreate {
        parent: NodeId::ROOT,
        base: CommandBase {
            branch: BranchId::MAIN,
            intent: IntentId(id),
            base: Frontier::root(),
        },
        name: &name,
    };
    let request = RequestV1::command(f.repo, AUTHOR, command).unwrap();
    let wire = Wire::new(f.key(), id, &request);
    let (mut peer, _) = host.connected().await;
    let answer = peer
        .upload(&wire, host.limits.wire.part_bytes as usize)
        .await;
    let WriteOutcome::Receipt(r) = answer.outcome else {
        panic!("expected DocCreate receipt")
    };
    assert_eq!(r.creating_key, wire.key);
    assert_eq!(r.request_id, id);
    assert_eq!(r.digest, wire.digest);
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(r.op_count, 1);
    assert!(r.ops[0].new);
    assert!(answer.next_base.is_some());
}

async fn refused(host: &Host<'_>, wire: &Wire, expected: Error<'_>) {
    let (mut peer, _) = host.connected().await;
    let width = host.limits.wire.part_bytes as usize;
    let parts = wire.parts(width);
    let upload = peer.begin(wire, parts).await;
    assert_eq!(upload.received, 0);
    for i in 0..parts {
        assert_eq!(peer.part(wire, width, upload.upload_id, i).await, i + 1);
    }
    peer.call("finish", &wire.finish(upload.upload_id)).await;
    peer.error(Some("finish"), expected).await;
    drop(peer);

    assert_eq!(
        status(host, wire.id, wire.digest).await,
        StatusOutcome::Unknown
    );
}

fn rejected_commands(p5: &Value) -> Vec<(&str, Vec<u8>, Error<'static>)> {
    let mut cases = Vec::new();
    let negatives = p5["negative"].as_object().unwrap();
    let mut counts = (0, 0);
    for (name, vector) in negatives {
        let expected = match vector["group"].as_str().unwrap() {
            "not encodable" => {
                counts.0 += 1;
                decode_error(vector)
            }
            "argument rejection before settlement" => {
                counts.1 += 1;
                argument_error(vector)
            }
            "legal bytes, other digest" => continue,
            group => panic!("unknown P5 group {group}"),
        };
        cases.push((name.as_str(), request_bytes(vector), expected));
    }
    assert_eq!(counts, (7, 17));

    // S2 §1.4: version, repo, form, length-prefixed method, method_version, author.
    let mut unknown = request_bytes(&negatives["X1"]);
    let method = negatives["X1"]["method"].as_str().unwrap().as_bytes();
    let start = 2 + 32 + 1 + 4;
    let version = start + method.len();
    assert_eq!(&unknown[start..version], method);
    unknown[start] = b'?';
    cases.push((
        "unknown method",
        unknown.clone(),
        Error::MethodNotFound(Empty {}),
    ));
    unknown.truncate(version + 2 + 31);
    cases.push((
        "short author",
        unknown.clone(),
        invalid("request", ParamRule::Length),
    ));
    unknown[version..version + 2].copy_from_slice(&2u16.to_be_bytes());
    cases.push((
        "bad version before short author",
        unknown,
        invalid("request.method_version", ParamRule::Value),
    ));
    cases
}

// H16: decoding wins even over a bad digest and leaves every ID free for DocCreate.
#[test]
fn ipc_multipart_invalid_command() {
    run(async {
        let p5: Value = serde_json::from_str(P5).unwrap();
        let f = Fixture::initialized();
        let host = f.start();
        let key = f.key();
        let mut requests = Vec::new();
        for (name, bytes, expected) in rejected_commands(&p5) {
            eprintln!("case {name}");
            let mut wire = Wire {
                key,
                id: [u8::try_from(requests.len() + 2).unwrap(); 16],
                digest: request_digest(&bytes),
                bytes,
            };
            refused(&host, &wire, expected.clone()).await;
            requests.push((wire.id, wire.digest));
            if requests.len() == 1 {
                // Repeat the first refusal with only the declared digest changed.
                wire.digest[0] ^= 1;
                refused(&host, &wire, expected).await;
            }
        }
        drop(host);

        // Inspect the entire batch before any ID is reused. Only genesis exists.
        let store = f.open();
        for &(request_id, digest) in &requests {
            let key = RequestKey {
                creating_key: key,
                request_id,
            };
            assert_eq!(
                store.request_status(key, digest).unwrap(),
                store::RequestStatus::Unknown
            );
        }
        assert_eq!(store.table_rows("requests").unwrap().len(), 1);
        assert!(store.table_rows("rejected_seen").unwrap().is_empty());
        let ops = store.test_read().unwrap().ops().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].0, f.genesis());
        store.close().unwrap();

        let host = f.start();
        for (id, _) in requests {
            commit_create(&f, &host, id).await;
        }
    });
}

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: pass pointers and layouts unchanged to System. The default realloc
// counts both blocks during growth. The counters use allocation-free TLS.
// A block that another thread allocated and this one frees lowers the count
// (saturating), so the peak can be undercounted by that much; the measured
// overhead is tens of kilobytes against a bound with megabytes of margin.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && PEAK.get() != 0 {
            let live = LIVE.get() + layout.size();
            LIVE.set(live);
            PEAK.set(PEAK.get().max(live));
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if PEAK.get() != 0 {
            LIVE.set(LIVE.get().saturating_sub(layout.size()));
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

// Both hooks run on the writer. Begin and part stay on the I/O thread, so
// the first engine answer after hello is finish. The payload is already
// charged to the assembly budget and allocated off the measured thread.
#[derive(Default)]
struct EnginePeak(OnceLock<usize>);

impl Hooks for EnginePeak {
    fn reached(&self, point: Point) {
        match point {
            Point::SessionOpened if self.0.get().is_none() => PEAK.set(1),
            Point::Answer(_) if self.0.get().is_none() => {
                self.0.set(PEAK.replace(0)).unwrap();
            }
            _ => {}
        }
    }
}

// H15: the widest empty entry gets a recorded framing rejection within budget and the next write commits.
#[test]
fn ipc_empty_frames() {
    run(async {
        let f = Fixture::initialized();
        let meter = Arc::new(EnginePeak::default());
        let host = f.start_with(|_, env| env.hooks = meter.clone());
        let limit = host.limits.wire.request_bytes as usize;
        assert_eq!(limit, 16 << 20);
        let one = RequestV1::signed_entry(f.repo, &[&[]])
            .unwrap()
            .encoded_len() as usize;
        let count = 1 + (limit - one) / 4; // Each empty blob adds just its u32 length.
        assert_eq!(count, 4_194_294);
        let bytes =
            RequestV1::encode_signed_entry(f.repo, std::iter::repeat_n(&[][..], count)).unwrap();
        assert!(bytes.len() <= limit && bytes.len() + 4 > limit);
        let wire = Wire {
            key: f.key(),
            id: [3; 16],
            digest: request_digest(&bytes),
            bytes,
        };
        let width = host.limits.wire.part_bytes as usize;
        assert_eq!(wire.parts(width), 64);
        let (mut peer, _) = host.connected().await;
        let answer = peer.upload(&wire, width).await;
        let WriteOutcome::Receipt(r) = answer.outcome else {
            panic!("expected a recorded rejection")
        };
        assert_eq!(
            r.state,
            ReceiptState::Rejected(Rejection {
                code: Code::MalformedFraming,
                failing: Some(FailingOp { index: 0, op: None }),
            })
        );
        assert_eq!(r.op_count, 0);
        assert_eq!(r.creating_key, wire.key);
        assert_eq!(r.request_id, wire.id);
        assert_eq!(r.digest, wire.digest);
        assert_eq!(answer.next_base, None);
        drop(peer);
        assert_eq!(
            status(&host, wire.id, wire.digest).await,
            StatusOutcome::Receipt(r)
        );
        commit_create(&f, &host, [2; 16]).await;
        drop(host);

        // A frame passing framing needs >=70 wire bytes plus its 4-byte length:
        // at most 226,718 slices (~3.5 MiB). Only the always-rejected empty
        // frames reach a 64 MiB list. Allow another 2 MiB for settlement (4a).
        let peak = *meter.0.get().expect("engine answer");
        let bound = 16 * count + (2 << 20);
        eprintln!("frames={count} peak={peak} bound={bound}");
        assert!(peak > 1 && peak <= bound, "peak={peak} bound={bound}");
    });
}
