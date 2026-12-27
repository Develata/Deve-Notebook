//! The shell chooses IDs from its taken version. Leave newer versions
//! queued to exercise both host-side conflicts and ID-based admission.
use super::*;
use deve_model::{Revocation, RevocationReason};

#[test]
fn a_live_document_keeps_its_stream_across_every_tree_action() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut p = peer(&host).await;
        let app = Shell::new(&f);
        let mut t = open(&app).await;
        let dir = done(
            &app,
            &mut t,
            create(NodeId::ROOT, NodeKind::Dir, &"x".repeat(255)),
        )
        .await;
        take_until(&mut t, |t| t.node(dir).is_some()).await;
        assert_eq!(t.node(dir).unwrap().name.len(), 255);
        let doc = done(&app, &mut t, create(dir, NodeKind::Doc, "😀")).await;
        take_until(&mut t, |t| t.node(doc).is_some()).await;
        assert_eq!(t.node(doc).unwrap().name, "😀");
        let mut w = app.open(OpId(doc.0), 64, true).await;
        let rename = Action::Rename {
            node: doc,
            name: "新".into(),
        };
        done(&app, &mut t, rename.clone()).await;
        take_until(&mut t, |t| t.node(doc).unwrap().name == "新").await;
        // Already achieved has a receipt but no op or tree change.
        done(&app, &mut t, rename).await;
        w.type_step("text");
        w.settled("text").await;
        for (action, parent) in [
            (
                Action::Move {
                    node: doc,
                    dst: NodeId::ROOT,
                },
                NodeId::ROOT,
            ),
            (Action::Delete { node: doc }, NodeId::TRASH),
            (
                Action::Restore {
                    node: doc,
                    dst: dir,
                },
                dir,
            ),
        ] {
            done(&app, &mut t, action).await;
            take_until(&mut t, |t| t.node(doc).unwrap().parent == parent).await;
            assert_eq!(w.view(), "text");
            assert_eq!(w.editor.closed(), None);
            agrees(&t, &mut p).await;
        }
        w.type_step("!");
        w.settled("text!").await;
        assert_eq!(app.attempts(), 1);
        w.close().await;
        t.close().await.unwrap();
        assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
        app.stop().await;
    });
}

async fn revoke(f: &Fixture, p: &mut Peer) {
    let mut op = grant_op(f.repo, f.key(), 18, [f.genesis()].into());
    op.payload = Payload::Revocation(Revocation {
        grant: f.genesis(),
        reason: RevocationReason::Revoked,
    });
    committed(
        p.call(&Call::EntrySubmit(f.entry(18, &signed(&op))))
            .await
            .unwrap(),
    );
}

async fn conflict(f: &Fixture, p: &mut Peer, actions: &[Action; 5], head: OpId, dst: NodeId) {
    let a = make(f, p, 8, NodeKind::Doc, NodeId::ROOT, "fresh", &[head]).await;
    let target = |i: usize| actions[i].target().unwrap();
    let b = send(
        f,
        p,
        9,
        Command::TreeRename {
            node: target(1),
            base: base(9, &[a]),
            name: "their name",
        },
    )
    .await;
    let c = send(
        f,
        p,
        10,
        Command::TreeMove {
            node: target(2),
            base: base(10, &b),
            dst,
        },
    )
    .await;
    let d = send(
        f,
        p,
        11,
        Command::TreeRename {
            node: target(3),
            base: base(11, &c),
            name: "kept",
        },
    )
    .await;
    send(
        f,
        p,
        12,
        Command::TreeRestore {
            node: target(4),
            base: base(12, &d),
            dst,
        },
    )
    .await;
}

#[test]
fn five_stale_bases_and_five_missing_rights_have_their_own_records() {
    run(async {
        for revoked in [false, true] {
            let f = Fixture::initialized();
            let host = f.start();
            let mut p = peer(&host).await;
            let (actions, head, dst) = five(&f, &mut p).await;
            let app = Shell::new(&f);
            let mut t = open(&app).await;
            if revoked {
                revoke(&f, &mut p).await;
            } else {
                conflict(&f, &mut p, &actions, head, dst).await;
            }
            let expected = if revoked {
                ["SigningRefused:Revoked"; 5]
            } else {
                [
                    "NameExists",
                    "NodeChanged:name",
                    "NodeChanged:parent",
                    "NodeChanged:name",
                    "NodeChanged:parent",
                ]
            };
            // No take between the competing writes and these submissions.
            let ids = actions.clone().map(|a| t.submit(a).unwrap());
            let mut given = 0;
            let mut ends = 0;
            for _ in 0..64 {
                if ends == 5 {
                    break;
                }
                match event(&mut t).await {
                    TreeEvent::Given(r) => {
                        assert_eq!(r.id, ids[given]);
                        assert_eq!(r.command, actions[given]);
                        given += 1;
                    }
                    TreeEvent::Ended(r) => {
                        assert!(given > ends);
                        assert_eq!(r.id, ids[ends]);
                        assert_eq!(r.state, TreeState::Refused(expected[ends].into()));
                        let records = app.files.rejected().unwrap();
                        assert!(records.iter().any(|record| {
                            let bytes = std::fs::read(record.path()).unwrap();
                            bytes.windows(16).any(|b| b == r.id)
                        }));
                        t.shown(r.id).unwrap();
                        ends += 1;
                    }
                    TreeEvent::Changed(_) | TreeEvent::Access(_) => (),
                    other => panic!("unexpected {other:?}"),
                }
            }
            assert_eq!(ends, 5);
            t.close().await.unwrap();
            assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
            assert_eq!(app.files.rejected().unwrap().len(), 5);
            app.stop().await;
        }
    });
}

#[test]
fn duplicate_names_survive_an_undo_and_a_cycle_cannot_hide_a_folder() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut p = peer(&host).await;
        let first = make(&f, &mut p, 1, NodeKind::Dir, NodeId::ROOT, "a", &[]).await;
        let rename = send(
            &f,
            &mut p,
            2,
            Command::TreeRename {
                node: node(first),
                name: "b",
                base: base(2, &[first]),
            },
        )
        .await;
        let second = make(&f, &mut p, 3, NodeKind::Dir, NodeId::ROOT, "a", &rename).await;
        let app = Shell::new(&f);
        let mut left = open(&app).await;
        send(
            &f,
            &mut p,
            4,
            Command::UndoIntent {
                base: base(4, &[second]),
                target_author: AUTHOR,
                target_intent: base(2, &[]).intent,
            },
        )
        .await;
        take_until(&mut left, |t| t.node(node(first)).unwrap().name == "a").await;
        let app2 = Shell::at(&f, f.base.path().join("right"));
        let mut right = open(&app2).await;
        for t in [&left, &right] {
            assert_eq!(
                t.children(NodeId::ROOT).filter(|n| n.name == "a").count(),
                2
            );
        }
        let (a, b) = (node(first), node(second));
        done(&app, &mut left, Action::Move { node: a, dst: b }).await;
        assert_eq!(
            result(&app2, &mut right, Action::Move { node: b, dst: a }).await,
            TreeState::Refused("WouldCreateCycle".into())
        );
        for t in [&mut left, &mut right] {
            take_until(t, |t| t.node(a).unwrap().parent == b).await;
            agrees(t, &mut p).await;
            t.close().await.unwrap();
        }
        app.stop().await;
        app2.stop().await;
    });
}
