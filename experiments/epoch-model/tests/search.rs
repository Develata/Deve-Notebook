use epoch_model::{epoch::Rule, search::*};
#[test]
fn small() {
    for rule in [Rule::Unsealed, Rule::Dual, Rule::Ledger] {
        for w in 2..=3 {
            if rule != Rule::Unsealed {
                println!("{rule:?} {w} seals {:?}", seals(rule, w))
            }
            let counts = deliveries(rule, w);
            assert_eq!(counts.leaves, 720);
            println!("{rule:?} {w} tail {counts:?}");
        }
        println!("{rule:?} seeds 1..=2 {:?}", seeded(rule, 2, 80));
    }
}
