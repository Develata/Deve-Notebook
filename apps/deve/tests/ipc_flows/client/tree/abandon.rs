//! Giving up frees a row but is neither a cancellation nor an answer.
use super::*;
use std::sync::Mutex;

async fn abandon(t: &mut Tree, id: RequestId) -> TreeEntry {
    t.abandon(id).unwrap();
    for _ in 0..32 {
        match event(t).await {
            TreeEvent::Abandoned(r) if r.id == id => {
                assert_eq!(r.state, TreeState::Abandoned);
                return *r;
            }
            TreeEvent::Access(_) | TreeEvent::Changed(_) => (),
            other => panic!("before abandon {other:?}"),
        }
    }
    panic!("no abandon");
}

#[test]
fn lost_final_status_keeps_abandonment_and_unknown_never_resends() {
    run(async {
        let mut f = Fixture::initialized();
        let drop_send = AtomicBool::new(true);
        let drop_status = AtomicBool::new(true);
        let (front, traffic) = behind(&mut f, move |s| match method(s).as_str() {
            "doc.create" if drop_send.swap(false, Ordering::Relaxed) => Fate::Cut,
            "request.status" if drop_status.swap(false, Ordering::Relaxed) => Fate::Cut,
            _ => Fate::Pass,
        });
        let host = f.start();
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "open"))
            .unwrap();
        given(&mut t, id).await;
        app.attempting(2).await;
        let entry = abandon(&mut t, id).await;
        assert_eq!(
            app.files.commands(f.repo).unwrap().entries,
            std::slice::from_ref(&entry)
        );
        app.allow(1);
        app.attempting(3).await;
        t.close().await.unwrap();
        assert_eq!(
            app.files.commands(f.repo).unwrap().entries,
            std::slice::from_ref(&entry)
        );
        drop(t);
        app.stop().await;

        let app = Shell::new(&front);
        let mut t = app.client.tree(BranchId::MAIN).unwrap();
        for _ in 0..16 {
            match event(&mut t).await {
                TreeEvent::Access(_) => continue,
                TreeEvent::Abandoned(r) => {
                    assert_eq!(*r, entry);
                    break;
                }
                other => panic!("first durable state {other:?}"),
            }
        }
        let end = ended(&mut t, id).await;
        assert_eq!(end.state, TreeState::NotCarriedOut);
        assert_eq!(app.files.commands(f.repo).unwrap().entries, [end]);
        t.shown(id).unwrap();
        t.close().await.unwrap();
        assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
        app.stop().await;
        assert!(read_tree(&mut peer(&host).await).await.nodes.is_empty());
        let methods = traffic.methods();
        assert_eq!(methods.iter().filter(|m| *m == "doc.create").count(), 1);
        assert_eq!(methods.iter().filter(|m| *m == "request.status").count(), 2);
    });
}

#[test]
fn a_late_answer_still_wins_and_the_row_is_free_in_the_meantime() {
    run(async {
        let f = Fixture::initialized();
        let doc = prepare(&f).await.doc;
        let (reached, held) = oneshot::channel();
        let (release, wait) = mpsc::channel();
        let host = faulted(&f, move |run| {
            let reached = Cell::new(Some(reached));
            observe(
                Cut::BeforeCommit,
                move || {
                    if let Some(ready) = reached.take() {
                        ready.send(()).unwrap();
                        wait.recv_timeout(common::WAIT).unwrap();
                    }
                },
                run,
            )
        });
        let app = Shell::new(&f);
        let mut t = open(&app).await;
        let first = t
            .submit(Action::Rename {
                node: doc,
                name: "first".into(),
            })
            .unwrap();
        given(&mut t, first).await;
        held.await.unwrap();
        let other = Action::Rename {
            node: doc,
            name: "second".into(),
        };
        assert_eq!(
            t.submit(other.clone()).unwrap_err().as_str(),
            "ClientCommandPending"
        );
        let abandoned = abandon(&mut t, first).await;
        assert_eq!(app.files.commands(f.repo).unwrap().entries, [abandoned]);
        let second = t.submit(other).unwrap();
        given(&mut t, second).await;
        release.send(()).unwrap();
        assert_eq!(ended(&mut t, first).await.state, TreeState::Done(doc));
        assert_eq!(
            ended(&mut t, second).await.state,
            TreeState::Refused("NodeChanged:name".into())
        );
        assert_eq!(app.files.rejected().unwrap().len(), 1);
        t.shown(first).unwrap();
        t.shown(second).unwrap();
        take_until(&mut t, |t| t.node(doc).unwrap().name == "first").await;
        agrees(&t, &mut peer(&host).await).await;
        assert_eq!(app.attempts(), 1);
        t.close().await.unwrap();
        app.stop().await;
    });
}

#[test]
fn a_lost_refusal_gets_a_record_before_its_end_even_after_giving_up() {
    run(async {
        let mut f = Fixture::initialized();
        let (front, traffic) = behind(&mut f, |s| {
            if method(s) == "doc.create" {
                Fate::Lose
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        let mut p = peer(&host).await;
        make_doc(&f, &mut p, "").await;
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "one.md"))
            .unwrap();
        given(&mut t, id).await;
        app.attempting(2).await;
        abandon(&mut t, id).await;
        app.allow(1);
        assert_eq!(
            ended(&mut t, id).await.state,
            TreeState::Refused("NameExists".into())
        );
        assert_eq!(app.files.rejected().unwrap().len(), 1);
        t.shown(id).unwrap();
        t.close().await.unwrap();
        assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
        app.stop().await;
        assert_eq!(
            traffic
                .methods()
                .iter()
                .filter(|m| *m == "doc.create")
                .count(),
            1
        );
    });
}

#[test]
fn an_unknown_already_on_the_way_is_not_the_final_question() {
    run(async {
        let mut f = Fixture::initialized();
        let (reached, held) = oneshot::channel();
        let wait_for_status = Mutex::new(Some(reached));
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let (front, traffic) = behind(&mut f, move |s| {
            match method(s).as_str() {
                "doc.create" => return Fate::Cut,
                "request.status" => {
                    if let Some(tx) = wait_for_status.lock().unwrap().take() {
                        tx.send(()).unwrap();
                        wait.lock().unwrap().recv_timeout(common::WAIT).unwrap();
                    }
                }
                _ => (),
            }
            Fate::Pass
        });
        let _host = f.start();
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "open"))
            .unwrap();
        given(&mut t, id).await;
        app.allow(1);
        held.await.unwrap();
        let abandoned = abandon(&mut t, id).await;
        release.send(()).unwrap();
        super::recovery::resumed(&mut t, None).await;
        assert_eq!(app.files.commands(f.repo).unwrap().entries, [abandoned]);
        let methods = traffic.methods();
        assert_eq!(methods.iter().filter(|m| *m == "request.status").count(), 1);
        assert_eq!(methods.iter().filter(|m| *m == "doc.create").count(), 1);
        t.close().await.unwrap();
        app.stop().await;
    });
}

#[test]
fn an_older_command_without_an_author_cannot_prevent_the_last_question() {
    run(async {
        let mut f = Fixture::initialized();
        let cut = AtomicBool::new(true);
        let (front, traffic) = behind(&mut f, move |s| match method(s).as_str() {
            "doc.create" if cut.swap(false, Ordering::Relaxed) => Fate::Cut,
            "doc.create" => relay::answered(s, &Error::AuthorNotBound(Empty {})),
            _ => Fate::Pass,
        });
        let _host = f.start();
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        let a = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "older"))
            .unwrap();
        let b = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "later"))
            .unwrap();
        given(&mut t, a).await;
        given(&mut t, b).await;
        app.attempting(2).await;
        abandon(&mut t, b).await;
        app.allow(1);
        // The first request can wait for a new author indefinitely. The
        // second one only needs a status, even on a read-only connection.
        assert_eq!(ended(&mut t, b).await.state, TreeState::NotCarriedOut);
        let mut waiting = false;
        for _ in 0..16 {
            match event(&mut t).await {
                TreeEvent::Waiting { id, code } => {
                    assert_eq!(id, a);
                    assert_eq!(code.as_str(), "AuthorNotBound");
                    waiting = true;
                    break;
                }
                TreeEvent::Access(_) => (),
                e => panic!("before author wait {e:?}"),
            }
        }
        assert!(waiting);
        t.shown(b).unwrap();
        t.close().await.unwrap();
        let kept = app.files.commands(f.repo).unwrap().entries;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, a);
        app.stop().await;
        let methods = traffic.methods();
        assert_eq!(methods.iter().filter(|m| *m == "request.status").count(), 2);
        assert_eq!(methods.iter().filter(|m| *m == "doc.create").count(), 2);
    });
}

#[test]
fn an_abandoned_partial_upload_releases_the_connection_for_the_next_request() {
    run(async {
        let mut f = Fixture::initialized();
        let created = {
            let host = f.start();
            let mut p = peer(&host).await;
            make_doc(&f, &mut p, "").await
        };
        let store = f.open();
        let op = store.test_read().unwrap().op(&created).unwrap().unwrap();
        store.close().unwrap();
        let key = DeviceKey::open(&f.device).unwrap();
        let (reached, held) = oneshot::channel();
        let signal = Mutex::new(Some(reached));
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let (front, traffic) = behind(&mut f, move |s| {
            if method(s) == "write.part"
                && let Some(tx) = signal.lock().unwrap().take()
            {
                tx.send(()).unwrap();
                wait.lock().unwrap().recv_timeout(common::WAIT).unwrap();
            }
            Fate::Pass
        });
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
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        assert_eq!(t.nodes().len(), 65);
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "partial"))
            .unwrap();
        given(&mut t, id).await;
        time::timeout(common::WAIT, held).await.unwrap().unwrap();
        abandon(&mut t, id).await;
        release.send(()).unwrap();
        app.attempting(2).await;
        app.allow(1);
        let end = super::recovery::resumed(&mut t, Some(id)).await.unwrap();
        assert_eq!(end.state, TreeState::NotCarriedOut);
        t.shown(id).unwrap();
        let done_id = done(&app, &mut t, create(NodeId::ROOT, NodeKind::Doc, "next")).await;
        take_until(&mut t, |t| t.node(done_id).is_some()).await;
        assert_eq!(t.nodes().len(), 66);
        agrees(&t, &mut p).await;
        t.close().await.unwrap();
        app.stop().await;
        let writes: Vec<_> = traffic
            .methods()
            .into_iter()
            .filter(|m| m.starts_with("write.") || m == "request.status" || m == "doc.create")
            .collect();
        assert_eq!(
            writes,
            [
                "write.begin",
                "write.part",
                "request.status",
                "write.begin",
                "write.part",
                "write.finish"
            ]
        );
    });
}

#[test]
fn a_late_rejection_keeps_its_record_turn_after_the_last_tree_closes() {
    run(async {
        let mut f = Fixture::initialized();
        // Hold the create until the tree has gone. A matched refusal still
        // needs the next turn, even though no stream needs the connection.
        let (sent, held) = oneshot::channel();
        let (close, closing) = oneshot::channel();
        let (release, wait) = mpsc::channel();
        let sent = Mutex::new(Some(sent));
        let close = Mutex::new(Some(close));
        let wait = Mutex::new(wait);
        let (front, traffic) = behind(&mut f, move |s| {
            let signal = match method(s).as_str() {
                "doc.create" => sent.lock().unwrap().take(),
                "stream.close" => close.lock().unwrap().take(),
                _ => None,
            };
            if let Some(tx) = signal {
                tx.send(()).unwrap();
                wait.lock().unwrap().recv_timeout(common::WAIT).unwrap();
            }
            Fate::Pass
        });
        let host = f.start();
        make_doc(&f, &mut peer(&host).await, "").await;
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "one.md"))
            .unwrap();
        given(&mut t, id).await;
        held.await.unwrap();
        abandon(&mut t, id).await;
        t.close().await.unwrap();
        release.send(()).unwrap();
        time::timeout(common::WAIT, closing)
            .await
            .expect("socket dropped before record turn")
            .unwrap();
        let mut again = app.client.tree(BranchId::MAIN).unwrap();
        release.send(()).unwrap();
        for _ in 0..16 {
            match event(&mut again).await {
                TreeEvent::Access(_) => (),
                TreeEvent::Abandoned(row) if row.id == id => break,
                e => panic!("before continued record {e:?}"),
            }
        }
        let end = ended(&mut again, id).await;
        assert_eq!(end.state, TreeState::Refused("NameExists".into()));
        assert_eq!(app.files.rejected().unwrap().len(), 1);
        again.shown(id).unwrap();
        again.close().await.unwrap();
        assert_eq!(app.attempts(), 1);
        assert!(!traffic.methods().iter().any(|m| m == "request.status"));
        app.stop().await;
    });
}
