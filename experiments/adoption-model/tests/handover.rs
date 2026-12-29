//! Check the pagination oracle against the complete uncut event history.
#[path = "../../../docs/research/2026-12-30-patch-algebra/handover/fixture.rs"]
mod fixture;
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use fixture::{N, Plan, SCALARS, text};

fn number(i: u8) -> OpId {
    OpId::from_u64(i.into())
}
fn offset(n: u64) -> u32 {
    (n as u32) * (SCALARS as u32)
}

fn event(i: u8) -> TextEvent {
    let author = ActorId::from_u64(13);
    let run = |lo, hi| TextOp::Insert {
        pos: offset(lo),
        text: String::from_utf8((lo..hi).flat_map(text).collect()).unwrap(),
    };
    let edit = match i {
        1..=32 => run(2 * u64::from(i - 1), 2 * u64::from(i)),
        34 => run(8, 10),
        33 | 35 => TextOp::Delete {
            pos: offset(8),
            len: offset(2),
        },
        36 => TextOp::Undo {
            target: IntentKey {
                author,
                intent: IntentId::from_u64(35),
            },
        },
        37 => TextOp::Insert {
            pos: offset(N - 2),
            text: "!".into(),
        },
        _ => unreachable!(),
    };
    if let TextOp::Insert { text, .. } = &edit {
        // Reserve at least half the rules-1 body for non-text fields.
        assert!(text.len() <= 512 * 1024);
    }
    let parents = match i {
        1 => Frontier::root(),
        37 => Frontier::from([number(35)]),
        _ => Frontier::from([number(i - 1)]),
    };
    TextEvent {
        id: number(i),
        author,
        intent: IntentId::from_u64(i.into()),
        text_parents: parents,
        auth_deps: Frontier::root(),
        op: edit,
    }
}

fn check(t: &EgWalkerText, plan: Plan, final_view: bool) {
    let mut count = 0;
    for i in 0..N {
        let restored = final_view && plan.early() && (8..10).contains(&i);
        let slot = if restored { N + i - 8 } else { i };
        let b = plan.payload(slot);
        assert_eq!(b[0], u8::from(restored));
        let id = number(b[4]);
        let start = u32::from_le_bytes(b[7..11].try_into().unwrap());
        let len = offset(1);
        let runs = t
            .visible_runs_in(offset(i)..offset(i + 1))
            .collect::<Vec<_>>();
        assert_eq!(runs, [(id, start, len)]);
        let (writer, chars) = t.text_of(id, start, len).unwrap();
        assert_eq!(writer, ActorId::from_u64(b[5].into()));
        assert!(chars.eq(std::str::from_utf8(&b[11..]).unwrap().chars()));
        count += b.len() - 11;
    }
    assert_eq!(count, 16 << 20);
    assert_eq!(t.visible_len(), offset(N) + u32::from(final_view));
    if final_view {
        assert_eq!(t.visible_runs().last(), Some((number(37), 0, 1)));
        assert_eq!(t.visible_values().last(), Some('!'));
    }
}

#[test]
fn both_fresh_plans_return_the_same_insertion_and_keep_the_late_append() {
    use Plan::{Earlier, First, Same};
    let mut text = EgWalkerText::default();
    for i in 1..=32 {
        text.apply(&event(i)).unwrap();
    }
    check(&text, Earlier, false);
    for i in 33..=34 {
        text.apply(&event(i)).unwrap();
    }
    check(&text, First, false);
    check(&text, Same, false);
    text.apply(&event(35)).unwrap();
    assert_eq!(text.visible_len(), offset(N - 2));
    assert_eq!(
        text.visible_runs().collect::<Vec<_>>(),
        (1..=32)
            .filter(|&i| i != 5)
            .map(|i| (number(i), 0, offset(2)))
            .collect::<Vec<_>>()
    );
    text.apply(&event(37)).unwrap();
    text.apply(&event(36)).unwrap();
    check(&text, Same, true);
    check(&text, Earlier, true);
    let undone = text.undone();
    assert_eq!(undone.len(), 1);
    assert_eq!(
        (undone[0].op, undone[0].covered_by.as_slice()),
        (number(35), [number(36)].as_slice())
    );
}

#[test]
fn a_shared_text_basis_does_not_identify_a_review_window() {
    for plan in [Plan::First, Plan::Same, Plan::Earlier] {
        assert_eq!(Plan::parse(plan.name()), plan);
        assert!(plan.length() < fixture::PROOF && fixture::PROOF < fixture::SEEN);
    }
    assert_eq!(Plan::First.proof(), Plan::Same.proof());
    assert_ne!(Plan::First.evidence(), Plan::Same.evidence());
    assert_eq!(Plan::Same.evidence(), Plan::Earlier.evidence());
    assert_ne!(Plan::Same.proof(), Plan::Earlier.proof());
    assert_eq!(Plan::Same.payload(8)[1..], Plan::Earlier.payload(N)[1..]);
    assert_ne!(Plan::Same.payload(8), Plan::Earlier.payload(N));
}
