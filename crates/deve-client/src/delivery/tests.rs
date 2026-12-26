use super::*;
use deve_editor::{EditId, Revision};
use deve_model::{ActorId, wire::*};

fn done(content: Content) -> Installable {
    Installable {
        subscription: 1,
        message: 4,
        version: Version {
            count: 1,
            fingerprint: [8; 32],
            frontier_ref: [0; 16],
            heads: Some(vec![OpId([1; 32])]),
        },
        cursor: Bytes(vec![1]),
        content,
    }
}

fn part(text: &'static str, offset: u32, len: u32) -> SnapshotContent<'static> {
    SnapshotContent::Text(TextSlice {
        text: text.into(),
        runs: vec![Run {
            op: OpId([2; 32]),
            offset,
            len,
            author: ActorId([3; 32]),
        }],
    })
}

#[test]
fn consecutive_scalar_edits_preserve_the_names_of_each_piece() {
    let mut first = done(Content::Snapshot(vec![
        part("a字", 4, 2),
        part("🦀x", 6, 2),
    ]));
    let d = Delivery::take(&mut first, vec![OpId([1; 32])], None).unwrap();
    assert!(matches!(first.content,Content::Snapshot(parts) if parts.is_empty()));
    assert_eq!(d.last_change(), None);
    assert_eq!(d.cost, "a字🦀x".len() + 2 * size_of::<NameRun>());
    let base = d.point.clone();
    assert_eq!(base.len, 4);
    let start = d.first().unwrap();
    assert_eq!(start.text.to_string(), "a字🦀x");
    assert_eq!(
        start.names.runs().next().unwrap().first(),
        name(OpId([2; 32]), 4)
    );
    let mut next = done(Content::Commit(vec![
        ChangeContent::Text(vec![TextChange::Delete(DeletePayload { pos: 1, len: 1 })]),
        ChangeContent::Text(vec![TextChange::Insert(InsertChange {
            pos: 2,
            op: OpId([9; 32]),
            offset: 5,
            len: 2,
            author: ActorId([3; 32]),
            text: "́文".into(),
        })]),
    ]));
    let d = Delivery::take(&mut next, vec![OpId([3; 32])], Some(&base)).unwrap();
    assert_eq!(d.cost, "\u{301}文".len() + 2 * size_of::<TextChange>());
    assert_eq!(d.point.len, 5);
    assert_eq!(d.last_change(), Some(Pos(4)));
    let HostEvent::Changed {
        from,
        to,
        changes,
        answer,
    } = d.deliver(&base, None).event
    else {
        panic!()
    };
    assert_eq!((from, to, answer), (Revision(0), Revision(1), None));
    assert_eq!(start.text.changed(&changes).unwrap().to_string(), "a🦀́文x");
    let mut head = deve_editor::Confirmed::new(start.text, start.names).unwrap();
    head.take(&Changes::identity(4), &[], &changes).unwrap();
    assert!(
        head.names()
            .runs()
            .any(|r| r.first() == name(OpId([9; 32]), 5) && r.len() == 2)
    );
    let answer = Answer {
        edit: EditId(8),
        names: vec![],
        place: None,
    };
    assert!(matches!(Delivery::at_head(&base,answer).event,
        HostEvent::Changed{from,to,changes,answer:Some(a)} if from==to && changes.is_identity() && a.edit==EditId(8)));
}

#[test]
fn a_bad_slice_or_change_cannot_advance_the_head() {
    let base = Point::after(None, vec![], [3; 32], Bytes(vec![]), 2).unwrap();
    for content in [
        Content::Snapshot(vec![part("字", 0, 3)]),
        Content::Snapshot(vec![part("xy", u32::MAX, 2)]),
        Content::Snapshot(vec![SnapshotContent::Tree(vec![])]),
        Content::Commit(vec![ChangeContent::Tree(vec![])]),
        Content::Commit(vec![ChangeContent::Text(vec![TextChange::Delete(
            DeletePayload { pos: 2, len: 1 },
        )])]),
    ] {
        assert!(matches!(
            Delivery::take(&mut done(content), vec![], Some(&base)),
            Err(Failure::Protocol)
        ));
    }
    assert!(Delivery::take(&mut done(Content::Commit(vec![])), vec![], None).is_err());
    let delta = Delivery::take(&mut done(Content::Commit(vec![])), vec![], Some(&base)).unwrap();
    assert!(delta.first().is_err());
    let snapshot = Delivery::take(
        &mut done(Content::Snapshot(vec![part("b", 0, 1)])),
        vec![],
        Some(&base),
    )
    .unwrap();
    assert!(matches!(
        snapshot.deliver(&base, None).event,
        HostEvent::Snapshot {
            revision: Revision(1),
            ..
        }
    ));
}
