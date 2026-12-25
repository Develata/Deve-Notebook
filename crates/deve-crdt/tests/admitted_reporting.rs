//! Trusted run reporting against the existing character reporter.

mod common;

use common::replay_past::{RefPast, WrongPast};
use common::undo_fixtures::{A, B, H, delete, insert, op, revert, undo};
use deve_crdt::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, random_delivery_order, text_undo_history,
};
use deve_crdt::text::{ChangeSink, EgWalkerText, TextReplica, VisibleChange, VisibleChar};
use deve_model::{CharId, OpId, TextEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Insert {
        pos: u32,
        op: OpId,
        offset: u32,
        len: u32,
    },
    Delete {
        pos: u32,
        len: u32,
    },
}

#[derive(Default)]
struct Runs(Vec<Run>);

impl ChangeSink for Runs {
    fn insert(&mut self, pos: u32, op: OpId, offset: u32, len: u32) {
        self.0.push(Run::Insert {
            pos,
            op,
            offset,
            len,
        });
    }

    fn delete(&mut self, pos: u32, len: u32) {
        self.0.push(Run::Delete { pos, len });
    }
}

fn expand(
    replica: &EgWalkerText,
    op: OpId,
    offset: u32,
    len: u32,
) -> impl Iterator<Item = VisibleChar> + '_ {
    let (author, chars) = replica.text_of(op, offset, len).unwrap();
    (offset..offset + len)
        .zip(chars)
        .map(move |(offset, value)| VisibleChar {
            id: CharId { op, offset },
            value,
            author,
        })
}

fn expanded_edits(replica: &EgWalkerText, runs: &[Run]) -> Vec<VisibleChange> {
    let mut edits = Vec::new();
    for &run in runs {
        match run {
            Run::Insert {
                pos,
                op,
                offset,
                len,
            } => {
                let run = expand(replica, op, offset, len);
                match edits.last_mut() {
                    Some(VisibleChange::Insert { pos: p, chars })
                        if *p as usize + chars.len() == pos as usize =>
                    {
                        chars.extend(run);
                    }
                    _ => edits.push(VisibleChange::Insert {
                        pos,
                        chars: run.collect(),
                    }),
                }
            }
            Run::Delete { pos, len } => edits.push(VisibleChange::Delete { pos, len }),
        }
    }
    edits
}

// Splits the older reporter's insertion groups by source op and offset.
fn maximal_runs(edits: &[VisibleChange]) -> Vec<Run> {
    let mut runs = Vec::new();
    for edit in edits {
        match edit {
            VisibleChange::Insert { pos, chars } => {
                for (i, c) in chars.iter().enumerate() {
                    let pos = *pos + u32::try_from(i).unwrap();
                    match runs.last_mut() {
                        Some(Run::Insert {
                            pos: p,
                            op,
                            offset,
                            len,
                        }) if *p + *len == pos
                            && *op == c.id.op
                            && *offset + *len == c.id.offset =>
                        {
                            *len += 1;
                        }
                        _ => runs.push(Run::Insert {
                            pos,
                            op: c.id.op,
                            offset: c.id.offset,
                            len: 1,
                        }),
                    }
                }
            }
            &VisibleChange::Delete { pos, len } => runs.push(Run::Delete { pos, len }),
        }
    }
    runs
}

// Merges each sink insert run that continues the previous one: same op,
// consecutive offsets, adjacent positions.
fn merge_continuing(runs: &[Run]) -> Vec<Run> {
    let mut merged: Vec<Run> = Vec::new();
    for &run in runs {
        match (merged.last_mut(), run) {
            (
                Some(Run::Insert {
                    pos: p,
                    op: o,
                    offset: f,
                    len: l,
                }),
                Run::Insert {
                    pos,
                    op,
                    offset,
                    len,
                },
            ) if *p + *l == pos && *o == op && *f + *l == offset => *l += len,
            _ => merged.push(run),
        }
    }
    merged
}

fn no_validation(replica: &EgWalkerText) {
    let counts = replica.replay_counters();
    assert_eq!(counts.judgments, 0);
    assert_eq!(counts.past_walk_steps.total(), 0);
}

fn compare_event(
    checked: &mut EgWalkerText,
    admitted: &mut EgWalkerText,
    event: &TextEvent,
    past: &mut RefPast,
) -> (Runs, Vec<VisibleChange>) {
    let mut expected = Vec::new();
    let mut sink = Runs::default();
    checked.apply_reporting(event, &mut expected).unwrap();
    admitted
        .apply_admitted_reporting(event, past, &mut sink)
        .unwrap();
    assert_eq!(
        expanded_edits(admitted, &sink.0),
        expected,
        "edit from {event:?}"
    );
    no_validation(admitted);
    assert_eq!(
        admitted.replay_counters().past_questions as usize,
        past.asked.len()
    );
    assert_eq!(admitted.applied_frontier(), checked.applied_frontier());
    assert_eq!(admitted.undone(), checked.undone());
    assert_eq!(admitted.control(), checked.control());
    let walk: Vec<_> = admitted
        .visible_runs()
        .flat_map(|(op, offset, len)| expand(admitted, op, offset, len))
        .collect();
    assert_eq!(walk, checked.visible(), "visible run walk after {event:?}");
    let before = admitted.char_lookups();
    assert!(admitted.visible_values().eq(walk.iter().map(|c| c.value)));
    assert_eq!(admitted.char_lookups(), before);
    (sink, expected)
}

#[test]
fn visible_values_cross_inserts_and_store_chunks_without_source_lookups() {
    let mut text = EgWalkerText::new();
    assert_eq!(text.visible_values().next(), None);
    let head = "界".repeat(4095);
    let tail = "🦀a\u{301}".repeat(2049);
    text.apply(&insert(1, A, 1, &[], 0, &head)).unwrap();
    text.apply(&insert(2, B, 2, &[1], 4095, &tail)).unwrap();
    assert_eq!(text.document_spans(), 1);
    let before = text.char_lookups();
    assert!(text.visible_values().eq(head.chars().chain(tail.chars())));
    assert_eq!(text.char_lookups(), before);
    text.apply(&delete(3, B, 3, &[2], 4094, 3)).unwrap();
    let before = text.char_lookups();
    assert!(
        text.visible_values()
            .eq(head.chars().take(4094).chain(tail.chars().skip(2)))
    );
    assert_eq!(text.char_lookups(), before);
    text.apply(&undo(4, H, 4, &[3], B, 3)).unwrap();
    let before = text.char_lookups();
    assert!(text.visible_values().eq(head.chars().chain(tail.chars())));
    assert_eq!(text.char_lookups(), before);
    text.apply(&revert(5, H, 5, &[4], &[4])).unwrap();
    let before = text.char_lookups();
    assert!(
        text.visible_values()
            .eq(head.chars().take(4094).chain(tail.chars().skip(2)))
    );
    assert_eq!(text.char_lookups(), before);
}

#[test]
fn admitted_reporting_matches_reporting_per_event() {
    for seed in 1..=40 {
        let cfg = TextUndoConfig {
            text: TextHistoryConfig {
                steps: 36,
                ..TextHistoryConfig::default()
            },
            ..TextUndoConfig::default()
        };
        let events = text_undo_history(&mut Rng::new(seed), &cfg);
        let mut rng = Rng::new(seed * 31);
        for _ in 0..3 {
            let mut past = RefPast::of_text(&events);
            let mut checked = EgWalkerText::new();
            let mut admitted = EgWalkerText::new();
            for i in random_delivery_order(&events, &mut rng) {
                compare_event(&mut checked, &mut admitted, &events[i], &mut past);
            }
        }
    }
}

#[test]
fn admitted_reporting_cold_load_controls_and_appends() {
    let events = [
        insert(1, A, 1, &[], 0, "aé🙂d"),
        delete(2, B, 2, &[1], 1, 2),
        undo(3, H, 3, &[2], B, 2),
        undo(4, H, 4, &[3], A, 1),
        revert(5, H, 5, &[4], &[4]),
        revert(6, H, 6, &[5], &[3]),
        insert(7, B, 7, &[6], 1, "中"),
        delete(8, B, 8, &[7], 0, 1),
    ];
    for cold_len in [2, 4, 6] {
        let mut past = RefPast::of_text(&events);
        let mut admitted = EgWalkerText::new();
        let mut checked = EgWalkerText::new();
        for event in &events[..cold_len] {
            admitted.apply_admitted(event, &mut past).unwrap();
            checked.apply(event).unwrap();
        }
        no_validation(&admitted);
        for event in &events[cold_len..] {
            compare_event(&mut checked, &mut admitted, event, &mut past);
        }
        // Reading by insert identity works even for deleted text.
        let (author, hidden) = admitted.text_of(op(1), 1, 2).unwrap();
        assert_eq!(author, events[0].author);
        assert_eq!(hidden.collect::<String>(), "é🙂");
        assert!(admitted.text_of(op(1), 4, 0).is_some());
        assert!(admitted.text_of(op(1), 3, 2).is_none());
        assert!(admitted.text_of(op(1), u32::MAX, 2).is_none());
        assert!(admitted.text_of(op(2), 0, 0).is_none());
        assert!(admitted.text_of(op(99), 0, 0).is_none());
    }
}

#[test]
fn admitted_reporting_fragmented_restore_and_spans_crossing_source_inserts() {
    let events = [
        insert(1, A, 1, &[], 0, "aé"),
        insert(2, B, 2, &[1], 2, "cd"),
        delete(3, B, 3, &[2], 0, 4),
        insert(4, A, 4, &[2], 1, "X"),
        undo(5, H, 5, &[3, 4], B, 3),
    ];
    for order in [[0, 1, 2, 3, 4], [0, 1, 3, 2, 4]] {
        let mut past = RefPast::of_text(&events);
        let mut checked = EgWalkerText::new();
        let mut admitted = EgWalkerText::new();
        for i in &order[..4] {
            compare_event(&mut checked, &mut admitted, &events[*i], &mut past);
        }
        let (runs, expected) = compare_event(&mut checked, &mut admitted, &events[4], &mut past);
        // The sink's own runs, merged where one continues the previous
        // (the contract allows that split), not only their expansion: the
        // restore is split by the concurrent insert and the source boundary.
        assert_eq!(merge_continuing(&runs.0), maximal_runs(&expected));
        assert_eq!(
            maximal_runs(&expected),
            [
                Run::Insert {
                    pos: 0,
                    op: op(1),
                    offset: 0,
                    len: 1
                },
                Run::Insert {
                    pos: 2,
                    op: op(1),
                    offset: 1,
                    len: 1
                },
                Run::Insert {
                    pos: 3,
                    op: op(2),
                    offset: 0,
                    len: 2
                },
            ]
        );
        assert_eq!(admitted.document_spans(), 3);
        assert_eq!(
            admitted.visible_runs().collect::<Vec<_>>(),
            [(op(1), 0, 1), (op(4), 0, 1), (op(1), 1, 1), (op(2), 0, 2)]
        );
    }
}

#[test]
fn admitted_reporting_damaged_event_with_partial_edit_is_silent() {
    let events = [
        insert(1, A, 1, &[], 0, "a"),
        insert(2, B, 2, &[1], 1, "X"),
        // Concurrent with X. The walker can delete a before it discovers
        // there is no second character in this delete's prepare version.
        delete(3, A, 3, &[1], 0, 2),
    ];
    let mut past = RefPast::of_text(&events);
    let mut admitted = EgWalkerText::new();
    for event in &events[..2] {
        admitted.apply_admitted(event, &mut past).unwrap();
    }
    let mut sink = Runs::default();
    let error = admitted
        .apply_admitted_reporting(&events[2], &mut past, &mut sink)
        .unwrap_err();
    assert_eq!(error.event, events[2].id);
    assert_eq!(error.reason, "rebuilt delete: end with characters left");
    assert!(sink.0.is_empty());
    no_validation(&admitted);
}

#[test]
fn admitted_reporting_detectable_wrong_membership_is_silent() {
    let events = [insert(1, A, 1, &[], 0, "a"), undo(2, H, 2, &[], A, 1)];
    let mut past = WrongPast::default();
    for event in &events {
        past.exact.add_text(event);
    }
    past.set(op(2), op(1), true);
    let mut admitted = EgWalkerText::new();
    admitted.apply_admitted(&events[0], &mut past).unwrap();
    let mut sink = Runs::default();
    let error = admitted
        .apply_admitted_reporting(&events[1], &mut past, &mut sink)
        .unwrap_err();
    assert_eq!(error.event, events[1].id);
    assert_eq!(error.reason, "walker prepare flips: insert absent");
    assert!(sink.0.is_empty());
    no_validation(&admitted);
    assert_eq!(admitted.replay_counters().past_questions, 1);
}
