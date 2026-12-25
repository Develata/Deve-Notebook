//! D114 through a signed history. The store uses the production limit, the
//! reference interpreter computes covers from causality, and a second load
//! keeps every list to check the space saving independently.

use super::*;
use crate::harness::text_event;
use deve_crdt::testkit::with_listed_covers;
use deve_crdt::text::{ReferenceText, TextReplica};

/// The same intent on two branches. Both delete the original 'a'. The
/// first Undo covers only the left branch, as does the one that follows
/// it. A concurrent insert arrives either inside that interval or after
/// both undos. The signed events themselves are identical in both orders.
fn branches(world: &World, n: usize, early: bool) -> Vec<Signed> {
    let make =
        |parents: &[OpId], payload, intent| text_op(world, "c0", payload, parents, &[], intent);
    let undo = || Payload::Undo {
        target: IntentKey {
            author: world.get("t0").op.author,
            intent: IntentId::from_u64(1000),
        },
    };
    let cancel = |targets: &[OpId]| {
        let mut targets = targets.to_vec();
        targets.sort_unstable();
        Payload::Revert { targets }
    };
    let root = world.id("t0");
    let mut ops = vec![make(&[root], Payload::Delete { pos: 0, len: 1 }, 1000)];
    for i in 1..n {
        ops.push(make(&[ops[i - 1].id], insert(0, "界"), 1000));
    }
    let u = make(&[ops[n - 1].id], undo(), 2000);
    let v = make(&[u.id], undo(), 2001);
    let off = make(&[v.id], cancel(&[u.id, v.id]), 2002);
    let on = make(&[off.id], cancel(&[off.id]), 2003);
    let right = make(&[root], insert(0, "🌱"), 1000);
    let delete = make(&[right.id], Payload::Delete { pos: 1, len: 1 }, 1000);
    let w = make(&[delete.id], undo(), 2004);
    let both = make(&[on.id, w.id], undo(), 2005);
    let restore = make(&[both.id], cancel(&[on.id, w.id, both.id]), 2006);
    ops.extend([u, v]);
    ops.insert(if early { 1 } else { ops.len() }, right);
    ops.extend([off, on, delete, w, both, restore]);
    ops
}

/// Rebuild the visible identities from the edits reported by the view.
struct Edits(Vec<(OpId, u32)>);

impl ChangeSink for Edits {
    fn insert(&mut self, pos: u32, op: OpId, offset: u32, len: u32) {
        let at = pos as usize;
        self.0
            .splice(at..at, (offset..offset + len).map(|i| (op, i)));
    }

    fn delete(&mut self, pos: u32, len: u32) {
        self.0.drain(pos as usize..(pos + len) as usize);
    }
}

fn compare(
    store: &Store,
    doc: DocId,
    reference: &ReferenceText,
    heads: &Frontier,
    left_is_long: bool,
) -> u64 {
    let loaded = store.test_load_text(doc).unwrap();
    let listed = with_listed_covers(usize::MAX, || store.test_load_text(doc).unwrap());
    for replica in [&loaded, &listed] {
        assert_eq!(replica.applied_frontier(), *heads);
        assert_eq!(replica.visible(), reference.visible());
        assert_eq!(replica.undone(), reference.undone());
        assert_eq!(replica.control(), reference.control());
        replica.check_invariants().unwrap();
        let counters = replica.replay_counters();
        assert_eq!(counters.past_walk_steps.total(), 0);
        assert_eq!(counters.judgments, 0);
    }
    assert_eq!(listed.replay_counters().stored_cover_steps, 0);
    let steps = loaded.replay_counters().stored_cover_steps;
    // The two stores have the same map layouts. Their estimation errors
    // cancel, so the difference must agree exactly with the allocator.
    let saved = listed
        .heap_bytes()
        .checked_sub(loaded.heap_bytes())
        .unwrap();
    let compressed = freed(loaded);
    let full = freed(listed);
    assert_eq!(full.checked_sub(compressed), Some(saved));
    // At 64, both left covers are lists. The merged 66-op cover may fit
    // entirely in the pool's spare capacity even when listed.
    if left_is_long {
        assert!(saved > 0);
    }
    println!("cold load freed {compressed} B vs {full} B listed, saved {saved} B, {steps} steps");
    steps
}

fn in_order(world: &World, n: usize, early: bool) -> ReferenceText {
    let doc = node(world, "c0");
    let ops = branches(world, n, early);
    let dir = Directory::new();
    let mut store = create(&dir, world);
    let mut reference = ReferenceText::default();
    reference.apply(&text_event(world.get("t0"))).unwrap();
    let load = |store: &Store, at: &Frontier| {
        store
            .reader()
            .text_view(doc, at, BranchId::MAIN)
            .unwrap()
            .unwrap()
            .0
    };
    let mut view = load(&store, &[world.id("t0")].into());
    let mut edits = Edits(characters(&view));
    for (i, op) in ops.iter().enumerate() {
        let case = format!("left {n}, early {early}, step {i}");
        reference.apply(&text_event(op)).unwrap();
        let commit = deliver(&mut store, doc, &frame(op), &case);
        assert!(
            store
                .reader()
                .update_text(&mut view, &commit, &mut edits)
                .unwrap()
        );
        let visible = reference.visible();
        let ids: Vec<_> = visible.iter().map(|c| (c.id.op, c.id.offset)).collect();
        assert_eq!(edits.0, ids, "{case}");
        assert_eq!(characters(&view), ids, "{case}");
        assert_eq!(
            view.text(),
            visible.iter().map(|c| c.value).collect::<String>(),
            "{case}"
        );
        // Compare the full control state from the first Undo onwards.
        if i < n + usize::from(early) {
            continue;
        }
        let at = heads(world, &ops[..=i]);
        let steps = compare(&store, doc, &reference, &at, n > 64);
        if i != n + 2 && i + 1 != ops.len() {
            continue;
        }
        if i == n + 2 {
            // Both undos are in force. The other branch's
            // insert survives even if it arrived early.
            assert_eq!(view.text(), "🌱ab");
            let undone = reference.undone();
            assert_eq!(undone.len(), n);
            assert!(undone.iter().all(|o| o.covered_by.len() == 2));
        } else {
            assert!(reference.undone().is_empty());
            assert_eq!(view.visible_len() as usize, n + 1);
            assert_eq!(steps > 0, early && n > 64);
        }
        store.test_check_hot().unwrap();
        check_view(&format!("{case}, kept view"), view);
        #[cfg(feature = "store-metrics")]
        judging::check_judge(&format!("{case}, judging replica"), &mut store, doc);
        store.close().unwrap();
        let options = Options {
            replica_budget: u64::MAX,
            ..Options::default()
        };
        store = Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap();
        store.set_shadow_oracle(false);
        assert!(store.test_hot().is_empty());
        view = load(&store, &at);
        assert_eq!(characters(&view), ids, "{case} after reopen");
        assert_eq!(compare(&store, doc, &reference, &at, n > 64), steps);
    }
    check_view("reopened after merge", view);
    store.close().unwrap();
    reference
}

#[test]
fn text_charge_long_undos_survive_reopen_and_merge() {
    let world = World::build();
    for n in [64, 65, 129] {
        let late = in_order(&world, n, false);
        let early = in_order(&world, n, true);
        assert_eq!(early.visible(), late.visible());
        assert_eq!(early.undone(), late.undone());
        assert_eq!(early.control(), late.control());
    }
}
