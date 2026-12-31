//! MCP over real pipes, with a separate host and owner.
#![cfg(unix)]
#[allow(dead_code)]
mod common;
use common::{
    Fixture, deve,
    host::run,
    reads::{make, node, splice},
    writes::commits,
};
use deve_model::{NodeId, NodeKind};
use rmcp::{
    ClientLifecycleMode, ClientServiceExt,
    model::{CallToolRequestParams, ProtocolVersion},
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

fn ask_agent(f: &Fixture, name: &str) -> Command {
    let mut command = Command::new(deve());
    command
        .args(["agent", "create", name, "--device-dir"])
        .arg(&f.device);
    command
}

fn agent(f: &Fixture) {
    assert!(ask_agent(f, "bot").output().unwrap().status.success());
}

#[cfg(feature = "owner")]
#[path = "mcp/parity.rs"]
mod parity;
#[cfg(feature = "owner")]
#[path = "mcp/recovery.rs"]
mod recovery;
#[cfg(feature = "owner")]
use common::{
    cli::{ask, done},
    owner::{id, root_path, seal_root, tells, with_passphrase},
    writes::tell,
};

#[cfg(feature = "owner")]
fn signed_cli(f: &Fixture, words: &[&str], args: &[&str]) -> Value {
    if !root_path(f).exists() {
        seal_root(f);
    }
    let mut command = ask(f, words, args);
    command.arg("--root").arg(root_path(f));
    with_passphrase(&mut command);
    let told = tells(command);
    assert_eq!(told.exit, 0, "{told:?}");
    told.last["result"].clone()
}

#[cfg(feature = "owner")]
fn rights(f: &Fixture, key: &str, author: &str, lease: &str) -> String {
    signed_cli(
        f,
        &["grant"],
        &[
            "--device",
            key,
            "--author",
            author,
            "--caps",
            "text,tree,undo_own",
            "--proposals",
            "none",
            "--lease",
            lease,
            "--label",
            "bot",
        ],
    )["op"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[cfg(feature = "owner")]
fn bot(f: &Fixture, lease: &str) -> String {
    let key = DeviceKey::open(&f.device.join("agents/bot")).unwrap();
    rights(
        f,
        &id(key.public_key()),
        &format!("{}:agent:bot", "06".repeat(32)),
        lease,
    )
}

#[cfg(feature = "owner")]
#[path = "mcp/after_send.rs"]
mod after_send;

#[cfg(feature = "owner")]
#[path = "mcp/authority.rs"]
mod authority;
#[cfg(feature = "owner")]
#[path = "mcp/replay_after_kill.rs"]
mod replay_after_kill;
struct Mcp {
    child: Child,
    output: BufReader<ChildStdout>,
    modern: bool,
    killed: bool,
}

impl Mcp {
    fn open(f: &Fixture) -> Self {
        Self::start(f, false)
    }
    fn start(f: &Fixture, modern: bool) -> Self {
        Self::named(f, "bot", modern)
    }
    fn named(f: &Fixture, name: &str, modern: bool) -> Self {
        let mut child = f
            .command(&["mcp", "--agent", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut m = Self {
            child,
            output: BufReader::new(stdout),
            modern,
            killed: false,
        };
        if modern {
            m.send(json!({"jsonrpc":"2.0","id":"discover","method":"server/discover"}));
            let answer = m.receive();
            assert_eq!(answer["result"]["supportedVersions"][0], "2026-07-28");
            return m;
        }
        m.send(json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}));
        assert_eq!(m.receive()["result"]["protocolVersion"], "2025-11-25");
        m.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        m
    }
    fn send(&mut self, mut value: Value) {
        if self.modern && value["method"] != "server/discover" {
            value["params"]["_meta"] =
                json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28"});
        }
        writeln!(self.child.stdin.as_mut().unwrap(), "{value}").unwrap();
    }
    fn receive(&mut self) -> Value {
        let mut s = String::new();
        self.output.read_line(&mut s).unwrap();
        let answer: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(answer["jsonrpc"], "2.0");
        match (answer.get("result"), answer.get("error")) {
            (Some(result), None) => {
                if self.modern {
                    assert_eq!(result["resultType"], "complete");
                }
            }
            (None, Some(error)) => {
                assert!(
                    error["code"].is_i64() && error["message"].is_string(),
                    "{answer}"
                );
            }
            _ => panic!("expected one result or error in {answer}"),
        }
        answer
    }
    fn ask(&mut self, id: u32, tool: &str, args: Value) {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}}));
    }
    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.ask(1, tool, args);
        self.answer()
    }
    fn answer(&mut self) -> Value {
        let response = self.receive();
        assert_eq!(response["id"], 1);
        let result = &response["result"];
        let value = &result["structuredContent"];
        assert_eq!(result["isError"], value.get("code").is_some(), "{response}");
        assert_eq!(
            serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
            *value
        );
        value.clone()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        if std::thread::panicking() {
            let _ = self.child.kill();
        }
        let status = self.child.wait().unwrap();
        if self.killed {
            assert!(!status.success());
            return;
        }
        if !std::thread::panicking() {
            assert!(status.success());
            assert!(self.output.fill_buf().unwrap().is_empty());
        }
    }
}

#[test]
fn sdk_speaks_both_eras() {
    deve();
    run(async {
        let f = Fixture::initialized();
        let _host = f.start();
        agent(&f);
        for mode in [
            ClientLifecycleMode::Initialize,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        ] {
            let transport = TokioChildProcess::new(tokio::process::Command::from(
                f.command(&["mcp", "--agent", "bot"]),
            ))
            .unwrap();
            let client = ().serve_with_lifecycle(transport, mode).await.unwrap();
            let tools = client.list_all_tools().await.unwrap();
            assert!(tools.iter().any(|tool| tool.name == "read"));
            let result = client
                .call_tool(CallToolRequestParams::new("list"))
                .await
                .unwrap();
            assert_eq!(result.structured_content.unwrap()["children"], json!([]));
            client.cancel().await.unwrap();
        }
    });
}

#[test]
fn pinned_pages_across_edits() {
    deve();
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| {
            config.reads.units.nodes = 1;
            config.reads.units.view = 100;
        });
        agent(&f);
        let mut owner = host.client().await.0;
        let op = make(&f, &mut owner, 3, NodeKind::Doc, NodeId::ROOT, "a%2F", &[]).await;
        make(
            &f,
            &mut owner,
            6,
            NodeKind::Dir,
            NodeId::ROOT,
            "later",
            &[op],
        )
        .await;
        let text = "文".repeat(600);
        let inserted = splice(
            &f,
            &mut owner,
            4,
            node(op),
            op,
            (0, 0),
            String::leak(format!("abc\r\n{text}")),
        )
        .await;
        let mut m = Mcp::open(&f);
        let list = m.call("list", json!({}));
        let tail = m.call("list", json!({"cursor":list["cursor"]}));
        assert_eq!(tail["children"][0]["name"], "later", "{tail}");
        assert!(tail.get("cursor").is_none());
        let child = &list["children"][0];
        assert_eq!(child["name"], "a%2F", "{list}");
        let first = m.call("read", json!({"path":"/a%2F","limit":1}));
        assert_eq!(first["text"], "abc\r\n", "{first}");
        splice(&f, &mut owner, 5, node(op), inserted, (5, 1), "z").await;
        let next = &first["cursor"];
        let wrong = m.call("read", json!({"id":child["id"],"limit":1,"cursor":next}));
        assert_eq!(wrong["code"], "PageCursorInvalid");
        let second = m.call("read", json!({"path":"/a%2F","limit":1,"cursor":next}));
        assert!(second["text"].is_string(), "{first} {second}");
        let last = m.call(
            "read",
            json!({"path":"/a%2F","limit":1,"cursor":second["cursor"]}),
        );
        assert_eq!(second["text"].as_str().unwrap().len(), 1023);
        assert_eq!(
            second["text"].as_str().unwrap().to_owned() + last["text"].as_str().unwrap(),
            text
        );
        assert_eq!(
            m.call(
                "read",
                json!({"id":child["id"],"version":first["version"],"limit":64})
            )["text"],
            format!("abc\r\n{text}")
        );
        for limit in [0, 65] {
            assert_eq!(
                m.call("read", json!({"id":child["id"],"limit":limit}))["code"],
                "InvalidParams"
            );
        }
        m.ask(7, "read", json!({"path":"/a%2F","unknown":1}));
        let invalid = m.receive();
        assert_eq!(invalid["error"]["code"], -32602);
        assert!(
            invalid["error"]["message"]
                .as_str()
                .unwrap()
                .contains("unknown field")
        );
        let past = m.call("read", json!({"id":child["id"],"line":99}));
        assert!(past["message"].as_str().unwrap().contains("line"));
        let current = m.call("read", json!({"id":child["id"],"line":2}));
        assert!(current["text"].as_str().unwrap().starts_with('z'));
        assert_eq!(
            m.call("read", json!({"path":"/missing"}))["code"],
            "PathNotFound"
        );
    });
}

#[test]
fn find_in_the_current_text() {
    deve();
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        agent(&f);
        let mut owner = host.client().await.0;
        let op = make(&f, &mut owner, 3, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let body = format!("Sum  α\n🙂Sum  α\n{}sum\tβ\nend", "文".repeat(400));
        let first = splice(&f, &mut owner, 4, node(op), op, (0, 0), String::leak(body)).await;
        let mut m = Mcp::open(&f);
        let hit = m.call(
            "find",
            json!({"path":"/a","text":"Sum  α","line":3,"limit":1}),
        );
        assert_eq!(hit["stage"], "exact");
        assert_eq!(
            hit["places"],
            json!([{
                "row":2,"column":2,"end_row":2,"end_column":8,"text":"🙂Sum  α"
            }])
        );
        let id = &hit["id"];
        let folded = m.call("find", json!({"id":id,"text":"SUM β END"}));
        assert_eq!(folded["stage"], "folded");
        let place = &folded["places"][0];
        assert_eq!(place["row"], 3);
        assert_eq!(place["column"], 401);
        assert_eq!(place["end_row"], 4);
        assert_eq!(place["end_column"], 4);
        let preview = place["text"].as_str().unwrap();
        assert!(preview.ends_with("sum\tβ") && preview.chars().count() <= 200);
        splice(&f, &mut owner, 5, node(op), first, (0, 0), "north\n").await;
        let near = m.call("find", json!({"id":id,"text":"nortx"}));
        assert_eq!(near["stage"], "near");
        assert_eq!(near["places"][0]["text"], "north");
        assert_ne!(near["version"], hit["version"]);
        assert_eq!(near["version"], m.call("read", json!({"id":id}))["version"]);
        let miss = m.call("find", json!({"id":id,"text":"XYZ"}));
        assert_eq!(miss["stage"], "none");
        assert_eq!(miss["places"], json!([]));
        assert_eq!(
            m.call("find", json!({"id":id,"text":""}))["code"],
            "InvalidParams"
        );
    });
}

#[test]
fn edit_selects_one_start_on_a_line() {
    deve();
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        agent(&f);
        grant(&f, &host, 6, 0).await;
        let mut m = Mcp::open(&f);
        let root = m.call("list", json!({}));
        let doc = m.call("create", create(&root["version"], "/a"));
        let written = m.call(
            "write",
            json!({"id":doc["id"],"version":doc["version"],"text":"aaa\r\n文aa\nend\naa\nend"}),
        );
        let replace =
            |edits: Value| json!({"path":"/a","version":written["version"],"edits":edits});
        for line in [1, 3, 9] {
            let bad = replace(json!([{"old":"aa","new":"?","line":line}]));
            assert_eq!(m.call("edit", bad)["code"], "OldTextNotUnique");
        }
        let changes = replace(json!([
            {"old":"aa\nend","new":"last","line":4},
            {"old":"aa","new":"first","line":2}
        ]));
        let receipt = m.call("edit", changes.clone());
        assert!(receipt["intent"].is_string(), "{receipt}");
        assert_eq!(m.call("edit", changes), receipt);
        drop(m);
        assert_eq!(
            Mcp::open(&f).call("read", json!({"path":"/a"}))["text"],
            "aaa\r\n文first\nend\nlast"
        );
    });
}

#[test]
fn edit_across_lf_retries_by_the_same_scalar_splices() {
    deve();
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        agent(&f);
        grant(&f, &host, 6, 0).await;
        drop(host);

        let persisted = || {
            let db = f.open();
            let ops = db.test_read().unwrap().ops().unwrap();
            let requests = db.table_rows("requests").unwrap();
            db.close().unwrap();
            (ops, requests)
        };
        let host = common::ready(&f, deve());
        let mut m = Mcp::open(&f);
        let root = m.call("list", json!({}));
        let doc = m.call("create", create(&root["version"], "/a"));
        let written = m.call(
            "write",
            json!({"id":doc["id"],"version":doc["version"],"text":"αx\r\nx\r\nx\r\nx\ne\u{301}"}),
        );
        let replace =
            |edits: &[Value]| json!({"id":doc["id"],"version":written["version"],"edits":edits});
        let mut edits = [
            json!({"old":"\nx","new":"\n四","line":3}),
            json!({"old":"\nx","new":"\n二","line":1}),
            json!({"old":"\nx","new":"\n三","line":2}),
            json!({"old":"α","new":"首","line":999}),
            json!({"old":"e\u{301}","new":"末","line":1}),
        ];
        let receipt = m.call("edit", replace(&edits));
        assert!(receipt["intent"].is_string(), "{receipt}");
        // Unique literals need no hint. Neither hints nor order enter a request.
        edits[3].as_object_mut().unwrap().remove("line");
        edits[4]["line"] = json!(5);
        edits.reverse();
        drop(m);
        drop(host);

        // Both product processes have exited. A new host reopens the same store.
        let once = persisted();
        let host = common::ready(&f, deve());
        let mut retry = Mcp::open(&f);
        assert_eq!(retry.call("edit", replace(&edits)), receipt);
        drop(retry);
        let read = Mcp::open(&f).call("read", json!({"path":"/a"}));
        assert_eq!(read["text"], "首x\r\n二\r\n三\r\n四\n末");
        assert_eq!(read["version"], receipt["version"]);
        drop(host);
        assert_eq!(persisted(), once);
    });
}

#[test]
fn host_key_cannot_be_an_agent() {
    deve();
    run(async {
        let f = Fixture::initialized();
        let _host = f.start();
        agent(&f);
        std::fs::copy(
            f.device.join("device.key"),
            f.device.join("agents/bot/device.key"),
        )
        .unwrap();
        let mut m = Mcp::open(&f);
        let error = m.call("list", json!({}));
        assert_eq!(error["code"], "CommandNeedsHostSession");
        let hint = error["message"].as_str().unwrap();
        for expected in ["Stop", "owner", "agents/", "restart"] {
            assert!(hint.contains(expected));
        }
        assert!(!hint.contains("PRIVATE KEY"));
    });
}

#[test]
fn a_cancelled_write_stays_cancelled_when_the_id_is_reused() {
    common::writes::with_cli(async {
        for modern in [false, true] {
            let mut f = Fixture::initialized();
            agent(&f);
            let relay = common::writes::Gate::new(&mut f, "view.get");
            let host = f.start();
            grant(&f, &host, 6, 0).await;
            let mut setup = Mcp::start(&f, modern);
            let root = setup.call("list", json!({}));
            let doc = setup.call("create", create(&root["version"], "/queued"));
            assert!(doc["id"].is_string(), "{doc}");
            drop(setup);

            // No tool can run past the read. The ping tells us that the
            // reader saw the cancellation and the second call under ID 2.
            let mut m = Mcp::start(&relay.front, modern);
            let read = json!({"id":doc["id"]});
            let write = |text: &str| json!({"id":doc["id"],"version":doc["version"],"text":text});
            m.ask(1, "read", read.clone());
            relay.arrived();
            m.ask(2, "write", write("cancelled"));
            m.ask(3, "unknown", json!({}));
            m.ask(4, "edit", json!([]));
            m.send(
                json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}),
            );
            m.ask(2, "write", write("kept"));
            m.send(json!({"jsonrpc":"2.0","id":"ready","method":"ping"}));
            let first = m.receive();
            relay.open();
            assert_eq!(first["id"], "ready", "{first}");
            assert_eq!(m.answer()["text"], "");
            for id in [3, 4] {
                let invalid = m.receive();
                assert_eq!(invalid["id"], id, "{invalid}");
                assert_eq!(invalid["error"]["code"], -32602);
            }
            let stored = m.receive();
            assert_eq!(stored["id"], 2);
            assert_eq!(stored["result"]["isError"], false, "{stored}");
            let page = m.call("read", read);
            assert_eq!(
                page["version"],
                stored["result"]["structuredContent"]["version"]
            );
            assert_eq!(page["text"], "kept");
            drop(m);
            assert_eq!(common::writes::sent(&relay.seen).len(), 1);
            drop(host);
            let db = f.open();
            // The device grant, agent grant, creation and just one write.
            assert_eq!(db.table_rows("requests").unwrap().len(), 4);
            db.close().unwrap();
        }
    });
}

#[test]
fn moved_path_and_cancel_while_reading() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        let relay = common::writes::Gate::new(&mut f, "view.get");
        let _host = f.start();
        commits(&f, &["doc", "create"], &["--path", "/old"]);
        let mut m = Mcp::open(&relay.front);
        m.ask(1, "read", json!({"path":"/old"}));
        relay.arrived();
        m.ask(2, "list", json!({}));
        m.send(
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}),
        );
        commits(
            &f,
            &["tree", "rename"],
            &["--path", "/old", "--name", "new"],
        );
        m.send(json!({"jsonrpc":"2.0","id":"barrier","method":"ping"}));
        assert_eq!(m.receive()["id"], "barrier");
        relay.open();
        assert_eq!(
            m.receive()["result"]["structuredContent"]["code"],
            "PathNotFound"
        );
        assert_eq!(m.call("list", json!({}))["children"][0]["name"], "new");
    });
}

use common::{
    host::{
        Host,
        grant::{grant_op, signed},
    },
    reads::committed,
    relay::{Fate, behind, method},
};
#[cfg(feature = "owner")]
use deve_app::device::Domain;
use deve_app::device::{DeviceKey, KeyStore};
#[cfg(feature = "owner")]
use deve_model::IntentId;
use deve_model::{ActorId, ActorKind, Payload, wire::Call};

async fn grant(f: &Fixture, host: &Host<'_>, n: u8, lease: u64) {
    let key = DeviceKey::open(&f.device.join("agents/bot")).unwrap();
    let mut op = grant_op(f.repo, key.public_key(), n, [f.genesis()].into());
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.authors[0].actor = ActorId([6; 32]);
    g.authors[0].kind = ActorKind::Agent;
    g.lease_term = lease;
    let frame = signed(&op);
    committed(
        host.client()
            .await
            .0
            .call(&Call::EntrySubmit(f.entry(n, &frame)))
            .await
            .unwrap(),
    );
}

fn create(version: &Value, path: &str) -> Value {
    json!({"path":path,"kind":"document","version":version})
}

#[cfg(feature = "owner")]
fn replay(m: &mut Mcp, tool: &str, args: Value) -> Value {
    let first = m.call(tool, args.clone());
    assert!(
        first["intent"].is_string() && first["version"].is_string(),
        "{tool} {first}"
    );
    assert_eq!(first, m.call(tool, args));
    first
}

#[cfg(feature = "owner")]
#[test]
fn mcp_all_writes_replay_at_the_original_cut() {
    common::writes::with_cli_within(common::owner::LONG, async {
        for modern in [false, true] {
            let f = Fixture::initialized();
            agent(&f);
            let host = f.start();
            bot(&f, "7776000");
            let mut m = Mcp::start(&f, modern);
            m.send(json!({"jsonrpc":"2.0","id":"tools","method":"tools/list","params":{}}));
            let listed = m.receive();
            let mut names: Vec<_> = listed["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap())
                .collect();
            names.sort_unstable();
            assert_eq!(
                names,
                [
                    "create", "delete", "edit", "find", "list", "move", "read", "undo", "write"
                ]
            );
            let root = m.call("list", json!({}));
            let new = create(&root["version"], "/note");
            let doc = replay(&mut m, "create", new.clone());
            let write = json!({"id":doc["id"],"version":doc["version"],"text":"\u{feff}a文\r\n🙂"});
            let written = replay(&mut m, "write", write);
            let found = m.call("find", json!({"id":doc["id"],"text":"🙂"}));
            assert_eq!(found["version"], written["version"]);
            assert_eq!(found["places"][0]["row"], 2);
            let edit = json!({"path":"/note","version":written["version"],"edits":[{"old":"🙂","new":"!"},{"old":"a文","new":"xyz"}]});
            let edited = replay(&mut m, "edit", edit.clone());
            assert_eq!(
                m.call("read", json!({"path":"/note"}))["text"],
                "\u{feff}xyz\r\n!"
            );
            let same = replay(
                &mut m,
                "write",
                json!({"path":"/note","text":"\u{feff}xyz\r\n!","version":edited["version"]}),
            );
            assert_eq!(same["already_achieved"], true);
            let undo = replay(
                &mut m,
                "undo",
                json!({"version":edited["version"],"intent":edited["intent"]}),
            );
            assert!(undo["visible_changed"].is_array());
            assert_eq!(m.call("edit", edit), edited);
            assert_eq!(
                m.call("read", json!({"id":doc["id"]}))["text"],
                "\u{feff}a文\r\n🙂"
            );
            let dir = replay(
                &mut m,
                "create",
                json!({"parent":deve_app::session::spelled(&NodeId::ROOT),"name":"d","kind":"directory","version":undo["version"]}),
            );
            let moved = replay(
                &mut m,
                "move",
                json!({"id":doc["id"],"version":dir["version"],"to_path":"/d"}),
            );
            let named = replay(
                &mut m,
                "move",
                json!({"path":"/d/note","version":moved["version"],"name":"next"}),
            );
            let trash = json!({"path":"/d/next","version":named["version"]});
            let deleted = replay(&mut m, "delete", trash.clone());
            assert_eq!(
                m.call("list", json!({"id":dir["id"]}))["children"],
                json!([])
            );
            drop((m, host));
            let _host = f.start();
            let mut m = Mcp::open(&f);
            assert_eq!(m.call("create", new), doc);
            assert_eq!(m.call("delete", trash), deleted);
            assert_eq!(m.call("list", json!({"path":"/d"}))["children"], json!([]));
        }
    });
}

#[cfg(feature = "owner")]
#[test]
fn mcp_refusals_and_conflict_snippets() {
    deve();
    run(async {
        let f = Fixture::initialized();
        agent(&f);
        let host = f.start();
        bot(&f, "7776000");
        let mut m = Mcp::open(&f);
        let doc = m.call("create", create(&json!("heads:"), "/note"));
        let exists = m.call("create", create(&doc["version"], "/note"));
        same_code(
            &exists,
            "NameExists",
            tell(&f, &["doc", "create"], &["--path", "/note"]),
        );
        let base = "文".repeat(240);
        let initial = m.call(
            "write",
            json!({"id":doc["id"],"version":doc["version"],"text":"start"}),
        );
        let read = m.call("read", json!({"path":"/note"}));
        assert_eq!(read["version"], initial["version"]);
        let original = m.call(
            "edit",
            json!({
                "id":read["id"], "version":read["version"],
                "edits":[{"old":read["text"],"new":base}]
            }),
        );
        let old = m.call("read", json!({"path":"/note"}));
        assert_eq!(old["version"], original["version"]);
        let file = f.base.path().join("splices");
        std::fs::write(
            &file,
            serde_json::to_vec(&json!([{"pos":0,"len":240,"text":"person"}])).unwrap(),
        )
        .unwrap();
        let person = commits(
            &f,
            &["doc", "edit"],
            &[
                "--path",
                "/note",
                "--base",
                "tip",
                "--splices",
                file.to_str().unwrap(),
            ],
        );
        let args =
            json!({"path":"/note","version":old["version"],"edits":[{"old":base,"new":"mine"}]});
        let conflict = m.call("edit", args.clone());
        let cli_edit = |base: &str| {
            tell(
                &f,
                &["doc", "edit"],
                &[
                    "--id",
                    doc["id"].as_str().unwrap(),
                    "--base",
                    base,
                    "--splices",
                    file.to_str().unwrap(),
                ],
            )
        };
        std::fs::write(&file, r#"[{"pos":0,"len":240,"text":"mine"}]"#).unwrap();
        same_code(
            &conflict,
            "BaseConflict:RunBroken",
            cli_edit(old["version"].as_str().unwrap()),
        );
        assert_eq!(conflict["code"], "BaseConflict:RunBroken", "{conflict}");
        assert_eq!(conflict["hunks"][0]["reason"], "RunBroken");
        assert_eq!(conflict["hunks"][0]["range"], json!([0, 240]));
        assert_eq!(conflict["hunks"][0]["text"], "文".repeat(200));
        let after = m.call("read", json!({"path":"/note"}));
        assert_eq!(after["text"], "person");
        assert_eq!(after["version"], conflict["version"]);
        let redo = replay(
            &mut m,
            "edit",
            json!({"path":"/note","version":after["version"],"edits":[{"old":"person","new":"redo"}]}),
        );
        assert_eq!(m.call("edit", args), conflict);
        let unknown = format!("heads:{}", "ff".repeat(32));
        let missing = m.call(
            "write",
            json!({"id":doc["id"],"version":unknown,"text":"unsafe"}),
        );
        same_code(&missing, "UnknownBase", cli_edit(&unknown));
        drop((m, host));
        let _host = f.start();
        let mut m = Mcp::open(&f);
        assert_eq!(m.call("read", json!({"path":"/note"}))["text"], "redo");
        let history = done(ask(&f, &["history"], &["--path", "/note"]));
        for receipt in [&initial, &original, &redo] {
            assert!(
                history.contains(&format!(
                    "author {} intent {}",
                    "06".repeat(32),
                    receipt["intent"].as_str().unwrap()
                )),
                "{history}"
            );
        }
        assert!(
            history.contains(&format!(
                "author {} intent {}",
                id(common::host::grant::AUTHOR),
                person["request"]["intent"].as_str().unwrap()
            )),
            "{history}"
        );
        commits(
            &f,
            &["undo"],
            &[
                redo["intent"].as_str().unwrap(),
                "--author",
                &"06".repeat(32),
            ],
        );
        assert_eq!(m.call("read", json!({"path":"/note"}))["text"], "person");
    });
}

#[cfg(feature = "owner")]
fn same_code(answer: &Value, expected: &str, cli: common::writes::Told) {
    assert_eq!(cli.exit, 1, "{cli:?}");
    assert_eq!(cli.code(), expected, "{cli:?}");
    assert_eq!(answer["code"], cli.code(), "{answer}");
}

#[cfg(feature = "owner")]
#[test]
fn mcp_renew_after_signing_refusal() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        // Keep all three hosts at one instant between the expiries.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let tomorrow = (now.as_secs() + 86_400) * 1_000;
        let future = move || Some(tomorrow);
        let host = f.start_with(|_, env| env.clock = Box::new(future));
        let mut m = Mcp::open(&f);
        let new = create(&json!("heads:"), "/one");
        assert_eq!(m.call("create", new.clone())["code"], "AuthorNotBound");
        bot(&f, "1");
        let refused = m.call("create", new.clone());
        assert_eq!(refused["code"], "SigningRefused:LeaseExpired", "{refused}");
        drop((m, host));
        // The CLI now uses the same expired key as its host device.
        let original = f.device.clone();
        f.device = original.join("agents/bot");
        let host = f.start_with(|_, env| env.clock = Box::new(future));
        same_code(
            &refused,
            "SigningRefused:LeaseExpired",
            tell(&f, &["doc", "create"], &["--path", "/one"]),
        );
        drop(host);
        f.device = original;
        let host = f.start_with(|_, env| env.clock = Box::new(future));
        let renewed = bot(&f, "7776000");
        let mut m = Mcp::open(&f);
        let done = replay(&mut m, "create", new);
        assert_ne!(done["request_id"], refused["request_id"]);
        assert_eq!(
            m.call("list", json!({}))["children"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        drop((m, host));
        let ops = common::owner::ledger(&f);
        let created = &ops[&deve_model::OpId(common::writes::node(&done["id"]).0)];
        assert_eq!(id(created.grant.unwrap()), renewed);
    });
}

#[test]
fn mcp_lost_commit_recovers_in_one_call() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        let first = std::sync::atomic::AtomicBool::new(true);
        let (front, seen) = behind(&mut f, move |text| {
            if method(text) == "doc.create"
                && first.swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                Fate::Lose
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        grant(&f, &host, 6, 0).await;
        let mut m = Mcp::open(&front);
        let new = create(&json!("heads:"), "/lost");
        let done = m.call("create", new.clone());
        assert!(done["id"].is_string(), "{done}");
        let calls = seen.calls();
        let writes: Vec<_> = calls
            .iter()
            .filter(|c| c["method"] == "doc.create")
            .collect();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0]["params"], writes[1]["params"]);
        assert_eq!(
            seen.methods()
                .iter()
                .filter(|s| *s == "request.status")
                .count(),
            2
        );
        assert_eq!(m.call("create", new), done);
        assert_eq!(
            m.call("list", json!({}))["children"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    });
}

#[test]
fn mcp_stops_after_three_reconnections() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (front, seen) = behind(&mut f, |s| {
            if method(s) == "doc.create" {
                Fate::Cut
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        grant(&f, &host, 6, 0).await;
        let mut m = Mcp::open(&front);
        let answer = m.call("create", create(&json!("heads:"), "/cut"));
        assert_eq!(answer["code"], "unsettled", "{answer}");
        assert!(answer["request_id"].is_string());
        let attempts: Vec<_> = seen
            .calls()
            .into_iter()
            .filter(|v| v["method"] == "doc.create")
            .collect();
        assert_eq!(attempts.len(), 4);
        assert!(
            attempts
                .iter()
                .all(|v| v["params"] == attempts[0]["params"])
        );
        assert_eq!(m.call("list", json!({}))["children"], json!([]));
    });
}

#[test]
fn mcp_multipart_when_one_message_cannot_hold_the_command() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start_with(|cfg, _| common::upload::short_messages(&mut cfg.limits.wire));
        grant(&f, &host, 6, 0).await;
        let mut m = Mcp::open(&front);
        let doc = m.call("create", create(&json!("heads:"), "/long"));
        let text = "\u{0001}".repeat(48 << 10);
        let written = m.call(
            "write",
            json!({"id":doc["id"],"version":doc["version"],"text":text}),
        );
        assert!(written["intent"].is_string(), "{written}");
        assert!(seen.methods().contains(&"write.begin".to_owned()));
        let read = m.call("read", json!({"path":"/long","limit":64}));
        assert_eq!(read["text"].as_str().map(str::len), Some(text.len()));
    });
}

#[cfg(feature = "owner")]
#[test]
fn mcp_65_heads_read_write_and_restart() {
    deve();
    run(async {
        let f = Fixture::initialized();
        agent(&f);
        let host = f.start();
        bot(&f, "7776000");
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, NodeId::ROOT, "wide", &[]).await;
        let typed = splice(&f, &mut peer, 4, node(doc), doc, (0, 0), "x").await;
        drop((peer, host));
        let store = f.open();
        let op = store.test_read().unwrap().op(&typed).unwrap().unwrap();
        store.close().unwrap();
        let key = DeviceKey::open(&f.device).unwrap();
        let host = f.start();
        let mut peer = host.client().await.0;
        for n in 10..74 {
            let body = deve_ledger::encode(&deve_model::Op {
                intent: IntentId([n; 16]),
                ..op.clone()
            });
            let frame = deve_ledger::encode_frame(&body, &key.sign(Domain::OpSig, &body).unwrap());
            committed(
                peer.call(&Call::EntrySubmit(f.entry(n, &frame)))
                    .await
                    .unwrap(),
            );
        }
        let mut m = Mcp::open(&f);
        let read = m.call("read", json!({"path":"/wide"}));
        assert_eq!(read["text"], "x".repeat(65), "{read}");
        assert!(read["version"].as_str().unwrap().starts_with("held:"));
        let args = json!({"path":"/wide","version":read["version"],"text":"done"});
        let answer = m.call("write", args.clone());
        assert!(answer["intent"].is_string(), "{answer}");
        drop(m);
        let mut m = Mcp::open(&f);
        assert_eq!(m.call("write", args)["code"], "FrontierRefExpired");
        assert_eq!(m.call("read", json!({"path":"/wide"}))["text"], "done");
    });
}

#[test]
fn mcp_recovers_large_conflict_detail() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        let lost = std::sync::atomic::AtomicBool::new(false);
        let (front, seen) = behind(&mut f, move |s| {
            if method(s) == "request.detail"
                && !lost.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                Fate::Lose
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        grant(&f, &host, 6, 0).await;
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, NodeId::ROOT, "cuts", &[]).await;
        let words: Vec<String> = (0..2100).map(|i| format!("w{i:04}")).collect();
        let full = words.join(" ");
        let length = full.len() as u32;
        let old = splice(&f, &mut peer, 4, node(doc), doc, (0, 0), full.leak()).await;
        splice(&f, &mut peer, 5, node(doc), old, (0, length), "gone").await;
        let edits: Vec<Value> = words.iter().map(|s| json!({"old":s,"new":"!"})).collect();
        let args = json!({"path":"/cuts","version":format!("heads:{}",deve_app::session::spelled(&old)),"edits":edits});
        let result = Mcp::open(&front).call("edit", args);
        assert_eq!(result["code"], "BaseConflict:RunBroken");
        let hunks = result["hunks"].as_array().unwrap();
        // Preserve even a zero-width hunk with the reason given by the host.
        assert_eq!(hunks.len(), 2048);
        assert!(result["total_hunks"].as_u64().unwrap() >= words.len() as u64);
        let runs: Vec<_> = hunks
            .iter()
            .filter(|h| h["text"] != "")
            .map(|h| h["text"].as_str().unwrap())
            .collect();
        assert_eq!(runs, words[..runs.len()]);
        assert!(runs.len() >= 2047);
        assert!(hunks.iter().all(|h| h["reason"] == "RunBroken"));
        assert!(
            hunks
                .iter()
                .filter(|h| h["text"] == "")
                .all(|h| h["range"][0] == h["range"][1])
        );
        assert!(
            seen.methods()
                .iter()
                .filter(|s| s.as_str() == "request.detail")
                .count()
                >= 3
        );
        assert_eq!(
            seen.methods()
                .iter()
                .filter(|s| s.as_str() == "doc.edit")
                .count(),
            1
        );
    });
}

#[test]
fn mcp_signing_retry_limit_and_lost_refusal() {
    deve();
    run(async {
        let mut f = Fixture::initialized();
        agent(&f);
        let lost = std::sync::atomic::AtomicBool::new(false);
        let (front, seen) = behind(&mut f, move |s| {
            if method(s) == "doc.create" && !lost.swap(true, std::sync::atomic::Ordering::SeqCst) {
                Fate::Lose
            } else {
                Fate::Pass
            }
        });
        let host = f.start_with(|_, env| env.clock = Box::new(|| Some(1_000)));
        grant(&f, &host, 6, 1).await;
        let mut m = Mcp::open(&front);
        let args = create(&json!("heads:"), "/cut");
        let mut last = Value::Null;
        for n in 0..32 {
            let refusal = m.call("create", args.clone());
            assert_eq!(refusal["code"], "SigningRefused:LeaseExpired");
            assert_ne!(last["request_id"], refusal["request_id"]);
            last = refusal;
            if n == 0 {
                assert_eq!(
                    seen.methods()
                        .iter()
                        .filter(|s| s.as_str() == "doc.create")
                        .count(),
                    1
                );
            }
        }
        grant(&f, &host, 7, 0).await;
        assert_eq!(m.call("create", args), last);
        assert_eq!(
            seen.methods()
                .iter()
                .filter(|s| s.as_str() == "doc.create")
                .count(),
            32
        );
    });
}

#[test]
fn mcp_clock_and_signer_errors_keep_the_first_id() {
    deve();
    run(async {
        use common::relay::answered;
        use deve_model::wire::{Empty, Error};
        let mut f = Fixture::initialized();
        agent(&f);
        let step = std::sync::atomic::AtomicUsize::new(0);
        let (front, seen) = behind(&mut f, move |s| {
            if method(s) != "doc.create" {
                return Fate::Pass;
            }
            match step.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => answered(s, &Error::ClockUnavailable(Empty {})),
                1 => answered(s, &Error::SignRefused(Empty {})),
                2 => answered(s, &Error::CommandNeedsHostSession(Empty {})),
                3 => answered(s, &Error::RequestConflict(Empty {})),
                _ => Fate::Pass,
            }
        });
        let host = f.start();
        grant(&f, &host, 6, 0).await;
        let mut m = Mcp::open(&front);
        let args = create(&json!("heads:"), "/clock");
        let a = m.call("create", args.clone());
        assert_eq!(a["code"], "unsettled", "{a}");
        assert_eq!(m.call("create", args.clone())["code"], "SignRefused");
        let error = m.call("create", args.clone());
        assert_eq!(error["code"], "CommandNeedsHostSession");
        assert!(error["message"].as_str().unwrap().contains("agents/"));
        assert_eq!(m.call("create", args.clone())["code"], "RequestConflict");
        let done = m.call("create", args);
        assert_eq!(a["request_id"], done["request_id"]);
        let calls = seen.calls();
        let writes: Vec<_> = calls
            .iter()
            .filter(|v| v["method"] == "doc.create")
            .collect();
        assert_eq!(writes.len(), 5);
        assert!(writes.iter().all(|v| v["params"] == writes[0]["params"]));
    });
}

#[cfg(feature = "owner")]
#[test]
fn mcp_large_requests_are_not_split() {
    deve();
    run(async {
        let f = Fixture::initialized();
        agent(&f);
        let _host = f.start();
        bot(&f, "7776000");
        let mut m = Mcp::open(&f);
        let doc = m.call("create", create(&json!("heads:"), "/large"));
        let over = m.call(
            "write",
            json!({"id":doc["id"],"version":doc["version"],"text":"x".repeat(16<<20)}),
        );
        assert_eq!(over["code"], "RequestTooLarge");
        assert!(over["message"].as_str().unwrap().contains("Never split"));
        let words: Vec<_> = (0..5001)
            .map(|n| char::from_u32(0x4e00 + n).unwrap().to_string())
            .collect();
        let wrote = m.call(
            "write",
            json!({"id":doc["id"],"version":doc["version"],"text":words.join(".")}),
        );
        let edits: Vec<_> = words.iter().map(|s| json!({"old":s,"new":"x"})).collect();
        let over = m.call(
            "edit",
            json!({"id":doc["id"],"version":wrote["version"],"edits":edits}),
        );
        let file = f.base.path().join("changes");
        let splices: Vec<_> = (0..5001)
            .map(|i| json!({"pos":i*2,"len":1,"text":"x"}))
            .collect();
        std::fs::write(&file, serde_json::to_vec(&splices).unwrap()).unwrap();
        same_code(
            &over,
            "TooManyChanges",
            tell(
                &f,
                &["doc", "edit"],
                &[
                    "--path",
                    "/large",
                    "--base",
                    "tip",
                    "--splices",
                    file.to_str().unwrap(),
                ],
            ),
        );
        assert_eq!(
            m.call("read", json!({"path":"/large","limit":64}))["text"],
            words.join(".")
        );
    });
}

#[test]
fn mcp_unknown_store_outcomes_recheck_the_same_request() {
    deve();
    run(async {
        use common::relay::answered;
        use deve_model::wire::{Error, FatalDetail, FatalOutcome};
        let mut f = Fixture::initialized();
        agent(&f);
        let step = std::sync::atomic::AtomicUsize::new(0);
        let (front, seen) = behind(&mut f, move |s| {
            if method(s) != "doc.create" {
                return Fate::Pass;
            }
            let unknown = FatalDetail {
                outcome: Some(FatalOutcome::Unknown),
            };
            match step.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0..=3 => answered(s, &Error::CounterOverflow(unknown)),
                4..=5 => answered(s, &Error::StoreCorrupt(unknown)),
                _ => Fate::Pass,
            }
        });
        let host = f.start();
        grant(&f, &host, 6, 0).await;
        let mut m = Mcp::open(&front);
        let args = create(&json!("heads:"), "/unknown");
        let a = m.call("create", args.clone());
        assert_eq!(a["code"], "unsettled", "{a}");
        let stop = m.call("create", args.clone());
        assert_eq!(stop["code"], "StoreCorrupt");
        assert_eq!(stop["unsettled"], true);
        assert_eq!(stop["request_id"], a["request_id"]);
        assert!(stop["message"].as_str().unwrap().contains("backup"));
        let done = m.call("create", args);
        assert!(done["id"].is_string(), "{done}");
        assert_eq!(a["request_id"], done["request_id"]);
        let calls = seen.calls();
        let writes: Vec<_> = calls
            .iter()
            .filter(|v| v["method"] == "doc.create")
            .collect();
        assert_eq!(writes.len(), 7);
        assert!(writes.iter().all(|v| v["params"] == writes[0]["params"]));
        assert_eq!(
            seen.methods()
                .iter()
                .filter(|m| *m == "request.status")
                .count(),
            7
        );
    });
}

#[cfg(feature = "owner")]
#[test]
fn three_mib_while_the_owner_edits() {
    common::writes::with_cli_within(common::owner::LONG, async {
        let f = Fixture::initialized();
        let _host = f.start();
        agent(&f);
        commits(&f, &["doc", "create"], &["--path", "/pages"]);
        let body = "文".repeat(1 << 20);
        let file = f.base.path().join("insert");
        std::fs::write(
            &file,
            serde_json::to_vec(&json!([{"pos":0,"len":0,"text":body}])).unwrap(),
        )
        .unwrap();
        let args = [
            "--path",
            "/pages",
            "--base",
            "tip",
            "--splices",
            file.to_str().unwrap(),
        ];
        commits(&f, &["doc", "edit"], &args);
        let mut m = Mcp::open(&f);
        let mut query = json!({"path":"/pages","limit":64});
        let mut version = Value::Null;
        let mut text = String::new();
        for i in 0..49 {
            let page = m.call("read", query.clone());
            if i == 0 {
                version = page["version"].clone();
            }
            assert_eq!(page["version"], version);
            let part = page["text"].as_str().unwrap();
            assert!(part.len() <= 65536);
            text.push_str(part);
            if i == 0 || i == 24 {
                std::fs::write(
                    &file,
                    serde_json::to_vec(&json!([{"pos":999999-i,"len":1,"text":"x"}])).unwrap(),
                )
                .unwrap();
                commits(&f, &["doc", "edit"], &args);
            }
            if i == 48 {
                assert!(page.get("cursor").is_none());
            } else {
                assert!(page["cursor"].is_string());
                query["cursor"] = page["cursor"].clone();
            }
        }
        assert!(text == body);
        assert_ne!(m.call("read", json!({"path":"/pages"}))["version"], version);
    });
}
