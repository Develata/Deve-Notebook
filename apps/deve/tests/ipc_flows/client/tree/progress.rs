//! Only the status round belongs ahead of opening the tree. The relay
//! keeps failing the chosen method until the shell has a usable snapshot.
use super::*;
use std::sync::Arc;

#[test]
fn snapshot_beside_a_retry_after_restart() {
    run(retry(Some("doc.create")));
}

#[test]
fn snapshot_beside_a_failing_status() {
    run(retry(Some("request.status")));
}

#[test]
fn snapshot_beside_a_retry_after_reset() {
    run(retry(None));
}

async fn retry(restart: Option<&'static str>) {
    let mut f = Fixture::initialized();
    let busy = Arc::new(AtomicBool::new(true));
    let block = busy.clone();
    let (front, traffic) = behind(&mut f, move |s| {
        if block.load(Ordering::Acquire) {
            match method(s).as_str() {
                "doc.create" => return relay::answered(s, &Error::ClockUnavailable(Empty {})),
                "request.status" if restart == Some("request.status") => {
                    return relay::answered(s, &Error::ResourceExhaustedVersions(Empty {}));
                }
                _ => (),
            }
        }
        Fate::Pass
    });
    let host = f.start_with(|_, env| {
        if restart.is_none() {
            // Each commit evicts the change. The real host must send
            // stream.reset, including on the second client's write.
            env.options.delivery.row_bytes = 1;
        }
    });
    let mut p = peer(&host).await;
    let mut app = Shell::new(&front);
    let mut t = open(&app).await;
    let id = t
        .submit(create(NodeId::ROOT, NodeKind::Doc, "once"))
        .unwrap();
    given(&mut t, id).await;
    let waiting = TreeEvent::Waiting {
        id,
        code: "ClockUnavailable".into(),
    };
    assert_eq!(event(&mut t).await, waiting);
    let waiting = if restart == Some("request.status") {
        TreeEvent::Waiting {
            id,
            code: "ResourceExhausted:Versions".into(),
        }
    } else {
        waiting
    };
    let start = traffic.methods().len();
    if restart.is_some() {
        t.close().await.unwrap();
        drop(t);
        app.stop().await;
        app = Shell::new(&front);
        t = app.client.tree(BranchId::MAIN).unwrap();
        given(&mut t, id).await;
    } else {
        make(&f, &mut p, 5, NodeKind::Dir, NodeId::ROOT, "other", &[]).await;
    }

    time::timeout(Duration::from_secs(2), async {
        let mut up = false;
        let mut paused = restart.is_none();
        for _ in 0..32 {
            match event(&mut t).await {
                TreeEvent::Snapshot => up = true,
                TreeEvent::Access(_) => (),
                e if e == waiting => paused = true,
                other => panic!("while blocked {other:?}"),
            }
            if up && paused {
                return;
            }
        }
        panic!("tree or retry missing")
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the retry kept the tree closed: {} attempts, {:?}",
            app.attempts(),
            traffic.methods()
        )
    });
    assert_eq!(t.nodes().len(), usize::from(restart.is_none()));
    agrees(&t, &mut p).await;
    assert_eq!(app.attempts(), 1);
    let calls = traffic.methods();
    let calls = &calls[start..];
    let opened = calls.iter().position(|s| s == "stream.open").unwrap();
    let statuses = calls.iter().filter(|s| *s == "request.status").count();
    if let Some(method) = restart {
        assert!(calls[..opened].iter().any(|s| s == "request.status"));
        if method == "request.status" {
            assert!(!calls.iter().any(|s| s == "doc.create"));
        } else {
            assert_eq!(statuses, 1);
        }
    } else {
        assert_eq!(statuses, 0);
    }
    busy.store(false, Ordering::Release);
    app.client.try_now();
    let TreeState::Done(node) = ended(&mut t, id).await.state else {
        panic!("not committed");
    };
    let current = read_tree(&mut p).await;
    assert_eq!(current.nodes.len(), 1 + usize::from(restart.is_none()));
    assert_eq!(current.nodes[&node].2, "once");
    converge(&mut t, &current).await;
    let calls = traffic.messages();
    let mut writes = calls.iter().filter(|s| method(s) == "doc.create");
    let mut scratch = deve_model::json::Scratch::default();
    let original = decode(writes.next().unwrap(), &mut scratch);
    assert_eq!(original.request_id, id);
    assert!(writes.all(|s| decode(s, &mut Default::default()).request_id == id));
    assert_eq!(receipt(&mut p, &original, 1).await.ops[0].op.0, node.0);
    t.shown(id).unwrap();
    t.close().await.unwrap();
    assert_eq!(app.attempts(), 1);
    app.stop().await;
}

#[test]
fn a_missing_file_waits_then_runs_once() {
    run(async {
        let mut f = Fixture::initialized();
        let home = f.base.path().join("client");
        let place = home.clone();
        let (path, missing) = oneshot::channel();
        let path = std::sync::Mutex::new(Some(path));
        let cut = AtomicBool::new(true);
        let (front, traffic) = behind(&mut f, move |s| {
            match method(s).as_str() {
                "doc.create" if cut.swap(false, Ordering::Relaxed) => return Fate::Cut,
                "request.status" => {
                    // The summary is known. Hide just the file that
                    // the next send needs, before answering unknown.
                    let file = std::fs::read_dir(&place)
                        .unwrap()
                        .map(|e| e.unwrap().path())
                        .find(|p| p.extension().is_some_and(|ext| ext == "tree"))
                        .unwrap();
                    std::fs::rename(&file, file.with_extension("away")).unwrap();
                    path.lock().unwrap().take().unwrap().send(file).unwrap();
                }
                _ => (),
            }
            Fate::Pass
        });
        let host = f.start();
        let app = Shell::at(&front, home);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "read again"))
            .unwrap();
        given(&mut t, id).await;
        app.attempting(2).await;
        app.allow(1);
        let path = time::timeout(common::WAIT, missing).await.unwrap().unwrap();
        let mut waiting = false;
        for _ in 0..16 {
            match event(&mut t).await {
                TreeEvent::Waiting { id: current, code } => {
                    assert_eq!((current, code.as_str()), (id, "ClientIo"));
                    waiting = true;
                    break;
                }
                TreeEvent::Access(_) | TreeEvent::Snapshot => (),
                e => panic!("missing file {e:?}"),
            }
        }
        assert!(waiting);
        assert_eq!(
            traffic
                .methods()
                .iter()
                .filter(|s| *s == "doc.create")
                .count(),
            1
        );
        std::fs::rename(path.with_extension("away"), path).unwrap();
        let TreeState::Done(node) = ended(&mut t, id).await.state else {
            panic!("no result")
        };
        let current = read_tree(&mut peer(&host).await).await;
        assert_eq!(current.nodes.len(), 1);
        assert_eq!(current.nodes[&node].2, "read again");
        converge(&mut t, &current).await;
        let methods = traffic.methods();
        assert_eq!(methods.iter().filter(|s| *s == "doc.create").count(), 2);
        assert_eq!(methods.iter().filter(|s| *s == "request.status").count(), 1);
        assert_eq!(app.attempts(), 2);
        t.shown(id).unwrap();
        t.close().await.unwrap();
        app.stop().await;
    });
}
