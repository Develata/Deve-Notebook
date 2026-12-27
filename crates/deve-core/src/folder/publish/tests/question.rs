//! A process list is not evidence for retiring an old file.
use super::*;
use std::os::unix::fs::PermissionsExt;

fn displaced<'a>(
    fs: &'a Faults,
    writer: &mut Engine,
    way: Strategy,
) -> (Bound<'a, Faults>, Displaced) {
    let mut active = initial(fs, writer, way);
    assert_eq!(active.row.can_ask, !fs.cannot_ask);
    assert!(
        stage(&mut active, writer)
            .publish(writer, || Some(NOW))
            .unwrap()
            .is_empty()
    );
    let file = old(&active, writer).pop().unwrap();
    fs.calls.take();
    (active, file)
}

fn second(file: &Displaced) -> PathBuf {
    Path::new(NEW).join(format!("held-{}", hex(&file.name)))
}

#[test]
fn the_question_precedes_the_read_and_both_unlinks_are_guarded() {
    let (_dir, mut writer, _) = fixture();
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let fs = Faults::new();
        let (mut active, file) = displaced(&fs, &mut writer, way);
        let path = file.path();
        let link = second(&file);
        // Group permission used to force a ten minute wait even when
        // nobody had the file. A stale PID hint must have no say.
        std::fs::set_permissions(
            fs.disk.location().unwrap().join(&path),
            std::fs::Permissions::from_mode(0o660),
        )
        .unwrap();
        let outcome = file
            .retire(
                &mut active,
                &mut Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                },
                Some(NOW),
            )
            .unwrap();
        assert!(
            matches!(outcome, Inspection::Retire(Some(_))),
            "{outcome:?}"
        );
        let trace = fs.calls.take();
        let interesting: Vec<_> = trace
            .iter()
            .filter(|(op, _)| *op != "stat")
            .map(|(op, path)| (*op, path.as_path()))
            .collect();
        assert_eq!(
            interesting,
            [
                ("link", link.as_path()),
                ("remove idle", &link),
                ("fingerprint", path.as_path()),
                ("sync dir", Path::new(NEW)),
                ("remove idle", &path),
                ("sync dir", Path::new(OLD)),
                ("tx", Path::new(""))
            ]
        );
        assert_eq!(trace[0], ("stat", path.clone()));
        for op in ["fingerprint", "remove idle"] {
            let at = trace
                .iter()
                .position(|(what, p)| *what == op && *p == path)
                .unwrap();
            assert_eq!(trace[at - 1], ("stat", path.clone()));
        }
        assert!(old(&active, &writer).is_empty());
        jobs::detach(&mut writer).unwrap();
    }
}

#[test]
fn einval_in_the_trial_gives_a_timed_plain_unlink() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let trial = fs.calls.take();
    assert!(
        trial
            .iter()
            .any(|(op, p)| *op == "remove idle" && p.ends_with("question")),
        "{trial:?}"
    );
    assert!(!active.row.can_ask);
    assert!(fs.disk.list(Path::new(NEW)).unwrap().is_empty());
    stage(&mut active, &mut writer)
        .publish(&mut writer, || Some(NOW))
        .unwrap();
    let file = old(&active, &writer).pop().unwrap();
    fs.calls.take();
    assert_eq!(
        file.retire(&mut active, &mut writer, Some(NOW + WAIT - 1))
            .unwrap(),
        Inspection::Waiting { timed: true }
    );
    assert!(matches!(
        file.retire(&mut active, &mut writer, Some(NOW + WAIT))
            .unwrap(),
        Inspection::Retire(Some(_))
    ));
    let trace = fs.calls.take();
    assert!(trace.contains(&("remove", file.path())));
    assert!(
        !trace
            .iter()
            .any(|(op, _)| matches!(*op, "open" | "link" | "remove idle"))
    );
    assert!(old(&active, &writer).is_empty());
}

#[test]
fn unsupported_in_service_corrects_the_binding_and_waits_ten_minutes() {
    for errno in [libc::EINVAL, libc::ENOTSUP, libc::ENOSYS] {
        let (_root, mut writer, _) = fixture();
        let fs = Faults::new();
        let (mut active, file) = displaced(&fs, &mut writer, Strategy::Exchange);
        fs.link_error.set(Some(errno));
        assert_eq!(
            file.retire(&mut active, &mut writer, Some(NOW + WAIT - 1))
                .unwrap(),
            Inspection::Waiting { timed: true }
        );
        assert!(!active.row.can_ask);
        assert!(!jobs::attached(&writer).unwrap().1.can_ask);
        assert_eq!(text(&fs, &file.path()), BEFORE);
        fs.link_error.set(Some(libc::EIO));
        fs.calls.take();
        {
            let mut batch = active.batch(&mut writer, &fs.location().unwrap()).unwrap();
            batch
                .stage(
                    &mut writer,
                    target(),
                    heads(3),
                    BEFORE,
                    Some(NOW + WAIT - 1),
                )
                .unwrap();
        }
        assert!(matches!(
            file.retire(&mut active, &mut writer, Some(NOW + WAIT))
                .unwrap(),
            Inspection::Retire(Some(_))
        ));
        assert!(
            !fs.calls
                .borrow()
                .iter()
                .any(|(op, _)| matches!(*op, "link" | "remove idle"))
        );
    }
}

#[test]
fn denial_is_local_and_io_failure_does_not_start_the_grace_period() {
    let (_root, mut writer, _) = fixture();
    let fs = Faults::new();
    let (mut active, file) = displaced(&fs, &mut writer, Strategy::Exchange);
    for errno in [libc::EPERM, libc::EACCES] {
        fs.link_error.set(Some(errno));
        assert_eq!(
            file.retire(&mut active, &mut writer, Some(NOW + WAIT - 1))
                .unwrap(),
            Inspection::Waiting { timed: true }
        );
    }
    fs.link_error.set(Some(libc::EIO));
    assert!(matches!(
        file.retire(&mut active, &mut writer, Some(LATER)),
        Err(Error::Io(e)) if e.raw_os_error()==Some(libc::EIO)
    ));
    assert_eq!(old(&active, &writer).len(), 1);
    assert_eq!(text(&fs, &file.path()), BEFORE);
    fs.link_error.set(Some(libc::EPERM));
    assert!(matches!(
        file.retire(&mut active, &mut writer, Some(NOW + WAIT))
            .unwrap(),
        Inspection::Retire(Some(_))
    ));
    assert!(fs.calls.borrow().contains(&("remove idle", file.path())));
    assert!(old(&active, &writer).is_empty());
}

#[test]
fn only_a_proved_second_name_is_ours_at_restart() {
    let (_dir, mut writer, _) = fixture();
    let fs = Faults::new();
    let (mut active, file) = displaced(&fs, &mut writer, Strategy::Exchange);
    let link = second(&file);
    let root = fs.disk.location().unwrap();
    let extra = Path::new(NEW).join(format!("held-{}", hex(&[5; 16])));
    let strange = Path::new(NEW).join("held-somebody");
    let unclaimed = private(OLD, [5; 16]);
    std::fs::hard_link(root.join(file.path()), root.join(&unclaimed)).unwrap();
    for p in [&link, &extra, &strange] {
        std::fs::hard_link(root.join(file.path()), root.join(p)).unwrap();
    }
    tidy(&active, &writer).unwrap();
    assert!(!root.join(&link).exists());
    for p in [&extra, &strange] {
        assert_eq!(text(&fs, p), BEFORE);
    }
    assert_eq!(
        file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
        Inspection::Waiting { timed: false }
    );
    fs.create(&link, b"something else", 0o600, None).unwrap();
    tidy(&active, &writer).unwrap();
    assert_eq!(text(&fs, &link), "something else");
    assert_eq!(text(&fs, &file.path()), BEFORE);
    assert_eq!(old(&active, &writer).len(), 1);
}

#[test]
fn cleanup_recognises_only_a_second_name_of_the_trial_file() {
    let (_dir, mut writer, _) = fixture();
    let fs = Faults::new();
    let active = attach(&fs, &mut writer, Strategy::Exchange);
    let root = fs.location().unwrap().join(NEW);
    let trial = |n| root.join(format!("trial-{}", hex(&[n; 16])));
    for n in 1..=4 {
        let path = trial(n);
        std::fs::create_dir(&path).unwrap();
        let first = path.join("moved");
        let other = path.join("two");
        std::fs::write(&first, if n == 3 { b"X" } else { b"A" }).unwrap();
        std::fs::write(&other, b"B").unwrap();
        let question = path.join("question");
        if n == 4 {
            std::fs::write(&question, b"A").unwrap();
        } else {
            std::fs::hard_link(&first, &question).unwrap();
        }
        if n == 2 {
            std::fs::hard_link(&first, root.join("unrelated")).unwrap();
        }
    }
    tidy(&active, &writer).unwrap();
    assert!(!trial(1).exists());
    for n in 2..=4 {
        for file in ["two", "moved", "question"] {
            assert!(trial(n).join(file).is_file(), "{n} {file}");
        }
    }
    assert_eq!(std::fs::read(root.join("unrelated")).unwrap(), b"A");
}

#[test]
fn interruption_during_busy_cleanup_preserves_the_writer_and_its_save() {
    use std::io::Write;
    let (_root, mut writer, _) = fixture();
    for fail in [
        Failure::Before,
        Failure::After,
        Failure::Kill,
        Failure::Power(Power {
            keep: 1,
            bytes: Bytes::All,
        }),
    ] {
        let fs = Faults::new();
        let (mut active, file) = displaced(&fs, &mut writer, Strategy::TwoRenames);
        let path = file.path();
        let mut fd = std::fs::OpenOptions::new()
            .write(true)
            .open(fs.disk.location().unwrap().join(&path))
            .unwrap();
        let busy = Inspection::Waiting { timed: false };
        assert_eq!(
            file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
            busy
        );
        let trace = fs.calls.take();
        let at = trace
            .iter()
            .position(|(op, p)| *op == "remove" && *p == second(&file))
            .unwrap()
            + 1;
        match fail {
            Failure::Before => fs.fail.set(Some(at)),
            Failure::After => fs.fail_after.set(Some(at)),
            _ => fs.stop.set(Some(at)),
        }
        let result = catch_unwind(AssertUnwindSafe(|| {
            file.retire(&mut active, &mut writer, Some(LATER))
        }));
        assert_eq!(
            result.is_err(),
            matches!(fail, Failure::Kill | Failure::Power(_))
        );
        assert!(!matches!(result, Ok(Ok(_))));
        fs.stop.set(None);
        fs.fail.set(None);
        fs.fail_after.set(None);
        drop(active);
        if let Failure::Power(power) = fail {
            fs.power(power);
        }
        let mut active = Bound::start(&fs, &mut writer, |_| {}).unwrap();
        recover(&active, &mut writer).unwrap();
        assert_eq!(fs.disk.stat(&path).unwrap().links, 1);
        assert_eq!(
            file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
            busy
        );
        fd.write_all(b"MY").unwrap();
        fd.sync_all().unwrap();
        drop(fd);
        assert!(matches!(
            file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
            Inspection::Changed(_)
        ));
        assert_eq!(text(&fs, &path), "MY original words\n");
        assert_eq!(old(&active, &writer).len(), 1);
        assert!(fs.disk.list(Path::new(NEW)).unwrap().is_empty());
        let id = jobs::detach(&mut writer).unwrap();
        jobs::forget(&mut writer, &[], id, true, false).unwrap();
    }
}

#[test]
fn interruption_at_each_question_read_and_retirement_boundary() {
    let (_root, mut writer, _) = fixture();
    let count = {
        let fs = Faults::new();
        let (mut active, file) = displaced(&fs, &mut writer, Strategy::Exchange);
        file.retire(
            &mut active,
            &mut Scheduled {
                engine: &mut writer,
                fs: &fs,
            },
            Some(NOW),
        )
        .unwrap();
        let trace = fs.calls.take();
        assert!(trace.iter().any(|(op, _)| *op == "link"));
        assert_eq!(trace.last().unwrap().0, "tx");
        jobs::detach(&mut writer).unwrap();
        trace.len()
    };
    for fail in [
        Failure::Before,
        Failure::After,
        Failure::Kill,
        Failure::Power(Power::default()),
        Failure::Power(Power {
            keep: 1,
            bytes: Bytes::All,
        }),
    ] {
        for index in 1..=count {
            let fs = Faults::new();
            let (mut active, file) = displaced(&fs, &mut writer, Strategy::Exchange);
            match fail {
                Failure::Before => fs.fail.set(Some(index)),
                Failure::After => fs.fail_after.set(Some(index)),
                _ => fs.stop.set(Some(index)),
            }
            let result = catch_unwind(AssertUnwindSafe(|| {
                file.retire(
                    &mut active,
                    &mut Scheduled {
                        engine: &mut writer,
                        fs: &fs,
                    },
                    Some(NOW),
                )
            }));
            let trace = fs.calls.take();
            assert_eq!(
                result.is_err(),
                matches!(fail, Failure::Kill | Failure::Power(_)),
                "{fail:?} {index}: {trace:?}"
            );
            assert!(!matches!(result, Ok(Ok(_))), "{fail:?} {index}: {trace:?}");
            fs.stop.set(None);
            fs.fail.set(None);
            fs.fail_after.set(None);
            drop(active);
            if let Failure::Power(power) = fail {
                fs.power(power);
            }
            let mut active = Bound::start(&fs, &mut writer, |_| {}).unwrap();
            let path = file.path();
            let remaining = old(&active, &writer);
            if fs.disk.stat(&path).is_ok() {
                assert_eq!(remaining.len(), 1);
                assert_eq!(text(&fs, &path), BEFORE);
            }
            recover(&active, &mut writer).unwrap();
            assert!(
                fs.disk.list(Path::new(NEW)).unwrap().is_empty(),
                "{fail:?} {index}: {trace:?}"
            );
            for item in remaining {
                assert!(
                    matches!(
                        item.retire(&mut active, &mut writer, Some(NOW)).unwrap(),
                        Inspection::Retire(_)
                    ),
                    "{fail:?} {index}: {trace:?}"
                );
            }
            assert!(old(&active, &writer).is_empty());
            assert!(fs.disk.list(Path::new(OLD)).unwrap().is_empty());
            assert_eq!(text(&fs, Path::new(P)), AFTER);
            let id = jobs::detach(&mut writer).unwrap();
            jobs::forget(&mut writer, &[], id, true, false).unwrap();
        }
    }
}
