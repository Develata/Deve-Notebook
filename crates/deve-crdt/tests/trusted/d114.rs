//! D114(3). Count questions to the index separately from local visits to
//! recover long covers. See docs/research/2026-12-26-d114-load-work.md.

use super::*;
use deve_crdt::text::{ReferenceText, replay};

fn id(j: u64, lane: u64) -> u64 {
    3 * j + lane
}

/// z is outside every undo's past, so the critical prefix is empty.
/// Siblings trade one A for one B. Each covers 2n ops with ends A1 and Hn.
fn three_chains(k: u64, width: u64) -> Vec<TextEvent> {
    let n = 4 * k;
    let mut events = vec![insert(1, B, 2, &[], 0, "z"), insert(2, C, 3, &[], 0, "c")];
    for j in 1..=n {
        for (lane, text) in [(0, "a"), (1, "b"), (2, "h")] {
            let parent = if j == 1 { 2 } else { id(j - 1, lane) };
            let mut parents = vec![parent];
            if lane == 0 && j == 2 && width > 0 {
                // Replace A1 -> A2 by two layers of another key. Use IDs
                // beyond the last join and fork, in delivery order here.
                let start = 17 * k + 3;
                for offset in [start, start + width] {
                    let layer = offset..offset + width;
                    for op in layer.clone() {
                        events.push(insert(op, B, 1000 + op, &parents, 0, "l"));
                    }
                    parents = layer.collect();
                }
            }
            events.push(insert(id(j, lane), A, 1, &parents, 0, text));
        }
    }
    for i in 1..=k {
        let parents = [id(n - i, 0), id(i, 1), id(n, 2)];
        events.push(undo(id(n, 2) + i, H, 90 + i, &parents, A, 1));
    }
    events
}

#[test]
fn trusted_counts_text_incomparable_covers() {
    for k in [2_u64, 8, 9] {
        let n = 4 * k;
        let events = three_chains(k, 0);
        // text_run checks the exact questions and zero judgments and
        // past walks after each event. No sibling inherits a cover.
        let ctx = format!("incomparable covers, k={k}");
        let (_, entry) = text_run(&events, EgWalkerText::new, usize::MAX, &ctx);
        let work = counters_t(&entry);
        assert_eq!(work.past_questions, 3 * n * k + k - 1, "{ctx}");
        let visits = if 2 * n > 64 { (k - 1) * 2 * n } else { 0 };
        assert_eq!(work.stored_cover_steps, visits, "{ctx}");

        let reference = replay::<ReferenceText>(&events).unwrap();
        assert_eq!(entry.visible(), reference.visible(), "{ctx}");
        assert_eq!(entry.undone(), reference.undone(), "{ctx}");
        let controls = entry.control();
        assert_eq!(controls, reference.control(), "{ctx}");
        assert_eq!(controls.len() as u64, k);
        for (i, u) in (1..=k).zip(controls) {
            let mut covered: Vec<_> = (1..=n - i)
                .map(|j| op(id(j, 0)))
                .chain((1..=i).map(|j| op(id(j, 1))))
                .chain((1..=n).map(|j| op(id(j, 2))))
                .collect();
            covered.sort_unstable();
            assert_eq!(u.effective_on, covered, "{ctx}, undo {i}");
        }
    }
}

/// Revert i lists undo i and (if present) revert i−1. Every new revert
/// flips all earlier controls in its past, in both effect and preparation.
/// Finally alternate between the two branches. Each crossing shifts all
/// the controls, in turn, so even one crossing costs cubic work.
#[test]
fn trusted_alternating_branches_repeat_revert_cascades() {
    for (k, width) in [(8_u64, 0), (8, 8), (9, 0), (9, 1), (9, 9), (10, 0)] {
        let n = 4 * k;
        let first = id(n, 2);
        let mut events = three_chains(k, width);
        let mut entry = EgWalkerText::new();
        let mut past = RefPast::of_text(&events);
        for e in &events {
            entry.apply_admitted(e, &mut past).unwrap();
        }
        let extra = if width > 0 {
            width * (width + 2) - 1
        } else {
            0
        };
        let per_cover = if k > 8 { 2 * n + extra } else { 0 };
        let mut reads = k - 1;
        let mut prev = entry.stats();
        let mut check = |e: TextEvent, expected: u64| {
            past.add_text(&e);
            entry.apply_admitted(&e, &mut past).unwrap();
            assert_eq!(
                counters_t(&entry).stored_cover_steps,
                expected * per_cover,
                "k={k}, event {:?}",
                e.id
            );
            events.push(e);
            entry.stats()
        };
        for i in 1..=k {
            let r = first + k + i;
            let mut targets = vec![first + i];
            if i > 1 {
                targets.push(r - 1);
            }
            // At i=1 retreat undo k and advance undo 1. Otherwise only
            // advance undo i. Then visit i covers twice.
            reads += 1 + u64::from(i == 1) + 2 * i;
            check(revert(r, H, 200 + i, &targets, &targets), reads);
        }
        let mut tips = [1, first + 2 * k];
        for i in 0..k {
            let branch = &mut tips[(i % 2) as usize];
            let next = first + 2 * k + i + 1;
            reads += k + k * (k + 1) / 2;
            check(insert(next, B, 300 + i, &[*branch], 0, "x"), reads);
            *branch = next;
        }
        let s = k + k * (k + 1) / 2;
        assert_eq!(reads, (k + 2) * s);
        if k > 8 && width == 0 {
            assert_eq!(reads * per_cover, 4 * k * k * (k + 2) * (k + 3));
        }

        // A primary joining all the tips clears the internal state. A
        // child of c0, missing z, next forces a rebuild from the start.
        let mut heads = vec![tips[0], tips[1], id(n, 0), id(n, 1)];
        for j in 1..=k {
            let join = first + 3 * k + 2 * j - 1;
            let merged = check(insert(join, C, 400 + join, &heads, 0, "m"), reads);
            assert_eq!(merged.clears, prev.clears + 1);
            assert_eq!(merged.fast_path, prev.fast_path + 1);
            assert_eq!(merged.rebuilds, prev.rebuilds);
            assert_eq!(merged.replayed, prev.replayed);
            reads += 2 * k + (k + k % 2 + 2 * j) * s;
            let forked = check(insert(join + 1, C, 401 + join, &[2], 0, "y"), reads);
            assert_eq!(forked.clears, merged.clears);
            assert_eq!(forked.fast_path, merged.fast_path);
            assert_eq!(forked.rebuilds, merged.rebuilds + 1);
            // IDs after c0 run consecutively up to this join except
            // for the two extra layers numbered above the last fork.
            assert_eq!(forked.replayed, merged.replayed + join + 2 * width);
            prev = forked;
            heads = vec![join, join + 1];
        }
        assert_eq!(events.len() as u64, 17 * k + 2 + 2 * width);
        let edges: usize = events.iter().map(|e| e.text_parents.len()).sum();
        assert_eq!(edges as u64, 21 * k + 1 + extra);
        let work = counters_t(&entry);
        assert_eq!(work.past_questions, 3 * n * k + 3 * k - 2);
        assert_eq!(work.judgments, 0);
        assert_eq!(work.past_walk_steps.total(), 0);
        // Also count every list entry used by propagation, even when
        // all undo lists fit inline and no recovery visits are recorded.
        let crossings = k * (2 * k + 1 + k % 2);
        let undo_edges = 2 * n * (reads + 2 * k);
        let revert_edges = k * k * (k + 2 + crossings);
        assert_eq!(entry.stats().control_edges, undo_edges + revert_edges);
        let reference = replay::<ReferenceText>(&events).unwrap();
        assert_eq!(entry.visible(), reference.visible());
        assert_eq!(entry.undone(), reference.undone());
        assert_eq!(entry.control(), reference.control());
    }
}
