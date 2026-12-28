use epoch_model::promise::rounds::{Omit::*, Route::*, explore};

#[test]
fn every_durable_record() {
    for n in 1..=3 {
        for route in [Star, Peers] {
            let c = explore(n, route, Nothing).unwrap();
            println!("{n} {route:?} {c:?}");
            assert_eq!(c.restarts, c.states);
            assert_eq!(c.completed, 1);
        }
    }
}

#[test]
fn safety_and_one_exchange_progress_controls() {
    for omit in [
        Settlement,
        Wait,
        Relay,
        Transfer,
        LocalUndo,
        Replay,
        Crossing,
        Shrink,
        Retirement,
        Verification,
        Switch,
        Tail,
        RequireAnotherVote,
    ] {
        for route in [Star, Peers] {
            assert!(explore(3, route, omit).is_none(), "{route:?} {omit:?}");
        }
    }
}
