use super::*;

// After a kill between Swap and Close, a second failure can strike any
// step of settle or end_open. Try once with no acknowledgement and once
// with an error after the effect. Only the final tx can forget the open.
#[test]
fn restart_is_retryable_at_every_barrier_including_close() {
    let (_dir, mut writer, _) = fixture();
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        let fs = files();
        let mut active = initial(&fs, &mut writer, way);
        let work = opened(&mut active, &mut writer);
        write_public(&fs, Path::new(P), b"my original");
        work.install(&fs, way, Some(NOW)).unwrap();
        let before = snapshot(&active, &writer);
        assert!(before.open.is_some());
        let mut finished = false;
        for i in 1..=48 {
            fs.calls.borrow_mut().clear();
            fs.fail.set(Some(i));
            {
                let mut scheduled = Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                };
                assert!(recover(&active, &mut scheduled).is_err(), "{way:?}/{i}");
            }
            let trace = fs.calls.take();
            assert_eq!(trace.len(), i);
            assert_eq!(snapshot(&active, &writer).open, before.open);
            assert_eq!(snapshot(&active, &writer).record, before.record);
            assert!(old(&active, &writer).is_empty());
            fs.fail.set(None);
            fs.fail_after.set(Some(i));
            {
                let mut scheduled = Scheduled {
                    engine: &mut writer,
                    fs: &fs,
                };
                assert!(recover(&active, &mut scheduled).is_err(), "{way:?}/{i}");
            }
            assert_eq!(fs.calls.take(), trace);
            fs.fail_after.set(None);
            if trace.last().unwrap().0 == "tx" {
                assert_eq!(
                    &trace[..3],
                    &[
                        ("sync dir", PathBuf::from(NEW)),
                        ("sync dir", PathBuf::from(OLD)),
                        ("sync dir", PathBuf::new())
                    ]
                );
                assert!(
                    trace
                        .iter()
                        .any(|(op, path)| *op == "sync file" && path == Path::new(P))
                );
                assert!(snapshot(&active, &writer).open.is_none());
                finished = true;
                break;
            }
            assert_eq!(snapshot(&active, &writer).open, before.open);
        }
        assert!(finished);
        drop(active);
        let mut active = Bound::start(&fs, &mut writer, |_| {}).unwrap();
        recover(&active, &mut writer).unwrap();
        assert_eq!(text(&fs, Path::new(P)), AFTER);
        let files = old(&active, &writer);
        assert_eq!(files.len(), 1);
        let displaced = &files[0];
        assert!(matches!(
            displaced
                .retire(&mut active, &mut writer, Some(LATER))
                .unwrap(),
            Inspection::Changed(_)
        ));
        assert_eq!(text(&fs, &displaced.path()), "my original");
        assert_eq!(displaced.row.history.visits[0].version.heads, heads(1));
        assert_eq!(displaced.row.also, Some(Fingerprint::of(AFTER.as_bytes())));
        assert_eq!(
            snapshot(&active, &writer)
                .record
                .unwrap()
                .doc
                .unwrap()
                .history
                .visits
                .len(),
            2
        );
        jobs::detach(&mut writer).unwrap();
    }
}

// A second directory can arrive before the host was able to reverse
// the first swap. Neither directory belongs to the host. Trading them
// again on every retry would keep hiding a different tree in old/.
#[test]
fn recovery_never_exchanges_two_unrelated_directories() {
    let (_dir, mut writer, _) = fixture();
    let fs = files();
    let mut active = initial(&fs, &mut writer, Strategy::Exchange);
    let work = opened(&mut active, &mut writer);
    let Some(Publish::Write { stage, .. }) = work.snapshot.open else {
        panic!()
    };
    fs.rename(&private(NEW, stage), &private(OLD, stage), Move::Exclusive)
        .unwrap();
    let displaced = private(OLD, stage);
    let root = fs.location().unwrap();
    let p = Path::new(P);
    std::fs::rename(root.join(p), root.join("backup")).unwrap();
    fs.mkdir(p, 0o700).unwrap();
    std::fs::write(root.join(p).join("first"), b"first directory").unwrap();
    fs.rename(&displaced, p, Move::Exchange).unwrap();
    std::fs::rename(root.join(p), root.join("published")).unwrap();
    fs.mkdir(p, 0o700).unwrap();
    std::fs::write(root.join(p).join("second"), b"second directory").unwrap();
    for _ in 0..2 {
        assert!(matches!(
            recover(&active, &mut writer),
            Err(Error::Code(Code::PathBlocked))
        ));
        assert!(snapshot(&active, &writer).open.is_some());
        assert_eq!(text(&fs, &p.join("second")), "second directory");
        assert_eq!(text(&fs, &displaced.join("first")), "first directory");
    }
    std::fs::rename(root.join(p), root.join("elsewhere")).unwrap();
    recover(&active, &mut writer).unwrap();
    assert!(snapshot(&active, &writer).open.is_none());
    assert_eq!(text(&fs, &p.join("first")), "first directory");
    assert_eq!(text(&fs, Path::new("elsewhere/second")), "second directory");
    assert_eq!(text(&fs, Path::new("backup")), BEFORE);
    assert_eq!(text(&fs, Path::new("published")), AFTER);
}
