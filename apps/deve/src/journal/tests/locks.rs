//! Two processes at one entry. `flock` belongs to an open file, so a second one in this
//! process stands for another's.

use super::super::{
    Patience, Want,
    fixtures::{Setup, command, edit, id, write_private},
    step::{After, Answer, End, Role, Stand},
};
use crate::test_support::{Process, observed, wait_until, worker};
use std::{
    fs,
    fs::File,
    path::PathBuf,
    time::{Duration, Instant},
};

const TRIES: [Role; 3] = [Role::Resend, Role::List, Role::Abandon];
const WAITS: [Role; 3] = [Role::Same, Role::SameAsks, Role::Revocation];

fn path(setup: &Setup) -> PathBuf {
    setup.root.path("journal").join(format!("{}.req", id(1)))
}

fn left(setup: &Setup) -> File {
    setup.leave(&edit(), id(1), command());
    let holder = File::open(path(setup)).unwrap();
    holder.lock().unwrap();
    holder
}

#[test]
fn a_held_entry_is_left_alone() {
    let setup = Setup::new();
    let holder = left(&setup);
    for role in TRIES.into_iter().chain(WAITS) {
        // Whoever waits has no time left.
        assert_eq!(setup.work(id(1), role), End::InFlight, "{role:?}");
    }
    assert_eq!(After::all([End::InFlight], Stand::Asks), After::InFlight);
    assert_eq!(setup.journal().in_flight(id(1)).unwrap(), Some(true));
    assert_eq!(setup.host.sends(), [""; 0]);
    holder.unlock().unwrap();
    assert_eq!(setup.journal().in_flight(id(1)).unwrap(), Some(false));
    assert_eq!(setup.journal().in_flight(id(2)).unwrap(), None);
    assert_eq!(
        setup.work(id(1), Role::Resend),
        End::Settled(Answer::Committed)
    );
}

/// Run `role` with a long time to wait, and do `other` when it finds the lock held.
fn waits(setup: &Setup, role: Role, other: impl FnOnce() + 'static) -> End {
    let mut other = Some(other);
    let act = move |stage: &str| {
        if stage == "blocked"
            && let Some(other) = other.take()
        {
            other();
        }
    };
    observed(act, || {
        setup.work_until(id(1), role, Duration::from_secs(3600))
    })
}

#[test]
fn a_command_of_the_same_action_waits() {
    for role in WAITS {
        // The holder gives up, or dies.
        let setup = Setup::new();
        setup.host.holds(id(1), Answer::Committed);
        let holder = left(&setup);
        let end = waits(&setup, role, move || holder.unlock().unwrap());
        let expected = match role {
            Role::Revocation => End::Settled(Answer::Committed),
            _ => End::Dequeued(Answer::Committed),
        };
        assert_eq!(end, expected);

        // The holder gives the result, and the entry is gone.
        let setup = Setup::new();
        let holder = left(&setup);
        let entry = path(&setup);
        let finish = move || {
            fs::remove_file(entry).unwrap();
            holder.unlock().unwrap();
        };
        assert_eq!(waits(&setup, role, finish), End::Gone, "{role:?}");
        assert_eq!(After::all([End::Gone], Stand::Asks), After::GoOn);
        assert_eq!(setup.host.sends(), [""; 0]);
        assert_eq!(setup.given(), [""; 0]);
    }
}

/// The time is up while it sleeps, and then the lock is free. That is too late: it has
/// said by then how long it waits.
#[test]
fn a_lock_that_is_free_after_the_deadline_is_not_taken() {
    for role in WAITS {
        let setup = Setup::new();
        let holder = left(&setup);
        let patience = Duration::from_millis(30);
        let late = move |stage: &str| {
            if stage == "blocked" {
                // The wait began before this, whatever the steps before it took.
                let blocked = Instant::now();
                wait_until(|| blocked.elapsed() > patience);
                holder.unlock().unwrap();
            }
        };
        let end = observed(late, || setup.work_until(id(1), role, patience));
        assert_eq!(end, End::InFlight, "{role:?}");
        assert_eq!(setup.host.sends(), [""; 0]);
    }
}

/// Only the wait for a lock counts, not what else the work does.
#[test]
fn a_work_says_how_long_it_waited_for_the_lock() {
    let slow = Duration::from_millis(40);
    let setup = Setup::new();
    let holder = left(&setup);
    let (began, mut holder) = (Instant::now(), Some(holder));
    let acts = move |stage: &str| match stage {
        "blocked" => {
            wait_until(|| began.elapsed() > slow);
            holder.take().unwrap().unlock().unwrap();
        }
        "Sync" => {
            let now = Instant::now();
            wait_until(|| now.elapsed() > 5 * slow);
        }
        _ => {}
    };
    let mut journal = setup.journal();
    let hour = Patience::For(Duration::from_secs(3600));
    let mut work = journal.work(id(1), Role::Same, hour);
    let began = Instant::now();
    observed(acts, || {
        assert!(matches!(work.run().unwrap(), Want::Status(_)))
    });
    assert!(began.elapsed() > 5 * slow);
    assert!((Duration::from_millis(1)..5 * slow).contains(&work.waited()));
}

#[test]
fn an_entry_that_goes_between_its_opening_and_its_lock_is_gone() {
    for role in TRIES.into_iter().chain(WAITS) {
        for replaced in [false, true] {
            let setup = Setup::new();
            setup.leave(&edit(), id(1), command());
            let entry = path(&setup);
            let finish = move |stage: &str| {
                if stage == "Open" {
                    let bytes = fs::read(&entry).unwrap();
                    fs::remove_file(&entry).unwrap();
                    if replaced {
                        write_private(&entry, &bytes);
                    }
                }
            };
            let end = observed(finish, || setup.work(id(1), role));
            assert_eq!(end, End::Gone, "{role:?}");
            assert_eq!(setup.host.sends(), [""; 0]);
            assert_eq!(path(&setup).exists(), replaced);
        }
    }
}

/// With real processes: a re-run waits for the maker, which then dies.
#[test]
fn a_re_run_takes_over_from_a_maker_that_dies() {
    if let Some((scratch, slot)) = worker() {
        let setup = Setup::at(&scratch);
        let end = match &slot[..] {
            "maker" => setup.make(&edit(), id(1), command()),
            _ => setup.work_until(id(1), Role::Same, Duration::from_secs(30)),
        };
        assert_eq!(end, End::Dequeued(Answer::Committed));
        return;
    }
    let setup = Setup::new();
    let test = "journal::tests::locks::a_re_run_takes_over_from_a_maker_that_dies";
    // It has sent the request, and has the answer.
    let mut maker = Process::spawn(test, &setup.path, "maker", "Send", "");
    wait_until(|| setup.path.join("maker.Send").exists());
    assert_eq!(setup.journal().in_flight(id(1)).unwrap(), Some(true));
    let mut rerun = Process::spawn(test, &setup.path, "rerun", "", "");
    wait_until(|| setup.path.join("rerun.blocked").exists());
    assert_eq!(setup.given(), [""; 0]);
    maker.kill();
    rerun.wait_success();
    assert_eq!(setup.given(), ["Committed"]);
    assert_eq!(setup.host.sends().len(), 1);
    assert_eq!(setup.files("journal"), [""; 0]);
}
