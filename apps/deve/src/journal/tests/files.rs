//! Publishing, and the temporary files of publishers who died.

use super::super::{
    Publication,
    files::remove_leftovers,
    fixtures::{Setup, command, edit, id},
    step::{Answer, End, Role},
};
use crate::{
    steps::break_syncs,
    test_support::{observed, traced},
};
use deve_local::{key_file::Directory, state::StateError};
use std::{
    ffi::{CStr, CString},
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

/// Every step of a maker whose request is rejected, in its first use of the root.
#[test]
fn first_use_is_durable() {
    let setup = Setup::new();
    setup.host.judges(Answer::Rejected);
    let mut stages = traced(|| {
        setup.make(&edit(), id(1), command());
    });
    // A file is written in several pieces.
    stages.dedup();
    let expected = [
        // `journal/` is made, and durable in the root.
        "directory-opened",
        "directory-synced",
        "root-synced",
        // The entry's bytes, its name, and the name's durability come before the send.
        "temp-created",
        "temp-locked",
        "temp-checked",
        "temp-written",
        "temp-synced",
        "linked",
        "Link",
        "directory-synced",
        "Sync",
        "Send",
        // The same for `rejected/` and the record.
        "directory-opened",
        "directory-synced",
        "root-synced",
        "temp-created",
        "temp-locked",
        "temp-checked",
        "temp-written",
        "temp-synced",
        "Record(Rejected)",
        "directory-synced",
        "SyncRecords(Rejected)",
        // Only then the result, and only then the entry goes.
        "Give(Rejected)",
        "Unlink(Some(Rejected))",
        "directory-synced",
        "SyncGone(Some(Rejected))",
    ];
    assert_eq!(stages, expected);
}

/// Every one of these fsyncs is the system's, and nothing goes on after one that fails: not
/// the send, not the result. Only the last comes when all is given, and is told.
#[test]
fn an_fsync_that_fails_stops_the_work() {
    let temp = |directory: PathBuf| {
        let mut names = fs::read_dir(directory).unwrap().map(|name| name.unwrap());
        let temp = names.find(|name| name.file_name().as_encoded_bytes().ends_with(b".tmp"));
        temp.unwrap().path()
    };
    // The step before, how often that comes first, and what is synced next: a directory of
    // the root, or the temporary file in it. Then what is left.
    for (after, n, place, file, sent, there) in [
        ("directory-opened", 1, "", false, 0, false),
        ("temp-checked", 1, "journal", true, 0, false),
        ("Link", 1, "journal", false, 0, true),
        ("directory-opened", 2, "", false, 1, true),
        ("temp-checked", 2, "rejected", true, 1, true),
        ("Record(Rejected)", 1, "rejected", false, 1, true),
        ("Unlink(Some(Rejected))", 1, "journal", false, 1, false),
    ] {
        let setup = Setup::new();
        setup.host.judges(Answer::Rejected);
        let root = setup.root.path("");
        let mut left = n;
        let breaks = move |stage: &str| {
            left -= i32::from(stage == after);
            if stage == after && left == 0 {
                let place = root.join(place);
                break_syncs(&if file { temp(place) } else { place });
            }
        };
        let end = observed(breaks, || setup.try_make(&edit(), id(1), command()));
        let last = after.starts_with("Unlink");
        match end {
            Ok(End::Dequeued(Answer::Rejected)) => assert!(last, "{after} {n}"),
            Err(StateError::Io { .. }) => assert!(!last, "{after} {n}"),
            other => panic!("{after} {n}: {other:?}"),
        }
        assert_eq!(setup.host.sends().len(), sent, "{after} {n}");
        assert_eq!(setup.given().len(), usize::from(last), "{after} {n}");
        let entry = setup.root.path("journal").join(format!("{}.req", id(1)));
        assert_eq!(entry.exists(), there, "{after} {n}");
        // Whatever is left, the next one goes on with it.
        let end = setup.work(id(1), Role::Same);
        let expected = match there {
            true => End::Dequeued(Answer::Rejected),
            false => End::Gone,
        };
        assert_eq!(end, expected, "{after} {n}");
    }
}

/// An entry that has its name is one, also if its temporary name cannot be removed. That one
/// is a leftover like any other: the next publisher takes it away.
#[test]
fn a_temporary_name_that_stays_is_no_failure() {
    let setup = Setup::new();
    setup.host.judges(Answer::Committed);
    let journal = setup.root.path("journal");
    let place = journal.clone();
    let holds = move |stage: &str| {
        let mode = match stage {
            "linked" => 0o500,
            "Link" => 0o700,
            _ => return,
        };
        fs::set_permissions(&place, fs::Permissions::from_mode(mode)).unwrap();
    };
    let end = observed(holds, || setup.make(&edit(), id(1), command()));
    assert_eq!(end, End::Dequeued(Answer::Committed));
    assert_eq!(setup.host.sends().len(), 1);
    let [left] = &names(&journal)[..] else {
        panic!("only the temporary name stays");
    };
    assert!(left.ends_with(".tmp"), "{left}");
    setup.make(&edit(), id(2), command());
    assert_eq!(names(&journal), [""; 0]);
}

#[test]
fn files_are_private_under_any_umask() {
    use crate::test_support::{Process, worker};
    if let Some((scratch, _)) = worker() {
        // SAFETY: this child process runs no other test, and sets only its own mask.
        #[allow(unsafe_code)]
        unsafe {
            libc::umask(0o200)
        };
        let setup = Setup::at(&scratch);
        setup.leave(&edit(), id(1), command());
        return;
    }
    let setup = Setup::new();
    let test = "journal::tests::files::files_are_private_under_any_umask";
    Process::spawn(test, &setup.path, "child", "", "").wait_success();
    let entry = setup.root.path("journal").join(format!("{}.req", id(1)));
    let mode = fs::metadata(entry).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o600);
}

fn publish(directory: &Directory, name: &CStr) {
    let mut publication = Publication::create(directory).unwrap();
    publication.write_all(name.to_bytes()).unwrap();
    publication.link(name).unwrap();
}

fn names(path: &Path) -> Vec<String> {
    let files = fs::read_dir(path).unwrap();
    let mut names: Vec<_> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_dead_publishers_file_goes_and_a_living_ones_stays() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = Directory::open(scratch.path()).unwrap();
    let dead = scratch.path().join(".0123456789abcdef.tmp");
    let kept = [".0123456789abcde.tmp", ".x.0123456789abcdef.tmp", "x.tmp"];
    fs::write(&dead, []).unwrap();
    for name in kept {
        fs::write(scratch.path().join(name), []).unwrap();
    }
    let living = Publication::create(&directory).unwrap();
    assert!(!dead.exists());
    let before = names(scratch.path());
    assert_eq!(before.len(), kept.len() + 1);
    let second = Publication::create(&directory).unwrap();
    // Dropping one before it has its name leaves nothing.
    drop(second);
    assert_eq!(names(scratch.path()), before);
    living.link(c"name").unwrap();
    // A name that is taken is refused, and what was there stays.
    fs::write(scratch.path().join("name"), b"first").unwrap();
    let error = Publication::create(&directory).unwrap().link(c"name");
    assert_eq!(error.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(scratch.path().join("name")).unwrap(), b"first");
    // Only a rename replaces.
    let mut second = Publication::create(&directory).unwrap();
    second.write_all(b"second").unwrap();
    second.rename(c"name").unwrap();
    assert_eq!(fs::read(scratch.path().join("name")).unwrap(), b"second");
    assert_eq!(names(scratch.path()).len(), kept.len() + 1);
}

/// Says that a thread is done, also when it panics. The others then go on, and the panic
/// reaches the test.
struct Done(usize, mpsc::Sender<(usize, bool)>);

impl Drop for Done {
    fn drop(&mut self) {
        let _ = self.1.send((self.0, false));
    }
}

type Body<'a> = &'a (dyn Fn() + Sync);

/// Run the bodies in threads that take turns, a turn being the way from one checkpoint to
/// the next, in the order that `choices` gives. Later turns go to the first that can.
/// Returns, for each turn, who took it and who else could have.
fn take_turns(bodies: &[Body<'_>], choices: &[usize]) -> Vec<(usize, Vec<usize>)> {
    thread::scope(|scope| {
        // Each says `true` when it waits for its turn, and `false` when it is done.
        let (says, hears) = mpsc::channel();
        let turns: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(i, body)| {
                let (turn, wait) = mpsc::channel::<()>();
                let says = says.clone();
                scope.spawn(move || {
                    let _done = Done(i, says.clone());
                    let pause = move |stage: &str| {
                        // Nobody else looks into a temporary file.
                        if stage != "temp-written" {
                            says.send((i, true)).unwrap();
                            wait.recv().unwrap();
                        }
                    };
                    pause("start");
                    observed(pause, body);
                });
                turn
            })
            .collect();
        for _ in bodies {
            assert!(hears.recv().unwrap().1);
        }
        let mut ready: Vec<usize> = (0..bodies.len()).collect();
        let mut taken = Vec::new();
        while !ready.is_empty() {
            let i = choices.get(taken.len()).copied().unwrap_or(ready[0]);
            taken.push((i, ready.clone()));
            turns[i].send(()).unwrap();
            // The one whose turn it is never waits for the other: it only tries locks.
            if !hears.recv().unwrap().1 {
                ready.retain(|&other| other != i);
            }
            assert!(taken.len() < 200, "a turn that never ends");
        }
        taken
    })
}

/// Every order in which the bodies can take their turns.
fn in_every_order(
    bodies: impl Fn(&Path) -> Vec<Box<dyn Fn() + Sync>>,
    check: impl Fn(&Path),
) -> usize {
    let mut choices: Vec<usize> = Vec::new();
    for orders in 1.. {
        let scratch = tempfile::tempdir().unwrap();
        let bodies = bodies(scratch.path());
        let bodies: Vec<Body<'_>> = bodies.iter().map(|body| &**body as Body<'_>).collect();
        let taken = take_turns(&bodies, &choices);
        check(scratch.path());
        // The last turn that another could have taken goes to the next one.
        let next = taken.iter().enumerate().rev().find_map(|(at, (i, ready))| {
            let other = ready.iter().copied().find(|other| other > i)?;
            Some((at, other))
        });
        let Some((at, other)) = next else {
            return orders;
        };
        choices = taken[..at].iter().map(|&(i, _)| i).collect();
        choices.push(other);
        assert!(orders < 100_000, "too many orders");
    }
    unreachable!()
}

/// Each publisher first removes what looks like a leftover. Neither takes the other's.
#[test]
fn every_order_of_a_publisher_and_a_cleaner() {
    let orders = in_every_order(
        |scratch| {
            let publisher = |name: &'static str| -> Box<dyn Fn() + Sync> {
                let directory = Directory::open(scratch).unwrap();
                let name = CString::new(name).unwrap();
                Box::new(move || publish(&directory, &name))
            };
            vec![publisher("one"), publisher("two")]
        },
        |scratch| {
            for name in ["one", "two"] {
                let bytes = fs::read(scratch.join(name)).unwrap();
                assert_eq!(bytes, name.as_bytes());
            }
            // A temporary name that a cleaner had in hand may be left, once.
            let directory = Directory::open(scratch).unwrap();
            drop(Publication::create(&directory).unwrap());
            assert_eq!(names(scratch), ["one", "two"]);
        },
    );
    println!("{orders} orders");
    assert!(orders > 100);
}

/// The same where a dead publisher left a file: both see it, and one of them removes it
/// while the other holds it too.
#[test]
fn every_order_of_two_cleaners_at_one_leftover() {
    let dead = ".0123456789abcdef.tmp";
    let orders = in_every_order(
        |scratch| {
            fs::write(scratch.join(dead), []).unwrap();
            let cleaner = || -> Box<dyn Fn() + Sync> {
                let directory = Directory::open(scratch).unwrap();
                Box::new(move || remove_leftovers(&directory).unwrap())
            };
            vec![cleaner(), cleaner()]
        },
        |scratch| assert_eq!(names(scratch), [""; 0]),
    );
    println!("{orders} orders");
    assert!(orders > 5);
}
