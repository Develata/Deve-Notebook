//! Drive the real socket client and editor. No translation in this fixture.
mod crash;
mod editing;
mod window;

use super::*;
use crate::common::{
    doomed::{self, Barrier, Doomed},
    faults::{self, Cut, damage_delivery, faulted, observe, peer, prepare, stopped_by},
    streams::Scene,
};
use deve_editor::{Access, Reason};
use std::{cell::Cell, sync::mpsc, time::Duration};
use tokio::{sync::oneshot, time};
pub(super) use window::*;

pub(super) async fn kill_at(child: Doomed, barrier: Barrier) {
    let said = tokio::task::spawn_blocking(move || child.said())
        .await
        .unwrap();
    let word = match barrier {
        Barrier::BeforeCommit => "commit before BeforeCommit",
        Barrier::AfterCommit => "commit after Published",
        _ => unreachable!(),
    };
    assert_eq!(said, word);
}

#[test]
fn client_host_restart() {
    run(async {
        for at in [Barrier::BeforeCommit, Barrier::AfterCommit] {
            let f = Fixture::initialized();
            let doc = OpId(prepare(&f).await.doc.0);
            let before = faults::op_count(&f);
            let host = Doomed::start(&f, at);
            let app = Shell::new(&f);
            let mut w = app.open(doc, 64, true).await;
            doomed::arm(&f);
            w.type_step("竹");
            kill_at(host, at).await;
            w.paused().await;
            assert_eq!(w.view(), "base竹");
            let host = f.start();
            let mut reader = peer(&host).await;
            let prior = document(&mut reader, At::Tip, doc).await;
            assert_eq!(
                prior.0,
                if at == Barrier::BeforeCommit {
                    "base"
                } else {
                    "base竹"
                }
            );
            app.allow(1);
            w.settled("base竹").await;
            assert_eq!(app.attempts(), 2);
            assert!(w.editor.drafts().is_empty());
            let saved = document(&mut reader, At::Tip, doc).await;
            assert_eq!(saved.0, w.view());
            assert_eq!(saved.1.len(), 2);
            w.close().await;
            app.stop().await;
            drop(reader);
            drop(host);
            assert_eq!(faults::op_count(&f), before + 1);
            let host = f.start();
            assert_eq!(document(&mut peer(&host).await, At::Tip, doc).await, saved);
        }
    });
}

#[test]
fn client_slow_answer() {
    run(async {
        let f = Fixture::initialized();
        let doc = OpId(prepare(&f).await.doc.0);
        let (reached, held) = oneshot::channel();
        let (release, wait) = mpsc::channel();
        let host = faulted(&f, move |run| {
            let reached = Cell::new(Some(reached));
            observe(
                Cut::BeforeCommit,
                move || {
                    reached.take().unwrap().send(()).unwrap();
                    wait.recv_timeout(common::WAIT).unwrap();
                },
                run,
            );
        });
        let app = Shell::new(&f);
        let mut w = app.open(doc, 64, true).await;
        let mut side = app.open(doc, 64, true).await;
        w.type_step("!");
        held.await.unwrap();
        time::pause();
        time::advance(Duration::from_secs(11)).await;
        time::resume();
        for window in [&mut w, &mut side] {
            window.paused().await;
            assert_eq!(window.editor.access(), &Access::Paused("SlowAnswer".into()));
        }
        assert_eq!(w.view(), "base!");
        assert_eq!(side.view(), "base");
        assert_eq!(app.attempts(), 1);
        release.send(()).unwrap();
        w.settled("base!").await;
        side.settled("base!").await;
        assert_eq!(
            document(&mut peer(&host).await, At::Tip, doc).await.0,
            w.view()
        );
        assert_eq!(app.attempts(), 1);
        w.close().await;
        side.close().await;
        app.stop().await;
    });
}

#[test]
fn client_changed_key() {
    use common::relay::{Fate, behind, method};
    use deve_editor::{Pos, Selection};
    use std::sync::atomic::{AtomicUsize, Ordering};
    run(async {
        let mut f = Fixture::initialized();
        let commands = AtomicUsize::new(0);
        let (front, traffic) = behind(&mut f, move |text| {
            if method(text) == "doc.edit" && commands.fetch_add(1, Ordering::SeqCst) == 1 {
                return Fate::Lose;
            }
            Fate::Pass
        });
        let host = f.start();
        let mut reader = peer(&host).await;
        let doc = make_doc(&f, &mut reader, "base").await;
        let (_, new_key) = common::recovery::other_key(&f);
        assert_ne!(new_key, f.key());
        let allow = grant_op(f.repo, new_key, 41, [f.genesis()].into());
        committed(
            reader
                .call(&Call::EntrySubmit(f.entry(41, &signed(&allow))))
                .await
                .unwrap(),
        );
        let app = Shell::new(&front);
        let mut old = app.open(doc, 64, true).await;
        let mut live = app.open(doc, 64, true).await;

        // Close before taking the first answer. The first ID has a
        // receipt under the old key, the second was never sent.
        old.type_step("old");
        old.type_step("queued");
        live.settled("baseold").await;
        assert_eq!(old.editor.backup().len(), 2);
        old.close().await;
        live.editor.select(0, Selection::caret(Pos(7)));
        live.type_step("live");
        live.paused().await;
        assert_eq!(live.view(), "baseoldlive");
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "baseoldlive");
        drop(reader);
        drop(host);

        let host = f.start_with(|config, _| config.device_dir = f.base.path().join("other"));
        let (mut reader, hello) = host.client().await;
        assert_eq!(hello.host_key, new_key);
        assert_eq!(hello.author, Some(AUTHOR));
        app.allow(1);
        live.settled("baseoldlive").await;
        let [draft] = live.editor.drafts() else {
            panic!("missing uncertain edit")
        };
        assert_eq!(draft.reason(), &Reason::Unknown("HostKeyChanged".into()));
        assert_eq!(draft.perhaps().unwrap().words()[0].come, "live");
        let again = app.open(doc, 64, true).await;
        let earlier = again.editor.earlier();
        assert_eq!(
            earlier
                .iter()
                .map(|k| (&*k.words[0].come, k.perhaps))
                .collect::<Vec<_>>(),
            [("old", true), ("queued", true)]
        );
        assert_eq!(again.view(), live.view());
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, live.view());
        again.close().await;
        live.close().await;
        app.stop().await;
        let calls = traffic.methods();
        let writes: Vec<_> = calls
            .iter()
            .map(String::as_str)
            .filter(|m| matches!(*m, "hello" | "doc.edit" | "request.status"))
            .collect();
        assert_eq!(writes, ["hello", "doc.edit", "doc.edit", "hello"]);
    });
}

#[test]
fn client_connection_limit() {
    run(async {
        let f = Fixture::initialized();
        let doc = OpId(prepare(&f).await.doc.0);
        let host = f.start();
        let app = Shell::new(&f);
        let mut w = app.open(doc, 64, true).await;
        drop(host);
        w.paused().await;
        let host = f.start();
        assert_eq!(host.limits.connections, 12);
        let mut slots = Vec::new();
        for _ in 0..host.limits.connections {
            slots.push(peer(&host).await);
        }
        app.allow(1);
        w.until(|e| e.access() == &Access::Paused("Busy".into()))
            .await;
        w.type_step(" kept");
        assert_eq!(w.view(), "base kept");
        let mut reader = slots.pop().unwrap();
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "base");
        drop(slots.pop());
        app.allow(3);
        w.settled("base kept").await;
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, w.view());
        assert!(w.editor.drafts().is_empty());
        assert!(app.attempts() >= 3);
        w.close().await;
        app.stop().await;
    });
}

#[test]
fn client_damaged_store() {
    run(async {
        let f = Fixture::initialized();
        let at = prepare(&f).await;
        let doc = OpId(at.doc.0);
        let host = f.start();
        let app = Shell::new(&f);
        let mut w = app.open(doc, 64, true).await;
        drop(host);
        w.paused().await;
        w.type_step("ab");
        w.type_step("字");
        assert_eq!(w.view(), "baseab字");

        // A delivery row below the tip is read only on resume. Each
        // start succeeds, but both independent hosts die at the same row.
        let host = f.start();
        let mut scene = Scene {
            f: &f,
            peer: peer(&host).await,
            n: 300,
            doc: at.doc,
            head: at.head,
        };
        let damaged = scene.prepend("x ").await;
        scene.prepend("y ").await;
        drop(scene);
        drop(host);
        damage_delivery(&f, damaged);

        let corrupt = || "StoreCorrupt".into();
        let host = f.start();
        app.allow(1);
        w.until(|e| e.access() == &Access::Paused(corrupt()) || app.attempts() >= 3)
            .await;
        assert!(matches!(
            stopped_by(host),
            deve_ledger::store::StoreError::StoreCorrupt(_)
        ));
        assert_eq!(w.editor.closed(), None);
        assert_eq!(w.view(), "baseab字");
        let host = f.start();
        app.allow(1);
        w.until(|e| e.closed().is_some()).await;
        assert!(matches!(
            stopped_by(host),
            deve_ledger::store::StoreError::StoreCorrupt(_)
        ));
        assert_eq!(w.editor.closed(), Some(&Reason::Closed(corrupt())));
        assert!(w.port.next().await.is_none());
        let [draft] = w.editor.drafts() else {
            panic!("one draft")
        };
        assert_eq!(draft.reason(), &Reason::Closed(corrupt()));
        // A successful subscribe can make the first edit eligible before
        // the damaged delta arrives. It may already be in the uncertain half.
        let text: String = draft
            .perhaps()
            .into_iter()
            .chain(draft.rest())
            .flat_map(|p| p.words())
            .map(|s| s.come.as_str())
            .collect();
        assert_eq!(text, "ab字");
        w.close().await;
        let saved = app.files.saved(f.repo, address(doc)).unwrap();
        assert!(saved.unreadable.is_empty());
        let text: String = saved
            .texts
            .iter()
            .map(|k| k.words[0].come.as_str())
            .collect();
        assert_eq!(text, "ab字");
        assert_eq!(app.attempts(), 3);
        app.stop().await;
    });
}
