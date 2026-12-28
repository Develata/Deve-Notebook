use epoch_model::search::promise::*;

#[test]
fn before_and_after_installation() {
    let result = small();
    println!("{result:?}");
    let c = result.count;
    assert_eq!((c.prefixes, c.deliveries, c.leaves), (3226, 9378, 3076));
    assert_eq!(
        (result.smaller, result.recuts, result.views),
        (1788, 3076, 17226)
    );
}

#[test]
fn exclusions_and_a_broken_promise_in_every_order() {
    for n in 2..=3 {
        let c = deliveries(n);
        println!("{n} deliveries {c:?}");
        assert_eq!(c.leaves, 720);
    }
}

#[test]
fn two_short_histories() {
    assert_eq!(seeded(2).leaves, 2);
}
