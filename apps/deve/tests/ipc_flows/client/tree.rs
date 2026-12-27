//! Compare the shell's last taken tree to a separate read of the host.
use super::*;
use common::{
    relay::{self, Fate, behind, method},
    streams::read_tree,
};
use deve_client::{ClientError, Tree, TreeEvent};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

async fn snapshot(tree: &mut Tree) {
    for _ in 0..32 {
        match tree.next().await.unwrap() {
            TreeEvent::Snapshot => return,
            TreeEvent::Access(_) => (),
            event => panic!("before first snapshot {event:?}"),
        }
    }
    panic!("no first tree")
}

async fn open(shell: &Shell) -> Tree {
    let mut tree = shell.client.tree(BranchId::MAIN).unwrap();
    snapshot(&mut tree).await;
    tree
}

async fn agrees(t: &Tree, p: &mut Peer) {
    let expected = read_tree(p).await;
    let actual: BTreeMap<_, _> = t
        .nodes()
        .map(|n| (n.id, (n.kind, n.parent, n.name.to_string())))
        .collect();
    assert_eq!(actual, expected.nodes);
    for (id, (_, parent, _)) in expected.nodes {
        assert_eq!(t.children(parent).filter(|n| n.id == id).count(), 1);
    }
}

#[test]
fn tree_and_three_document_streams_release_their_places() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut p = peer(&host).await;
        let doc = make_doc(&f, &mut p, "base").await;
        let app = Shell::new(&f);
        let mut tree = open(&app).await;
        assert!(matches!(
            app.client.tree(BranchId::MAIN),
            Err(ClientError::Limit)
        ));
        let mut first = app.open(doc, 64, true).await;
        let mut second = app.open(doc, 64, false).await;
        let mut third = app.open(doc, 64, true).await;
        assert!(matches!(
            app.client.open(address(doc), true),
            Err(ClientError::Limit)
        ));
        first.type_step("!");
        first.settled("base!").await;
        second.settled("base!").await;
        third.settled("base!").await;
        let dir = make(&f, &mut p, 3, NodeKind::Dir, NodeId::ROOT, "two", &[doc]).await;
        for _ in 0..8 {
            if tree.node(node(dir)).is_some() {
                break;
            }
            assert!(matches!(tree.next().await, Some(TreeEvent::Changed(_))));
        }
        assert_eq!(tree.node(node(dir)).unwrap().name, "two");
        agrees(&tree, &mut p).await;
        tree.close().await.unwrap();
        let fourth = app.open(doc, 64, false).await;
        assert!(matches!(
            app.client.tree(BranchId::MAIN),
            Err(ClientError::Limit)
        ));
        fourth.close().await;
        let mut again = open(&app).await;
        agrees(&again, &mut p).await;
        assert_eq!(app.attempts(), 1);
        first.close().await;
        second.close().await;
        third.close().await;
        again.close().await.unwrap();
        app.stop().await;
    });
}

#[test]
fn tree_resume_or_atomic_replacement_after_a_lost_ack() {
    run(async {
        for evicted in [false, true] {
            let mut f = Fixture::initialized();
            let cut = AtomicBool::new(false);
            let (front, traffic) = behind(&mut f, move |text| match method(text).as_str() {
                "stream.ack"
                    if text.contains("applied_cursor") && !cut.swap(true, Ordering::Relaxed) =>
                {
                    Fate::Cut
                }
                "stream.resume" if evicted => {
                    relay::answered(text, &Error::CursorInvalidEvicted(Empty {}))
                }
                _ => Fate::Pass,
            });
            let host = f.start();
            let mut p = peer(&host).await;
            let doc = make_doc(&f, &mut p, "").await;
            let app = Shell::new(&front);
            let mut tree = open(&app).await;
            app.attempting(2).await;
            let id = node(doc);
            let rename = Command::TreeRename {
                node: id,
                base: base(7, &[doc]),
                name: "new",
            };
            send(&f, &mut p, 7, rename).await;
            app.allow(1);
            let mut replaced = false;
            for _ in 0..24 {
                assert_eq!(tree.node(id).unwrap().name, "one.md");
                match tree.next().await.unwrap() {
                    TreeEvent::Access(_) => continue,
                    TreeEvent::Changed(ids) if !evicted => assert_eq!(ids, [id]),
                    TreeEvent::Snapshot if evicted => (),
                    event => panic!("unexpected tree event {event:?}"),
                }
                replaced = true;
                break;
            }
            assert!(replaced);
            assert_eq!(tree.node(id).unwrap().name, "new");
            agrees(&tree, &mut p).await;
            tree.close().await.unwrap();
            app.stop().await;
            let calls = traffic.methods();
            assert_eq!(calls.iter().filter(|m| *m == "stream.resume").count(), 1);
            assert_eq!(
                calls.iter().filter(|m| *m == "stream.open").count(),
                1 + usize::from(evicted)
            );
        }
    });
}
