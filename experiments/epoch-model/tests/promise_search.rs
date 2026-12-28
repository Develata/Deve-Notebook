use epoch_model::search::promise::*;

#[test]
fn before_and_after_installation() {
    let result = small();
    println!("{result:?}");
    assert!(result.smaller > 0 && result.recuts > result.smaller);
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
