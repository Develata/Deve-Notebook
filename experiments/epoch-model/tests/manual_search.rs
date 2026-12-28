use epoch_model::search::manual::*;

#[test]
fn prefix_and_suffix() {
    let c = small();
    println!("small {c:?}");
    assert!(c.leaves > 0);
}

#[test]
fn every_order() {
    for n in 2..=3 {
        let c = deliveries(n);
        println!("{n} deliveries {c:?}");
        assert_eq!(c.leaves, 720);
    }
}

#[test]
fn short_seeds() {
    assert_eq!(seeded(2).leaves, 2);
}
