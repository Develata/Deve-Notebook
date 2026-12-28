//! Compare the shell's last taken tree to a separate read of the host.
mod abandon;
mod actions;
mod follows;
mod kill;
mod namespace;
mod progress;
mod records;
mod recovery;
mod uploads;
use super::*;
use common::{
    relay::{self, Fate, behind, method},
    streams::{HeldTree, read_tree},
};
use deve_client::{ClientError, Tree, TreeCommand as Action, TreeEntry, TreeEvent, TreeState};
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
    compare(t, &read_tree(p).await);
}

async fn converge(t: &mut Tree, expected: &HeldTree) {
    take_until(t, |t| {
        t.nodes().len() == expected.nodes.len()
            && t.nodes().all(|n| {
                expected
                    .nodes
                    .get(&n.id)
                    .is_some_and(|(kind, parent, name)| {
                        (*kind, *parent, name.as_str()) == (n.kind, n.parent, n.name.as_ref())
                    })
            })
    })
    .await;
    compare(t, expected);
}

fn compare(t: &Tree, expected: &HeldTree) {
    let actual: BTreeMap<_, _> = t
        .nodes()
        .map(|n| (n.id, (n.kind, n.parent, n.name.to_string())))
        .collect();
    assert_eq!(actual, expected.nodes);
    use std::collections::BTreeSet;
    for parent in [NodeId::ROOT, NodeId::TRASH]
        .into_iter()
        .chain(expected.nodes.keys().copied())
    {
        let ids = expected
            .nodes
            .iter()
            .filter_map(|(id, (_, p, _))| (*p == parent).then_some(*id));
        assert_eq!(
            t.children(parent).map(|n| n.id).collect::<BTreeSet<_>>(),
            ids.collect()
        );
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

fn create(parent: NodeId, kind: NodeKind, name: &str) -> Action {
    Action::Create {
        parent,
        kind,
        name: name.into(),
    }
}

async fn event(t: &mut Tree) -> TreeEvent {
    time::timeout(common::WAIT, t.next())
        .await
        .expect("no tree event")
        .expect("tree closed")
}

async fn given(t: &mut Tree, id: RequestId) -> TreeEntry {
    for _ in 0..128 {
        match event(t).await {
            TreeEvent::Given(r) if r.id == id => {
                assert_eq!(r.state, TreeState::Open);
                return *r;
            }
            TreeEvent::Changed(_) | TreeEvent::Access(_) => (),
            other => panic!("before Given {other:?}"),
        }
    }
    panic!("no Given");
}

async fn ended(t: &mut Tree, id: RequestId) -> TreeEntry {
    for _ in 0..128 {
        match event(t).await {
            TreeEvent::Ended(r) if r.id == id => return *r,
            TreeEvent::Changed(_) | TreeEvent::Access(_) | TreeEvent::Snapshot => (),
            other => panic!("before Ended {other:?}"),
        }
    }
    panic!("no Ended");
}

async fn take_until(t: &mut Tree, condition: impl Fn(&Tree) -> bool) {
    for _ in 0..128 {
        if condition(t) {
            return;
        }
        let e = event(t).await;
        assert!(
            matches!(
                e,
                TreeEvent::Changed(_) | TreeEvent::Access(_) | TreeEvent::Snapshot
            ),
            "{e:?}"
        );
    }
    panic!("tree did not converge")
}

/// Check the state through a fresh disk read before acknowledging it.
async fn result(app: &Shell, t: &mut Tree, command: Action) -> TreeState {
    let id = t.submit(command.clone()).unwrap();
    assert_eq!(given(t, id).await.command, command);
    let end = ended(t, id).await;
    assert_eq!(end.command, command);
    assert!(app.files.commands(end.repo).unwrap().entries.contains(&end));
    t.shown(id).unwrap();
    assert_eq!(t.shown(id).unwrap_err().as_str(), "ClientRequestOrder");
    end.state
}

async fn done(app: &Shell, t: &mut Tree, command: Action) -> NodeId {
    let expected = command.target();
    let state = result(app, t, command).await;
    let TreeState::Done(id) = state else {
        panic!("not done {state:?}")
    };
    if let Some(node) = expected {
        assert_eq!(id, node);
    }
    id
}

/// All five commands have distinct targets. The last node is in trash.
async fn five(f: &Fixture, p: &mut Peer) -> ([Action; 5], OpId, NodeId) {
    let mut ids = vec![];
    let mut heads = vec![];
    for (i, name) in ["to", "other", "a", "b", "c", "d"].into_iter().enumerate() {
        let op = make(
            f,
            p,
            i as u16 + 1,
            NodeKind::Dir,
            NodeId::ROOT,
            name,
            &heads,
        )
        .await;
        ids.push(node(op));
        heads = vec![op];
    }
    let op = send(
        f,
        p,
        7,
        Command::TreeDelete {
            node: ids[5],
            base: base(7, &heads),
        },
    )
    .await[0];
    (
        [
            create(NodeId::ROOT, NodeKind::Doc, "fresh"),
            Action::Rename {
                node: ids[2],
                name: "renamed".into(),
            },
            Action::Move {
                node: ids[3],
                dst: ids[0],
            },
            Action::Delete { node: ids[4] },
            Action::Restore {
                node: ids[5],
                dst: ids[0],
            },
        ],
        op,
        ids[1],
    )
}

/// After status the first snapshot and the local publication of each
/// end race. Take both, checking the order and identity of the ends.
async fn first_view(t: &mut Tree, ids: &[RequestId]) -> Vec<TreeEntry> {
    let mut snapshot = false;
    let mut ends = Vec::new();
    for _ in 0..32 {
        match event(t).await {
            TreeEvent::Snapshot if !snapshot => snapshot = true,
            TreeEvent::Ended(row) if ids.get(ends.len()) == Some(&row.id) => ends.push(*row),
            TreeEvent::Changed(_) if snapshot => (),
            TreeEvent::Access(_) => (),
            e => panic!("before first view {e:?}"),
        }
        if snapshot && ends.len() == ids.len() {
            return ends;
        }
    }
    panic!("missing snapshot or end")
}
