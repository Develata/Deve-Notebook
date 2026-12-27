use super::*;

#[test]
fn a_live_descriptor_and_a_mapping_can_still_write_after_the_exchange() {
    use crate::folder::files::{Hold, unix::Disk};
    use std::io::Write;
    for mapped in [false, true] {
        let (store, mut writer, _) = fixture();
        let directory = tempfile::tempdir().unwrap();
        let fs = Disk::open(directory.path()).unwrap();
        let mut active = Bound::attach(&fs, &mut writer, |_| {}).unwrap();
        let p = Path::new(P);
        let mut first = active.batch(&mut writer, store.path()).unwrap();
        first
            .stage(&mut writer, target(), heads(1), BEFORE, Some(1_000))
            .unwrap();
        assert!(
            first
                .publish(&mut writer, || Some(1_000))
                .unwrap()
                .is_empty()
        );
        let mut handle = (!mapped).then(|| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(directory.path().join(p))
                .unwrap()
        });
        let mapping = mapped.then(|| fs.hold(p, Hold::Mapping).unwrap());
        let mut next = active.batch(&mut writer, store.path()).unwrap();
        next.stage(&mut writer, target(), heads(2), AFTER, Some(NOW))
            .unwrap();
        assert!(next.publish(&mut writer, || Some(NOW)).unwrap().is_empty());
        let old = old(&active, &writer).pop().unwrap();
        let later = if active.row.can_ask {
            LATER
        } else {
            NOW + WAIT - 1
        };
        let held = old.retire(&mut active, &mut writer, Some(later)).unwrap();
        assert!(matches!(held, Inspection::Waiting { .. }), "{held:?}");
        if let Some(mut mapping) = mapping {
            mapping.write_first(b'X').unwrap();
        } else {
            let fd = handle.as_mut().unwrap();
            fd.write_all(b"X").unwrap();
            fd.sync_all().unwrap();
        }
        drop(handle);
        assert!(matches!(
            old.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
            Inspection::Changed(_)
        ));
        assert_eq!(text(&fs, &old.path()), BEFORE.replacen('m', "X", 1));
        assert_eq!(text(&fs, p), AFTER);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn hfs_plus_publishes_both_names_durably_without_an_exchange() {
    crate::folder::trials::tests::image::image("HFS+", |fs| {
        let (store, mut writer, _) = fixture();
        let mut active = Bound::attach(fs, &mut writer, |_| {}).unwrap();
        assert_eq!(active.row.strategy, Strategy::TwoRenames);
        let p = Path::new(P);
        fs.create(p, BEFORE.as_bytes(), 0o600, None).unwrap();
        let first = fs.stat(p).unwrap();
        for (version, body, time) in [(1, BEFORE, 1_000), (2, AFTER, NOW)] {
            let mut batch = active.batch(&mut writer, store.path()).unwrap();
            batch
                .stage(&mut writer, target(), heads(version), body, Some(time))
                .unwrap();
            assert!(
                batch
                    .publish(&mut writer, || Some(time))
                    .unwrap()
                    .is_empty()
            );
        }
        let displaced = old(&active, &writer).pop().unwrap();
        assert_eq!(text(fs, &displaced.path()), BEFORE);
        assert_eq!(text(fs, p), AFTER);
        assert!(fs.stat(p).unwrap().mtime.seconds >= first.mtime.seconds + 2);
        drop(active);
        let mut active = Bound::start(fs, &mut writer, |_| {}).unwrap();
        assert_eq!(
            snapshot(&active, &writer).record.unwrap().file,
            fs.stat(p).unwrap().id
        );
        assert!(matches!(
            displaced
                .retire(&mut active, &mut writer, Some(LATER))
                .unwrap(),
            Inspection::Retire(_)
        ));
    });
}

fn numbered(n: u64) -> Target {
    let name = format!("note-{n}.md");
    let at = Place {
        parent: NodeId::ROOT,
        name: name.clone(),
    };
    Target {
        node: NodeId::from_u64(100 + n),
        path: name.into(),
        to: Destination {
            at: at.clone(),
            chosen_for: at,
        },
        missing: false,
    }
}

#[test]
fn a_group_of_64_shares_two_transactions_and_a_bad_swap_does_not_block_its_peers() {
    let (_dir, mut engine, _) = fixture();
    let fs = files();
    let mut active = attach(&fs, &mut engine, Strategy::Exchange);
    let mut writer = Scheduled {
        engine: &mut engine,
        fs: &fs,
    };
    let mut batch = active.batch(&mut writer, &fs.location().unwrap()).unwrap();
    fs.calls.borrow_mut().clear();
    for i in 0..64 {
        batch
            .stage(&mut writer, numbered(i), heads(i + 1), BEFORE, Some(NOW))
            .unwrap();
    }
    assert!(matches!(
        batch.stage(&mut writer, numbered(64), heads(65), BEFORE, Some(NOW)),
        Err(Error::Stale)
    ));
    let foreign = numbered(8);
    write_public(&fs, &foreign.path, b"outside");
    let errors = batch.publish(&mut writer, || Some(NOW)).unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, foreign.node);
    assert_eq!(
        fs.calls
            .borrow()
            .iter()
            .filter(|(call, _)| *call == "tx")
            .count(),
        2
    );
    for i in 0..64 {
        let target = numbered(i);
        let before = Snapshot::read(&writer, active.id, target.node).unwrap();
        if i == 8 {
            assert!(before.open.is_some() && before.record.is_none());
            assert_eq!(text(&fs, &target.path), "outside");
        } else {
            assert!(before.record.is_some() && before.open.is_none());
            assert_eq!(text(&fs, &target.path), BEFORE);
        }
    }
    assert!(stat(&fs, &numbered(64).path).unwrap().is_none());
}

#[test]
fn a_stale_row_refuses_the_entire_open_before_a_single_swap() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = attach(&fs, &mut writer, Strategy::Exchange);
    let id = active.id;
    let mut batch = active.batch(&mut writer, &fs.location().unwrap()).unwrap();
    for n in 0..2 {
        batch
            .stage(&mut writer, numbered(n), heads(n + 1), BEFORE, Some(NOW))
            .unwrap();
    }
    jobs::local(&mut writer, move |_, _, changes, _, _| {
        changes.set((id, numbered(1).node), &Publish::RemoveDir)?;
        Ok(store::folder::Write::Rows(Ok(())))
    })
    .unwrap();
    assert!(matches!(
        batch.publish(&mut writer, || Some(NOW)),
        Err(Error::Stale)
    ));
    assert!(
        Snapshot::read(&writer, id, numbered(0).node)
            .unwrap()
            .open
            .is_none()
    );
    assert_eq!(
        Snapshot::read(&writer, id, numbered(1).node).unwrap().open,
        Some(Publish::RemoveDir)
    );
    for n in 0..2 {
        assert!(stat(&fs, &numbered(n).path).unwrap().is_none());
    }
    tidy(&active, &writer).unwrap();
    assert!(fs.list(Path::new(NEW)).unwrap().is_empty());
}

#[test]
fn unknown_open_state_never_exceeds_the_count_or_rate_and_never_forgets_before_sync() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let dir = fs.location().unwrap();
    for i in 0..21 {
        // Count before the coincident retirement at ten minutes.
        let now = NOW + i * 30_000;
        let mut batch = active.batch(&mut writer, &dir).unwrap();
        if i > 0 {
            assert!(matches!(
                batch.stage(
                    &mut writer,
                    target(),
                    heads(i + 2),
                    &format!("new {i}"),
                    Some(now - 1)
                ),
                Err(Error::Stale)
            ));
        }
        batch
            .stage(
                &mut writer,
                target(),
                heads(i + 2),
                &format!("new {i}"),
                Some(now),
            )
            .unwrap();
        assert!(batch.publish(&mut writer, || Some(now)).unwrap().is_empty());
    }
    let files = old(&active, &writer);
    assert_eq!(files.len(), 21);
    let mut batch = active.batch(&mut writer, &dir).unwrap();
    assert!(matches!(
        batch.stage(&mut writer, target(), heads(97), "another", None),
        Err(Error::Code(Code::OldFilesFull))
    ));
    let file = files.iter().min_by_key(|f| f.row.since).unwrap();
    assert!(matches!(
        file.retire(&mut active, &mut writer, None).unwrap(),
        Inspection::Waiting { timed: true }
    ));
    fs.calls.borrow_mut().clear();
    // stat, fingerprint, stat, remove, then failed directory sync
    fs.fail.set(Some(5));
    assert!(file.retire(&mut active, &mut writer, Some(LATER)).is_err());
    fs.fail.set(None);
    assert!(stat(&fs, &file.path()).unwrap().is_none());
    assert_eq!(old(&active, &writer).len(), 21);
    assert_eq!(
        file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
        Inspection::Retire(None)
    );
    assert_eq!(old(&active, &writer).len(), 20);
}

#[test]
fn a_killed_probe_leaves_no_trial_or_unfinished_stage_after_tidy() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let active = attach(&fs, &mut writer, Strategy::Exchange);
    let dir = Path::new(NEW).join(format!("trial-{}", hex(&[7; 16])));
    fs.mkdir(&dir, 0o700).unwrap();
    fs.create(&dir.join("moved"), b"A", 0o600, None).unwrap();
    fs.create(&private(NEW, [19; 16]), b"unfinished", 0o600, None)
        .unwrap();
    fs.create(&private(OLD, [20; 16]), b"", 0o600, None)
        .unwrap();
    tidy(&active, &writer).unwrap();
    assert!(fs.list(Path::new(NEW)).unwrap().is_empty());
    assert_eq!(fs.list(Path::new(OLD)).unwrap().len(), 1);
}

#[test]
fn a_directory_or_symlink_slipping_into_the_swap_is_put_back() {
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        for directory in [true, false] {
            let (_store, mut writer, _) = fixture();
            let fs = files();
            let mut active = initial(&fs, &mut writer, way);
            let work = opened(&mut active, &mut writer);
            let p = Path::new(P);
            let gate = match work.snapshot.open.as_ref().unwrap() {
                Publish::Write {
                    old: Some(name), ..
                } => private(OLD, *name),
                _ => p.to_path_buf(),
            };
            fs.before_rename(&gate, move |disk| {
                let root = disk.location().unwrap();
                let p = root.join(P);
                std::fs::rename(&p, root.join("backup")).unwrap();
                if directory {
                    std::fs::create_dir(&p).unwrap();
                    std::fs::write(p.join("child"), b"never touch").unwrap();
                } else {
                    std::os::unix::fs::symlink("backup", p).unwrap();
                }
            });
            assert!(work.install(&fs, way, Some(NOW)).is_err());
            recover(&active, &mut writer).unwrap();
            let root = fs.location().unwrap();
            assert_eq!(text(&fs, Path::new("backup")), BEFORE);
            if directory {
                assert_eq!(
                    std::fs::read(root.join(P).join("child")).unwrap(),
                    b"never touch"
                );
            } else {
                assert_eq!(
                    std::fs::read_link(root.join(P)).unwrap(),
                    Path::new("backup")
                );
            }
            for file in old(&active, &writer) {
                assert_eq!(text(&fs, &file.path()), AFTER);
            }
        }
    }
}

#[test]
fn an_unrelated_rename_does_not_strand_an_open_in_a_vanished_directory() {
    let (_store, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let work = opened(&mut active, &mut writer);
    settle(
        &fs,
        Path::new("now/missing/notes.md"),
        work.snapshot.open.as_ref().unwrap(),
    )
    .unwrap();
    let step = end_open(&fs, work.snapshot, Some(Path::new(P)), Some(NOW)).unwrap();
    state::commit(&mut writer, active.id, &active.row, vec![step]).unwrap();
    tidy(&active, &writer).unwrap();
    assert_eq!(text(&fs, Path::new(P)), BEFORE);
    assert!(fs.list(Path::new(NEW)).unwrap().is_empty());
    assert!(snapshot(&active, &writer).open.is_none());
}

#[test]
fn a_collision_after_the_open_halts_before_any_name_is_replaced() {
    let (_store, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let batch = stage(&mut active, &mut writer);
    let Some(Publish::Write { stage, .. }) = batch.work[0].snapshot.open else {
        panic!()
    };
    let taken = private(OLD, stage);
    fs.before_rename(&taken, move |disk| {
        disk.create(&private(OLD, stage), b"only copy", 0o600, None)
            .unwrap();
    });
    assert!(matches!(
        batch.publish(&mut writer, || Some(NOW)),
        Err(Error::Code(Code::FolderHalted))
    ));
    assert_eq!(active.row.halt, Some(Halt::Occupied));
    assert_eq!(
        jobs::attached(&writer).unwrap().1.halt,
        Some(Halt::Occupied)
    );
    assert!(tidy(&active, &writer).is_err());
    assert_eq!(text(&fs, &taken), "only copy");
    assert_eq!(text(&fs, Path::new(P)), BEFORE);
}

fn pause_writer(fs: &Faults, way: Strategy) {
    // Interpose a save at the last instant, after the host has
    // inspected P and before the first rename that removes its name.
    let dest = match way {
        Strategy::TwoRenames => {
            fs.draws.replace(vec![[27; 16], [26; 16]]);
            private(OLD, [27; 16])
        }
        _ => PathBuf::from(P),
    };
    fs.before_rename(&dest, |disk| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(disk.location().unwrap().join(P))
            .unwrap();
        std::io::Write::write_all(&mut file, EDIT.as_bytes()).unwrap();
        file.sync_all().unwrap();
        disk.sync(Path::new(""), true).unwrap();
    });
}

const EDIT: &str = "saved just then!!\n";

#[test]
fn an_external_save_survives_every_stop_after_the_rename_takes_it() {
    let (_dir, mut writer, _) = fixture();
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let trace = {
            let fs = files();
            let mut active = initial(&fs, &mut writer, way);
            pause_writer(&fs, way);
            try_once(
                &mut active,
                &mut Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                },
                None,
            )
            .unwrap();
            // Freeze the schedule before any assertions do their own I/O.
            let trace = fs.calls.take();
            let files = old(&active, &writer);
            assert_eq!(files.len(), 1);
            assert_eq!(text(&fs, &files[0].path()), EDIT);
            let id = jobs::detach(&mut writer).unwrap();
            jobs::forget(&mut writer, &[], id, true, false).unwrap();
            trace
        };
        let first = trace
            .iter()
            .position(|(op, p)| {
                (*op == "exchange" && p == Path::new(P))
                    || (*op == "rename" && p == &private(OLD, [27; 16]))
            })
            .unwrap()
            + 1;
        for i in first..=trace.len() {
            for failure in [
                Failure::After,
                Failure::Kill,
                Failure::Power(Power::default()),
            ] {
                let fs = files();
                let mut active = initial(&fs, &mut writer, way);
                pause_writer(&fs, way);
                let mut scheduled = Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                };
                let ran = catch_unwind(AssertUnwindSafe(|| {
                    try_once(&mut active, &mut scheduled, Some((failure, i)))
                }));
                assert_eq!(
                    ran.is_err(),
                    !matches!(failure, Failure::After),
                    "{way:?}/{i}/{failure:?}"
                );
                if let Ok(result) = ran {
                    assert!(result.is_err());
                }
                assert_eq!(fs.calls.borrow().len(), i);
                fs.stop.set(None);
                fs.fail_after.set(None);
                drop(active);
                if let Failure::Power(power) = failure {
                    fs.power(power);
                }
                let mut active = Bound::start(&fs, &mut writer, |_| {}).unwrap();
                recover(&active, &mut writer).unwrap();
                let p = Path::new(P);
                let mut count =
                    usize::from(stat(&fs, p).unwrap().is_some() && text(&fs, p) == EDIT);
                for item in old(&active, &writer) {
                    if matches!(
                        item.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
                        Inspection::Changed(_)
                    ) {
                        assert_eq!(text(&fs, &item.path()), EDIT);
                        assert_eq!(item.row.history.visits[0].version.heads, heads(1));
                        count += 1;
                    }
                }
                assert_eq!(count, 1, "{way:?} / call {i} / {failure:?}");
                let id = jobs::detach(&mut writer).unwrap();
                jobs::forget(&mut writer, &[], id, true, false).unwrap();
            }
        }
    }
}

#[test]
fn every_directory_acknowledgement_precedes_its_dependent_step() {
    let (_dir, mut writer, _) = fixture();
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let fs = files();
        let mut active = initial(&fs, &mut writer, way);
        try_once(
            &mut active,
            &mut Scheduled {
                engine: &mut writer,
                fs: &fs,
            },
            None,
        )
        .unwrap();
        let trace = fs.calls.take();
        let actions: Vec<_> = trace
            .iter()
            .filter(|(op, _)| {
                matches!(
                    *op,
                    "tx" | "sync file" | "sync dir" | "create" | "rename" | "exchange" | "remove"
                )
            })
            .map(|(op, p)| {
                let path = if matches!(
                    *op,
                    "create" | "sync file" | "remove" | "rename" | "exchange"
                ) {
                    p.parent().unwrap()
                } else {
                    p
                };
                (*op, path.to_str().unwrap())
            })
            .collect();
        let mut want = vec![
            ("create", NEW),
            ("sync file", NEW),
            ("sync dir", NEW),
            ("tx", ""),
            ("rename", OLD),
            ("sync dir", NEW),
            ("sync dir", OLD),
        ];
        match way {
            Strategy::Exchange => want.push(("exchange", "")),
            _ => want.extend([
                ("rename", OLD),
                ("sync dir", OLD),
                ("sync dir", ""),
                ("rename", ""),
            ]),
        }
        want.extend([
            ("sync dir", OLD),
            ("sync dir", ""),
            ("tx", ""),
            ("remove", OLD),
            ("sync dir", OLD),
            ("tx", ""),
        ]);
        assert_eq!(actions, want, "{way:?}");
        jobs::detach(&mut writer).unwrap();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_negative_process_list_cannot_authorize_unlinking_an_open_file() {
    use crate::folder::files::Hold;
    for how in [Hold::Descriptor, Hold::Mapping] {
        let (_store, mut writer, _) = fixture();
        let fs = files();
        let mut active = initial(&fs, &mut writer, Strategy::Exchange);
        let mut row = active.row.clone();
        row.can_ask = true;
        active.set(&mut writer, row).unwrap();
        // Another descriptor can close while libproc is walking
        // the list. Reproduce the observed false negative.
        fs.opened.set(Some(false));
        let handle = fs.hold(Path::new(P), how).unwrap();
        stage(&mut active, &mut writer)
            .publish(&mut writer, || Some(NOW))
            .unwrap();
        let file = old(&active, &writer).pop().unwrap();
        let seen = file.retire(&mut active, &mut writer, Some(LATER));
        assert!(
            matches!(seen, Ok(Inspection::Waiting { .. })),
            "{how:?} {seen:?}"
        );
        assert_eq!(text(&fs, &file.path()), BEFORE);
        assert_eq!(old(&active, &writer).len(), 1);
        drop(handle);
        assert!(matches!(
            file.retire(&mut active, &mut writer, Some(LATER)).unwrap(),
            Inspection::Retire(_)
        ));
        assert!(old(&active, &writer).is_empty());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_busy_file_is_not_removed_on_hfs_plus() {
    use crate::folder::files::Hold;
    crate::folder::trials::tests::image::image("HFS+", |disk| {
        let path = private(OLD, [3; 16]);
        disk.mkdir(Path::new(".deve"), 0o700).unwrap();
        disk.mkdir(Path::new(OLD), 0o700).unwrap();
        disk.create(&path, b"held", 0o600, None).unwrap();
        for how in [Hold::Descriptor, Hold::Mapping] {
            let held = disk.hold(&path, how).unwrap();
            let result = disk.remove_idle(&path);
            assert_eq!(
                result.unwrap_err().raw_os_error(),
                Some(libc::EBUSY),
                "{how:?}"
            );
            assert_eq!(text(disk, &path), "held");
            drop(held);
        }
        disk.remove_idle(&path).unwrap();
    });
}

#[test]
fn restart_must_not_certify_young_attributes_even_if_the_open_publish_landed() {
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let (_store, mut writer, _) = fixture();
        let fs = files();
        let mut active = initial(&fs, &mut writer, way);
        opened(&mut active, &mut writer)
            .install(&fs, way, Some(NOW))
            .unwrap();
        drop(active);
        let active = Bound::start(&fs, &mut writer, |_| {}).unwrap();
        recover(&active, &mut writer).unwrap();
        let doc = snapshot(&active, &writer).record.unwrap().doc.unwrap();
        assert_eq!(doc.observed, Fingerprint::of(AFTER.as_bytes()));
        assert!(doc.read.is_none(), "{way:?}");
    }
}

#[test]
fn neither_file_time_can_be_a_nanosecond_too_young_to_reuse() {
    let fs = files();
    let mut file = fs.create(Path::new(P), b"unchanged", 0o600, None).unwrap();
    let boundary = Time {
        seconds: 10,
        nanos: 123_000_000,
    };
    file.mtime = boundary;
    file.ctime = boundary;
    let now = Some(12_123);
    assert_eq!(reusable(file, now), Some(attributes(file)));
    assert!(reusable(file, None).is_none());
    assert!(reusable(file, Some(12_122)).is_none());
    for changed in [true, false] {
        let mut fresh = file;
        let time = if changed {
            &mut fresh.ctime
        } else {
            &mut fresh.mtime
        };
        time.nanos += 1;
        assert!(reusable(fresh, now).is_none(), "ctime={changed}");
        assert_eq!(reusable(fresh, Some(12_124)), Some(attributes(fresh)));
    }
}

#[test]
fn tidy_preserves_unknown_directories_including_reserved_looking_names() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let active = attach(&fs, &mut writer, Strategy::Exchange);
    let root = fs.location().unwrap().join(NEW);
    let mixed = format!("trial-{}", hex(&[3; 16]));
    let stage = hex(&[4; 16]);
    let spelling = format!("spell-{}", hex(&[5; 16]));
    for name in ["extra", mixed.as_str(), &stage, &spelling] {
        let dir = root.join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("one"), b"A").unwrap();
        std::fs::create_dir(dir.join("nested")).unwrap();
        std::fs::write(dir.join("nested/save"), b"only copy").unwrap();
    }
    let stale = private(NEW, [6; 16]);
    fs.create(&stale, b"unfinished", 0o600, None).unwrap();
    tidy(&active, &writer).unwrap();
    for name in ["extra", &mixed, &stage, &spelling] {
        let dir = root.join(name);
        assert_eq!(std::fs::read(dir.join("one")).unwrap(), b"A");
        assert_eq!(
            std::fs::read(dir.join("nested/save")).unwrap(),
            b"only copy"
        );
    }
    assert!(stat(&fs, &stale).unwrap().is_none());
}

#[test]
fn tidy_does_not_take_an_unrecognised_file_or_a_name_of_an_open_write() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::TwoRenames);
    let staged = opened(&mut active, &mut writer);
    let Some(Publish::Write { stage, .. }) = staged.snapshot.open else {
        panic!()
    };
    let root = fs.location().unwrap().join(NEW);
    let foreign = root.join("other.txt");
    let extra = root.join(hex(&[0xaa; 16]).to_ascii_uppercase());
    std::fs::write(&foreign, b"only copy").unwrap();
    std::fs::write(&extra, b"lower case only").unwrap();
    let run = root.join(format!("run-{}", hex(&[18; 16])));
    std::fs::write(&run, &hex(&[18; 16])[..10]).unwrap();
    let foreign_run = root.join(format!("run-{}", hex(&[21; 16])));
    std::fs::write(&foreign_run, b"not a run").unwrap();
    tidy(&active, &writer).unwrap();
    assert_eq!(std::fs::read(&foreign_run).unwrap(), b"not a run");
    assert_eq!(text(&fs, &private(NEW, stage)), AFTER);
    assert_eq!(std::fs::read(&foreign).unwrap(), b"only copy");
    assert_eq!(std::fs::read(&extra).unwrap(), b"lower case only");
    assert!(!run.try_exists().unwrap());
}

#[test]
fn tidy_leaves_links_and_unexpected_trial_bytes_untouched() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let active = attach(&fs, &mut writer, Strategy::Exchange);
    let root = fs.location().unwrap().join(NEW);
    let other = fs.location().unwrap().join("other");
    std::fs::write(&other, b"text").unwrap();
    let alias = root.join(hex(&[11; 16]));
    let hard = root.join(hex(&[12; 16]));
    std::os::unix::fs::symlink(&other, &alias).unwrap();
    std::fs::hard_link(&other, &hard).unwrap();
    let dir = root.join(format!("trial-{}", hex(&[14; 16])));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("one"), b"not trial data").unwrap();
    tidy(&active, &writer).unwrap();
    assert_eq!(std::fs::read_link(alias).unwrap(), other);
    assert_eq!(std::fs::read(hard).unwrap(), b"text");
    assert_eq!(std::fs::read(dir.join("one")).unwrap(), b"not trial data");
}

#[test]
fn tidy_leaves_foreign_content_alone_even_in_probe_directories() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let active = attach(&fs, &mut writer, Strategy::Exchange);
    let root = fs.location().unwrap().join(NEW);
    let spelling = root.join(format!("spell-{}", hex(&[22; 16])));
    let trial = root.join(format!("trial-{}", hex(&[23; 16])));
    let filling = root.join(format!("trial-{}", hex(&[24; 16])));
    for d in [&spelling, &trial, &filling] {
        std::fs::create_dir(d).unwrap();
    }
    std::fs::write(spelling.join("目.md"), b"save").unwrap();
    std::fs::write(trial.join("two"), b"X").unwrap();
    std::fs::write(filling.join("moved"), b"B").unwrap();
    let late = filling.join("late");
    fs.at_transfer.replace(Some(Box::new(move || {
        if !late.try_exists().unwrap() {
            std::fs::write(&late, b"mine").unwrap();
        }
    })));
    tidy(&active, &writer).unwrap();
    fs.at_transfer.take();
    assert_eq!(std::fs::read(spelling.join("目.md")).unwrap(), b"save");
    assert_eq!(std::fs::read(trial.join("two")).unwrap(), b"X");
    assert_eq!(std::fs::read(filling.join("late")).unwrap(), b"mine");
    assert!(!filling.join("moved").try_exists().unwrap());
}
