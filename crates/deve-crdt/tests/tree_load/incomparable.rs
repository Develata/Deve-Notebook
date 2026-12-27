//! D114(3). Equal counted metadata can describe incomparable covers.
//! Expected IDs come from the explicit branch lengths below.

use super::*;
use common::tree_undo_fixtures::nodes;
use common::undo_fixtures::{op, undone};
use deve_crdt::{ReplayPast, UndoneOp};
use deve_model::OpId;

fn counted(events: &[TreeEvent], questions: u64, visits: u64) -> MoveTree {
    let mut past = RefPast::of_tree(events);
    let mut batch = TreeLoad::default();
    for e in events {
        batch.apply_admitted(e, &mut past).unwrap();
    }
    assert_eq!(past.asked.len() as u64, questions);
    assert_eq!(batch.replay_counters().stored_cover_steps, 0);
    let (result, work) = batch.finish_counted();
    let tree = result.unwrap();
    assert_eq!(work.judgments, 0);
    assert_eq!(work.past_walk_steps.total(), 0);
    assert_eq!(work.past_questions, questions);
    assert_eq!(work.stored_cover_steps, visits);
    tree
}

/// One error at an otherwise exact source. Retain the failing pair in the
/// trace so an error followed by more questions is distinguishable, too.
struct FailingPast {
    exact: RefPast,
    fail: (OpId, OpId),
}

impl ReplayPast for FailingPast {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        let exact = self.exact.contains(event, candidate)?;
        if (event, candidate) == self.fail {
            return Err(LogCorrupt {
                event,
                reason: "selected membership failure",
            });
        }
        Ok(exact)
    }
}

#[test]
fn each_sibling_question_can_be_the_first_error() {
    // All moves of one intent precede every Undo. No Undo precedes
    // another in the graph. There is no pass to recover a stored cover.
    for m in [1_u64, 8, 9] {
        let mut events = vec![create(1, A, 1, &[], ROOT, "one")];
        for id in 2..=m {
            events.push(create(id, A, 1, &[id - 1], ROOT, &format!("m{id}")));
        }
        let mut queries = vec![];
        for id in m + 1..=m + 3 {
            events.push(tree_undo(id, A, id, &[m], A, 1));
            if id > m + 1 {
                queries.push((op(id), op(id - 1)));
            }
            queries.extend((1..=m).map(|candidate| (op(id), op(candidate))));
        }
        let tree = counted(&events, 3 * m + 2, 0);
        assert!(tree.nodes().is_empty());
        assert!(tree == live(&events));
        for (at, &fail) in queries.iter().enumerate() {
            let mut loader = TreeLoad::default();
            let mut past = FailingPast {
                exact: RefPast::of_tree(&events),
                fail,
            };
            let result = events
                .iter()
                .try_for_each(|e| loader.apply_admitted(e, &mut past));
            assert_eq!(
                result,
                Err(LogCorrupt {
                    event: fail.0,
                    reason: "selected membership failure"
                })
            );
            assert_eq!(past.exact.asked, &queries[..=at]);
        }
    }
}

#[test]
fn equal_length_newest_and_floor_do_not_identify_a_cover() {
    let mut events = vec![create(1, A, 1, &[], ROOT, "c")];
    for j in 2..=8 {
        events.push(create(j, A, 1, &[j - 1], ROOT, "c"));
    }
    events.extend([
        create(9, A, 1, &[1], ROOT, "x"),
        create(10, A, 1, &[1], ROOT, "y"),
        tree_undo(11, A, 11, &[8, 9], A, 1),
        tree_undo(12, A, 12, &[8, 10], A, 1),
    ]);

    // Each pass pops both parents, seven chain edges and the side edge.
    // Event 1 is popped twice. It is covered only once by each undo.
    let both = counted(&events, 21, 20);
    assert!(both.nodes().is_empty());
    let shared: &[u64] = &[11, 12];
    let mut want: Vec<_> = (1..=8).map(|j| (j, shared)).collect();
    want.push((9, &[11]));
    want.push((10, &[12]));
    assert_eq!(both.undone(), undone(&want));

    // One extra target question. Only undo 12 needs its pass now.
    events.push(tree_revert(13, A, 13, &[11, 12], &[11]));
    let one = counted(&events, 22, 10);
    assert_eq!(one.nodes(), nodes(&[(node(9), ROOT, "x")]));
    let remaining: &[u64] = &[12];
    let keep: Vec<_> = (1..=8).chain([10]).map(|j| (j, remaining)).collect();
    assert_eq!(one.undone(), undone(&keep));
}

#[test]
fn a_hole_revisits_parent_edges_even_when_no_more_questions_are_needed() {
    // Replace 1 -> 2 in the shared chain above with two layers of width r
    // from another intent. All r² middle edges are above the cover floor.
    for r in [1_u64, 3, 9, 33] {
        let lower: Vec<_> = (20..20 + r).collect();
        let upper: Vec<_> = (20 + r..20 + 2 * r).collect();
        let mut events = vec![create(1, A, 1, &[], ROOT, "c")];
        for (layer, parents) in [(&lower, &[1_u64][..]), (&upper, lower.as_slice())] {
            for &id in layer {
                events.push(create(id, A, 2, parents, ROOT, &format!("bridge{id}")));
            }
        }
        events.push(create(2, A, 1, &upper, ROOT, "c"));
        for j in 3..=8 {
            events.push(create(j, A, 1, &[j - 1], ROOT, "c"));
        }
        events.extend([
            create(9, A, 1, &[1], ROOT, "x"),
            create(10, A, 1, &[1], ROOT, "y"),
            tree_undo(11, A, 11, &[8, 9], A, 1),
            tree_undo(12, A, 12, &[8, 10], A, 1),
        ]);

        let extra_edges = r * r + 2 * r - 1;
        let tree = counted(&events, 21, 2 * (10 + extra_edges));
        assert!(tree == live(&events));
        let visible: Vec<_> = lower.iter().chain(&upper).copied().map(node).collect();
        assert_eq!(tree.nodes().into_keys().collect::<Vec<_>>(), visible);
    }
}

#[test]
fn three_chains_give_distinct_cuts_with_the_same_counted_metadata() {
    for k in [2_u64, 3, 8] {
        let n = 4 * k;
        let id = |j: u64, lane: u64| 2 + 3 * (j - 1) + lane;
        let undo = |i: u64| 1 + 3 * n + i;
        let mut events = vec![create(1, A, 2, &[], ROOT, "base")];
        for j in 1..=n {
            for lane in 0..3 {
                let p = if j == 1 { 1 } else { id(j - 1, lane) };
                let name = format!("m{j}-{lane}");
                events.push(create(id(j, lane), A, 1, &[p], ROOT, &name));
            }
        }
        for i in 1..=k {
            let parents = [id(n - i, 0), id(i, 1), id(n, 2)];
            events.push(tree_undo(undo(i), A, undo(i), &parents, A, 1));
        }

        // Siblings ask about all moves and, after the first, one earlier
        // undo. The three disjoint prefixes stop before the common base.
        let tree = counted(&events, 3 * n * k + k - 1, 2 * n * k);
        let mut want = Vec::new();
        for j in 1..=n {
            for lane in 0..3 {
                let covered_by: Vec<_> = (1..=k)
                    .filter(|&i| match lane {
                        0 => j + i <= n,
                        1 => j <= i,
                        _ => true,
                    })
                    .map(|i| op(undo(i)))
                    .collect();
                if !covered_by.is_empty() {
                    want.push(UndoneOp {
                        op: op(id(j, lane)),
                        covered_by,
                    });
                }
            }
        }
        assert_eq!(tree.undone(), want);
        let mut visible = vec![node(1)];
        visible.extend((k + 1..n).map(|j| node(id(j, 1))));
        visible.extend([node(id(n, 0)), node(id(n, 1))]);
        assert_eq!(tree.nodes().into_keys().collect::<Vec<_>>(), visible);
    }
}
