use epoch_model::search::promise::seeded;

fn main() {
    println!(
        "Promise 1..=128, four batches of 10+10, two orders {:?}",
        seeded(128)
    );
}
