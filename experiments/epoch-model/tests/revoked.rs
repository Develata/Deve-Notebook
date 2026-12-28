use epoch_model::search::revoked::*;

#[test]
fn shuffled_prefixes() {
    let c = shuffled(2);
    assert_eq!((c.leaves, c.deliveries, c.prefixes), (2, 332, 332));
}

#[test]
fn exhaust_delivery_subsets() {
    for (stolen, dags) in [(1, 64), (2, 3840)] {
        let c = graphs(stolen);
        let events = 2 * stolen + 2;
        assert_eq!(c.leaves, dags);
        assert_eq!(c.prefixes, dags << events);
        assert_eq!(c.deliveries, (dags * events) << (events - 1));
        println!("Main {stolen} revocations {c:?}");
    }
}

#[test]
fn exhaust_local_knowledge() {
    for (stolen, pairs, violations) in [(1, 256, 0), (2, 5144, 2840)] {
        let (c, escapes) = knowledge(stolen);
        assert_eq!((c.leaves, escapes), (pairs, violations));
        println!("Main {stolen} local knowledge {c:?}, single-revocation escapes {escapes}");
    }
}
