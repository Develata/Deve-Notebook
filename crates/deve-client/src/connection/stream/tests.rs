use super::*;
use crate::{Files, backup::example, client, files::tests::Scratch, shell::tests::complete};

fn check(test: impl FnOnce(&mut Stream)) {
    let tmp = Scratch::new();
    let b = example();
    let (c, d) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
    let mut window = c.open(b.address, false).unwrap();
    let port = d.hub.live().pop().unwrap();
    let mut s = Stream::new(port);
    s.subscription = Some(3);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&mut s)));
    complete(window.close(Vec::new())).unwrap();
    complete(d.records.stop()).unwrap();
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

fn notice() -> HostEvent {
    HostEvent::Unknown {
        edit: EditId(1),
        code: "HostKeyChanged".into(),
    }
}

#[test]
fn the_terminal_message_itself_can_cross_the_limit() {
    check(|s| {
        s.port
            .document()
            .unwrap()
            .push(Message::new(notice(), None, (8 << 20) - 1024));
        assert!(!s.port.full());
        s.terminal = Some(notice());
        s.update();
        assert!(s.port.full());
        assert_eq!(s.closing, Some(3));
    })
}

#[test]
fn a_blocked_window_cannot_rearm_a_spent_timer() {
    check(|s| {
        s.port
            .document()
            .unwrap()
            .push(Message::new(notice(), None, 8 << 20));
        let due = Instant::now();
        s.retry = Some(due);
        // Until the next inspection, even a timer that just expired
        // must wake the scheduler. After it, only the shell can help.
        assert_eq!(s.until(), Some(due));
        s.update();
        assert_eq!(s.until(), None);
    })
}

#[test]
fn a_reset_keeps_the_taken_tree_through_the_replacement() {
    use crate::{TreeEvent, tree::Frame};
    use deve_model::{BranchId, NodeId, NodeKind, OpId};
    use deve_protocol::{
        client::{Content, Installable},
        limits::HostLimits,
    };

    let tmp = Scratch::new();
    let b = example();
    let (c, d) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
    let mut tree = c.tree(BranchId::MAIN).unwrap();
    let port = d.hub.tree().unwrap();
    let mut s = Stream::open(Endpoint::Tree(port.clone()));
    let mut done = Installable {
        subscription: 3,
        message: 4,
        version: Version {
            count: 1,
            heads: None,
            fingerprint: [1; 32],
            frontier_ref: [1; 16],
        },
        cursor: Bytes(vec![1]),
        content: Content::Snapshot(vec![SnapshotContent::Tree(vec![Node {
            id: NodeId::from_u64(1),
            parent: NodeId::ROOT,
            name: "one".into(),
            kind: NodeKind::Doc,
        }])]),
    };
    let first = Frame::take(&mut done, vec![OpId::from_u64(1)], None).unwrap();
    s.point = Some(first.point.clone());
    s.subscription = Some(3);
    port.push(first);
    assert!(matches!(tree.try_next(), Some(TreeEvent::Access(_))));
    assert_eq!(tree.try_next(), Some(TreeEvent::Snapshot));
    let limits = HostLimits::default().wire;
    assert!(
        s.receive(
            Event::Reset {
                subscription: 3,
                code: ErrorCode::SnapshotTooLarge,
                limit: Some(limits.snapshot_bytes)
            },
            &limits
        )
        .is_ok()
    );
    assert_eq!(s.subscription, None);
    assert!(s.snapshot.is_some());
    s.access(
        Peer {
            key: b.key,
            author: Some(deve_model::ActorId([1; 32])),
        },
        None,
    );
    assert!(matches!(
        tree.try_next(),
        Some(TreeEvent::Access(Access::Paused(_)))
    ));
    assert_eq!(tree.nodes().len(), 1);

    // Even the last part cannot be installed while the heads are missing.
    s.subscription = Some(4);
    done.subscription = 4;
    done.version.count = 65;
    assert!(s.receive(Event::Installable(done), &limits).is_ok());
    assert!(s.staging());
    assert_eq!(tree.try_next(), None);
    assert_eq!(tree.nodes().len(), 1);
    assert!(
        s.receive(
            Event::Reset {
                subscription: 4,
                code: ErrorCode::SnapshotTooLarge,
                limit: Some(limits.snapshot_bytes)
            },
            &limits
        )
        .is_ok()
    );
    assert!(!s.staging());
    assert_eq!(
        tree.try_next(),
        Some(TreeEvent::Closed("SnapshotTooLarge".into()))
    );
    assert_eq!(tree.nodes().len(), 1);
    complete(tree.close()).unwrap();
    complete(d.records.stop()).unwrap();
}
