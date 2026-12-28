use epoch_model::search::manual::seeded;

fn main() {
    println!(
        "Manual 1..=128, four batches of 20, two orders {:?}",
        seeded(128)
    );
}
