//! After a send, no answer hides a commit, and no change of the grant lets another author sign.
use super::*;
use common::{
    WAIT,
    host::run_within,
    owner::{device, ledger},
    relay::answered,
};
use deve_model::{
    json::Encode,
    wire::{self, Empty, Error},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    time::Duration,
};
const LONG: Duration = Duration::from_secs(240);

/// The answer names its request, so it is a receipt or an open outcome.
fn named(answer: &Value, request: &Value) {
    assert!(request.is_string());
    assert_eq!(&answer["request_id"], request, "{answer}");
}

/// Nothing is simulated here. A large write committed and was answered. Four other clients
/// fill the host's assembly budget. The identical call then hears `Committed` from
/// request.status, and its replay for the next base is refused.
#[test]
fn a_known_commit_whose_repeated_upload_is_refused() {
    deve();
    run_within(LONG, async {
        let f = Fixture::initialized();
        agent(&f);
        let host = f.start();
        bot(&f, "7776000");
        let mut m = Mcp::open(&f);
        let doc = m.call("create", create(&json!("heads:"), "/large"));
        let args = json!({"id":doc["id"],"version":doc["version"],"text":"a\n".repeat(3 << 20)});
        let first = m.call("write", args.clone());
        assert!(first["intent"].is_string(), "{first}");
        assert_eq!(
            m.call("write", args.clone())["request_id"],
            first["request_id"]
        );
        let mut others = Vec::new();
        for n in 0..4 {
            let (mut peer, hello) = host.client().await;
            let total = u64::from(hello.limits.request_bytes);
            let call = Call::WriteBegin(wire::WriteBegin {
                creating_key: f.key(),
                request_id: [n; 16],
                digest: [n; 32],
                total_bytes: total,
                part_count: total.div_ceil(u64::from(hello.limits.part_bytes)) as u32,
            });
            assert!(matches!(
                peer.call(&call).await.unwrap(),
                deve_protocol::client::Response::Result(_)
            ));
            others.push(peer);
        }
        let again = m.call("write", args.clone());
        drop(others);
        named(&again, &first["request_id"]);
    });
}

/// Simulated: a committed receipt whose detail comes in pages, and the host refuses a page.
#[test]
fn a_commit_whose_detail_page_is_refused() {
    deve();
    run_within(LONG, async {
        for case in 0..2 {
            let mut f = Fixture::initialized();
            agent(&f);
            let id = Arc::new(Mutex::new(String::new()));
            let seen = id.clone();
            let (front, _) = behind(&mut f, move |s| match method(s).as_str() {
                "doc.create" => {
                    let answer = common::relay::typed(s, |call| {
                        let Call::Command(c) = call else {
                            unreachable!()
                        };
                        *seen.lock().unwrap() = id_hex(&c.request_id);
                        wire::WriteAnswer {
                            outcome: wire::WriteOutcome::Receipt(Box::new(wire::Receipt {
                                repo: c.repo,
                                creating_key: c.creating_key,
                                request_id: c.request_id,
                                digest: c.digest,
                                state: wire::ReceiptState::Committed,
                                op_count: 1,
                                detail_tag: 3,
                                detail_bytes: 70_000,
                                fingerprint: [7; 32],
                                ops: vec![wire::OpEntry {
                                    op: deve_model::OpId([8; 32]),
                                    new: true,
                                }],
                                detail: None,
                            })),
                            next_base: Some(wire::NextBase::Unavailable(wire::Unavailable {
                                count: 1,
                            })),
                        }
                        .to_json()
                    })
                    .unwrap();
                    let call: Value = serde_json::from_str(s).unwrap();
                    Fate::Say(format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":{answer}}}"#,
                        call["id"]
                    ))
                }
                "request.detail" if case == 0 => answered(s, &Error::RequestConflict(Empty {})),
                "request.detail" => answered(
                    s,
                    &Error::InvalidParams(wire::InvalidParamsDetail {
                        field: "page".into(),
                        rule: wire::ParamRule::NoSuchPage,
                    }),
                ),
                _ => Fate::Pass,
            });
            let _host = f.start();
            bot(&f, "7776000");
            let answer = Mcp::open(&front).call("create", create(&json!("heads:"), "/paged"));
            let id = json!(*id.lock().unwrap());
            assert_ne!(id, "", "the command was seen");
            named(&answer, &id);
        }
    });
}

fn id_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The commit's answer is lost and the call ends `unsettled`. The owner revokes the grant.
/// The agent makes the same call again, as it was told.
#[test]
fn an_open_outcome_then_a_revocation_then_the_same_call() {
    deve();
    run_within(LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let lost = AtomicBool::new(false);
        let away = Arc::new(AtomicBool::new(false));
        let gone = away.clone();
        let (front, _) = behind(&mut f, move |s| match method(s).as_str() {
            "doc.create" if !lost.swap(true, SeqCst) => {
                gone.store(true, SeqCst);
                Fate::Lose
            }
            "session.bind" if gone.load(SeqCst) => Fate::Cut,
            _ => Fate::Pass,
        });
        let _host = f.start();
        let given = bot(&f, "7776000");
        let mut m = Mcp::open(&front);
        let args = create(&json!("heads:"), "/kept");
        let open = m.call("create", args.clone());
        assert_eq!(open["code"], "unsettled", "{open}");
        signed_cli(&f, &["revoke", "grant"], &[&given]);
        away.store(false, SeqCst);
        assert_eq!(
            m.call("list", json!({}))["children"][0]["name"],
            "kept",
            "it is committed"
        );
        let again = m.call("create", args);
        named(&again, &open["request_id"]);
    });
}

/// A send that never arrived, then a definite refusal: open once, definite on the next call,
/// and done once after a new grant.
#[test]
fn a_definite_refusal_is_open_only_once() {
    deve();
    run_within(LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (here, arrived) = mpsc::channel();
        let (open, opened) = mpsc::channel::<()>();
        let opened = Mutex::new(opened);
        let step = AtomicUsize::new(0);
        let (front, _) = behind(&mut f, move |s| match method(s).as_str() {
            "doc.create" if step.load(SeqCst) == 0 => {
                step.store(1, SeqCst);
                Fate::Cut
            }
            "hello" if step.load(SeqCst) == 1 => {
                step.store(2, SeqCst);
                here.send(()).unwrap();
                opened.lock().unwrap().recv_timeout(WAIT).unwrap();
                Fate::Pass
            }
            _ => Fate::Pass,
        });
        let host = f.start();
        let given = bot(&f, "7776000");
        let mut m = Mcp::open(&front);
        let args = create(&json!("heads:"), "/once");
        m.ask(1, "create", args.clone());
        arrived.recv_timeout(WAIT).unwrap();
        signed_cli(&f, &["revoke", "grant"], &[&given]);
        open.send(()).unwrap();
        let first = m.answer();
        assert_eq!(first["code"], "unsettled", "{first}");
        assert_eq!(first["cause"], "AuthorNotBound", "{first}");
        for _ in 0..2 {
            let again = m.call("create", args.clone());
            assert_eq!(again["code"], "AuthorNotBound", "{again}");
            assert!(again["request_id"].is_null(), "{again}");
        }
        bot(&f, "7776000");
        let done = m.call("create", args.clone());
        assert_eq!(done["request_id"], first["request_id"], "{done}");
        assert_eq!(m.call("create", args), done);
        drop((m, host));
        let key = DeviceKey::open(&f.device.join("agents/bot")).unwrap();
        let ops = ledger(&f);
        assert_eq!(
            ops.values()
                .filter(|op| op.signer == key.public_key())
                .count(),
            1
        );
    });
}

/// The key's grant is revoked and another author is granted to it, at three moments of one
/// call. The host never signs for the new author what the old one's session asked for.
#[test]
fn another_author_for_the_key_during_a_call() {
    deve();
    run_within(LONG, async {
        // 0: before the rebind, and the request never arrived. 1: the same, and it had been
        // committed. 2: after the bind, while the request is on its way.
        for case in 0..3 {
            let mut f = Fixture::initialized();
            agent(&f);
            let (here, arrived) = mpsc::channel();
            let (open, opened) = mpsc::channel::<()>();
            let opened = Mutex::new(opened);
            let step = AtomicUsize::new(0);
            let wait = move || {
                here.send(()).unwrap();
                opened.lock().unwrap().recv_timeout(WAIT).unwrap();
                Fate::Pass
            };
            let (front, seen) = behind(&mut f, move |s| match method(s).as_str() {
                "doc.create" if step.load(SeqCst) == 0 => {
                    step.store(1, SeqCst);
                    match case {
                        0 => Fate::Cut,
                        1 => Fate::Lose,
                        _ => wait(),
                    }
                }
                "hello" if step.load(SeqCst) == 1 => {
                    step.store(2, SeqCst);
                    wait()
                }
                _ => Fate::Pass,
            });
            let host = f.start();
            let given = bot(&f, "7776000");
            let key = DeviceKey::open(&f.device.join("agents/bot"))
                .unwrap()
                .public_key();
            let mut m = Mcp::open(&front);
            let args = create(&json!("heads:"), "/whose");
            m.ask(1, "create", args.clone());
            arrived.recv_timeout(WAIT).unwrap();
            signed_cli(&f, &["revoke", "grant"], &[&given]);
            rights(
                &f,
                &id(key),
                &format!("{}:agent:bot", "07".repeat(32)),
                "7776000",
            );
            open.send(()).unwrap();
            let answer = m.answer();
            match case {
                0 => {
                    assert_eq!(answer["code"], "unsettled", "{answer}");
                    assert_eq!(answer["cause"], "AuthorNotBound", "{answer}");
                }
                1 => assert!(answer["id"].is_string(), "{answer}"),
                _ => assert_eq!(answer["code"], "AuthorNotBound", "{answer}"),
            }
            let sends = seen.methods().iter().filter(|m| *m == "doc.create").count();
            assert_eq!(sends, [2, 2, 1][case]);
            drop((m, host));
            let mine: Vec<_> = ledger(&f)
                .into_values()
                .filter(|op| op.signer == key)
                .map(|op| id(op.author))
                .collect();
            let expected = if case == 1 {
                vec!["06".repeat(32)]
            } else {
                vec![]
            };
            assert_eq!(mine, expected, "{case}");
            assert_ne!(device(99).0, key);
        }
    });
}
