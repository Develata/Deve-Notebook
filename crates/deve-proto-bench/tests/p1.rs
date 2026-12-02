//! P1's checks at test size (`docs/research/2026-12-02-p1-reachability.md`,
//! "Correctness"): four vertices exhaustively with every query, random
//! histories with both dependency kinds, every mutant caught, and the
//! synthetic inputs measured against a breadth-first search. The heavy
//! enumeration runs in `deve-proto-bench p1`.

use deve_proto_bench::p1::check::{Variant, exhaustive, random_histories};
use deve_proto_bench::p1::index::Policy;
use deve_proto_bench::p1::{input, measure};

#[test]
fn every_dag_of_four_vertices_and_every_assignment_agrees() {
    for n in 1..=4 {
        let t = exhaustive(n, true, Variant::Correct, 2);
        assert_eq!(t.failures, 0, "n = {n}");
        assert!(t.anchors > 0 && t.revocations > 0 && t.lookups > 0);
    }
    // The count matches Opus's enumeration rule: 376 assignments over the
    // 64 DAGs of four vertices.
    assert_eq!(exhaustive(4, false, Variant::Correct, 2).assignments, 376);
}

#[test]
fn random_two_kind_histories_agree() {
    let t = random_histories(300, 0x5eed_2026_1202, Variant::Correct);
    assert_eq!(t.failures, 0);
    assert_eq!(t.assignments, 1200, "L and R, by policy and at random");
}

#[test]
fn every_mutant_is_caught() {
    for m in Variant::MUTANTS {
        let ex = exhaustive(4, true, m, 2);
        let rnd = random_histories(300, 0x0bad_5eed, m);
        assert!(ex.failures + rnd.failures > 0, "{m:?} was not caught");
    }
}

#[test]
fn synthetic_inputs_agree_with_a_search() {
    for policy in [Policy::Method, Policy::OwnDagOnly] {
        for inp in [
            input::i5_governance_chain(1_200).expect("I5"),
            input::i6_anchor(40, 3).expect("I6"),
        ] {
            let m = measure(&inp, 30, 7, policy).expect("measured");
            assert_eq!(m["oracle"]["failures"], 0, "{}", inp.name);
            assert!(m["oracle"]["table_entries_compared"].as_u64() > Some(0));
        }
    }
}
