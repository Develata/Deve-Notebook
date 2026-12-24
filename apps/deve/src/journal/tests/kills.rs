//! A child process is killed at every checkpoint it passes, one child for each, and the
//! next process goes on from what is left (S2 §1.8, "Crash windows").

use super::super::{
    fixtures::{Setup, command, edit, id},
    step::{Answer, End, Role},
};
use super::work::{record, rejected};
use crate::test_support::{killed_at_every_checkpoint, worker};
use std::{fs, path::Path};

/// What must hold whenever a process died, before anybody else does anything. Returns
/// whether the entry is there.
fn holds(setup: &Setup, stage: &str) -> bool {
    let entry = setup.files("journal").contains(&format!("{}.req", id(1)));
    if !entry {
        let (sent, given) = (setup.host.sends(), setup.given());
        assert!(
            sent.is_empty() || !given.is_empty(),
            "a request was sent and not told, and has no entry: {stage}"
        );
        let records = given.iter().any(|answer| answer != "Committed");
        assert_eq!(records_of_the_first(setup), usize::from(records), "{stage}");
    }
    assert!(setup.host.effects().len() <= 1, "{stage}");
    // A record that has its name is whole, and holds the entry as it was.
    let records = setup.files("rejected").into_iter();
    for name in records.filter(|name| name.starts_with(&id(1).to_string())) {
        let bytes = fs::read(setup.root.path("rejected").join(&name)).unwrap();
        let kept = usize::try_from(u32::from_be_bytes(bytes[2..6].try_into().unwrap())).unwrap();
        let file = setup.root.path("journal").join(format!("{}.req", id(1)));
        if entry {
            assert_eq!(bytes[6..6 + kept], fs::read(file).unwrap(), "{stage}");
        }
        let outcome = match setup.host.holding(id(1)) {
            Answer::Conflict => vec![2],
            _ => rejected(setup),
        };
        assert_eq!(
            (name, bytes.clone()),
            record(&bytes[6..6 + kept], &outcome),
            "{stage}"
        );
    }
    // The lock died with its holder.
    let in_flight = setup.journal().in_flight(id(1)).unwrap();
    assert_eq!(in_flight, entry.then_some(false), "{stage}");
    entry
}

fn records_of_the_first(setup: &Setup) -> usize {
    let first = id(1).to_string();
    let records = setup.files("rejected");
    records
        .iter()
        .filter(|name| name.starts_with(&first))
        .count()
}

/// The next command of the same action, and then an unrelated one.
fn goes_on(setup: &Setup, judged: Answer, stage: &str) {
    let given = setup.given().len();
    let there = holds(setup, stage);
    let end = setup.work(id(1), Role::Same);
    if there {
        assert_eq!(end, End::Dequeued(judged), "{stage}");
        // A result that was given already is given once more.
        assert_eq!(setup.given().len(), given + 1);
    } else {
        assert_eq!(end, End::Gone, "{stage}");
    }
    let given = setup.given();
    let truth = format!("{judged:?}");
    assert!(given.iter().all(|answer| *answer == truth), "{stage}");
    let told = |answer| usize::from(judged == answer && !given.is_empty());
    assert_eq!(
        setup.host.effects().len(),
        told(Answer::Committed),
        "{stage}"
    );
    assert_eq!(
        records_of_the_first(setup),
        told(Answer::Rejected),
        "{stage}"
    );

    // Another publisher in each directory removes what the dead one left.
    setup.host.judges(Answer::Rejected);
    let end = setup.make(&edit(), id(2), command());
    assert_eq!(end, End::Dequeued(Answer::Rejected));
    assert_eq!(setup.files("journal"), [""; 0], "{stage}");
    let records = setup.files("rejected");
    assert!(records.iter().all(|name| name.ends_with(".rej")), "{stage}");
}

#[test]
fn a_killed_maker() {
    let make = |scratch: &Path| {
        Setup::at(scratch).make(&edit(), id(1), command());
    };
    if let Some((scratch, _)) = worker() {
        return make(&scratch);
    }
    for judged in [Answer::Committed, Answer::Rejected] {
        killed_at_every_checkpoint(
            "journal::tests::kills::a_killed_maker",
            |scratch| Setup::at(scratch).host.judges(judged),
            make,
            |scratch, stage| goes_on(&Setup::at(scratch), judged, stage),
        );
    }
}

#[test]
fn a_killed_own_action() {
    let work = |scratch: &Path| {
        Setup::at(scratch).work(id(1), Role::Same);
    };
    if let Some((scratch, _)) = worker() {
        return work(&scratch);
    }
    // A rejected one goes through every step of a committed one, and through the record's.
    let judged = Answer::Rejected;
    killed_at_every_checkpoint(
        "journal::tests::kills::a_killed_own_action",
        |scratch| {
            let setup = Setup::at(scratch);
            setup.host.judges(judged);
            setup.leave(&edit(), id(1), command());
        },
        work,
        |scratch, stage| goes_on(&Setup::at(scratch), judged, stage),
    );
}

/// Whoever is not its own action leaves the entry, wherever it dies.
#[test]
fn a_killed_resend() {
    let resend = |scratch: &Path| {
        Setup::at(scratch).work(id(1), Role::Resend);
    };
    if let Some((scratch, _)) = worker() {
        return resend(&scratch);
    }
    killed_at_every_checkpoint(
        "journal::tests::kills::a_killed_resend",
        |scratch| Setup::at(scratch).leave(&edit(), id(1), command()),
        resend,
        |scratch, stage| {
            let setup = Setup::at(scratch);
            assert_eq!(setup.files("journal"), [format!("{}.req", id(1))]);
            goes_on(&setup, Answer::Committed, stage);
        },
    );
}

#[test]
fn a_killed_abandon() {
    let abandon = |scratch: &Path| {
        Setup::at(scratch).work(id(1), Role::Abandon);
    };
    if let Some((scratch, _)) = worker() {
        return abandon(&scratch);
    }
    for answer in [Answer::Conflict, Answer::Waiting] {
        killed_at_every_checkpoint(
            "journal::tests::kills::a_killed_abandon",
            |scratch| {
                let setup = Setup::at(scratch);
                setup.leave(&edit(), id(1), command());
                setup.host.holds(id(1), answer);
            },
            abandon,
            |scratch, stage| {
                let setup = Setup::at(scratch);
                let end = match (holds(&setup, stage), answer) {
                    (false, _) => End::Gone,
                    (true, Answer::Waiting) => End::Removed,
                    (true, _) => End::Dequeued(answer),
                };
                assert_eq!(setup.work(id(1), Role::Abandon), end, "{stage}");
                let entry = format!("{}.req", id(1));
                assert!(!setup.files("journal").contains(&entry), "{stage}");
                let records = usize::from(answer == Answer::Conflict);
                assert_eq!(records_of_the_first(&setup), records, "{stage}");
                assert_eq!(setup.host.sends(), [""; 0]);
            },
        );
    }
}
