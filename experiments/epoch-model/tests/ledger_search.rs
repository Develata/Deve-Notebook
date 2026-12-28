use epoch_model::ledger::rounds::{Route, explore};

#[test]
fn every_durable_boundary() {
    for n in [2, 3] {
        for route in [Route::Star, Route::Peers] {
            let c = explore(n, route);
            assert_eq!(c.states, c.restarts);
            println!("{n}+1 {route:?} {c:?}");
        }
    }
}
