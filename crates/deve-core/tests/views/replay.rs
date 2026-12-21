use super::*;
use deve_ledger::store::ReadCut;
use deve_model::Target;
use proptest::prelude::*;
use std::collections::BTreeSet;

// Walk the decoded L edges independently of the history and reachability indexes.
// Subtract direct parents at the end so traversal order does not matter.
fn decoded_heads(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    branch: BranchId,
    target: Target,
) -> deve_ledger::store::Result<Frontier> {
    let mut pending: Vec<_> = frontier.iter().copied().collect();
    let mut seen = BTreeSet::new();
    let mut visible = BTreeSet::new();
    let mut parents = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let op = cut.op(id)?.expect("admitted dependency");
        pending.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
        if op.target == target && deve_ledger::visible(&op, branch) {
            visible.insert(id);
            parents.extend(op.parents.iter().copied());
        }
    }
    Ok(visible.difference(&parents).copied().collect())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn views_replay_heads_match_decoded_direct_parents(
        extra in prop::collection::vec(1..=3usize, 1..=3),
        partner in any::<prop::sample::Index>(),
    ) {
        let (_dir, mut e) = engine(0);
        let w = World::build();
        admit_names(&mut e, &w, &["g1", "c0", "t0"]);
        let target = Target::Doc(id(&w, "c0"));
        let mut ops = Vec::new();
        let mut insert = |branch, parents, auth_deps| {
            let mut op = w.get("tX").op.clone();
            op.branch = branch;
            op.parents = parents;
            op.auth_deps = auth_deps;
            op.intent = IntentId::from_u64(2000 + ops.len() as u64);
            let op = signed(op, "D1");
            let id = op.id;
            ops.push(op);
            id
        };

        // Equal-height siblings fan out from t0. Keep at least four concurrent
        // heads, with a unique tallest head and at least two shorter heights.
        let mut tips = Vec::new();
        for depth in [1, 2].into_iter().chain(extra).chain([4]) {
            let mut tip = w.id("t0");
            for _ in 0..depth {
                tip = insert(MAIN, [tip].into(), Frontier::root());
            }
            tips.push(tip);
        }
        let before: Frontier = tips.iter().copied().collect();
        let tallest = tips.pop().unwrap();
        let other = tips.remove(partner.index(tips.len()));
        // B merges just two heads. A third is reachable through C by an L-only
        // edge, so B must keep that head even when the frontier is just the merge.
        let hidden = insert(branch("C"), [tips.pop().unwrap()].into(), Frontier::root());
        let merge = insert(branch("B"), [tallest, other].into(), [hidden].into());
        let after = tips.into_iter().chain([merge]).collect();
        admit(&mut e, &ops.iter().collect::<Vec<_>>());

        for frontier in [before, [merge].into(), after] {
            for branch in [MAIN, branch("B"), branch("C")] {
                let expected = e
                    .test_reader()
                    .at_cut(|cut| decoded_heads(&cut, &frontier, branch, target))
                    .unwrap();
                let actual = e.project_base(&frontier, branch, target).unwrap();
                prop_assert_eq!(
                    actual.parents, expected, "branch {:?}, frontier {:?}", branch, frontier
                );
            }
        }
    }
}

#[test]
fn replay_budgets() {
    for bytes in [0, 320, usize::MAX] {
        deve_ledger::store::test_set_frontier_budget(bytes);
        views_replay_heads_match_decoded_direct_parents();
    }
}

#[test]
fn parent_history_key_and_decode_counts() {
    use deve_ledger::store::{StoreError, with_hook_counts};
    let w = World::build();
    for budget in [0, 160, usize::MAX] {
        let (_dir, mut e) = engine(0);
        e.test_set_frontier_budget(budget);
        admit_names(&mut e, &w, &["g1", "c0", "t0", "tX"]);
        let a = w.id("t0");
        let b = w.id("tX");
        let target = w.get("tX").op.target;
        let child = |parent, serial| {
            let mut op = w.get("tX").op.clone();
            op.parents = [parent].into();
            op.intent = IntentId::from_u64(serial);
            signed(op, "D1")
        };
        let c = child(b, 601);
        let sibling = child(a, 602);
        admit(&mut e, &[&c, &sibling]);
        for (heads, bodies, misses) in [(vec![c.id], 3, 0), (vec![c.id, sibling.id], 4, 1)] {
            let f = heads.into_iter().collect();
            let (result, work) = with_hook_counts(|| e.project_base(&f, MAIN, target));
            assert_eq!(result.unwrap().parents, f);
            assert_eq!(
                (work.read_bodies, work.parent_heights, work.parent_keys),
                (bodies, misses, misses)
            );
        }
        e.test_delete_history(b).unwrap();
        let (result, work) = with_hook_counts(|| e.project_base(&[c.id].into(), MAIN, target));
        assert!(
            matches!(
                result,
                Err(deve_core::ReadError::Store(StoreError::StoreCorrupt(
                    "history_order"
                )))
            ),
            "{result:?}"
        );
        assert_eq!((work.parent_heights, work.parent_keys), (1, 1));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6))]
    #[test]
    fn deleted_history_matches_old_or_fails_closed(choices in prop::collection::vec(any::<usize>(),4..9), missing in any::<usize>()) {
        let w=World::build();
        for bytes in [0,320,usize::MAX] {
            let (_dir,mut e)=engine(0);
            e.test_set_frontier_budget(bytes);
            admit_names(&mut e,&w,&["g1","c0","t0"]);
            let target=w.get("t0").op.target;
            let mut ids=vec![w.id("t0")];
            let mut events=Vec::new();
            for &choice in &choices {
                let mut op=w.get("tX").op.clone();
                op.parents=[ids[choice%ids.len()]].into();
                op.intent=IntentId::from_u64(800+ids.len() as u64);
                let child=signed(op,"D1");
                ids.push(child.id);
                events.push(child);
            }
            admit(&mut e,&events.iter().collect::<Vec<_>>());
            let f=ids.iter().copied().collect();
            let reader=e.test_reader();
            let intact=reader.at_cut(|cut|decoded_heads(&cut,&f,MAIN,target)).unwrap();
            e.test_delete_history(ids[missing%ids.len()]).unwrap();
            // All surviving rows are explicit, visible members. Reproduce
            // the former running-head removal by strict R ancestry.
            let old:Frontier=reader.at_cut(|cut|{
                let mut heads=Vec::new();
                cut.visit_history(target,None,|_,id|{
                    let mut next=Vec::new();
                    for p in heads.drain(..) {
                        if cut.covers_r(id,p)?!=Some(true){next.push(p);}
                    }
                    next.push(id);
                    heads=next;
                    Ok(true)
                })?;
                Ok(heads.into_iter().collect())
            }).unwrap();
            match e.project_base(&f,MAIN,target) {
                Ok(a)=>prop_assert!(a.parents==intact || a.parents==old),
                Err(deve_core::ReadError::Store(deve_ledger::store::StoreError::StoreCorrupt(_)))=>{},
                Err(error)=>panic!("{error:?}"),
            }
        }
    }
}
