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
