use super::peer::*;
use crate::paused;
use deve_editor::{Access, EditId, HostEvent, Kept, Request, Swap};
use deve_model::{SignerKey, wire::*};
use std::fs;

fn kept(n: u64, s: &str) -> Kept {
    Kept {
        edit: Some(EditId(n)),
        perhaps: false,
        words: vec![Swap {
            gone: String::new(),
            come: s.into(),
        }],
    }
}

#[test]
fn shutdown_before_the_backup_timer_survives_restart_or_reports_failure() {
    run(async {
        for failures in 0..=2 {
            let mut test = Test::new();
            let mut d = test.client.open(DOC, true).unwrap();
            let mut p = test.connect().await;
            p.snapshot().await;
            let mut editor = deve_editor::Editor::open(d.start().await.unwrap(), 0).unwrap();
            p.applied().await;
            editor.insert(0, "last").unwrap();
            assert!(editor.requests().is_empty());
            test.client.shutdown();
            let closed = d.next().await.unwrap();
            assert!(
                matches!(&closed, HostEvent::Closed { code } if code.as_str()=="ClientShutdown")
            );
            editor.take(0, closed);
            let path = test.home.path().join("client");
            let held = test.home.path().join("held");
            if failures > 0 {
                fs::rename(&path, &held).unwrap();
            }
            for request in editor.requests() {
                d.send(request).unwrap();
            }
            for _ in 0..failures {
                assert!(matches!(
                    d.close(editor.backup()).await,
                    Err(deve_client::ClientError::Files(_))
                ));
            }
            if failures == 2 {
                assert_eq!(editor.backup()[0].words[0].come, "last");
                drop(d);
                test.finish().await;
                continue;
            }
            if failures == 1 {
                fs::rename(&held, &path).unwrap();
            }
            d.close(editor.backup()).await.unwrap();
            drop(d);
            let mut test = test.restart().await;
            let mut d = test.client.open(DOC, true).unwrap();
            let mut p = test.connect().await;
            p.snapshot().await;
            let earlier = d.start().await.unwrap().earlier;
            assert_eq!(earlier.len(), 1);
            assert_eq!(earlier[0].words[0].come, "last");
            p.applied().await;
            d.close(earlier).await.unwrap();
            test.finish().await;
        }
    });
}

#[test]
fn a_failed_backup_fences_its_submit_and_a_newer_one_can_release_it() {
    run(async {
        let mut test = Test::new();
        let mut d = test.client.open(DOC, true).unwrap();
        let mut p = test.connect().await;
        p.snapshot().await;
        d.start().await.unwrap();
        p.applied().await;
        let path = test.home.path().join("client");
        let held = test.home.path().join("held");
        fs::rename(&path, &held).unwrap();
        let mut texts = vec![kept(1, "x")];
        d.send(Request::Backup(texts.clone())).unwrap();
        submit(&mut d, 1, "x");
        assert!(
            matches!(d.next().await,Some(HostEvent::Access(Access::Paused(c))) if c.as_str()=="ClientIo")
        );
        advance(0).await;
        assert!(p.jobs.is_empty());
        fs::rename(&held, &path).unwrap();
        texts.push(kept(2, "y"));
        d.send(Request::Backup(texts.clone())).unwrap();
        let (_held, q) = p.command().await;
        assert_ne!(q.digest, [0; 32]);
        assert_eq!(test.files.saved(REPO, DOC).unwrap().texts.len(), 2);
        d.close(texts).await.unwrap();
        let offline = test.files.saved(REPO, DOC).unwrap().texts;
        assert!(offline.iter().all(|t| t.perhaps && t.edit.is_none()));
        assert_eq!(offline[0].words[0].come, "x");
        test.finish().await;
    });
}

#[test]
fn an_unwritable_rejection_keeps_the_request_open() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut a) = test.started().await;
        submit(&mut d, 1, "x");
        let (t, q) = a.command().await;
        a.answer(t, Err(&Error::RequestConflict(Empty {})));
        advance(0).await;
        paused(&mut d, "RequestConflict");
        let path = test.home.path().join("client");
        let held = test.home.path().join("held");
        fs::rename(&path, &held).unwrap();
        a.task.abort();
        advance(0).await;
        advance(100).await;
        let mut b = test.host(SignerKey([18; 32]), Some(AUTHOR), false).await;
        for turn in 0..4 {
            match d.next().await {
                Some(HostEvent::Access(Access::Paused(c))) if c.as_str() == "ClientIo" => break,
                Some(HostEvent::Access(_)) if turn < 3 => {}
                e => panic!("expected a disk pause before the terminal event, got {e:?}"),
            }
        }
        assert!(b.jobs.is_empty());
        fs::rename(&held, &path).unwrap();
        advance(100).await;
        b.resume().await;
        for turn in 0..4 {
            match d.next().await {
                Some(HostEvent::Access(_)) if turn < 3 => {}
                Some(HostEvent::Unknown {
                    edit: EditId(1), ..
                }) => break,
                e => panic!("expected Unknown {e:?}"),
            }
        }
        let records = test.files.rejected().unwrap();
        assert_eq!(records.len(), 1);
        let file = fs::read(records[0].path()).unwrap();
        assert!(file.windows(32).any(|x| x == q.digest));
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn the_last_untimed_backup_is_recovered_once_per_file_before_open() {
    run(async {
        let mut test = Test::new();
        let mut a = test.client.open(DOC, true).unwrap();
        let mut p = test.connect().await;
        p.snapshot().await;
        a.start().await.unwrap();
        p.applied().await;
        let mut b = test.client.open(DOC, true).unwrap();
        p.snapshot().await;
        b.start().await.unwrap();
        p.applied().await;
        a.close(vec![kept(1, "a"), kept(2, "b")]).await.unwrap();
        b.close(vec![kept(1, "c"), kept(2, "d")]).await.unwrap();
        advance(0).await;
        assert_eq!(test.files.saved(REPO, DOC).unwrap().texts.len(), 4);
        let mut d = test.client.open(DOC, true).unwrap();
        let mut q = test.connect().await;
        let mut ids = std::collections::BTreeSet::new();
        for _ in 0..4 {
            let Job::Status(t, req) = q.next().await else {
                panic!("missing check of saved edit")
            };
            assert!(ids.insert(req.request_id));
            assert_eq!(req.digest, [0; 32]);
            q.answer(
                t,
                Ok(&Reply::RequestStatus(RequestStatusResult {
                    outcome: StatusOutcome::Unknown,
                })),
            );
        }
        q.snapshot().await;
        let start = d.start().await.unwrap();
        q.applied().await;
        let mut seen = Vec::new();
        for k in &start.earlier {
            assert!(k.edit.is_none());
            seen.push((k.words[0].come.as_str(), k.perhaps));
        }
        seen.sort_unstable();
        assert_eq!(seen, [("a", true), ("b", false), ("c", true), ("d", false)]);
        assert_eq!(test.files.saved(REPO, DOC).unwrap().texts.len(), 4);
        d.close(start.earlier).await.unwrap();
        advance(0).await;
        let mut next = test.open();
        let mut last = test.connect().await;
        last.snapshot().await;
        assert_eq!(next.start().await.unwrap().earlier.len(), 4);
        last.applied().await;
        next.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn damage_is_reported_alongside_a_working_stream() {
    run(async {
        let mut test = Test::new();
        let mut d = test.client.open(DOC, true).unwrap();
        let mut p = test.connect().await;
        p.snapshot().await;
        d.start().await.unwrap();
        p.applied().await;
        let mut draft = kept(1, "saved");
        draft.edit = None;
        d.close(vec![draft]).await.unwrap();
        advance(0).await;
        let path = fs::read_dir(test.home.path().join("client"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|s| s == "bak"))
            .unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        let path = path.with_file_name(format!(
            "{}{}.bak",
            &name[..name.len() - 36],
            "0".repeat(32)
        ));
        fs::write(&path, b"new format").unwrap();
        let mut d = test.open();
        let mut b = test.connect().await;
        b.snapshot().await;
        let inherited = d.start().await.unwrap().earlier;
        assert_eq!(inherited.len(), 1);
        assert!(inherited[0].perhaps);
        assert_eq!(inherited[0].words[0].come, "saved");
        b.applied().await;
        assert_eq!(d.unreadable_backups(), std::slice::from_ref(&path));
        assert_eq!(fs::read(&path).unwrap(), b"new format");
        assert_eq!(test.files.saved(REPO, DOC).unwrap().unreadable, [path]);
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}
