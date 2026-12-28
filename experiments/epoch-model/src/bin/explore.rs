use epoch_model::{epoch::Rule, search::*};
fn main() {
    for rule in [Rule::Unsealed, Rule::Dual, Rule::Ledger] {
        println!(
            "{rule:?} seeds 1..=128, 80 actions, checkpoints at 0/20/40/60 {:?}",
            seeded(rule, 128, 80)
        );
    }
    println!(
        "Main seeds 1..=128, 80 actions + 86 shuffled deliveries {:?}",
        revoked::shuffled(128)
    );
}
