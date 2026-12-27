use super::*;
use crate::backup::example;
use deve_editor::{Pos, Revision};
use deve_model::wire::{Bytes, ErrorCode};

fn version(n: usize) -> Arc<Point> {
    let heads = (0..n as u64).map(OpId::from_u64).collect();
    Point::after(None, heads, [1; 32], Bytes(vec![]), 4).unwrap()
}

fn who() -> Binding {
    Binding {
        key: example().key,
        author: ActorId([9; 32]),
    }
}

fn change(n: u64, action: Action) -> Request {
    Request::Submit {
        edit: EditId(n),
        step: StepId(n),
        base: Revision(0),
        action,
    }
}

fn write(owner: u64, point: &Arc<Point>, len: usize) -> Item<Submission> {
    let b = example();
    let cuts = vec![Splice {
        at: Pos(1),
        len: 1,
        text: "a".repeat(len),
    }];
    let work = Submission::new(
        who(),
        b.repo,
        b.address,
        point,
        change(1, Action::Splices(cuts)),
        &mut Ids::default(),
    )
    .unwrap();
    Item {
        owner,
        work,
        disk: Arc::new(Disk::default()),
        fence: 4,
    }
}

#[test]
fn a_largest_base_is_sized_before_admission_and_a_largest_request_fits_alone() {
    let mut orders = Orders::default();
    assert_eq!(limit(), 16 << 20);
    let too_wide = write(1, &version(524_288), 1);
    assert!(too_wide.work.size > limit());
    assert!(matches!(
        orders.admit(too_wide),
        Err(ErrorCode::RequestTooLarge)
    ));
    let header = write(1, &version(0), 0).work.size;
    let point = version((limit() - header - 1) / 32);
    let len = limit() - header - point.heads.len() * 32;
    let over = write(1, &point, len + 1);
    assert_eq!(over.work.size, limit() + 1);
    assert!(matches!(
        orders.admit(over),
        Err(ErrorCode::RequestTooLarge)
    ));
    assert_eq!(orders.used, 0);
    assert!(orders.waiting.is_empty());
    assert!(orders.admit(write(1, &point, len)).unwrap());
    let fits = orders.ready.pop_front().unwrap().freeze();
    assert_eq!(fits.work.frozen.plan.bytes().len(), 16 << 20);
    assert_eq!(orders.used, limit());
    assert!(fits.work.frozen.wide);
    assert!(!orders.admit(write(2, &version(0), 1)).unwrap());
    orders.withdraw(1);
    assert_eq!(orders.used, limit());
    assert!(orders.next().is_none());
    orders.settle(fits.work);
    assert_eq!(orders.next().unwrap().owner, 2);
}

#[test]
fn a_small_edit_never_jumps_a_waiting_one_and_close_frees_no_admitted_bytes() {
    let mut orders = Orders::default();
    let point = version(0);
    let first = write(1, &point, 3);
    let n = first.work.size;
    orders.used = limit() - n * 2;
    assert!(orders.admit(first).unwrap());
    let first = orders.ready.front().unwrap();
    assert_eq!(first.work.size, n);
    assert_eq!(first.fence, 4);
    assert_eq!(first.disk.status().durable, 0);
    assert_eq!(first.work.edit, EditId(1));
    for owner in 2..=4 {
        let next = write(owner, &point, if owner == 2 { 5 } else { 1 });
        assert!(!orders.admit(next).unwrap());
    }
    orders.withdraw(1);
    orders.withdraw(3);
    assert_eq!(orders.used, limit() - n);
    assert!(orders.next().is_none());
    let first = orders.ready.pop_front().unwrap().freeze();
    assert!(!first.work.frozen.wide);
    orders.settle(first.work);
    let second = orders.next().unwrap();
    assert_eq!(second.owner, 2);
    let fourth = orders.next().unwrap();
    assert_eq!(fourth.owner, 4);
    assert_eq!(orders.used, limit());
}

#[test]
fn exact_request_identity_bytes_undo_and_redo_follow_one_opening() {
    let b = example();
    let point = version(64);
    let mut ids = Ids::default();
    let edit = Action::Splices(vec![Splice {
        at: Pos(2),
        len: 1,
        text: "字🦀".into(),
    }]);
    let mut stale = change(1, edit.clone());
    if let Request::Submit { base, .. } = &mut stale {
        *base = Revision(4);
    }
    let make = |r, ids: &mut Ids| Submission::new(who(), b.repo, b.address, &point, r, ids);
    assert!(make(stale, &mut ids).is_err());
    assert!(make(change(2, Action::Undo(StepId(1))), &mut ids).is_err());
    let ticket = ids.request(EditId(1)).unwrap();
    let s = make(change(1, edit), &mut ids).unwrap().freeze();
    assert_eq!(s.step, StepId(1));
    assert_eq!(s.frozen.status().request_id, ticket.id);
    assert!(!s.frozen.wide);
    let intent = ids.target(StepId(1)).unwrap();
    let check = |s: &Material| {
        let Call::Command(c) = s.frozen.direct() else {
            panic!()
        };
        assert_eq!(
            (c.repo, c.creating_key, c.request_id, c.method_version),
            (b.repo, b.key, s.ticket.id, 1)
        );
        let canonical = RequestV1 {
            repo: b.repo,
            form: RequestForm::Command(c.command.clone()),
        };
        assert_eq!(canonical.encode(), s.frozen.plan.bytes());
        assert_eq!(canonical.digest(), s.frozen.status().digest);
        assert_eq!(c.digest, s.frozen.status().digest);
        assert_eq!(c.command.author(), who().author);
    };
    check(&s);
    let Call::Command(c) = s.frozen.direct() else {
        panic!()
    };
    let Command::DocEdit {
        base,
        doc,
        merge,
        input: EditInput::Splices(cuts),
    } = c.command.into_command()
    else {
        panic!()
    };
    assert_eq!(
        (base.intent, base.branch, doc, merge),
        (intent, b.address.branch, b.address.doc, true)
    );
    assert!(base.base.iter().eq(&point.heads));
    assert_eq!(
        cuts,
        [Cut {
            pos: 2,
            len: 1,
            text: "字🦀"
        }]
    );
    let undo = make(change(2, Action::Undo(StepId(1))), &mut ids)
        .unwrap()
        .freeze();
    check(&undo);
    let Call::Command(c) = undo.frozen.direct() else {
        panic!()
    };
    assert!(
        matches!(c.command.command(),Command::UndoIntent{target_author,target_intent,..} if *target_intent==intent && *target_author==who().author)
    );
    let redo = change(3, Action::Redo(StepId(2)));
    assert!(make(redo.clone(), &mut ids).is_err());
    let target = OpId([8; 32]);
    ids.answered(StepId(2), target);
    let redo = make(redo, &mut ids).unwrap().freeze();
    check(&redo);
    let Call::Command(c) = redo.frozen.direct() else {
        panic!()
    };
    assert!(
        matches!(c.command.command(),Command::RedoOps{targets,..} if *targets==[target].into())
    );
}

#[test]
fn a_waiting_edit_is_bounded_also_across_splices() {
    let point = version(0);
    let action = |extra: usize| {
        Action::Splices(vec![
            Splice {
                at: Pos(0),
                len: 0,
                text: "a".repeat(1 << 19),
            },
            Splice {
                at: Pos(2),
                len: 0,
                text: "b".repeat((1 << 19) + extra),
            },
        ])
    };
    let make = |n| {
        Submission::new(
            who(),
            example().repo,
            example().address,
            &point,
            change(1, action(n)),
            &mut Ids::default(),
        )
    };
    assert!(make(0).is_ok());
    assert!(make(1).is_err());
}

#[test]
fn one_allowance_and_wait_order_for_edits_and_the_tree() {
    let point = version(0);
    let mut orders = Orders::default();
    assert!(orders.admit(write(1, &point, 7)).unwrap());
    let old = orders.ready.pop_front().unwrap().freeze();
    assert!(!orders.tree(limit()));
    assert!(!orders.admit(write(2, &point, 8)).unwrap());
    orders.settle(old.work);
    assert!(orders.next().is_none());
    assert!(orders.tree(limit()));
    assert_eq!(orders.charged(), limit());
    assert!(orders.next().is_none());
    assert!(!orders.admit(write(3, &point, 1)).unwrap());
    orders.release_tree(limit());
    assert!(!orders.tree(limit()));
    orders.withdraw(2);
    let third = orders.next().unwrap().freeze();
    assert_eq!(third.owner, 3);
    assert!(!orders.tree(limit()));
    orders.settle(third.work);
    assert!(orders.tree(limit()));
    orders.release_tree(limit());
    assert_eq!(orders.charged(), 0);
}
