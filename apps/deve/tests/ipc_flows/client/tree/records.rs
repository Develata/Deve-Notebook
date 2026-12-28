//! Refusals must survive a failed record write, even if the peer
//! changes while the only remaining work is local.
use super::*;
use std::fs;

#[test]
fn refusal_waits_for_its_record() {
    run(block_record(false));
}

#[test]
fn conflict_outlives_the_connection() {
    run(block_record(true));
}

async fn block_record(conflict: bool) {
    let mut f = Fixture::initialized();
    let home = f.base.path().join("client");
    let away = home.with_file_name("away");
    let path = home.clone();
    let (front, traffic) = behind(&mut f, move |s| {
        if method(s) == "doc.create" {
            // The file has been loaded and this call can be answered.
            fs::rename(&path, path.with_file_name("away")).unwrap();
            if conflict {
                return relay::answered(s, &Error::RequestConflict(Empty {}));
            }
        }
        Fate::Pass
    });
    let mut host = f.start();
    if !conflict {
        make_doc(&f, &mut peer(&host).await, "").await;
    }
    let app = Shell::at(&front, &home);
    let mut t = open(&app).await;
    let id = t
        .submit(create(NodeId::ROOT, NodeKind::Doc, "one.md"))
        .unwrap();
    let original = given(&mut t, id).await;
    assert_eq!(
        event(&mut t).await,
        TreeEvent::Waiting {
            id,
            code: "ClientIo".into()
        }
    );
    let count = |suffix: &str| {
        fs::read_dir(&away)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|v| v == suffix)
            })
            .count()
    };
    assert_eq!(count("tree"), 1);
    assert_eq!(count("rej"), 0);
    if conflict {
        drop(host);
        app.attempting(2).await;
        let (_, other) = common::recovery::other_key(&f);
        assert_ne!(other, original.key);
        host = f.start_with(|config, _| config.device_dir = f.base.path().join("other"));
    }
    fs::rename(away, home).unwrap();
    if conflict {
        app.allow(1);
    } else {
        app.client.try_now();
    }
    let result = ended(&mut t, id).await;
    let code = if conflict {
        "RequestConflict"
    } else {
        "NameExists"
    };
    assert_eq!(result.state, TreeState::Refused(code.into()));
    let records = app.files.rejected().unwrap();
    assert_eq!(records.len(), 1);
    let record = records[0].read().unwrap();
    assert_eq!(record.id, id);
    assert_eq!(record.key, original.key);
    assert_eq!(record.code.name(), code);
    assert_eq!(record.receipt.is_none(), conflict);
    let methods = traffic.methods();
    assert_eq!(methods.iter().filter(|m| *m == "doc.create").count(), 1);
    assert_eq!(methods.iter().any(|m| m == "request.status"), !conflict);
    t.shown(id).unwrap();
    t.close().await.unwrap();
    app.stop().await;
    drop(host);
}

#[test]
fn a_refusal_missing_its_file_cannot_block_the_other_status() {
    use std::sync::Mutex;
    run(async {
        let mut f = Fixture::initialized();
        let home = f.base.path().join("client");
        let (ready, started) = oneshot::channel();
        let first = Mutex::new(Some(ready));
        let (go, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let (hide, file) = mpsc::channel::<std::path::PathBuf>();
        let file = Mutex::new(file);
        let original = AtomicBool::new(true);
        let (front, traffic) = behind(&mut f, move |s| {
            if method(s) == "doc.create"
                && let Some(tx) = first.lock().unwrap().take()
            {
                tx.send(()).unwrap();
                wait.lock().unwrap().recv_timeout(common::WAIT).unwrap();
                return Fate::Lose;
            }
            if method(s) == "request.status" && original.swap(false, Ordering::Relaxed) {
                // The new process already has both summaries. Only the
                // first refusal will need to read a missing file.
                let path = file.lock().unwrap().try_recv().unwrap();
                fs::rename(&path, path.with_extension("away")).unwrap();
            }
            Fate::Pass
        });
        let host = f.start();
        let mut p = peer(&host).await;
        make_doc(&f, &mut p, "").await;
        let app = Shell::at(&front, &home);
        let mut t = open(&app).await;
        let a = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "one.md"))
            .unwrap();
        given(&mut t, a).await;
        time::timeout(common::WAIT, started).await.unwrap().unwrap();
        let path = fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|ext| ext == "tree"))
            .unwrap();
        hide.send(path.clone()).unwrap();
        let b = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "new"))
            .unwrap();
        given(&mut t, b).await;
        go.send(()).unwrap();
        app.attempting(2).await;
        t.close().await.unwrap();
        drop(t);
        app.stop().await;

        let app = Shell::at(&front, home);
        let mut t = app.client.tree(BranchId::MAIN).unwrap();
        given(&mut t, a).await;
        given(&mut t, b).await;
        time::timeout(Duration::from_secs(2), async {
            let mut view = false;
            let mut waiting = false;
            for _ in 0..16 {
                match event(&mut t).await {
                    TreeEvent::Snapshot => view = true,
                    TreeEvent::Waiting { id, code } => {
                        assert_eq!((id, code.as_str()), (a, "ClientIo"));
                        waiting = true;
                    }
                    TreeEvent::Access(_) => (),
                    e => panic!("before recovery {e:?}"),
                }
                if view && waiting {
                    return;
                }
            }
            panic!("missing snapshot or pause")
        })
        .await
        .unwrap_or_else(|_| panic!("blocked behind the record {:?}", traffic.methods()));
        let calls = traffic.methods();
        let methods: Vec<_> = calls
            .iter()
            .map(String::as_str)
            .filter(|s| matches!(*s, "doc.create" | "request.status" | "stream.open"))
            .collect();
        assert_eq!(
            methods,
            [
                "stream.open",
                "doc.create",
                "request.status",
                "request.status",
                "stream.open"
            ]
        );
        agrees(&t, &mut p).await;
        assert!(app.files.rejected().unwrap().is_empty());
        fs::rename(path.with_extension("away"), path).unwrap();
        app.client.try_now();
        assert_eq!(
            ended(&mut t, a).await.state,
            TreeState::Refused("NameExists".into())
        );
        assert_eq!(app.files.rejected().unwrap()[0].read().unwrap().id, a);
        assert!(matches!(ended(&mut t, b).await.state, TreeState::Done(_)));
        assert_eq!(
            traffic
                .methods()
                .iter()
                .filter(|m| *m == "doc.create")
                .count(),
            2
        );
        t.shown(a).unwrap();
        t.shown(b).unwrap();
        t.close().await.unwrap();
        app.stop().await;
    });
}
