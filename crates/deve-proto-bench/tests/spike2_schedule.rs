//! B6 review 9 and 19: the people's open-loop schedule at the plan's seed
//! and parameters, replayed offline. The reviewer replayed the same time
//! stream independently and counted 6,151, 6,271, 5,862 and 5,986
//! keystrokes in the window, 24,270 in all, with 3 undos and no redo.

use deve_proto_bench::spike2::corpus::SetupParams;
use deve_proto_bench::spike2::load::{PersonEv, PersonSchedule, person_plan};
use std::time::Duration;

#[test]
fn the_plan_seed_schedules_the_reviewers_keystrokes() {
    let seed = SetupParams::default().seed;
    let (warm, end) = (Duration::from_secs(120), Duration::from_secs(120 + 1800));
    let p = PersonSchedule {
        n_hot: 8,
        end,
        burst_keys: (20, 200),
        undo_p: 0.02,
        redo_p: 0.25,
    };
    let mut keys = Vec::new();
    let (mut undos, mut redos) = (0, 0);
    for i in 0..4 {
        let plan = person_plan(seed, i, &p);
        assert!(
            plan.windows(2).all(|w| w[0].0 <= w[1].0),
            "times never decrease"
        );
        let in_window = |t: &Duration| *t >= warm && *t < end;
        keys.push(
            plan.iter()
                .filter(|(t, e)| matches!(e, PersonEv::Key { .. }) && in_window(t))
                .count(),
        );
        undos += plan
            .iter()
            .filter(|(t, e)| matches!(e, PersonEv::Undo { .. }) && in_window(t))
            .count();
        redos += plan
            .iter()
            .filter(|(t, e)| matches!(e, PersonEv::Redo { .. }) && in_window(t))
            .count();
        assert_eq!(
            person_plan(seed, i, &p),
            plan,
            "a pure function of the seed"
        );
    }
    eprintln!("keystrokes in the window: {keys:?}, undos {undos}, redos {redos}");
    assert_eq!(keys, [6_151, 6_271, 5_862, 5_986]);
    assert_eq!(keys.iter().sum::<usize>(), 24_270);
    assert_eq!((undos, redos), (3, 0));
}
