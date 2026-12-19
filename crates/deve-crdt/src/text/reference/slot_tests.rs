use super::*;
use crate::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, random_delivery_order, text_undo_history,
};
use crate::text::{EgWalkerText, SlotRun, to_string};
use crate::{LogCorrupt, ReplayPast};
use deve_model::{ActorId, IntentId, TextOp};
use serde_json::Value;

struct Exact(BTreeSet<OpId>);

impl ReplayPast for Exact {
    fn contains(&mut self, _: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        Ok(self.0.contains(&candidate))
    }
}

/// The runs' characters, each with its visibility.
fn chars(runs: &[SlotRun]) -> Vec<(CharId, bool)> {
    assert!(runs.iter().all(|r| r.len > 0), "an empty run: {runs:?}");
    let each = |r: &SlotRun| {
        let (op, visible) = (r.op, r.visible);
        (r.offset..r.offset + r.len).map(move |offset| (CharId { op, offset }, visible))
    };
    runs.iter().flat_map(each).collect()
}

fn verify_reference(
    events: &[TextEvent],
    delivery: impl IntoIterator<Item = usize>,
    label: impl std::fmt::Debug,
) -> u64 {
    let mut handle_rebuilds = 0;
    let mut reference = ReferenceText::default();
    let mut checked = EgWalkerText::with_node_capacity(true, 3);
    let mut admitted = EgWalkerText::new();
    let mut out = Vec::new();
    for i in delivery {
        let event = &events[i];
        let mut exact = Exact(reference.version(&event.text_parents));
        reference.apply(event).unwrap();
        checked.apply(event).unwrap();
        admitted.apply_admitted(event, &mut exact).unwrap();
        let version = reference.everything();
        let view = reference.undo_view(&version);
        let full: Vec<_> = reference
            .order
            .iter()
            .map(|&id| (id, view.is_visible(id)))
            .collect();
        let bounds: Vec<_> = std::iter::once((0, None))
            .chain(
                full.iter()
                    .enumerate()
                    .filter_map(|(i, &(id, visible))| visible.then_some((i, Some(id)))),
            )
            .chain(std::iter::once((full.len(), None)))
            .collect();
        let slots: Vec<_> = std::iter::once((0, None, full.len(), None))
            .chain(bounds.windows(2).chain(bounds.windows(3)).map(|pair| {
                let (start, left) = pair[0];
                let (end, right) = pair[pair.len() - 1];
                (start + usize::from(left.is_some()), left, end, right)
            }))
            .collect();
        for replica in [&checked, &admitted] {
            for &(start, left, end, right) in &slots {
                replica.order_in_slot(left, right, &mut out);
                assert_eq!(
                    chars(&out),
                    full[start..end],
                    "{label:?} after {event:?}, in ({left:?}, {right:?})"
                );
            }
            // One handle answers every slot of this version with at most
            // one rebuild, made when the handle is built.
            let before = EgWalkerText::full_order_rebuilds();
            let order = replica.full_order();
            let built = EgWalkerText::full_order_rebuilds() - before;
            assert!(built <= 1, "{label:?} after {event:?}: {built} rebuilds");
            for &(start, left, end, right) in &slots {
                order.order_in_slot(left, right, &mut out);
                assert_eq!(
                    chars(&out),
                    full[start..end],
                    "{label:?} after {event:?}, in ({left:?}, {right:?}), handle"
                );
            }
            assert_eq!(
                EgWalkerText::full_order_rebuilds() - before,
                built,
                "{label:?} after {event:?}: a handle query rebuilt"
            );
            handle_rebuilds += built;
        }
    }
    handle_rebuilds
}

fn event(id: u64, parents: &[u64], op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        text_parents: parents.iter().copied().map(OpId::from_u64).collect(),
        auth_deps: Frontier::root(),
        op,
    }
}

fn insert(id: u64, parents: &[u64], pos: u32, text: &str) -> TextEvent {
    event(
        id,
        parents,
        TextOp::Insert {
            pos,
            text: text.into(),
        },
    )
}

fn delete(id: u64, parents: &[u64], pos: u32, len: u32) -> TextEvent {
    event(id, parents, TextOp::Delete { pos, len })
}

fn undo(id: u64, parents: &[u64], target: u64) -> TextEvent {
    event(
        id,
        parents,
        TextOp::Undo {
            target: IntentKey {
                author: ActorId::from_u64(1),
                intent: IntentId::from_u64(target),
            },
        },
    )
}

fn redo(id: u64, parent: u64, target: u64) -> TextEvent {
    event(
        id,
        &[parent],
        TextOp::Revert {
            targets: vec![OpId::from_u64(target)],
        },
    )
}

#[test]
fn order_in_slot_reference_random_delivery_prefixes() {
    let mut handle_rebuilds = 0;
    for seed in 1..=24 {
        let config = TextUndoConfig {
            text: TextHistoryConfig {
                steps: 24,
                ..TextHistoryConfig::default()
            },
            ..TextUndoConfig::default()
        };
        let events = text_undo_history(&mut Rng::new(seed), &config);
        let mut rng = Rng::new(seed * 73);
        for delivery in 0..3 {
            handle_rebuilds += verify_reference(
                &events,
                random_delivery_order(&events, &mut rng),
                (seed, delivery),
            );
        }
    }
    assert!(handle_rebuilds > 0, "no handle needed a rebuild");
}

#[test]
fn order_in_slot_reference_late_critical_base_and_insert_delete_controls() {
    let events = [
        insert(1, &[], 0, "abc"),
        delete(2, &[1], 1, 1),
        insert(3, &[2], 1, "X"),
        insert(4, &[2], 2, "Y"),
        undo(5, &[3, 4], 2),
        redo(6, 5, 5),
        undo(7, &[6], 3),
        redo(8, 7, 7),
        insert(9, &[8], 0, "Z"),
    ];
    let mut probe = EgWalkerText::new();
    for e in &events[..4] {
        probe.apply(e).unwrap();
    }
    assert_eq!(probe.internal_base(), Some(2));
    verify_reference(&events, 0..events.len(), "late critical base");
    verify_reference(
        &events,
        [0, 1, 3, 2, 4, 5, 6, 7, 8],
        "reverse concurrent pair",
    );
}

#[test]
fn order_in_slot_call_counter_includes_ephemeral_replicas() {
    let before = EgWalkerText::order_in_slot_calls();
    let mut replica = EgWalkerText::new();
    let mut out = vec![SlotRun {
        op: OpId::from_u64(9),
        offset: 0,
        len: 1,
        visible: true,
    }];
    replica.apply(&insert(1, &[], 0, "a")).unwrap();
    assert_eq!(EgWalkerText::order_in_slot_calls(), before);
    EgWalkerText::new().order_in_slot(None, None, &mut out);
    assert!(out.is_empty(), "output is replaced");
    assert_eq!(EgWalkerText::order_in_slot_calls(), before + 1);
    // A handle counts its queries, not its construction.
    let order = replica.full_order();
    assert_eq!(EgWalkerText::order_in_slot_calls(), before + 1);
    order.order_in_slot(None, None, &mut out);
    order.order_in_slot(None, None, &mut out);
    assert_eq!(EgWalkerText::order_in_slot_calls(), before + 3);
}

/// The output follows the slot's runs, not its characters (D70): between two
/// visible characters, `n - 2` deleted ones and a new one in their middle.
#[test]
fn order_in_slot_lists_runs_not_characters() {
    for n in [9, 1_000_001] {
        let mut replica = EgWalkerText::new();
        let text = "a".repeat(n as usize);
        replica.apply(&insert(1, &[], 0, &text)).unwrap();
        replica.apply(&insert(2, &[1], n / 2, "X")).unwrap();
        replica.apply(&delete(3, &[1], 1, n - 2)).unwrap();
        let at = |offset| {
            let op = OpId::from_u64(1);
            Some(CharId { op, offset })
        };
        let run = |op, offset, len, visible| SlotRun {
            op: OpId::from_u64(op),
            offset,
            len,
            visible,
        };
        let mut out = Vec::new();
        replica.order_in_slot(at(0), at(n - 1), &mut out);
        let hidden = |from, to| run(1, from, to - from, false);
        let want = [hidden(1, n / 2), run(2, 0, 1, true), hidden(n / 2, n - 1)];
        assert_eq!(out, want);
    }
}

fn fixture_id(vectors: &Value, label: &str) -> OpId {
    let hex = vectors["fixtures"][format!("p5 item6: op {label}")]
        .as_str()
        .unwrap();
    assert_eq!(hex.len(), 64);
    OpId(std::array::from_fn(|i| {
        u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()
    }))
}

#[test]
fn order_in_slot_owner_item6_vectors() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../../docs/research/2026-12-15-p5-vectors/vectors_item6.json"
    ))
    .unwrap();
    let mut checked_slots = 0;
    for case in vectors["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let (base_text, mut events) = match name {
            "I6-1-X2" => (
                "abcde",
                vec![delete(4, &[1], 2, 1), insert(2, &[1], 2, "X")],
            ),
            "I6-2-C0" => ("abcde", vec![delete(4, &[1], 2, 1)]),
            "I6-3-mirror" => (
                "abcde",
                vec![delete(4, &[1], 2, 1), insert(2, &[1], 3, "X")],
            ),
            "I6-4-undo-restored-aX" => (
                "aXb",
                vec![
                    delete(4, &[1], 1, 1),
                    delete(5, &[1], 2, 1),
                    undo(6, &[4, 5], 4),
                ],
            ),
            "I6-5-two-splices-one-slot" => (
                "abcdef",
                vec![
                    delete(4, &[1], 3, 2),
                    delete(5, &[4], 1, 2),
                    insert(2, &[1], 4, "X"),
                    insert(3, &[1], 3, "Y"),
                ],
            ),
            "I6-6-hunks-sharing-anchors" => {
                ("abc", vec![delete(4, &[1], 1, 1), insert(2, &[1], 2, "X")])
            }
            _ => panic!("unexpected item 6 vector {name}"),
        };
        events.insert(0, insert(1, &[], 0, base_text));
        let t = fixture_id(&vectors, &format!("t (Insert '{base_text}')"));
        let x = fixture_id(
            &vectors,
            if name == "I6-1-X2" {
                "x (Insert 'X' between b and c)"
            } else {
                "x (Insert 'X')"
            },
        );
        let y = fixture_id(&vectors, "y (Insert 'Y')");
        let replace_id = |id| match id {
            id if id == OpId::from_u64(1) => t,
            id if id == OpId::from_u64(2) => x,
            id if id == OpId::from_u64(3) => y,
            id => id,
        };
        for e in &mut events {
            e.id = replace_id(e.id);
            e.text_parents = e.text_parents.iter().copied().map(replace_id).collect();
        }
        let mut replica = EgWalkerText::new();
        for event in &events {
            replica.apply(event).unwrap();
        }
        assert_eq!(
            to_string(&replica.visible()),
            case["C"].as_str().unwrap(),
            "{name}"
        );
        let mut base = Vec::new();
        let mut expected = Vec::new();
        for entry in case["full_order"].as_array().unwrap() {
            let op = match entry[0].as_str().unwrap() {
                "t" => t,
                "x" => x,
                "y" => y,
                label => panic!("unexpected insert label {label}"),
            };
            let offset = u32::try_from(entry[1].as_u64().unwrap()).unwrap();
            if entry[3].as_bool().unwrap() {
                base.push(expected.len());
            }
            assert_eq!(
                replica
                    .text_of(op, offset, 1)
                    .unwrap()
                    .1
                    .collect::<String>(),
                entry[2].as_str().unwrap(),
                "{name}"
            );
            expected.push((CharId { op, offset }, entry[4].as_bool().unwrap()));
        }
        let mut out = Vec::new();
        replica.order_in_slot(None, None, &mut out);
        assert_eq!(chars(&out), expected, "{name} full order");
        for slot in case["query_slots"].as_array().unwrap() {
            let (left, right) = (
                slot[0].as_i64().unwrap(),
                slot[1].as_u64().unwrap() as usize,
            );
            let left = usize::try_from(left).ok().map(|i| base[i]);
            let right = base.get(right).copied();
            replica.order_in_slot(
                left.map(|i| expected[i].0),
                right.map(|i| expected[i].0),
                &mut out,
            );
            assert_eq!(
                chars(&out),
                expected[left.map_or(0, |i| i + 1)..right.unwrap_or(expected.len())],
                "{name} slot"
            );
            checked_slots += 1;
        }
    }
    assert_eq!(checked_slots, 5);
}
