//! Lose each reply after the writer has settled the request. Restart with
//! two clients and wait for both copies of the write before forwarding either.
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};

fn rows(f: &Fixture) -> (usize, usize) {
    let db = f.open();
    let counts = (
        db.test_read().unwrap().ops().unwrap().len(),
        db.table_rows("requests").unwrap().len(),
    );
    db.close().unwrap();
    counts
}

#[test]
fn killed_and_replayed_twice() {
    common::writes::with_cli_within(common::owner::LONG, async {
        let mut f = Fixture::initialized();
        agent(&f);
        let (signal, wait) = mpsc::channel();
        let (resume, go) = mpsc::channel();
        let go = Mutex::new(go);
        let losing = std::sync::atomic::AtomicBool::new(false);
        let writes = AtomicUsize::new(0);
        let (front, seen) = behind(&mut f, move |s| {
            let call: Value = serde_json::from_str(s).unwrap();
            if call["method"] == "request.status" && losing.swap(false, Ordering::SeqCst) {
                signal.send("lost").unwrap();
                return Fate::Hold;
            }
            if call["params"].get("digest").is_some() && !method(s).starts_with("request.") {
                if writes.fetch_add(1, Ordering::SeqCst).is_multiple_of(3) {
                    losing.store(true, Ordering::SeqCst);
                    return Fate::Lose;
                }
                signal.send("retry").unwrap();
                go.lock().unwrap().recv_timeout(common::WAIT).unwrap();
            }
            Fate::Pass
        });
        let host = f.start();
        bot(&f, "7776000");
        drop(host);
        for tool in ["create", "write", "edit", "move", "delete", "undo"] {
            let host = f.start();
            let mut setup = Mcp::open(&f);
            let path = format!("/{tool}");
            let root = setup.call("list", json!({}));
            let new = create(&root["version"], &path);
            let args = if tool == "create" {
                new
            } else {
                let doc = setup.call("create", new);
                let mut args = json!({"id":doc["id"],"version":doc["version"]});
                match tool {
                    "write" => args["text"] = json!("new"),
                    "edit" | "undo" => {
                        let wrote = setup.call(
                            "write",
                            json!({"id":doc["id"],"version":doc["version"],"text":"old"}),
                        );
                        args["version"] = wrote["version"].clone();
                        if tool == "undo" {
                            args.as_object_mut().unwrap().remove("id");
                            args["intent"] = wrote["intent"].clone();
                        } else {
                            args["edits"] = json!([{"old":"old","new":"new"}]);
                        }
                    }
                    "move" => args["name"] = json!("moved"),
                    "delete" => (),
                    _ => unreachable!(),
                }
                args
            };
            drop((setup, host));
            let before = rows(&f);
            let host = f.start();
            let mut lost = Mcp::open(&front);
            lost.ask(1, tool, args.clone());
            // Lose closes the stream only when the host answers. A second
            // status proves the adapter has observed that close.
            assert_eq!(wait.recv_timeout(common::WAIT).unwrap(), "lost", "{tool}");
            lost.child.kill().unwrap();
            lost.killed = true;
            drop((lost, host));
            let after = rows(&f);
            assert!(after.0 > before.0, "{tool}");
            assert_eq!(after.1, before.1 + 1);
            let host = f.start();
            let mut a = Mcp::open(&front);
            let mut b = Mcp::open(&front);
            a.ask(1, tool, args.clone());
            b.ask(1, tool, args);
            for _ in 0..2 {
                assert_eq!(wait.recv_timeout(common::WAIT).unwrap(), "retry");
            }
            for _ in 0..2 {
                resume.send(()).unwrap();
            }
            let result = a.answer();
            assert_eq!(result, b.answer());
            let calls = seen.calls();
            let sent: Vec<_> = calls
                .iter()
                .filter(|c| {
                    c["params"].get("digest").is_some()
                        && !c["method"].as_str().unwrap().starts_with("request.")
                })
                .rev()
                .take(3)
                .collect();
            assert_eq!(sent.len(), 3);
            for call in sent {
                assert_eq!(call["params"]["request_id"], result["request_id"]);
                assert_eq!(call["params"]["intent"], result["intent"]);
            }
            assert!(result["intent"].is_string(), "{result}");
            drop((a, b, host));
            assert_eq!(rows(&f), after, "{tool}");
        }
    });
}
