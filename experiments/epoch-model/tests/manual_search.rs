use epoch_model::search::manual::*;

#[test]
fn prefix_and_suffix() {
    let (c, versions) = small();
    println!("small {c:?}, {versions} retained views");
    assert_eq!((c.prefixes, c.deliveries, c.leaves), (8196, 24296, 7084));
    assert_eq!(versions, 32662);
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
