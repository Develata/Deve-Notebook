use super::*;
use deve_model::{ActorId, BranchId, IntentId, SignerKey};

fn insert(text: &'static str, more: bool) -> wire::HistoryRow<'static> {
    wire::HistoryRow {
        op_id: OpId::from_u64(1),
        branch: BranchId::MAIN,
        author: ActorId::from_u64(1),
        signer: SignerKey([1; 32]),
        grant: OpId::from_u64(3),
        intent: IntentId::from_u64(4),
        received_ms_local: Some(0),
        parents: Frontier::root(),
        auth_deps: Frontier::root(),
        payload: HistoryPayload::Insert(wire::InsertPayload {
            pos: 0,
            text: text.into(),
        }),
        more,
    }
}

#[test]
fn history_repeats_the_fixed_fields_and_keeps_advancing() {
    let mut row = insert("", true);
    row.parents = [OpId::from_u64(2)].into();
    let mut f = Fragments::default();
    assert!(f.history(&row));
    row.parents = [OpId::from_u64(3)].into();
    row.auth_deps = [OpId::from_u64(1)].into();
    assert!(f.history(&row));
    assert!(f.history(&insert("甲", true)));
    assert!(f.history(&insert("乙", false)));
    assert!(f.0.is_none());

    let rejects = |end| {
        let mut f = Fragments::default();
        assert!(f.history(&insert("甲", true)));
        assert!(!f.history(&end), "{end:?}");
    };
    let end = || insert("乙", false);
    rejects(insert("", false));
    rejects(wire::HistoryRow {
        author: ActorId::from_u64(2),
        ..end()
    });
    rejects(wire::HistoryRow {
        branch: BranchId([3; 16]),
        ..end()
    });
    rejects(wire::HistoryRow {
        signer: SignerKey([3; 32]),
        ..end()
    });
    rejects(wire::HistoryRow {
        grant: OpId::from_u64(2),
        ..end()
    });
    rejects(wire::HistoryRow {
        intent: IntentId::from_u64(3),
        ..end()
    });
    rejects(wire::HistoryRow {
        received_ms_local: None,
        ..end()
    });
    rejects(wire::HistoryRow {
        parents: [OpId::from_u64(5)].into(),
        ..end()
    });
    rejects(wire::HistoryRow {
        payload: HistoryPayload::Insert(wire::InsertPayload {
            pos: 1,
            text: "乙".into(),
        }),
        ..end()
    });
    rejects(wire::HistoryRow {
        payload: HistoryPayload::Revert(wire::RevertPayload {
            targets: [OpId::from_u64(4)].into(),
        }),
        ..end()
    });
}

#[test]
fn consecutive_fragments_of_the_same_set_are_strictly_ordered() {
    for (n, ok) in [(1, false), (2, false), (3, true)] {
        let row = |id, more| wire::HistoryRow {
            payload: HistoryPayload::Revert(wire::RevertPayload {
                targets: [OpId::from_u64(id)].into(),
            }),
            ..insert("", more)
        };
        let mut f = Fragments::default();
        assert!(f.history(&row(2, true)));
        assert_eq!(f.history(&row(n, false)), ok);
    }
}

#[test]
fn delete_and_undo_repeat_even_when_only_the_sets_are_split() {
    let delete = |pos, len| HistoryPayload::Delete(wire::DeletePayload { pos, len });
    let undo = |a, i| {
        HistoryPayload::Undo(wire::UndoPayload {
            target_author: ActorId::from_u64(a),
            target_intent: IntentId::from_u64(i),
        })
    };
    for payload in [delete(3, 4), undo(5, 6)] {
        let first = wire::HistoryRow {
            parents: [OpId::from_u64(2), OpId::from_u64(7)].into(),
            payload: payload.clone(),
            ..insert("", true)
        };
        let second = wire::HistoryRow {
            auth_deps: [OpId::from_u64(3), OpId::from_u64(8)].into(),
            payload: payload.clone(),
            ..insert("", false)
        };
        let accepts = |tail| {
            let mut f = Fragments::default();
            assert!(f.history(&first));
            f.history(&tail)
        };
        // A new set starts its own order, even with a smaller first ID.
        assert!(accepts(second.clone()));
        // A whole row can have no slices. A continuation must advance.
        let whole = wire::HistoryRow {
            payload: payload.clone(),
            ..insert("", false)
        };
        assert!(Fragments::default().history(&whole));
        assert!(!accepts(whole));
        for changed in [delete(4, 4), delete(3, 5), undo(4, 6), undo(5, 7)] {
            assert!(!accepts(wire::HistoryRow {
                payload: changed,
                ..second.clone()
            }));
        }
        // Compare the previous last ID with the next first, including
        // when that next fragment already reaches the evidence.
        for (id, ok) in [(6, false), (7, false), (9, true)] {
            assert_eq!(
                accepts(wire::HistoryRow {
                    parents: [OpId::from_u64(id), OpId::from_u64(10)].into(),
                    ..second.clone()
                }),
                ok
            );
        }
    }
}

#[test]
fn a_history_row_cannot_end_before_its_text_or_targets() {
    let revert = |targets| HistoryPayload::Revert(wire::RevertPayload { targets });
    for (empty, full) in [
        (insert("", false).payload, insert("甲", false).payload),
        (revert(Frontier::root()), revert([OpId::from_u64(8)].into())),
    ] {
        let first = wire::HistoryRow {
            payload: empty.clone(),
            parents: [OpId::from_u64(5)].into(),
            ..insert("", true)
        };
        let header = wire::HistoryRow {
            payload: empty,
            auth_deps: [OpId::from_u64(2)].into(),
            ..insert("", false)
        };
        assert!(!Fragments::default().history(&header));
        let mut f = Fragments::default();
        assert!(f.history(&first));
        assert!(!f.history(&header));

        let mut f = Fragments::default();
        assert!(f.history(&first));
        assert!(f.history(&wire::HistoryRow {
            more: true,
            ..header
        }));
        assert!(f.history(&wire::HistoryRow {
            payload: full,
            ..insert("", false)
        }));
        assert!(f.0.is_none());
    }
}
