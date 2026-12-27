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

fn agent(f: &Fixture) {
    assert!(
        Command::new(deve())
            .args(["agent", "create", "bot", "--device-dir"])
            .arg(&f.device)
            .output()
            .unwrap()
            .status
            .success()
    );
}

struct Mcp(Child, BufReader<ChildStdout>);

impl Mcp {
    fn open(f: &Fixture) -> Self {
        let mut child = f
            .command(&["mcp", "--agent", "bot"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut m = Self(child, BufReader::new(stdout));
        m.send(json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}));
        assert_eq!(m.receive()["result"]["protocolVersion"], "2025-11-25");
        m.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        m
    }
    fn send(&mut self, value: Value) {
        writeln!(self.0.stdin.as_mut().unwrap(), "{value}").unwrap();
    }
    fn receive(&mut self) -> Value {
        let mut s = String::new();
        self.1.read_line(&mut s).unwrap();
        serde_json::from_str(&s).unwrap()
    }
    fn ask(&mut self, id: u32, tool: &str, args: Value) {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}}));
    }
    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.ask(1, tool, args);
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
        drop(self.0.stdin.take());
        if std::thread::panicking() {
            let _ = self.0.kill();
        }
        let status = self.0.wait().unwrap();
        if !std::thread::panicking() {
            assert!(status.success());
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
        let current = m.call("read", json!({"id":child["id"],"line":2}));
        assert!(current["text"].as_str().unwrap().starts_with('z'));
        assert_eq!(
            m.call("read", json!({"path":"/missing"}))["code"],
            "PathNotFound"
        );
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
