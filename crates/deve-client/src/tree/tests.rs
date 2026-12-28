use super::*;
use crate::{
    backup::example,
    client,
    files::{Files, tests::Scratch},
    shell::tests::complete,
};
use deve_model::{BranchId, NodeKind, OpId, wire::*};
use deve_protocol::client::{Content, Installable};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    task::Wake,
};

fn id(n: u64) -> NodeId {
    NodeId::from_u64(n)
}

fn node(n: u64, parent: NodeId) -> Node<'static> {
    Node {
        id: id(n),
        parent,
        name: "same".into(),
        kind: NodeKind::Dir,
    }
}

fn frame(tree: &Tree, n: u64, content: Content) -> Frame {
    let mut done = Installable {
        subscription: 1,
        message: n,
        version: Version {
            count: 1,
            heads: None,
            fingerprint: [n as u8; 32],
            frontier_ref: [0; 16],
        },
        cursor: Bytes(vec![n as u8]),
        content,
    };
    Frame::take(&mut done, vec![OpId::from_u64(n)], tree.point.as_deref()).unwrap()
}

fn snapshot(tree: &Tree, n: u64, nodes: Vec<Node<'static>>) -> Frame {
    frame(
        tree,
        n,
        Content::Snapshot(vec![SnapshotContent::Tree(nodes)]),
    )
}

fn change(n: u64, old: Option<NodeId>, new: Option<NodeId>) -> TreeChange<'static> {
    let place = |parent| Placement {
        parent,
        name: "same".into(),
    };
    TreeChange {
        id: id(n),
        kind: NodeKind::Dir,
        before: old.map(place),
        after: new.map(place),
    }
}

fn check(f: impl FnOnce(&mut Tree)) {
    check_files(|t, _| f(t));
}

fn check_files(f: impl FnOnce(&mut Tree, &Files)) {
    let tmp = Scratch::new();
    let b = example();
    let files = Files::open(&tmp.0).unwrap();
    let (app, d) = client(b.repo, b.store, files.clone()).unwrap();
    let mut tree = app.tree(BranchId::MAIN).unwrap();
    assert!(matches!(
        tree.try_next(),
        Some(TreeEvent::Access(Access::Paused(_)))
    ));
    // Even a failing assertion must let the writer retire before the
    // scratch directory is removed.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut tree, &files)));
    complete(tree.commands().stop());
    complete(d.records.stop()).unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
    complete(tree.close()).unwrap();
}

#[test]
fn versions_and_all_parts_cross_together_only_when_taken() {
    check(|t| {
        t.port.push(snapshot(
            t,
            1,
            vec![node(1, id(3)), node(2, id(3)), node(3, NodeId::ROOT)],
        ));
        assert!(t.point.is_none());
        assert_eq!(t.nodes().len(), 0);
        assert_eq!(t.try_next(), Some(TreeEvent::Snapshot));
        assert_eq!(t.children(id(3)).count(), 2);
        assert_eq!(t.point.as_ref().unwrap().cursor, Bytes(vec![1]));

        let parts = vec![
            ChangeContent::Tree(vec![
                change(1, Some(id(3)), Some(id(5))),
                change(2, Some(id(3)), None),
            ]),
            ChangeContent::Tree(vec![change(5, None, Some(NodeId::TRASH))]),
        ];
        t.port.push(frame(t, 2, Content::Commit(parts)));
        assert_eq!(t.point.as_ref().unwrap().heads, [OpId::from_u64(1)]);
        assert_eq!(t.children(id(3)).count(), 2);
        assert_eq!(
            t.try_next(),
            Some(TreeEvent::Changed(vec![id(1), id(2), id(5)]))
        );
        assert!(t.node(id(2)).is_none());
        assert_eq!(t.children(id(3)).count(), 0);
        assert_eq!(t.children(NodeId::TRASH).next().unwrap().id, id(5));
        assert_eq!(t.children(id(5)).next().unwrap().id, id(1));

        t.port.push(frame(t, 3, Content::Commit(vec![])));
        assert_eq!(t.try_next(), Some(TreeEvent::Changed(vec![])));
        assert_eq!(t.point.as_ref().unwrap().heads, [OpId::from_u64(3)]);
        t.port.push(snapshot(t, 4, vec![node(6, NodeId::ROOT)]));
        assert_eq!(t.nodes().len(), 3);
        assert_eq!(t.node(id(1)).unwrap().parent, id(5));
        assert_eq!(t.try_next(), Some(TreeEvent::Snapshot));
        assert_eq!(t.nodes().len(), 1);
        assert!(t.node(id(6)).is_some());
    });
}

#[test]
fn one_move_leaves_all_descendant_placements_alone() {
    check(|t| {
        let nodes = (1..=5_000).map(|n| node(n, id(n - 1))).collect();
        t.port.push(snapshot(t, 1, nodes));
        assert_eq!(t.try_next(), Some(TreeEvent::Snapshot));
        let delta = vec![ChangeContent::Tree(vec![change(
            1,
            Some(NodeId::ROOT),
            Some(NodeId::TRASH),
        )])];
        t.port.push(frame(t, 2, Content::Commit(delta)));
        assert_eq!(t.try_next(), Some(TreeEvent::Changed(vec![id(1)])));
        assert_eq!(t.children(NodeId::ROOT).count(), 0);
        assert_eq!(t.children(NodeId::TRASH).next().unwrap().id, id(1));
        assert_eq!(t.nodes().len(), 5_000);
        for n in 2..=5000 {
            assert_eq!(t.node(id(n)).unwrap().parent, id(n - 1));
        }
    });
}

#[test]
fn inconsistent_last_change_never_installs_the_first() {
    check(|t| {
        t.port.push(snapshot(t, 1, vec![node(1, NodeId::ROOT)]));
        assert_eq!(t.try_next(), Some(TreeEvent::Snapshot));
        let parts = vec![ChangeContent::Tree(vec![
            change(1, Some(NodeId::ROOT), None),
            change(2, Some(NodeId::ROOT), None),
        ])];
        t.port.push(frame(t, 2, Content::Commit(parts)));
        assert_eq!(
            t.try_next(),
            Some(TreeEvent::Closed("ClientProtocol".into()))
        );
        assert!(t.node(id(1)).is_some());
        assert_eq!(t.point.as_ref().unwrap().cursor, Bytes(vec![1]));
    });
}

#[derive(Default)]
struct WakeCount(AtomicUsize);

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn latest_waker_and_one_terminal_event() {
    check(|t| {
        let old = Arc::new(WakeCount::default());
        let new = Arc::new(WakeCount::default());
        let poll = |t: &mut Tree, w: &Arc<WakeCount>| {
            t.poll_next(&mut Context::from_waker(&w.clone().into()))
        };
        assert!(poll(t, &old).is_pending());
        assert!(poll(t, &new).is_pending());
        t.port.push(snapshot(t, 1, vec![node(1, NodeId::ROOT)]));
        assert_eq!(old.0.load(Ordering::Relaxed), 0);
        assert_eq!(new.0.load(Ordering::Relaxed), 1);
        assert_eq!(complete(t.next()), Some(TreeEvent::Snapshot));
        t.port.end("end".into());
        assert_eq!(complete(t.next()), Some(TreeEvent::Closed("end".into())));
        assert!(complete(t.next()).is_none());
    });
}

pub(super) mod admission;

#[test]
fn a_full_tree_yields_until_the_shell_takes_a_frame() {
    use crate::shell::Queued;
    check(|t| {
        let count = (8 << 20) / snapshot(t, 1, vec![]).bytes();
        assert!((1..=8192).contains(&count));
        for n in 1..=count + 1 {
            assert!(!t.port.full());
            t.port.push(snapshot(t, n as u64, vec![]));
        }
        assert!(t.port.full());
        assert_eq!(t.try_next(), Some(TreeEvent::Snapshot));
        assert!(!t.port.full());
        t.port.push(snapshot(t, (count + 2) as u64, vec![]));
        assert!(t.port.full());
    });
}
