use super::*;
use crate::folder::{
    files::{faults::Faults, unix::Disk},
    tests::{engine, fixture},
};
use std::panic::{AssertUnwindSafe, catch_unwind};

fn no_wait(time: Duration) {
    assert_eq!(time, Duration::from_secs(1))
}

#[test]
fn fresh_binding_detach_and_reattach() {
    let (_store, mut writer, _) = fixture();
    let fs = Faults::new();
    let active = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    let id = active.id;
    let run = active.row.run;
    assert_eq!(read_run(&fs).unwrap(), Some(run));
    assert_eq!(
        fs.list(Path::new(ADMIN)).unwrap(),
        [".gitignore", "folder.json", "lock", "new", "old", "run"]
    );
    assert!(matches!(
        Bound::start(&fs, &mut writer, no_wait),
        Err(Error::Code(Code::FolderInUse))
    ));
    jobs::detach(&mut writer).unwrap();
    drop(active);
    let mut active = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    active.verify(&mut writer).unwrap();
    assert_eq!(active.id, id);
    assert_ne!(active.row.run, run);
    assert_eq!(read_run(&fs).unwrap(), Some(active.row.run));
    assert!(active.row.next.is_none());
}

#[test]
fn bound_elsewhere_or_unsupported_leaves_the_folder_alone() {
    let (_store, mut writer, _) = fixture();
    let mut fs = Faults::new();
    fs.locks_both = true;
    assert!(matches!(
        Bound::attach(&fs, &mut writer, no_wait),
        Err(Error::Unsupported { .. })
    ));
    assert!(fs.disk.list(Path::new("")).unwrap().is_empty());
    fs.locks_both = false;
    fs.mkdir(Path::new(ADMIN), 0o700).unwrap();
    fs.mkdir(Path::new(RUN), 0o700).unwrap();
    let owner = Owner::load(&mut writer).unwrap();
    for marker in [
        None,
        Some(Owner {
            repo: RepoId([7; 32]),
            ..owner
        }),
        Some(Owner {
            device: SignerKey([8; 32]),
            ..owner
        }),
    ] {
        let name = Path::new(".deve/folder.json");
        if let Some(other) = marker {
            fs.disk
                .create(name, other.marker([1; 16]).as_bytes(), 0o600, None)
                .unwrap();
        }
        let before = fs.disk.list(Path::new(ADMIN)).unwrap();
        fs.calls.borrow_mut().clear();
        assert!(matches!(
            Bound::attach(&fs, &mut writer, no_wait),
            Err(Error::Code(Code::FolderBoundElsewhere))
        ));
        assert_eq!(fs.disk.list(Path::new(ADMIN)).unwrap(), before);
        assert!(
            !fs.calls
                .borrow()
                .iter()
                .any(|(c, _)| matches!(*c, "create" | "hold" | "rename" | "remove"))
        );
        if marker.is_some() {
            fs.disk.remove(name, false).unwrap()
        }
    }
    let fresh = Faults::new();
    let active = Bound::attach(&fresh, &mut writer, no_wait).unwrap();
    let dir = fresh.location().unwrap().join("child");
    fresh.mkdir(Path::new("child"), 0o700).unwrap();
    let (_other_dir, mut other, _) = fixture();
    let nested = Disk::open(&dir).unwrap();
    assert!(matches!(
        Bound::attach(&nested, &mut other, no_wait),
        Err(Error::Code(Code::FolderBoundElsewhere))
    ));
    assert!(nested.list(Path::new("")).unwrap().is_empty());
    drop(active);
}

#[test]
fn a_copy_needs_both_the_lock_and_the_run_number() {
    let (dir, mut writer, _) = fixture();
    let fs = Faults::new();
    drop(Bound::attach(&fs, &mut writer, no_wait).unwrap());
    writer.close().unwrap();
    let backup = tempfile::tempdir().unwrap();
    std::fs::copy(
        dir.path().join("ledger.redb"),
        backup.path().join("ledger.redb"),
    )
    .unwrap();
    let mut writer = engine(&dir);
    let mut copy = engine(&backup);
    let active = Bound::start(&fs, &mut writer, no_wait).unwrap();
    assert!(matches!(
        Bound::start(&fs, &mut copy, no_wait),
        Err(Error::Code(Code::FolderInUse))
    ));
    drop(active);
    let mut different = Bound::start(&fs, &mut copy, no_wait).unwrap();
    assert_eq!(
        different.verify(&mut copy).unwrap_err().code(),
        Code::FolderRestored
    );
    assert_eq!(jobs::attached(&copy).unwrap().1.halt, Some(Halt::Restored));
    drop(different);
    let mut original = Bound::start(&fs, &mut writer, no_wait).unwrap();
    original.verify(&mut writer).unwrap();
    fs.remove(Path::new(RUN), false).unwrap();
    assert_eq!(
        original.verify(&mut writer).unwrap_err().code(),
        Code::FolderRestored
    );
}

fn no_probe() -> Faults {
    let mut fs = Faults::new();
    fs.cannot_ask = true;
    fs
}

#[test]
fn killed_at_every_call_of_attach() {
    let (_dir, mut writer, _) = fixture();
    let reference = no_probe();
    drop(Bound::attach(&reference, &mut writer, no_wait).unwrap());
    let count = reference.calls.borrow().len();
    assert!((32..128).contains(&count));
    jobs::detach(&mut writer).unwrap();
    for power in [false, true] {
        for i in 1..=count {
            let fs = no_probe();
            fs.stop.set(Some(i));
            let result = catch_unwind(AssertUnwindSafe(|| {
                drop(Bound::attach(&fs, &mut writer, no_wait))
            }));
            assert!(result.is_err(), "attach call {i}");
            fs.stop.set(None);
            if power {
                fs.power(Default::default())
            }
            let mut fresh = Bound::attach(&fs, &mut writer, no_wait)
                .unwrap_or_else(|e| panic!("attach {i}, power {power}: {e}"));
            fresh.verify(&mut writer).unwrap();
            jobs::detach(&mut writer).unwrap();
        }
    }
}

#[test]
fn reattachment_checks_the_run_before_starting_the_volume_trials() {
    let (_dir, mut writer, _) = fixture();
    let fs = no_probe();
    drop(Bound::attach(&fs, &mut writer, no_wait).unwrap());
    jobs::detach(&mut writer).unwrap();
    fs.disk.remove(Path::new(RUN), false).unwrap();
    fs.calls.borrow_mut().clear();
    let mut bound = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    assert_eq!(
        bound.verify(&mut writer).unwrap_err().code(),
        Code::FolderRestored
    );
    assert!(!fs.calls.borrow().iter().any(|(c, _)| matches!(
        *c,
        "create" | "rename" | "exchange" | "run" | "ignore" | "mkdir"
    )));
    assert!(read_run(&fs).unwrap().is_none());
}

#[test]
fn interrupted_rotation_never_revalidates_an_older_store() {
    let (_dir, mut writer, _) = fixture();
    let (_backup, mut copy, _) = fixture();
    let reference = no_probe();
    drop(Bound::attach(&reference, &mut writer, no_wait).unwrap());
    reference.calls.borrow_mut().clear();
    drop(Bound::start(&reference, &mut writer, no_wait).unwrap());
    let count = reference.calls.borrow().len();
    assert!((12..64).contains(&count));
    jobs::detach(&mut writer).unwrap();
    for power in [false, true] {
        for i in 1..=count {
            let fs = no_probe();
            drop(Bound::attach(&fs, &mut writer, no_wait).unwrap());
            let (id, before) = jobs::attached(&writer).unwrap();
            jobs::replace(&mut copy, id, None, before.clone(), true).unwrap();
            fs.calls.borrow_mut().clear();
            fs.stop.set(Some(i));
            assert!(
                catch_unwind(AssertUnwindSafe(|| drop(Bound::start(
                    &fs,
                    &mut writer,
                    no_wait
                ))))
                .is_err()
            );
            fs.stop.set(None);
            if power {
                fs.power(Default::default())
            }
            let mut live = Bound::start(&fs, &mut writer, no_wait).unwrap();
            live.verify(&mut writer).unwrap();
            assert_ne!(read_run(&fs).unwrap(), Some(before.run));
            assert!(live.row.next.is_none());
            drop(live);
            if power {
                fs.power(Default::default())
            }
            let old = Bound::start(&fs, &mut copy, no_wait).unwrap();
            assert_eq!(
                old.row.halt,
                Some(Halt::Restored),
                "step {i}, power {power}"
            );
            drop(old);
            jobs::detach(&mut copy).unwrap();
            jobs::detach(&mut writer).unwrap();
        }
    }
}

#[test]
fn a_transient_read_error_is_not_evidence_for_a_change_of_folder_or_run() {
    let (_dir, mut writer, _) = fixture();
    let fs = no_probe();
    let mut active = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    fs.calls.borrow_mut().clear();
    active.verify(&mut writer).unwrap();
    let calls = fs.calls.borrow().clone();
    assert!(calls.iter().any(|(op, _)| *op == "root"));
    for name in [RUN, ".deve/folder.json"] {
        assert!(calls.iter().any(|(_, path)| path == Path::new(name)));
    }
    for (step, call) in calls.iter().enumerate() {
        for fault in [&fs.fail, &fs.fail_after] {
            fs.calls.borrow_mut().clear();
            fault.set(Some(step + 1));
            let error = active.verify(&mut writer).unwrap_err();
            fault.set(None);
            assert!(
                matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(libc::EIO)),
                "{call:?} {error:?}"
            );
            assert!(active.row.halt.is_none());
            assert_eq!(jobs::attached(&writer).unwrap().1, active.row);
            active.verify(&mut writer).unwrap();
        }
    }
    let root = fs.location().unwrap();
    std::fs::rename(root.join(".deve/folder.json"), root.join("previous")).unwrap();
    assert_eq!(
        active.verify(&mut writer).unwrap_err().code(),
        Code::FolderHalted
    );
}

#[test]
fn a_persistent_missing_marker_does_not_rewrite_the_halt_on_each_retry() {
    let (_dir, mut writer, _) = fixture();
    let fs = no_probe();
    drop(Bound::attach(&fs, &mut writer, no_wait).unwrap());
    std::fs::remove_file(fs.location().unwrap().join(".deve/folder.json")).unwrap();
    assert!(matches!(
        Bound::start(&fs, &mut writer, no_wait),
        Err(Error::Code(Code::FolderHalted))
    ));
    let (id, row) = jobs::attached(&writer).unwrap();
    assert_eq!(row.halt, Some(Halt::Folder));
    let mut retry = writer
        .connect_folder(|_| panic!("rewriting an existing halt"))
        .unwrap();
    halt(&mut retry, id, &row, Halt::Folder).unwrap();
}

#[test]
fn a_restored_binding_uses_the_new_volume_only_after_a_successful_trial() {
    let (_dir, mut writer, _) = fixture();
    let fs = no_probe();
    let mut active = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    let original = active.row.clone();
    let mut previous = original.clone();
    previous.can_ask = true;
    previous.identity = !original.identity;
    previous.strategy = if original.strategy == Strategy::Exchange {
        Strategy::TwoRenames
    } else {
        Strategy::Exchange
    };
    previous.halt = Some(Halt::Restored);
    active.set(&mut writer, previous.clone()).unwrap();
    let run = read_run(&fs).unwrap();

    // The change of volume is not represented by a path or its spelling.
    fs.calls.borrow_mut().clear();
    active.answer(&mut writer, Answer::Files).unwrap();
    let accepted = jobs::attached(&writer).unwrap().1;
    assert_eq!(accepted.strategy, original.strategy);
    assert_eq!(accepted.identity, original.identity);
    assert_eq!(accepted.can_ask, original.can_ask);
    assert_eq!(accepted.answer, Answer::Files);
    assert_eq!(accepted.halt, None);
    let rename = fs
        .calls
        .borrow()
        .iter()
        .position(|(name, _)| *name == "rename")
        .unwrap()
        + 1;
    assert_ne!(read_run(&fs).unwrap(), run);

    // Stop the first exclusive rename trial and keep the question open.
    previous.run = accepted.run;
    active.set(&mut writer, previous).unwrap();
    fs.calls.borrow_mut().clear();
    fs.fail.set(Some(rename));
    let error = active.answer(&mut writer, Answer::Notebook).unwrap_err();
    fs.fail.set(None);
    assert_eq!(error.code(), Code::FolderUnsupported);
    let pending = jobs::attached(&writer).unwrap().1;
    assert_eq!(pending.halt, Some(Halt::Restored));
    assert_eq!(pending.answer, Answer::None);
    assert_eq!(read_run(&fs).unwrap(), Some(accepted.run));
    active.answer(&mut writer, Answer::Notebook).unwrap();
    let after = jobs::attached(&writer).unwrap().1;
    assert_eq!(after.strategy, original.strategy);
    assert_eq!(after.halt, None);
    assert_eq!(after.answer, Answer::Notebook);
}

#[test]
fn a_matching_root_id_alone_cannot_vouch_for_the_open_probe() {
    let (_dir, mut writer, _) = fixture();
    let fs = no_probe();
    let mut active = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    let original = active.row.clone();
    // Inode numbers and birth times are local to a volume. Reproduce
    // a matching identity with a stale open-file trial and another path.
    let mut previous = original.clone();
    previous.path.extend_from_slice(b"-former");
    previous.can_ask = true;
    previous.halt = Some(Halt::Folder);
    active.set(&mut writer, previous).unwrap();
    drop(active);
    Bound::moved(&fs, &mut writer, no_wait).unwrap();
    assert_eq!(jobs::attached(&writer).unwrap().1, original);
}

#[test]
fn a_halted_move_checks_the_volume_when_the_files_are_accepted() {
    let (_dir, mut writer, _) = fixture();
    let fs = no_probe();
    let mut active = Bound::attach(&fs, &mut writer, no_wait).unwrap();
    let mut halted = active.row.clone();
    halted.path.extend_from_slice(b"-former");
    halted.can_ask = true;
    halted.halt = Some(Halt::ManyMissing);
    active.set(&mut writer, halted).unwrap();
    drop(active);
    Bound::moved(&fs, &mut writer, no_wait).unwrap();
    let mut active = Bound::start(&fs, &mut writer, no_wait).unwrap();
    assert_eq!(active.row.halt, Some(Halt::ManyMissing));
    active.answer(&mut writer, Answer::Files).unwrap();
    assert!(!jobs::attached(&writer).unwrap().1.can_ask);
}
