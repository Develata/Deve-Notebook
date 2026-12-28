use super::*;

mod outage;

fn ready(t: &mut Tree) {
    complete(t.commands().flush()).unwrap();
    let peer = Peer {
        key: example().key,
        author: Some(deve_model::ActorId([7; 32])),
    };
    t.port.access(Some(peer), Access::ReadWrite);
    t.port.push(snapshot(t, 1, vec![node(7, NodeId::ROOT)]));
    assert_eq!(t.try_next(), Some(TreeEvent::Access(Access::ReadWrite)));
    assert_eq!(t.try_next(), Some(TreeEvent::Snapshot));
}

fn create(parent: NodeId) -> TreeCommand {
    TreeCommand::Create {
        parent,
        name: "folder".into(),
        kind: NodeKind::Dir,
    }
}

#[test]
fn only_a_taken_writable_base_can_publish() {
    check(|t| {
        let action = create(NodeId::ROOT);
        assert_eq!(t.submit(action.clone()).unwrap_err().as_str(), "Connecting");
        ready(t);
        for (bad, expected) in [
            (create(id(2)), "NodeNotInBase"),
            (
                TreeCommand::Move {
                    node: id(7),
                    dst: id(2),
                },
                "NodeNotInBase",
            ),
            (TreeCommand::Delete { node: id(2) }, "NodeNotInBase"),
            (
                TreeCommand::Rename {
                    node: id(7),
                    name: "😀".repeat(64),
                },
                "InvalidName",
            ),
            (
                TreeCommand::Delete {
                    node: NodeId::TRASH,
                },
                "ReservedNode",
            ),
        ] {
            assert_eq!(t.submit(bad).unwrap_err().as_str(), expected);
        }
        let old = t.peer.unwrap();
        t.port.access(None, Access::Paused("SlowAnswer".into()));
        assert_eq!(t.submit(action.clone()).unwrap_err().as_str(), "SlowAnswer");
        t.port.access(
            Some(Peer {
                author: None,
                ..old
            }),
            Access::ReadOnly("AuthorNotBound".into()),
        );
        assert_eq!(
            t.submit(action.clone()).unwrap_err().as_str(),
            "AuthorNotBound"
        );
        assert!(matches!(
            t.try_next(),
            Some(TreeEvent::Access(Access::ReadOnly(_)))
        ));
        t.port.access(Some(old), Access::ReadWrite);
        assert_eq!(t.submit(action).unwrap_err().as_str(), "AuthorNotBound");
        assert!(!t.commands().busy());
    });
}

#[test]
fn open_rows_and_the_limit_include_pending_files_but_not_abandoned_ones() {
    check(|t| {
        ready(t);
        let delete = TreeCommand::Delete { node: id(7) };
        let first = t.submit(delete.clone()).unwrap();
        assert_eq!(
            t.submit(delete.clone()).unwrap_err().as_str(),
            "ClientCommandPending"
        );
        let mut expected = vec![first];
        for _ in 1..64 {
            expected.push(t.submit(create(NodeId::ROOT)).unwrap());
        }
        assert_eq!(
            t.submit(create(NodeId::ROOT)).unwrap_err().as_str(),
            "ClientCommandLimit"
        );
        complete(t.commands().flush()).unwrap();
        for wanted in expected {
            assert!(matches!(t.try_next(),Some(TreeEvent::Given(r)) if r.id==wanted));
        }
        assert_eq!(
            t.submit(create(NodeId::ROOT)).unwrap_err().as_str(),
            "ClientCommandLimit"
        );
        t.abandon(first).unwrap();
        assert!(t.abandon(first).is_err());
        complete(t.commands().flush()).unwrap();
        assert!(matches!(t.try_next(),Some(TreeEvent::Abandoned(r)) if r.id==first));
        assert!(t.submit(delete).is_ok());
    });
}

#[test]
fn no_sendable_or_announced_command_when_the_disk_refuses() {
    let tmp = Scratch::new();
    let b = example();
    let files = Files::open(&tmp.0).unwrap();
    let (app, d) = client(b.repo, b.store.clone(), files.clone()).unwrap();
    let mut t = app.tree(BranchId::MAIN).unwrap();
    ready(&mut t);
    let away = Scratch::new();
    std::fs::rename(&tmp.0, &away.0).unwrap();
    let id = t.submit(create(NodeId::ROOT)).unwrap();
    let synced = complete(t.commands().flush());
    std::fs::rename(&away.0, &tmp.0).unwrap();
    assert!(matches!(t.commands().first(b.key, &b.store), Due::Idle));
    assert!(synced.is_err());
    assert_eq!(
        t.try_next(),
        Some(TreeEvent::Failed {
            id: Some(id),
            code: "ClientIo".into()
        })
    );
    assert!(files.commands(b.repo).unwrap().entries.is_empty());
    // The refused first publication was already reported by the fence.
    complete(t.close()).unwrap();
    complete(t.commands().stop());
    complete(d.records.stop()).unwrap();
}

#[test]
fn an_unseen_end_cannot_be_acknowledged_even_if_it_is_already_durable() {
    check(|t| {
        ready(t);
        let request = t.submit(create(NodeId::ROOT)).unwrap();
        complete(t.commands().flush()).unwrap();
        t.commands().finish(request, TreeState::Done(id(9)));
        complete(t.commands().flush()).unwrap();
        assert!(matches!(t.try_next(), Some(TreeEvent::Given(_))));
        assert!(t.shown(request).is_err());
        assert!(matches!(t.try_next(),Some(TreeEvent::Ended(r)) if r.id==request));
        t.shown(request).unwrap();
        complete(t.commands().stop());
    });
}

#[test]
fn a_synchronous_waker_can_reenter_the_command_queue() {
    struct Probe(Arc<Hub>, AtomicUsize);
    impl Wake for Probe {
        fn wake(self: Arc<Self>) {
            // Inspect instead of trying to take the same lock a second time.
            if self.0.commands.get().unwrap().unlocked() {
                self.1.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    check(|t| {
        ready(t);
        let w = Arc::new(Probe(t.hub.clone(), AtomicUsize::new(0)));
        let mut poll = || t.poll_next(&mut Context::from_waker(&w.clone().into()));
        assert!(poll().is_pending());
        let request = t.submit(create(NodeId::ROOT)).unwrap();
        complete(t.commands().flush()).unwrap();
        assert_eq!(w.1.load(Ordering::Relaxed), 1);
        assert!(matches!(t.try_next(), Some(TreeEvent::Given(_))));
        assert!(
            t.poll_next(&mut Context::from_waker(&w.clone().into()))
                .is_pending()
        );
        t.commands().waiting(request, "AuthorNotBound".into());
        assert_eq!(w.1.load(Ordering::Relaxed), 2);
        assert!(matches!(t.try_next(), Some(TreeEvent::Waiting { .. })));
    });
}

/// A real, durable first action for the socket scheduler's unit checks.
pub(crate) fn with_given(f: impl FnOnce(&Hub, Box<TreeEntry>)) {
    check(|t| {
        ready(t);
        let id = t.submit(create(NodeId::ROOT)).unwrap();
        let Some(TreeEvent::Given(row)) = complete(t.next()) else {
            panic!("no publication");
        };
        assert_eq!(row.id, id);
        f(&t.hub, row);
    });
}

#[test]
fn a_later_command_of_the_same_author_also_waits() {
    check(|t| {
        ready(t);
        let first = t.submit(create(NodeId::ROOT)).unwrap();
        let Some(TreeEvent::Given(a)) = complete(t.next()) else {
            panic!("first publication")
        };
        t.commands().unbound(a.author);
        let wait = |id| TreeEvent::Waiting {
            id,
            code: "AuthorNotBound".into(),
        };
        assert_eq!(t.try_next(), Some(wait(first)));
        let second = t.submit(create(NodeId::ROOT)).unwrap();
        complete(t.commands().flush()).unwrap();
        assert!(matches!(t.try_next(), Some(TreeEvent::Given(r)) if r.id==second));
        assert_eq!(t.try_next(), Some(wait(second)));
        t.abandon(first).unwrap();
        complete(t.commands().flush()).unwrap();
        assert!(t.commands().needs_author());
        assert!(!t.commands().busy());
        assert!(matches!(t.commands().first(a.key, &a.store), Due::Idle));
        t.commands().connected();
        assert!(!t.commands().needs_author());
        assert!(t.commands().busy());
    });
}
