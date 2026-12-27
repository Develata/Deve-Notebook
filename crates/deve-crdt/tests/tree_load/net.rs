//! Compare every batch with the difference of two complete snapshots from
//! ordinary walking replay. Neither the changed IDs nor the old values are
//! inferred from the submitted children.
use super::*;
use common::tree_undo_fixtures::tree_undo_errors;
use deve_crdt::tree::{TreeEntry, TreeUpdate};
use std::collections::BTreeMap;

type Old = BTreeMap<NodeId, Option<TreeEntry>>;

fn check(events: &[TreeEvent], size: usize, checked: bool) -> Vec<Old> {
    let mut past = RefPast::of_tree(events);
    let mut full = MoveTree::default();
    let mut tracked = MoveTree::default();
    let mut batches = Vec::new();
    for batch in events.chunks(size) {
        let mut before = full.nodes();
        let mut update = TreeUpdate::new(&mut tracked);
        for event in batch {
            full.apply(event).unwrap();
            if checked {
                update.apply_checked(event, &mut past).unwrap().unwrap();
            } else {
                update.apply_admitted(event, &mut past).unwrap();
            }
        }
        let reported = update.finish();
        let after = full.nodes();
        let expected: Old = before
            .keys()
            .chain(after.keys())
            .filter(|id| before.get(id) != after.get(id))
            .map(|&id| (id, before.get(&id).cloned()))
            .collect();
        assert_eq!(reported, expected, "batch {batch:?}");
        for &id in reported.keys() {
            if let Some(node) = tracked.node(id) {
                before.insert(id, node.clone());
            } else {
                before.remove(&id);
            }
        }
        assert_eq!(before, after);
        assert!(full == tracked);
        assert_eq!(full.replayed_entries(), tracked.replayed_entries());
        batches.push(reported);
    }
    batches
}

#[test]
fn net_includes_a_different_child_unplaced_by_a_late_move() {
    // The creation of x is undone. Move 4 places x under y until the
    // concurrent move 3 arrives, rolls 4 back and turns it into a cycle.
    let (x, y) = (node(1), node(2));
    let events = [
        create(1, A, 1, &[], ROOT, "x"),
        create(2, A, 2, &[], ROOT, "y"),
        tree_undo(5, B, 90, &[1], A, 1),
        mv(4, A, 4, &[1, 2], x, y, "x"),
        mv(3, A, 3, &[1, 2], y, x, "y"),
        tree_undo(6, B, 91, &[3, 4, 5], A, 3),
        tree_revert(7, B, 92, &[6], &[6]),
        tree_revert(8, B, 93, &[7], &[7]),
        mv(9, A, 9, &[8], y, NodeId::TRASH, "gone"),
        mv(10, A, 10, &[9], y, ROOT, "y"),
    ];
    for checked in [false, true] {
        let deltas = check(&events, 1, checked);
        assert_eq!(deltas[4].keys().copied().collect::<Vec<_>>(), [x, y]);
        assert_eq!(deltas[4][&x].as_ref().unwrap().parent, y);
        assert_eq!(deltas[5][&x], None);
        assert_eq!(deltas[6], deltas[4]);
        assert_eq!(deltas[7], deltas[5]);
        let pairs = check(&events, 2, checked);
        assert!(pairs[2..].iter().all(Old::is_empty));
    }
}

#[test]
fn net_of_a_compressed_undo_excludes_a_late_sibling() {
    // Nine creations pass the production list limit. The late creation
    // shares their intent and sorts among them but was outside the undo.
    let mut events: Vec<_> = (1..=9)
        .map(|i| {
            let parents = (i > 1).then(|| i - 1).into_iter().collect::<Vec<_>>();
            create(i, A, 7, &parents, ROOT, "n")
        })
        .collect();
    events.extend([
        tree_undo(10, B, 90, &[9], A, 7),
        create(20, A, 7, &[1], ROOT, "late"),
        tree_revert(11, B, 91, &[10], &[10]),
        tree_revert(12, B, 92, &[11], &[11]),
    ]);
    for checked in [false, true] {
        let deltas = check(&events, 1, checked);
        assert_eq!(deltas[9].len(), 9);
        assert_eq!(deltas[10], [(node(20), None)].into());
        assert_eq!(deltas[11], (1..=9).map(|i| (node(i), None)).collect());
        assert_eq!(deltas[12], deltas[9]);
    }
}

#[test]
fn net_matches_full_snapshots_across_generated_batches() {
    for seed in 0..128 {
        for events in histories(seed) {
            for size in [1, 2 + seed as usize % 11, events.len().max(1)] {
                assert_eq!(check(&events, size, true), check(&events, size, false));
            }
        }
    }
}

#[test]
fn checked_refusals_leave_no_placement_changes() {
    for case in tree_undo_errors() {
        let mut tree = live(&case.setup);
        let initial = tree.clone();
        let mut update = TreeUpdate::new(&mut tree);
        let mut past = RefPast::of_tree(case.setup.iter().chain([&case.probe]));
        let result = update.apply_checked(&case.probe, &mut past).unwrap();
        assert_eq!(result, case.expected, "{}", case.name);
        let changes = update.finish();
        if result.is_err() {
            assert!(changes.is_empty());
            assert!(tree == initial);
        } else {
            // Three valid controls accompany the refusal vectors.
            assert_eq!(changes.len(), 1);
            assert_ne!(tree.nodes(), initial.nodes());
        }
    }
}
