//! A missing client directory is a real I/O failure. Use the publication
//! events and the worker's fence to place it, including during a late reply.
use super::*;
use std::fs;

fn away(files: &Files) -> Scratch {
    let dir = Scratch::new();
    fs::rename(files.path(), &dir.0).unwrap();
    dir
}

fn restore(files: &Files, dir: Scratch) {
    fs::rename(&dir.0, files.path()).unwrap();
}

fn given(t: &mut Tree) -> Box<TreeEntry> {
    let req = t.submit(create(NodeId::ROOT)).unwrap();
    let Some(TreeEvent::Given(row)) = complete(t.next()) else {
        panic!("no publication");
    };
    assert_eq!(row.id, req);
    row
}

fn failed(t: &mut Tree, req: RequestId, why: &str) {
    assert_eq!(
        complete(t.next()),
        Some(TreeEvent::Failed {
            id: Some(req),
            code: why.into(),
        })
    );
}

fn state(files: &Files) -> TreeState {
    let mut rows = files.commands(example().repo).unwrap().entries;
    assert_eq!(rows.len(), 1);
    rows.pop().unwrap().state
}

#[test]
fn publish_after_repair() {
    check_files(|t, files| {
        ready(t);
        let dir = away(files);
        let req = t.submit(create(NodeId::ROOT)).unwrap();
        failed(t, req, "ClientIo");
        restore(files, dir);
        let row = given(t);
        assert_ne!(row.id, req);
        assert_eq!(state(files), TreeState::Open);
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn abandon_after_repair() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        let dir = away(files);
        t.abandon(row.id).unwrap();
        failed(t, row.id, "ClientIo");
        assert!(complete(t.commands().flush()).is_err());
        restore(files, dir);
        t.commands().connected();
        assert!(!t.commands().current(&row));
        assert!(matches!(t.commands().first(row.key, &row.store), Due::Idle));
        assert_eq!(state(files), TreeState::Open);
        t.abandon(row.id).unwrap();
        assert!(matches!(complete(t.next()), Some(TreeEvent::Abandoned(r)) if r.id == row.id));
        assert_eq!(state(files), TreeState::Abandoned);
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn end_after_repair() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        let dir = away(files);
        let end = TreeState::Done(id(8));
        t.commands().finish(row.id, end.clone());
        failed(t, row.id, "ClientIo");
        assert!(complete(t.commands().flush()).is_err());
        assert!(t.try_next().is_none());
        assert!(!t.commands().current(&row));
        restore(files, dir);
        assert!(matches!(complete(t.next()), Some(TreeEvent::Ended(r)) if r.state == end));
        assert_eq!(state(files), end);
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn shown_after_repair() {
    for end in [TreeState::Done(id(9)), TreeState::Unknown] {
        check_files(|t, files| {
            ready(t);
            let row = given(t);
            t.commands().finish(row.id, end.clone());
            assert!(matches!(complete(t.next()), Some(TreeEvent::Ended(_))));
            let dir = away(files);
            t.shown(row.id).unwrap();
            failed(t, row.id, "ClientIo");
            assert!(complete(t.commands().flush()).is_err());
            restore(files, dir);
            assert_eq!(state(files), end);
            t.shown(row.id).unwrap();
            complete(t.commands().flush()).unwrap();
            if end == TreeState::Unknown {
                assert_eq!(state(files), TreeState::ShownUnknown);
            } else {
                assert!(files.commands(example().repo).unwrap().entries.is_empty());
            }
        });
    }
}

#[test]
fn load_after_repair() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        let dir = away(files);
        assert!(
            complete(t.commands().load(row.id).unwrap())
                .unwrap()
                .is_err()
        );
        restore(files, dir);
        assert!(
            complete(t.commands().load(row.id).unwrap())
                .unwrap()
                .is_ok()
        );
        assert!(t.commands().current(&row));
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn uncertain_writes_are_never_announced_as_absent() {
    check_files(|t, files| {
        ready(t);
        files.fail_next_tree_sync();
        let req = t.submit(create(NodeId::ROOT)).unwrap();
        failed(t, req, "ClientPublicationUncertain");
        assert_eq!(state(files), TreeState::Open);
        assert!(complete(t.commands().flush()).is_err());
        assert!(!t.commands().busy());
        given(t);
    });
}

#[test]
fn a_change_after_rename_still_needs_a_barrier() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        files.fail_next_tree_sync();
        t.abandon(row.id).unwrap();
        failed(t, row.id, "ClientPublicationUncertain");
        assert_eq!(state(files), TreeState::Abandoned);
        assert!(!t.commands().current(&row));
        assert!(complete(t.commands().flush()).is_err());
        t.abandon(row.id).unwrap();
        assert!(matches!(complete(t.next()), Some(TreeEvent::Abandoned(r)) if r.id == row.id));
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn a_late_end_wins_even_after_an_uncertain_abandon() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        files.fail_next_tree_sync();
        t.abandon(row.id).unwrap();
        failed(t, row.id, "ClientPublicationUncertain");
        files.fail_next_tree_sync();
        let end = TreeState::Done(id(9));
        t.commands().finish(row.id, end.clone());
        failed(t, row.id, "ClientPublicationUncertain");
        assert!(!t.commands().current(&row));
        assert!(matches!(complete(t.next()), Some(TreeEvent::Ended(r)) if r.state == end));
        assert_eq!(state(files), end);
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn an_uncertain_ack_can_finish_after_unlink_or_rename() {
    for end in [TreeState::Done(id(9)), TreeState::Unknown] {
        check_files(|t, files| {
            ready(t);
            let row = given(t);
            t.commands().finish(row.id, end.clone());
            assert!(matches!(complete(t.next()), Some(TreeEvent::Ended(_))));
            files.fail_next_tree_sync();
            t.shown(row.id).unwrap();
            failed(t, row.id, "ClientPublicationUncertain");
            assert!(complete(t.commands().flush()).is_err());
            t.shown(row.id).unwrap();
            complete(t.commands().flush()).unwrap();
            let entries = files.commands(example().repo).unwrap().entries;
            if end == TreeState::Unknown {
                assert_eq!(entries[0].state, TreeState::ShownUnknown);
            } else {
                assert!(entries.is_empty());
            }
        });
    }
}

#[test]
fn reopen_reports_the_end_retried_without_a_handle() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let (app, d) = client(b.repo, b.store, files.clone()).unwrap();
    let mut t = app.tree(BranchId::MAIN).unwrap();
    ready(&mut t);
    let row = given(&mut t);
    let dir = away(&files);
    let end = TreeState::Done(id(9));
    t.commands().finish(row.id, end.clone());
    failed(&mut t, row.id, "ClientIo");
    assert!(complete(t.close()).is_err());
    restore(&files, dir);

    // No driver runs. Only the disk thread can wake us.
    for _ in 0..4 {
        if state(&files) == end {
            break;
        }
        complete(d.hub.wake.notified());
    }
    assert_eq!(state(&files), end);
    // Seeing the renamed file alone is not proof of the worker's barrier.
    complete(t.commands().flush()).unwrap();
    let mut t = app.tree(BranchId::MAIN).unwrap();
    assert!(t.shown(row.id).is_err());
    assert!(matches!(t.try_next(), Some(TreeEvent::Access(_))));
    assert!(matches!(t.try_next(), Some(TreeEvent::Ended(r)) if r.state == end));
    t.shown(row.id).unwrap();
    complete(t.close()).unwrap();
    complete(t.commands().stop());
    complete(d.records.stop()).unwrap();
}

#[test]
fn a_failed_inventory_never_allows_a_blind_submission() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let (app, d) = client(b.repo, b.store, files.clone()).unwrap();
    let dir = away(&files);
    let mut t = app.tree(BranchId::MAIN).unwrap();
    assert!(matches!(t.try_next(), Some(TreeEvent::Access(_))));
    assert!(matches!(
        complete(t.next()),
        Some(TreeEvent::Failed { id: None, .. })
    ));
    assert!(matches!(
        t.commands().first(b.key, &example().store),
        Due::Loading
    ));
    assert!(complete(t.commands().flush()).is_err());
    restore(&files, dir);
    for _ in 0..4 {
        if matches!(t.commands().first(b.key, &example().store), Due::Idle) {
            break;
        }
        complete(d.hub.wake.notified());
    }
    ready(&mut t);
    given(&mut t);
    complete(t.close()).unwrap();
    complete(t.commands().stop());
    complete(d.records.stop()).unwrap();
}

#[test]
fn a_known_end_cannot_be_replaced_while_retrying() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        let dir = away(files);
        let known = TreeState::Done(id(8));
        t.commands().finish(row.id, known.clone());
        failed(t, row.id, "ClientIo");
        // A second conclusion (for instance, on a change of key) must
        // not be queued ahead of a matching receipt already being saved.
        t.commands().finish(row.id, TreeState::Unknown);
        assert!(complete(t.commands().flush()).is_err());
        assert!(t.try_next().is_none());
        restore(files, dir);
        assert!(matches!(complete(t.next()), Some(TreeEvent::Ended(r)) if r.state == known));
        assert_eq!(state(files), known);
        complete(t.commands().flush()).unwrap();
    });
}

#[test]
fn damaged_request_is_not_runnable() {
    check_files(|t, files| {
        ready(t);
        let row = given(t);
        let path = fs::read_dir(files.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|ext| ext == "tree"))
            .unwrap();
        fs::write(&path, b"damaged").unwrap();
        assert!(
            complete(t.commands().load(row.id).unwrap())
                .unwrap()
                .is_err()
        );
        assert!(!t.commands().current(&row));
        assert!(!t.commands().busy());
        t.commands().connected();
        assert!(matches!(t.commands().first(row.key, &row.store), Due::Idle));
        failed(t, row.id, "ClientIo");
        assert_eq!(t.try_next(), Some(TreeEvent::Unreadable(path.clone())));
        assert_eq!(fs::read(path).unwrap(), b"damaged");
    });
}

#[test]
fn a_click_wakes_an_idle_author_wait_without_unbinding_the_guard() {
    let tmp = Scratch::new();
    let b = example();
    let (app, d) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
    let mut t = app.tree(BranchId::MAIN).unwrap();
    ready(&mut t);
    let row = given(&mut t);
    let commands = d.hub.commands.get().unwrap();
    commands.unbound(row.author);
    complete(t.close()).unwrap();
    drop(t);
    assert!(!commands.busy());
    app.try_now();
    assert!(commands.busy());
    assert!(commands.needs_author());
    assert!(matches!(commands.first(row.key, &row.store), Due::Idle));
    commands.connected();
    assert!(matches!(
        commands.first(row.key, &row.store),
        Due::Ready(_, Route::Status)
    ));
    complete(commands.stop());
    complete(d.records.stop()).unwrap();
}
