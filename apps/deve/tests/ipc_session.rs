//! Session and wire contracts through the deployed host's dispatch and store.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture, WAIT, descriptor,
    host::{Raw, command, create, entry, grant::AUTHOR, hello, result, run, status, untouched},
    streams::Watch,
};
use deve_app::{
    device::{DeviceKey, Domain, KeyStore},
    host::Point,
};
use deve_ledger::Descriptor;
use deve_model::{
    BranchId, Frontier, IntentId, NodeId,
    json::{Encode, Outgoing},
    request::{Command, CommandBase},
    session::proof_message,
    wire::*,
};
use deve_protocol::client::Response;
use std::sync::{Arc, Mutex, mpsc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    time::timeout,
};

async fn next(raw: &mut Raw, id: &str) {
    raw.call(id, &Call::RepoStatus(Empty {})).await;
    let text = raw.text().await;
    let Reply::RepoStatus(s) = result(&text, id, Method::RepoStatus) else {
        unreachable!()
    };
    assert_eq!(s.state, RepoState::Initialized);
}

fn bind(f: &Fixture, h: &HelloResult) -> Call<'static> {
    let device = DeviceKey::open_or_create(&f.base.path().join("other")).unwrap();
    let key = device.public_key();
    let message = proof_message(h.repo, &h.challenge.0, key);
    let signature = Signature(device.sign(Domain::LocalSession, &message).unwrap());
    Call::SessionBind(SessionBind { key, signature })
}

#[test]
fn a_slow_opening_cannot_fill_the_door() {
    run(async {
        let a = Fixture::new();
        let b = Fixture::of_another_repository();
        let watch = Watch::default();
        let host = a.start_with(|cfg, env| {
            cfg.initial = None;
            env.hooks = Arc::new(watch.clone());
        });
        let held = watch.hold(Point::Opening);
        let mut first = host.raw().await;
        first.call("a", &hello(a.repo, a.instance())).await;
        watch.until(Point::Opening, 1).await;
        timeout(WAIT / 3, async {
            let mut others = Vec::new();
            for n in 2..=8 {
                let mut raw = host.raw().await;
                raw.call("a", &hello(a.repo, a.instance())).await;
                watch.until(Point::Waiting, n).await;
                others.push(raw);
            }
            let mut ninth = host.raw().await;
            ninth.call("a", &hello(a.repo, a.instance())).await;
            ninth.error(Some("a"), Error::OpenFailed(StartFailure::new(
                deve_model::code::Code::DeviceBusy,
            ))).await;
            let mut free = host.raw().await;
            free.call("b", &hello(b.repo, b.instance())).await;
            assert!(matches!(
                result(&free.text().await, "b", Method::Hello),
                Reply::Hello(h) if h.repo == b.repo
            ));
            assert_eq!(watch.count(Point::Opening), 2);
            assert_eq!(watch.count(Point::Reserved), 1);
            drop(first);
            drop(held);
            for mut raw in others {
                assert!(matches!(result(&raw.text().await, "a", Method::Hello), Reply::Hello(h) if h.repo == a.repo));
            }
            assert_eq!(watch.count(Point::Opening), 2);
        }).await.expect("opening A blocked the listener");
    })
}

#[test]
fn a_creator_waits_for_the_missing_open() {
    run(async {
        let f = Fixture::empty();
        let watch = Watch::default();
        let mut clock = None;
        let host = f.start_with(|cfg, env| {
            cfg.initial = None;
            clock = Some(common::host::pause(env));
            env.hooks = Arc::new(watch.clone());
        });
        let (mut plain, mut init) = (host.raw().await, host.raw().await);
        let hold = watch.hold(Point::Opening);
        plain.call("1", &hello(f.repo, f.instance())).await;
        watch.until(Point::Opening, 1).await;
        let Call::Hello(mut h) = hello(f.repo, f.instance()) else {
            unreachable!()
        };
        let d = descriptor();
        h.descriptor = Some(Creation {
            root_key: d.root_key,
            nonce: d.nonce,
        });
        init.call("2", &Call::Hello(h)).await;
        timeout(WAIT / 3, watch.until(Point::Waiting, 2))
            .await
            .expect("creator was never admitted");
        // Time spent in the shared open is not capacity wait time.
        common::host::advance(&clock.unwrap(), 6000).await;
        drop(hold);
        plain
            .error(
                Some("1"),
                Error::OpenFailed(StartFailure::new(deve_model::code::Code::StoreMissing)),
            )
            .await;
        assert!(
            matches!(result(&init.text().await, "2", Method::Hello), Reply::Hello(h) if h.repo == f.repo)
        );
        assert_eq!(watch.count(Point::Opening), 2);
        drop((plain, init, host));
        f.open().close().unwrap();
    });
}

#[test]
fn a_creator_missing_its_directory_gets_one_refusal() {
    run(async {
        use std::os::unix::ffi::OsStrExt;
        let f = Fixture::empty();
        let host = f.start_with(|cfg, _| cfg.initial = None);
        let mut init = host.raw().await;
        let mut path = f.store.canonicalize().unwrap();
        path.push("no-such-directory");
        let Call::Hello(mut h) = hello(f.repo, Bytes(path.as_os_str().as_bytes().to_vec())) else {
            unreachable!()
        };
        let d = descriptor();
        h.descriptor = Some(Creation {
            root_key: d.root_key,
            nonce: d.nonce,
        });
        init.call("1", &Call::Hello(h)).await;
        init.error(
            Some("1"),
            Error::OpenFailed(StartFailure::new(deve_model::code::Code::StoreMissing)),
        )
        .await;
    })
}

#[test]
fn a_place_freed_at_capacity_goes_to_the_line() {
    run(async {
        let a = Fixture::new();
        let b = Fixture::of_another_repository();
        let c = Fixture::new();
        let watch = Watch::default();
        let host = a.start_with(|_, env| env.hooks = Arc::new(watch.clone()));
        let (first, _) = host.connected().await;
        let mut second = host.raw().await;
        second.call("b", &hello(b.repo, b.instance())).await;
        assert!(matches!(
            result(&second.text().await, "b", Method::Hello),
            Reply::Hello(_)
        ));
        let mut third = host.raw().await;
        third.call("c", &hello(c.repo, c.instance())).await;
        watch.until(Point::Waiting, 3).await;
        drop(first);
        assert!(
            matches!(result(&third.text().await, "c", Method::Hello), Reply::Hello(h) if h.instance == c.instance())
        );
        assert_eq!(watch.count(Point::StoreClosed), 1);
        a.open().close().unwrap();
        assert!(matches!(
            deve_ledger::store::Store::open(&b.store, b.repo, Default::default(), &|| Some(2)),
            Err(deve_ledger::store::StoreError::StoreLocked)
        ));
    })
}

#[test]
fn a_waiter_has_no_place_until_it_attaches() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|cfg, _| cfg.limits.connections = 1);
        let mut waiting = host.raw().await;
        let (mut taken, _) = host.connected().await;
        waiting.call("1", &hello(f.repo, f.instance())).await;
        waiting
            .error(
                Some("1"),
                Error::OpenFailed(StartFailure::new(deve_model::code::Code::DeviceBusy)),
            )
            .await;
        waiting.close(1011, "OpenFailed").await;
        next(&mut taken, "2").await;
    });
}

#[test]
fn a_waiting_socket_is_small_only_until_hello() {
    run(async {
        const LIMIT: usize = 64 << 10;
        let f = Fixture::initialized();
        let host = f.start();
        for split in [false, true] {
            let mut raw = host.raw().await;
            if split {
                raw.frame_prefix(0x01, LIMIT, &vec![b' '; LIMIT]).await;
                raw.frame_prefix(0x80, 1, &[]).await;
            } else {
                raw.frame_prefix(0x81, LIMIT + 1, &[]).await;
            }
            // Just the header is enough. No oversized allocation, including
            // when the first fragment used up the entire allowance.
            raw.error(
                None,
                Error::MessageTooLarge(ByteLimit {
                    limit: LIMIT as u32,
                }),
            )
            .await;
            raw.close(1009, "MessageTooLarge").await;
        }
        let mut raw = host.raw().await;
        let hello = Outgoing::Call("1", &hello(f.repo, f.instance())).to_json();
        let status = Outgoing::Call("2", &Call::RepoStatus(Empty {})).to_json();
        let big = format!("{status}{}", " ".repeat(LIMIT));
        // Upgrade and attachment must not drop read-ahead. The second
        // header can arrive with hello, but the other limit applies.
        raw.pipeline(&[&hello, &big]).await;
        assert!(matches!(
            result(&raw.text().await, "1", Method::Hello),
            Reply::Hello(_)
        ));
        assert!(matches!(
            result(&raw.text().await, "2", Method::RepoStatus),
            Reply::RepoStatus(_)
        ));
    });
}

#[test]
fn ipc_hello() {
    run(async {
        let f = Fixture::new();
        let watch = Watch::default();
        let host = f.start_with(|_, env| env.hooks = Arc::new(watch.clone()));
        // The engine is held at the first connection's session. `hello` does
        // not wait for it, so a second connection is welcomed meanwhile.
        let release = watch.hold(Point::SessionOpened);
        let (_held, _) = host.client().await;
        watch.until(Point::SessionOpened, 1).await;
        // The hold lets go by itself after `WAIT`, so the deadline is shorter.
        let (mut client, h) = timeout(WAIT / 3, host.client())
            .await
            .expect("hello waited for the engine");
        assert_eq!(h.version, 1);
        assert!(h.capabilities.is_empty());
        assert_eq!(
            (h.repo, h.instance, h.host_key, h.author),
            (f.repo, f.instance(), f.key(), None)
        );
        assert_eq!(h.limits, host.limits.wire);
        assert_ne!(h.challenge, host.client().await.1.challenge);
        drop(release);
        let Response::Result(Reply::RepoStatus(s)) =
            client.call(&Call::RepoStatus(Empty {})).await.unwrap()
        else {
            panic!("repo.status after hello")
        };
        assert_eq!(
            (s.repo, s.instance, s.state),
            (f.repo, f.instance(), RepoState::Uninitialized)
        );
        assert_eq!(s.readable_versions, [1]);
    });
}

#[test]
fn ipc_subprotocol_refusal() {
    run(async {
        let f = Fixture::new();
        let host = f.start();
        for header in [
            "",
            "Sec-WebSocket-Protocol: deve.v2\r\n",
            "Sec-WebSocket-Protocol: deve.v1\r\n",
        ] {
            let mut io = host.stream().await;
            let request = format!(
                "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{header}\r\n"
            );
            io.write_all(request.as_bytes()).await.unwrap();
            // A matching offer with the otherwise identical HTTP request
            // rules out an unrelated handshake error in this raw client.
            let mut response = Vec::new();
            while !response.ends_with(b"\r\n\r\n") {
                response.push(io.read_u8().await.unwrap());
            }
            let response = String::from_utf8(response).unwrap();
            if header.contains("deve.v1") {
                assert!(response.starts_with("HTTP/1.1 101 "), "{response}");
            } else {
                assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
                assert_eq!(io.read(&mut [0]).await.unwrap(), 0);
            }
        }
    });
}

async fn incompatible(params: &str, reason: IncompatibleReason) {
    let f = Fixture::initialized();
    let host = f.start();
    let mut raw = host.raw().await;
    let write = create(&f);
    raw.pipeline(&[
        &message("hello", params),
        &Outgoing::Call("write", &Call::Command(write.clone())).to_json(),
    ])
    .await;
    raw.error(
        Some("x"),
        Error::IncompatibleClient(IncompatibleDetail { reason }),
    )
    .await;
    raw.close(1008, "IncompatibleClient").await;
    untouched(&f, host, write.request_id, write.digest).await;
}

#[test]
fn ipc_version_refusal() {
    let params = hello(deve_model::RepoId([1; 32]), Bytes(vec![b'/']))
        .to_json()
        .replacen(r#""version":1"#, r#""version":2"#, 1);
    run(async move {
        incompatible(
            &params,
            IncompatibleReason::Version(SupportedVersions { supported: vec![1] }),
        )
        .await;
    });
}

#[test]
fn ipc_capability_missing() {
    run(async {
        let params = hello(deve_model::RepoId([1; 32]), Bytes(vec![b'/']))
            .to_json()
            .replace("[]", r#"["missing"]"#);
        incompatible(
            &params,
            IncompatibleReason::Capability(MissingCapability { index: 0 }),
        )
        .await;
    });
}

fn message(method: &str, params: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":"x","method":"{method}","params":{params}}}"#)
}

#[test]
fn ipc_hello_required() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut raw = host.raw().await;
        let write = create(&f);
        // Even method lookup must wait for the handshake.
        raw.send(&message("unknown", "{}")).await;
        raw.error(Some("x"), Error::HelloRequired(Empty {})).await;
        let mut count = 0;
        // Check the full catalog before parameter decoding, including a
        // command which would actually commit on a negotiated connection.
        for name in include_str!("../../../docs/work/2-p6-wire.md")
            .lines()
            .filter_map(|l| l.strip_prefix("### Method `")?.strip_suffix('`'))
            .filter(|&name| name != "hello")
        {
            let params = if name == "doc.create" {
                write.to_json()
            } else {
                "{}".into()
            };
            raw.send(&message(name, &params)).await;
            raw.error(Some("x"), Error::HelloRequired(Empty {})).await;
            count += 1;
        }
        assert_eq!(count, 41);
        let h = raw.hello().await;
        next(&mut raw, "ok").await;
        drop(raw);
        assert_eq!(h.author, Some(AUTHOR));
        untouched(&f, host, write.request_id, write.digest).await;
    });
}

#[test]
fn ipc_session_bad_proof() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, h) = host.connected().await;
        let Call::SessionBind(mut b) = bind(&f, &h) else {
            unreachable!()
        };
        b.signature.0[0] ^= 1;
        let write = create(&f);
        raw.pipeline(&[
            &Outgoing::Call("bad", &Call::SessionBind(b)).to_json(),
            &Outgoing::Call("fallback", &Call::Command(write.clone())).to_json(),
        ])
        .await;
        raw.error(Some("bad"), Error::BadSessionProof(Empty {}))
            .await;
        raw.close(1008, "BadSessionProof").await;
        untouched(&f, host, write.request_id, write.digest).await;
    });
}

async fn refused_bind(raw: &mut Raw, call: &Call<'_>, reason: BindReason) {
    raw.call("b", call).await;
    raw.error(Some("b"), Error::BindNotAllowed(BindDetail { reason }))
        .await;
    next(raw, "ok").await;
}

#[test]
fn ipc_session_bind_root() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, h) = host.connected().await;
        let root = Call::SessionBind(SessionBind {
            key: descriptor().root_key,
            signature: Signature([0; 64]),
        });
        refused_bind(&mut raw, &root, BindReason::RootKey).await;
        refused_bind(&mut raw, &bind(&f, &h), BindReason::AlreadySent).await;
    });
}

#[test]
fn ipc_session_bind_after_write() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, h) = host.connected().await;
        raw.call("w", &Call::EntrySubmit(entry(&f, 2))).await;
        let text = raw.text().await;
        let Reply::EntrySubmit(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        }) = result(&text, "w", Method::EntrySubmit)
        else {
            panic!("{text}")
        };
        assert_eq!(r.state, ReceiptState::Committed);
        assert_eq!(r.op_count, 1);
        refused_bind(&mut raw, &bind(&f, &h), BindReason::AfterWrite).await;
    });
}

#[test]
fn ipc_notification_no_effect() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, h) = host.connected().await;
        let write = create(&f);
        let text = Outgoing::Call("notify", &Call::Command(write.clone())).to_json();
        raw.send(&text.replace(r#""id":"notify","#, "")).await;
        let call = bind(&f, &h);
        let Call::SessionBind(ref b) = call else {
            unreachable!()
        };
        raw.call("bind", &call).await;
        let text = raw.text().await;
        assert_eq!(
            result(&text, "bind", Method::SessionBind),
            Reply::SessionBind(SessionBindResult {
                key: b.key,
                author: None
            })
        );
        next(&mut raw, "ok").await;
        drop(raw);
        untouched(&f, host, write.request_id, write.digest).await;
    });
}

#[test]
fn ipc_batch_refusal() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let w = create(&f);
        let e = entry(&f, 3);
        let first = Outgoing::Call("a", &Call::Command(w.clone())).to_json();
        let second = Outgoing::Call("b", &Call::EntrySubmit(e.clone())).to_json();
        raw.send(&format!("[{first},{second}]")).await;
        raw.error(
            None,
            Error::InvalidRequest(InvalidRequestDetail {
                reason: InvalidRequestReason::Batch,
            }),
        )
        .await;
        next(&mut raw, "ok").await;
        drop(raw);
        assert_eq!(
            status(&host, e.request_id, e.digest).await,
            StatusOutcome::Unknown
        );
        untouched(&f, host, w.request_id, w.digest).await;
    });
}

async fn invalid_id(id: &str) {
    let f = Fixture::initialized();
    let host = f.start();
    let (mut raw, _) = host.connected().await;
    next(&mut raw, &"A.z:0_-1".repeat(16)).await;
    let w = create(&f);
    raw.call(id, &Call::Command(w.clone())).await;
    raw.close(1008, "InvalidCallId").await;
    untouched(&f, host, w.request_id, w.digest).await;
}

#[test]
fn ipc_call_id_length() {
    run(async { invalid_id(&"a".repeat(129)).await });
}

#[test]
fn ipc_call_id_alphabet() {
    run(invalid_id("bad/id"));
}

async fn invalid(raw: &mut Raw, text: &str, field: &str, rule: ParamRule) {
    raw.send(text).await;
    raw.error(
        Some("x"),
        Error::InvalidParams(InvalidParamsDetail {
            field: field.into(),
            rule,
        }),
    )
    .await;
    next(raw, "ok").await;
}

#[test]
fn ipc_strict_json() {
    use ParamRule::*;
    use deve_model::request::{EditInput, Splice};
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let edit = command(
            &f,
            2,
            Command::DocEdit {
                doc: NodeId([8; 32]),
                base: CommandBase {
                    branch: BranchId::MAIN,
                    base: Frontier::root(),
                    intent: IntentId([2; 16]),
                },
                merge: false,
                input: EditInput::Splices(vec![Splice {
                    pos: 0,
                    len: 0,
                    text: "x",
                }]),
            },
        );
        let text = message("doc.edit", &edit.to_json());

        // At the envelope, step 4 has no usable ID, and step 6 has no
        // parameter path. Check their specified reasons before typed fields.
        for (bad, id, reason) in [
            (
                text.replace(r#""id":"x""#, r#""id":"x","\u0069d":"y""#),
                None,
                InvalidRequestReason::Duplicate,
            ),
            (
                text.replace(r#""jsonrpc":"#, r#""extra":0,"jsonrpc":"#),
                Some("x"),
                InvalidRequestReason::Unknown,
            ),
            (
                text.replace(r#""doc.edit""#, "null"),
                Some("x"),
                InvalidRequestReason::Method,
            ),
        ] {
            raw.send(&bad).await;
            raw.error(id, Error::InvalidRequest(InvalidRequestDetail { reason }))
                .await;
            next(&mut raw, "ok").await;
        }
        raw.send("{").await;
        raw.error(None, Error::ParseError(Empty {})).await;
        next(&mut raw, "ok").await;

        for (from, to, field, rule) in [
            (r#""doc":"#, r#""\u0064oc":0,"doc":"#, "doc", Duplicate),
            (r#""doc":"#, r#""extra":0,"doc":"#, "params", Unknown),
            (r#""merge":false"#, r#""merge":null"#, "merge", Null),
            (r#""merge":false"#, r#""merge":1"#, "merge", Type),
            (r#""merge":false"#, r#""merge":"false""#, "merge", Type),
            (r#""splices":"#, r#""future":"#, "input", Variant),
            (
                r#""text":"#,
                r#""\u0074ext":"x","text":"#,
                "input.splices[0].text",
                Duplicate,
            ),
            (
                r#""text":"#,
                r#""extra":0,"text":"#,
                "input.splices[0]",
                Unknown,
            ),
            (
                r#""text":"x""#,
                r#""text":null"#,
                "input.splices[0].text",
                Null,
            ),
            (
                r#""text":"x""#,
                r#""text":{}"#,
                "input.splices[0].text",
                Type,
            ),
            (
                r#""text":"x""#,
                r#""text":"\uD800""#,
                "input.splices[0].text",
                Surrogate,
            ),
            (
                r#""text":"x""#,
                r#""text":"\uDC00""#,
                "input.splices[0].text",
                Surrogate,
            ),
            (r#""doc":"0"#, r#""doc":"A"#, "doc", Hex),
            (r#""intent":"0"#, r#""intent":""#, "intent", Hex),
            (
                r#""method_version":1"#,
                r#""method_version":65536"#,
                "method_version",
                Integer,
            ),
        ] {
            let bad = text.replacen(from, to, 1);
            assert_ne!(bad, text, "{from}");
            invalid(&mut raw, &bad, field, rule).await;
        }
        for n in ["-1", "-0", "0.5", "1e0", "4294967296"] {
            let bad = text.replace(r#""pos":0"#, &format!(r#""pos":{n}"#));
            invalid(&mut raw, &bad, "input.splices[0].pos", Integer).await;
        }
        for (n, rule) in [
            ("9007199254740993", Type),
            (r#""01""#, Integer),
            (r#""18446744073709551616""#, Integer),
        ] {
            let params = format!(r#"{{"subscription":1,"consumed_message":{n}}}"#);
            invalid(
                &mut raw,
                &message("stream.ack", &params),
                "consumed_message",
                rule,
            )
            .await;
        }
        let a = "1".repeat(64);
        let b = "2".repeat(64);
        for first in [&b, &a] {
            let bad = text.replace(r#""base":[]"#, &format!(r#""base":["{first}","{a}"]"#));
            invalid(&mut raw, &bad, "base[1]", Order).await;
            let params = format!(
                r#"{{"branch":"{}","at":{{"frontier":["{first}","{a}"]}}}}"#,
                "0".repeat(32)
            );
            invalid(
                &mut raw,
                &message("tree.list", &params),
                "at.frontier[1]",
                Order,
            )
            .await;
        }
        let mut e = entry(&f, 3);
        e.frames = Frames::new([b"f".as_slice()]).unwrap();
        for blob in ["Zh==", "Zg", "Zg== ", "Zg--"] {
            invalid(
                &mut raw,
                &message("entry.submit", &e.to_json().replace("Zg==", blob)),
                "frames[0]",
                Base64,
            )
            .await;
        }
        let short = format!(r#"{{"key":"{a}","signature":"Zg=="}}"#);
        invalid(
            &mut raw,
            &message("session.bind", &short),
            "signature",
            Base64,
        )
        .await;
        let unordered = text.replace(r#""pos":0"#, r#""pos":2,"len":1,"text":"x"},{"pos":0"#);
        raw.send(&unordered).await;
        raw.error(
            Some("x"),
            Error::SplicesOutOfOrder(SpliceIndex { index: 1 }),
        )
        .await;
        next(&mut raw, "ok").await;
        drop(raw);
        untouched(&f, host, edit.request_id, edit.digest).await;
    });
}

#[test]
fn ipc_duplicate_call_id() {
    run(async {
        let f = Fixture::initialized();
        type Gate = (oneshot::Sender<()>, mpsc::Receiver<()>);
        let gate = Arc::new(Mutex::new(None::<Gate>));
        let clock_gate = gate.clone();
        let host = f.start_with(|_, env| {
            env.clock = Box::new(move || {
                if let Some((entered, release)) = clock_gate.lock().unwrap().take() {
                    entered.send(()).unwrap();
                    let _ = release.recv_timeout(WAIT);
                }
                Some(2)
            });
        });
        let (mut raw, _) = host.connected().await;
        // Arm only after boot. Hold the writer inside settlement while the
        // I/O thread judges a different durable request with the same call ID.
        let (entered, running) = oneshot::channel();
        let (release, wait) = mpsc::channel();
        *gate.lock().unwrap() = Some((entered, wait));
        let a = entry(&f, 2);
        let b = entry(&f, 3);
        raw.call("same", &Call::EntrySubmit(a.clone())).await;
        running.await.unwrap();
        // A following local refusal would be immediately observable even
        // with the writer blocked. Only the Close may reach the client.
        raw.pipeline(&[
            &Outgoing::Call("same", &Call::EntrySubmit(b.clone())).to_json(),
            &message("unknown", "{}"),
        ])
        .await;
        raw.close(1008, "DuplicateCallId").await;
        release.send(()).unwrap();

        let StatusOutcome::Receipt(r) = status(&host, a.request_id, a.digest).await else {
            panic!("first request did not settle")
        };
        assert_eq!(r.state, ReceiptState::Committed);
        assert_eq!(r.op_count, 1);
        assert_eq!(r.ops.len(), 1);
        assert!(r.ops[0].new);
        assert_eq!(
            status(&host, b.request_id, b.digest).await,
            StatusOutcome::Unknown
        );
        drop(host);
        let store = f.open();
        assert_eq!(store.table_rows("requests").unwrap().len(), 2);
        let ops = store.test_read().unwrap().ops().unwrap();
        assert_eq!(ops.len(), 2);
        assert!(ops.iter().any(|(id, _)| *id == r.ops[0].op));
        store.close().unwrap();
    });
}

// S2 §1.10 publishes flat records of hex strings. Read only their named hex
// fields, bounded by the end of the record, without another JSON dependency.
fn vector(name: &str, field: &str) -> Vec<u8> {
    let data = include_str!("../../../docs/research/2026-12-02-s2-vectors/vectors.json");
    let (_, rest) = data.split_once(&format!(r#""{name}": {{"#)).unwrap();
    let prefix = format!(r#""{field}": ""#);
    let s = rest
        .lines()
        .map(str::trim)
        .take_while(|line| !line.starts_with('}'))
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("missing {name}.{field}"))
        .split_once('"')
        .unwrap()
        .0;
    assert_eq!(s.len() % 2, 0);
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn r1() -> Fixture {
    // B5 §F, L0's R1. The host still opens and checks the real store pin.
    Fixture::with_descriptor(Descriptor {
        root_key: deve_ledger::public_key(&[1; 32]),
        nonce: [0; 16],
    })
}

#[test]
fn ipc_session_proof_vector() {
    run(async {
        let f = r1();
        let host = f.start_with(|_, env| {
            env.challenge = |out| {
                out.copy_from_slice(&vector("S1", "challenge"));
                Ok(())
            };
        });
        let (mut c, h) = host.client().await;
        let key = deve_model::SignerKey(vector("S1", "key").try_into().unwrap());
        let sig = Signature(vector("S1", "signature").try_into().unwrap());
        let message: [u8; 99] = vector("S1", "message").try_into().unwrap();
        assert_eq!(h.repo, f.repo);
        assert_eq!(h.challenge, Bytes32([0x11; 32]));
        assert_eq!(key, deve_ledger::public_key(&[5; 32]));
        assert_eq!(proof_message(h.repo, &h.challenge.0, key), message);
        assert!(deve_ledger::verify_op(&message, &key, &sig.0).is_err());
        let answer = c
            .bind(key, |bytes| {
                assert_eq!(bytes, &message);
                Some(sig)
            })
            .await
            .unwrap();
        let Response::Result(Reply::SessionBind(bound)) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(bound, SessionBindResult { key, author: None });
    });
}

#[test]
fn ipc_request_vectors() {
    run(async {
        let f = r1();
        let host = f.start();
        let (mut client, h) = host.client().await;
        for name in ["C1", "C2", "C3", "C4", "C5", "E1", "E2", "E3", "E4"] {
            let bytes = vector(name, "request");
            let digest: Digest = vector(name, "digest").try_into().unwrap();
            let mut frames = Vec::new();
            // C5 is an encoding vector even on hosts without whole-text edits.
            let req = decode_assembled(&bytes, true, &mut frames).unwrap();
            assert_eq!(req.repo, f.repo);
            assert_eq!(req.encode(), bytes, "{name}");
            assert_eq!(req.digest(), digest, "{name}");
            if name == "E1" {
                let mut tampered = digest;
                tampered[0] ^= 1;
                let call = Call::EntrySubmit(EntrySubmit {
                    creating_key: h.host_key,
                    request_id: [1; 16],
                    digest: tampered,
                    repo: h.repo,
                    frames: Frames::new(frames.iter().copied()).unwrap(),
                });
                let Response::Error(error) = client.call(&call).await.unwrap() else {
                    panic!("accepted a tampered digest")
                };
                assert_eq!(
                    error,
                    Error::DigestMismatch(ComputedDigest { computed: digest })
                );
                assert_eq!(status(&host, [1; 16], digest).await, StatusOutcome::Unknown);
            }
        }
    });
}
