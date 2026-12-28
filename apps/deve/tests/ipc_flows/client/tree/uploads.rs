//! Force both a tree command and a document onto the upload path.
use super::*;
use std::sync::Mutex;

pub(super) async fn wide(f: &Fixture) -> OpId {
    let created = {
        let host = f.start();
        let mut p = peer(&host).await;
        make_doc(f, &mut p, "").await
    };
    let store = f.open();
    let op = store.test_read().unwrap().op(&created).unwrap().unwrap();
    store.close().unwrap();
    let key = DeviceKey::open(&f.device).unwrap();

    let host = f.start();
    let mut p = peer(&host).await;
    // A branch with 65 concurrent heads requires an upload even
    // for a short name. Each creation starts at the empty tree.
    for n in 10..74 {
        let body = deve_ledger::encode(&Op {
            intent: IntentId([n; 16]),
            ..op.clone()
        });
        let frame = deve_ledger::encode_frame(&body, &key.sign_op_body(&body).unwrap());
        committed(
            p.call(&Call::EntrySubmit(f.entry(n, &frame)))
                .await
                .unwrap(),
        );
    }

    created
}

#[test]
fn a_document_turn_between_tree_parts() {
    run(advance(false));
}

#[test]
fn a_tree_retry_waits_for_the_document_upload() {
    run(advance(true));
}

async fn advance(collide: bool) {
    let mut f = Fixture::initialized();
    let doc = wide(&f).await;
    let (first, begun) = oneshot::channel();
    let first = Mutex::new(Some(first));
    let (second, editing) = oneshot::channel();
    let second = Mutex::new(Some(second));
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let (front, traffic) = behind(&mut f, move |s| {
        if method(s) == "write.begin" {
            if let Some(tx) = first.lock().unwrap().take() {
                tx.send(()).unwrap();
                wait.lock().unwrap().recv_timeout(common::WAIT).unwrap();
                if collide {
                    return relay::answered(
                        s,
                        &Error::AssemblyLimit(AssemblyLimitDetail {
                            limit: AssemblyLimitKind::Host,
                        }),
                    );
                }
            } else if collide && let Some(tx) = second.lock().unwrap().take() {
                tx.send(()).unwrap();
                wait.lock().unwrap().recv_timeout(common::WAIT).unwrap();
            }
        }
        Fate::Pass
    });
    let host = f.start();
    let app = Shell::new(&front);
    let mut w = app.open(doc, 64, false).await;
    let mut t = open(&app).await;
    let start = traffic.methods().len();
    let id = t
        .submit(create(NodeId::ROOT, NodeKind::Doc, "alongside"))
        .unwrap();
    given(&mut t, id).await;
    time::timeout(common::WAIT, begun).await.unwrap().unwrap();
    if collide {
        // The document is ready before the tree attempt is refused.
        // Make the tree ready again precisely during the other begin.
        w.type_step("text");
        release.send(()).unwrap();
        assert_eq!(
            event(&mut t).await,
            TreeEvent::Waiting {
                id,
                code: "AssemblyLimit".into()
            }
        );
        time::timeout(common::WAIT, editing).await.unwrap().unwrap();
        app.client.try_now();
        release.send(()).unwrap();
        w.until(|e| matches!(e.access(), Access::Paused(_)) || e.pending().next().is_none())
            .await;
        assert_eq!(w.editor.access(), &Access::ReadWrite);
        w.settled("text").await;
    } else {
        w.port
            .send(deve_editor::Request::Resync { edit: None })
            .unwrap();
        release.send(()).unwrap();
        let mut replaced = false;
        for _ in 0..16 {
            if matches!(w.next().await.0, deve_editor::HostEvent::Snapshot { .. }) {
                replaced = true;
                break;
            }
        }
        assert!(replaced);
    }
    assert!(matches!(ended(&mut t, id).await.state, TreeState::Done(_)));
    let calls = traffic.calls();
    let calls = &calls[start..];
    let writes: Vec<_> = calls
        .iter()
        .filter(|c| {
            matches!(
                c["method"].as_str().unwrap(),
                "write.begin" | "write.part" | "write.finish" | "stream.open"
            )
        })
        .collect();
    let methods: Vec<_> = writes
        .iter()
        .map(|v| v["method"].as_str().unwrap())
        .collect();
    assert_eq!(app.attempts(), 1, "{methods:?}");
    if collide {
        assert_eq!(
            methods,
            [
                "write.begin",
                "write.begin",
                "write.part",
                "write.finish",
                "write.begin",
                "write.part",
                "write.finish"
            ]
        );
        assert_eq!(writes[0]["params"], writes[4]["params"]);
        assert_ne!(
            writes[0]["params"]["request_id"],
            writes[1]["params"]["request_id"]
        );
    } else {
        assert_eq!(
            methods,
            ["write.begin", "stream.open", "write.part", "write.finish"]
        );
    }
    let mut reader = peer(&host).await;
    let expected = read_tree(&mut reader).await;
    assert_eq!(expected.nodes.len(), 66);
    converge(&mut t, &expected).await;
    t.shown(id).unwrap();
    t.close().await.unwrap();
    w.close().await;
    app.stop().await;
}
