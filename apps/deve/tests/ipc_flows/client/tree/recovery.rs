//! Inspect the real traffic both sides of a loss. The gate in Shell
//! lets the independent reader observe the exact cut before recovery.
use super::*;
use common::host::lookup;
use deve_model::json::Scratch;
use std::sync::atomic::AtomicUsize;

const METHODS: [&str; 5] = [
    "doc.create",
    "tree.rename",
    "tree.move",
    "tree.delete",
    "tree.restore",
];

pub(super) async fn resumed(t: &mut Tree) {
    for _ in 0..32 {
        match event(t).await {
            TreeEvent::Access(Access::ReadWrite) => return,
            TreeEvent::Access(_) | TreeEvent::Snapshot | TreeEvent::Changed(_) => (),
            other => panic!("before resume {other:?}"),
        }
    }
    panic!("no resume")
}

#[test]
fn every_loss_checks_status_before_resend_and_resume() {
    run(async {
        for committed in [false, true] {
            let mut f = Fixture::initialized();
            let cut = AtomicUsize::new(0);
            let (front, traffic) = behind(&mut f, move |text| {
                if let Some(i) = METHODS.iter().position(|m| *m == method(text))
                    && cut
                        .compare_exchange(i, i + 1, Ordering::Relaxed, Ordering::Relaxed)
                        .is_ok()
                {
                    return if committed { Fate::Lose } else { Fate::Cut };
                }
                Fate::Pass
            });
            let host = f.start();
            let mut p = peer(&host).await;
            let (actions, _, _) = five(&f, &mut p).await;
            let app = Shell::new(&front);
            let mut t = open(&app).await;
            for (i, action) in actions.into_iter().enumerate() {
                let start = traffic.methods().len();
                let id = t.submit(action.clone()).unwrap();
                given(&mut t, id).await;
                app.attempting(i + 2).await;
                let calls = traffic.messages();
                let first = calls.iter().find(|s| method(s) == METHODS[i]).unwrap();
                let mut scratch = Scratch::default();
                let original = decode(first, &mut scratch);
                assert_eq!(original.request_id, id);
                let prior = lookup(&mut p, id, original.digest).await;
                assert!(if committed {
                    matches!(prior, StatusOutcome::Receipt(_))
                } else {
                    matches!(prior, StatusOutcome::Unknown)
                });
                // The base has changed on the host by the time of resend.
                make(
                    &f,
                    &mut p,
                    100 + i as u16,
                    NodeKind::Doc,
                    NodeId::ROOT,
                    ["q", "r", "s", "t", "u"][i],
                    &[],
                )
                .await;
                app.allow(1);
                let end = ended(&mut t, id).await;
                let TreeState::Done(node) = end.state else {
                    panic!("unexpected end {end:?}")
                };
                let proof = receipt(&mut p, &original, 1).await;
                assert_eq!(node, action.target().unwrap_or(NodeId(proof.ops[0].op.0)));
                t.shown(id).unwrap();
                resumed(&mut t).await;
                let calls = traffic.calls();
                let relevant: Vec<_> = calls[start..]
                    .iter()
                    .filter(|call| {
                        let m = call["method"].as_str().unwrap();
                        METHODS.contains(&m)
                            || matches!(m, "request.status" | "stream.resume" | "stream.open")
                    })
                    .collect();
                let mut expected = vec![METHODS[i], "request.status"];
                if !committed {
                    expected.push(METHODS[i]);
                }
                expected.push("stream.resume");
                assert_eq!(
                    relevant
                        .iter()
                        .map(|v| v["method"].as_str().unwrap())
                        .collect::<Vec<_>>(),
                    expected
                );
                if !committed {
                    assert_eq!(relevant[0]["params"], relevant[2]["params"]);
                }
                let expected = read_tree(&mut p).await;
                take_until(&mut t, |t| {
                    t.nodes().len() == expected.nodes.len()
                        && t.nodes().all(|n| {
                            expected.nodes[&n.id] == (n.kind, n.parent, n.name.to_string())
                        })
                })
                .await;
            }
            agrees(&t, &mut p).await;
            assert_eq!(app.attempts(), 6);
            t.close().await.unwrap();
            assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
            app.stop().await;
        }
    });
}

#[test]
fn passing_error_retries_the_identical_request_and_conflict_records_without_resend() {
    run(async {
        let mut f = Fixture::initialized();
        let count = AtomicUsize::new(0);
        let (front, traffic) = behind(&mut f, move |s| {
            if method(s) == "doc.create" {
                match count.fetch_add(1, Ordering::Relaxed) {
                    0 | 1 => return relay::answered(s, &Error::ClockUnavailable(Empty {})),
                    3 => return relay::answered(s, &Error::RequestConflict(Empty {})),
                    _ => (),
                }
            }
            Fate::Pass
        });
        let host = f.start();
        let mut p = peer(&host).await;
        let app = Shell::new(&front);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "first"))
            .unwrap();
        given(&mut t, id).await;
        assert_eq!(
            event(&mut t).await,
            TreeEvent::Waiting {
                id,
                code: "ClockUnavailable".into()
            }
        );
        assert_eq!(
            app.files.commands(f.repo).unwrap().entries[0].state,
            TreeState::Open
        );
        assert!(matches!(ended(&mut t, id).await.state, TreeState::Done(_)));
        t.shown(id).unwrap();
        let conflict = create(NodeId::ROOT, NodeKind::Doc, "second");
        assert_eq!(
            result(&app, &mut t, conflict).await,
            TreeState::Refused("RequestConflict".into())
        );
        assert_eq!(app.files.rejected().unwrap().len(), 1);
        t.close().await.unwrap();
        app.stop().await;
        let calls = traffic.calls();
        let writes: Vec<_> = calls
            .iter()
            .filter(|v| v["method"] == "doc.create")
            .collect();
        assert_eq!(writes.len(), 4);
        assert!(
            writes[..3]
                .iter()
                .all(|v| v["params"] == writes[0]["params"])
        );
        assert_eq!(read_tree(&mut p).await.nodes.len(), 1);
    });
}
