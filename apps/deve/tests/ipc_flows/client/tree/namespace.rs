//! The same private client directory can encounter more than one
//! repository, instance or key. None can settle another's material.
use super::*;
use common::host::lookup;
use deve_model::json::{Encode, Scratch};
use std::sync::{Arc, Mutex};

#[test]
fn a_different_store_or_key_gets_neither_question_nor_command() {
    run(async {
        for changed_store in [true, false] {
            let mut f = Fixture::initialized();
            let cut = AtomicBool::new(true);
            let (mut front, traffic) = behind(&mut f, move |s| {
                if method(s) == "doc.create" && cut.swap(false, Ordering::Relaxed) {
                    Fate::Cut
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let home = front.base.path().join("client");
            let app = Shell::new(&front);
            let mut t = open(&app).await;
            let id = t
                .submit(create(NodeId::ROOT, NodeKind::Doc, "wrong host"))
                .unwrap();
            let open_entry = given(&mut t, id).await;
            app.attempting(2).await;
            t.close().await.unwrap();
            drop(t);
            app.stop().await;
            drop(host);

            let other = Fixture::of_another_repository();
            other.grant_in(other.open());
            let other_host = other.start();
            let app = Shell::at(&other, &home);
            let mut t = open(&app).await;
            assert!(app.files.commands(other.repo).unwrap().entries.is_empty());
            assert_eq!(
                app.files.commands(f.repo).unwrap().entries,
                std::slice::from_ref(&open_entry)
            );
            t.close().await.unwrap();
            drop(t);
            app.stop().await;
            drop(other_host);

            let device = if changed_store {
                let to = f.base.path().join("moved");
                std::fs::rename(&f.store, &to).unwrap();
                f.store = to.clone();
                front.store = to;
                f.device.clone()
            } else {
                let (_, key) = common::recovery::other_key(&f);
                assert_ne!(key, open_entry.key);
                f.base.path().join("other")
            };
            // The socket name includes the instance. Install the relay
            // at its new name too, before opening the replacement host.
            let traffic = if changed_store {
                relay::relay(&front, &f.run, |_| Fate::Pass)
            } else {
                traffic
            };
            let host = f.start_with(|config, _| config.device_dir = device);
            let mut p = peer(&host).await;
            let app = Shell::at(&front, &home);
            let mut t = app.client.tree(BranchId::MAIN).unwrap();
            assert_eq!(given(&mut t, id).await, open_entry);
            assert_eq!(first_view(&mut t, &[id]).await[0].state, TreeState::Unknown);
            assert!(read_tree(&mut p).await.nodes.is_empty());
            t.shown(id).unwrap();
            t.close().await.unwrap();
            drop(t);
            let mut expected = open_entry;
            expected.state = TreeState::ShownUnknown;
            assert_eq!(app.files.commands(f.repo).unwrap().entries, [expected]);
            app.stop().await;
            let app = Shell::at(&front, &home);
            let mut t = open(&app).await;
            t.close().await.unwrap();
            app.stop().await;
            let methods = traffic.methods();
            assert_eq!(
                methods.iter().filter(|m| *m == "doc.create").count(),
                usize::from(!changed_store)
            );
            assert!(!methods.iter().any(|m| m == "request.status"));
        }
    });
}

#[test]
fn neither_a_wrong_receipt_nor_a_wrong_created_id_can_settle() {
    run(async {
        for field in ["digest", "repo", "key", "request_id", "node"] {
            let mut f = Fixture::initialized();
            let answer = Arc::new(Mutex::new(None::<Box<Receipt>>));
            let inject = answer.clone();
            let (front, traffic) = behind(&mut f, move |text| match method(text).as_str() {
                "doc.create" => Fate::Lose,
                "request.status" => {
                    let call: serde_json::Value = serde_json::from_str(text).unwrap();
                    let bad = inject.lock().unwrap().take().unwrap();
                    let reply = RequestStatusResult {
                        outcome: StatusOutcome::Receipt(bad),
                    };
                    Fate::Say(format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":{}}}"#,
                        call["id"],
                        reply.to_json()
                    ))
                }
                _ => Fate::Pass,
            });
            let host = f.start();
            let mut p = peer(&host).await;
            let app = Shell::new(&front);
            let mut t = open(&app).await;
            let id = t
                .submit(create(NodeId::ROOT, NodeKind::Doc, "one"))
                .unwrap();
            given(&mut t, id).await;
            app.attempting(2).await;
            let calls = traffic.messages();
            let mut scratch = Scratch::default();
            let sent = decode(
                calls.iter().find(|s| method(s) == "doc.create").unwrap(),
                &mut scratch,
            );
            let StatusOutcome::Receipt(mut r) = lookup(&mut p, id, sent.digest).await else {
                panic!("not committed")
            };
            let created = node(r.ops[0].op);
            match field {
                "digest" => r.digest[0] ^= 1,
                "repo" => r.repo.0[0] ^= 1,
                "key" => r.creating_key.0[0] ^= 1,
                "request_id" => r.request_id[0] ^= 1,
                "node" => r.detail.as_mut().unwrap().0[0] ^= 1,
                _ => unreachable!(),
            }
            *answer.lock().unwrap() = Some(r);
            app.allow(1);
            for _ in 0..32 {
                match event(&mut t).await {
                    TreeEvent::Given(row) => {
                        assert_eq!(row.id, id);
                        assert_eq!(row.state, TreeState::Held("ClientProtocol".into()));
                        break;
                    }
                    TreeEvent::Access(_) | TreeEvent::Changed(_) | TreeEvent::Snapshot => (),
                    other => panic!("mismatched {field} yielded {other:?}"),
                }
            }
            take_until(&mut t, |t| t.node(created).is_some()).await;
            assert!(t.shown(id).is_err());
            assert_eq!(
                app.files.commands(f.repo).unwrap().entries[0].state,
                TreeState::Held("ClientProtocol".into())
            );
            assert_eq!(app.attempts(), 2);
            t.close().await.unwrap();
            app.stop().await;
        }
    });
}

#[test]
fn unbound_author_cannot_create_a_command_file() {
    run(async {
        let f = Fixture::new();
        let host = f.start();
        let (_, hello) = host.client().await;
        assert!(hello.author.is_none());
        let app = Shell::new(&f);
        let mut t = open(&app).await;
        assert_eq!(
            t.submit(create(NodeId::ROOT, NodeKind::Doc, "a"))
                .unwrap_err()
                .as_str(),
            "AuthorNotBound"
        );
        t.close().await.unwrap();
        assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
        app.stop().await;
    });
}
