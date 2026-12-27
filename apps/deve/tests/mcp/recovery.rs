//! A missing answer does not turn a commit into a refusal.
use super::*;
use common::{
    WAIT,
    host::run_within,
    reads::namesakes,
    relay::{Gate, answered},
};
use deve_model::{
    BranchId, Frontier,
    wire::{self, At, Empty, Error},
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};
const LONG: Duration = Duration::from_secs(240);

/// The commit is recorded and its answer lost. The grant is revoked before the adapter is
/// bound again. The host then says `Committed` to request.status.
#[test]
fn known_commit_after_revocation() {
    deve();
    run_within(LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (here, arrived) = mpsc::channel();
        let gate = Gate::default();
        let opened = gate.clone();
        let hellos = AtomicUsize::new(0);
        let lost = AtomicBool::new(false);
        let (front, _) = behind(&mut f, move |s| match method(s).as_str() {
            "hello" if lost.load(SeqCst) => {
                if hellos.fetch_add(1, SeqCst) == 0 {
                    here.send(()).unwrap();
                }
                opened.pass();
                Fate::Pass
            }
            "doc.create" if !lost.swap(true, SeqCst) => Fate::Lose,
            _ => Fate::Pass,
        });
        let _host = f.start();
        let given = bot(&f, "7776000");
        let mut m = Mcp::open(&front);
        m.ask(1, "create", create(&json!("heads:"), "/kept"));
        arrived.recv_timeout(WAIT).unwrap();
        signed_cli(&f, &["revoke", "grant"], &[&given]);
        gate.open();
        let answer = m.receive();
        let result = &answer["result"]["structuredContent"];
        assert!(
            result["request_id"].is_string() && result["id"].is_string(),
            "{answer}"
        );
        let list = m.call("list", json!({}));
        assert_eq!(list["children"][0]["id"], result["id"]);
    });
}

/// A document in a repository with 70 concurrent tree heads. The next base of an edit then
/// needs frontier.heads. Other reads evict its reference first.
#[test]
fn known_commit_with_an_evicted_next_base() {
    deve();
    run_within(LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (here, arrived) = mpsc::channel();
        let gate = Gate::default();
        let opened = gate.clone();
        let edited = AtomicUsize::new(0);
        let (front, _) = behind(&mut f, move |s| {
            match method(s).as_str() {
                // The first is the write of the text, the second the edit.
                "doc.edit" => {
                    edited.fetch_add(1, SeqCst);
                }
                "frontier.heads" if edited.load(SeqCst) > 1 => {
                    if edited.swap(9, SeqCst) == 2 {
                        here.send(()).unwrap();
                    }
                    opened.pass();
                }
                _ => {}
            }
            Fate::Pass
        });
        let host = f.start();
        bot(&f, "7776000");
        let mut owner = host.client().await.0;
        make(&f, &mut owner, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let first = make(&f, &mut owner, 301, NodeKind::Doc, NodeId::ROOT, "n", &[]).await;
        drop((owner, host));
        let more = namesakes(&f, first, &[NodeKind::Doc; 70], 100);
        let host = f.start();
        let mut owner = host.client().await.0;
        let mut heads = Vec::new();
        for entry in more {
            heads.push(committed(
                owner.call(&Call::EntrySubmit(entry)).await.unwrap(),
            ));
        }
        let mut m = Mcp::open(&front);
        let read = m.call("read", json!({"path":"/doc"}));

        assert!(read["version"].as_str().unwrap().starts_with("held:"));
        let wrote = m.call(
            "write",
            json!({"path":"/doc","version":read["version"],"text":"# List\n"}),
        );
        assert!(wrote["intent"].is_string(), "{wrote}");
        let edit = json!([{"old":"# List\n","new":"# List\n- item\n"}]);
        let args = json!({"path":"/doc","version":wrote["version"],"edits":edit});
        m.ask(7, "edit", args.clone());
        arrived.recv_timeout(WAIT).unwrap();
        let mut n = 0;
        'all: for (i, a) in heads.iter().enumerate() {
            for b in &heads[..i] {
                let at: Frontier = [*a, *b].into_iter().collect();
                let call = Call::TreeList(wire::TreeList {
                    branch: BranchId::MAIN,
                    parent: NodeId::ROOT,
                    at: At::Frontier(at),
                    page: None,
                });
                assert!(matches!(
                    owner.call(&call).await.unwrap(),
                    deve_protocol::client::Response::Result(_)
                ));
                n += 1;
                if n == 200 {
                    break 'all;
                }
            }
        }
        gate.open();
        let answer = m.receive();
        let result = &answer["result"]["structuredContent"];
        assert!(
            result["intent"].is_string() && result["unavailable"]["count"].as_u64().unwrap() > 64,
            "{answer}"
        );
        assert_eq!(result["request_id"], m.call("edit", args)["request_id"]);
        assert_eq!(
            m.call("read", json!({"path":"/doc"}))["text"],
            "# List\n- item\n"
        );
    });
}

/// The answer of a commit is lost, and there is no new session: the key went meanwhile.
#[test]
fn lost_commit_and_no_new_session() {
    deve();
    run_within(LONG, async {
        for case in 0..3 {
            let mut f = Fixture::initialized();
            agent(&f);
            let lost = AtomicBool::new(false);
            let folder = f.device.join("agents/bot");
            let away = f.base.path().join("away");
            let (front, _) = behind(&mut f, move |s| match method(s).as_str() {
                "doc.create" if !lost.swap(true, SeqCst) => Fate::Lose,
                "session.bind" if lost.load(SeqCst) && case == 0 => {
                    let _ = std::fs::rename(&folder, &away);
                    Fate::Cut
                }
                // The host holds the store and answers nobody any more.
                "hello" if lost.load(SeqCst) && case == 2 => Fate::Cut,
                "hello" if lost.load(SeqCst) && case == 1 => answered(
                    s,
                    &Error::IncompatibleClient(wire::IncompatibleDetail {
                        reason: wire::IncompatibleReason::Version(wire::SupportedVersions {
                            supported: vec![2],
                        }),
                    }),
                ),
                _ => Fate::Pass,
            });
            let _host = f.start();
            bot(&f, "7776000");
            let mut m = Mcp::open(&front);
            let answer = m.call("create", create(&json!("heads:"), "/kept"));
            assert_eq!(answer["code"], "unsettled", "{case}: {answer}");
            assert!(answer["cause"].is_string());
            if case == 0 {
                std::fs::rename(f.base.path().join("away"), f.device.join("agents/bot")).unwrap();
            }
            let mut direct = Mcp::open(&f);
            assert_eq!(
                direct.call("list", json!({}))["children"][0]["name"],
                "kept"
            );
            let replay = direct.call("create", create(&json!("heads:"), "/kept"));
            assert!(replay["id"].is_string(), "{replay}");
            assert_eq!(answer["request_id"], replay["request_id"]);
        }
    });
}

/// The host refuses an edit, and what the adapter reads after that is refused too.
#[test]
fn conflict_with_a_failed_read() {
    deve();
    run_within(LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let edited = AtomicBool::new(false);
        let (front, _) = behind(&mut f, move |s| match method(s).as_str() {
            "doc.edit" => {
                edited.store(true, SeqCst);
                Fate::Pass
            }
            "view.get" if edited.load(SeqCst) => {
                answered(s, &Error::ResourceExhaustedVersions(Empty {}))
            }
            _ => Fate::Pass,
        });
        let host = f.start();
        bot(&f, "7776000");
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, NodeId::ROOT, "d", &[]).await;
        let old = splice(&f, &mut peer, 4, node(doc), doc, (0, 0), "abc").await;
        splice(&f, &mut peer, 5, node(doc), old, (0, 3), "gone").await;
        let args = json!({"path":"/d","version":format!("heads:{}",deve_app::session::spelled(&old)),"text":"xyz"});
        let answer = Mcp::open(&front).call("write", args);
        assert_eq!(answer["code"], "BaseConflict:RunBroken", "{answer}");
        assert_eq!(answer["hunks"][0]["range"], json!([0, 3]));
        assert!(answer["hunks"][0].get("text").is_none());
    });
}

/// Standard output is gone while a call runs, and the client keeps standard input open.
#[test]
fn the_process_ends_when_its_reader_is_gone() {
    deve();
    run_within(LONG, async {
        let f = Fixture::initialized();
        agent(&f);
        let _host = f.start();
        let mut child = f
            .command(&["mcp", "--agent", "bot"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{}}}}"#
        )
        .unwrap();
        let mut s = String::new();
        out.read_line(&mut s).unwrap();
        drop(out);
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"list"}}}}"#
        )
        .unwrap();
        common::until(Instant::now() + WAIT, || {
            child.try_wait().unwrap().is_some()
        });
        assert!(!child.wait().unwrap().success());
        drop(stdin);
    });
}

#[test]
fn next_call_rebinds_but_never_under_a_replacement_key() {
    deve();
    run_within(LONG, async {
        let f = Fixture::initialized();
        agent(&f);
        let _host = f.start();
        let mut m = Mcp::open(&f);
        assert_eq!(m.call("list", json!({}))["children"], json!([]));
        // Calls go on during the grant. After ten idle seconds the adapter would drop its
        // connection, and the call below would already bind again.
        std::thread::scope(|s| {
            let grant = s.spawn(|| bot(&f, "7776000"));
            while !grant.is_finished() {
                assert_eq!(m.call("list", json!({}))["children"], json!([]));
                std::thread::sleep(Duration::from_millis(200));
            }
            grant.join().unwrap();
        });
        let args = create(&json!("heads:"), "/first");
        assert_eq!(m.call("create", args.clone())["code"], "AuthorNotBound");
        let made = m.call("create", args.clone());
        assert!(made["id"].is_string(), "{made}");
        assert_eq!(
            m.call("read", json!({"path":"/missing"}))["code"],
            "PathNotFound"
        );
        std::fs::rename(f.device.join("agents/bot"), f.base.path().join("away")).unwrap();
        agent(&f);
        bot(&f, "7776000");
        assert_eq!(m.call("create", args)["code"], "DeviceKeyUnavailable");
    });
}
