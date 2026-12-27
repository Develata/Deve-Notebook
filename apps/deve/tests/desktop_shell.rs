//! Headless single-window contract on the real local transport.
#![cfg(all(unix, feature = "testkit"))]
#[allow(dead_code)]
mod common;
#[path = "common/desktop.rs"]
mod desktop;

use common::{
    Fixture,
    host::{hello, run},
    reads::{Peer, make, node, splice},
};
use deve_client::{Address, Attempt, ConnectError, Files, client};
use deve_model::{BranchId, NodeId, NodeKind, OpId, wire::Reply};
use deve_protocol::{client::Response, limits::HostLimits};
use deve_shell::{Effect, Event, Role, Shell};
use std::{
    future::poll_fn,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
};
use tokio::{net::UnixStream, task::JoinHandle};

fn at(doc: OpId) -> Address {
    Address {
        branch: BranchId::MAIN,
        doc: node(doc),
    }
}

fn window(f: &Fixture, doc: OpId) -> (Shell, JoinHandle<()>) {
    let path = f.socket();
    let files = Files::open(f.base.path().join("client")).unwrap();
    let (app, driver) = client(f.repo, f.instance(), files).unwrap();
    let shell = Shell::new(app, at(doc), vec![]).unwrap();
    let task = tokio::spawn(driver.run(move |repo, store| {
        let path = path.clone();
        async move {
            let result = match UnixStream::connect(path).await {
                Ok(io) => {
                    let mut p = Peer::connect(io, &HostLimits::default(), repo, store)
                        .await
                        .unwrap();
                    assert!(matches!(
                        p.call(&hello()).await.unwrap(),
                        Response::Result(Reply::Hello(_))
                    ));
                    Ok(p)
                }
                Err(_) => Err(ConnectError::Later("Offline".into())),
            };
            Attempt {
                result,
                damaged: false,
            }
        }
    }));
    (shell, task)
}

fn read(s: &mut Shell) -> (String, String) {
    let mut text = Vec::new();
    let mut status = String::new();
    for (_, n) in s.accessibility().nodes {
        match n.role() {
            Role::TextRun => text.push(n.value().unwrap().to_owned()),
            Role::Status => status = n.label().unwrap().to_owned(),
            _ => {}
        }
    }
    (text.join("\n"), status)
}

async fn until(s: &mut Shell, done: impl Fn(&str, &str) -> bool) {
    let mut calls = 0;
    poll_fn(|cx| {
        calls += 1;
        assert!(calls <= 512);
        s.poll(0, cx);
        let (text, msg) = read(s);
        if done(&text, &msg) {
            return Poll::Ready(());
        }
        if s.next_wake() == Some(0) {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}

async fn close(s: &mut Shell, task: JoinHandle<()>) {
    s.handle(20_000, Event::Close);
    let effect = poll_fn(|cx| s.poll(20_000, cx).map_or(Poll::Pending, Poll::Ready)).await;
    assert_eq!(effect, Effect::Quit);
    task.await.unwrap();
}

async fn make_doc(f: &Fixture, p: &mut Peer, text: &'static str) -> (OpId, OpId) {
    let doc = make(f, p, 1, NodeKind::Doc, NodeId::ROOT, "page.md", &[]).await;
    let last = if text.is_empty() {
        doc
    } else {
        splice(f, p, 2, node(doc), doc, (0, 0), text).await
    };
    (doc, last)
}

#[test]
fn live_changes_reconnect_read_only_and_idle() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut author, "first\nsecond").await;
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |text, _| !text.is_empty()).await;
        assert_eq!(read(&mut shell).0, "first\nsecond");
        splice(&f, &mut author, 3, node(doc), last, (12, 0), "!").await;
        until(&mut shell, |text, _| text.ends_with('!')).await;
        assert_eq!(read(&mut shell).0, "first\nsecond!");
        drop(author);
        drop(host);
        until(&mut shell, |_, status| status.contains("Offline")).await;
        assert_eq!(read(&mut shell).0, "first\nsecond!");
        let restarted = f.start();
        until(&mut shell, |_, status| status == "Read only").await;
        let mut cx = Context::from_waker(Waker::noop());
        shell.handle(0, Event::Resize(640., 400., 1.));
        assert_eq!(shell.next_wake(), Some(10_000));
        shell.poll(10_000, &mut cx);
        display(&mut shell);
        shell.poll(11_000, &mut cx);
        assert_eq!(shell.next_wake(), None);
        assert!(!shell.marked());
        close(&mut shell, task).await;
        drop(shell);
        drop(restarted);
        let other = f.base.path().join("other");
        deve_app::device::DeviceKey::open_or_create(&other).unwrap();
        let _host = f.start_with(|config, _| config.device_dir = other);
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |text, msg| {
            !text.is_empty() && msg.contains("AuthorNotBound")
        })
        .await;
        assert_eq!(read(&mut shell).0, "first\nsecond!");
        close(&mut shell, task).await;
    });
}

#[test]
fn a_remote_edit_does_not_reset_a_scrolled_view() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let text = TEXT.get_or_init(|| (0..80).map(|i| format!("line {i:02}\n\n")).collect());
        let (doc, last) = make_doc(&f, &mut author, text).await;
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |_, msg| msg == "Read only").await;
        shell.handle(0, Event::Scroll(0., 680.));
        let visible = read(&mut shell).0;
        let mut lines = visible.lines();
        let top = lines.next().unwrap();
        assert_ne!(top, "line 00");
        let next = lines.find(|line| !line.is_empty()).unwrap();
        assert!(!top.is_empty());
        let pos = text.find(next).unwrap() as u32;
        splice(&f, &mut author, 3, node(doc), last, (pos, 0), "updated ").await;
        until(&mut shell, |text, _| text.contains("updated")).await;
        assert_eq!(read(&mut shell).0.lines().next(), Some(top));
        close(&mut shell, task).await;
    });
}

fn long_text() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| "line of text here!\n\n".repeat(5000))
}

#[test]
fn resize_scroll_and_finish_layout() {
    common::host::run_within(std::time::Duration::from_secs(180), async {
        for text in ["", long_text()] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut author, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut author, text).await;
            let (mut shell, task) = window(&f, doc);
            until(&mut shell, |_, msg| msg == "Read only").await;
            let mut cx = Context::from_waker(Waker::noop());
            for _ in 0..256 {
                if shell.next_wake() != Some(0) {
                    break;
                }
                shell.poll(0, &mut cx);
            }
            assert_eq!(shell.next_wake(), None);
            shell.handle(0, Event::Scroll(0., 1e7));
            let (y, max) = shell.offset().unwrap();
            assert!((y - max).abs() < 1.);
            assert_eq!(y > 0., !text.is_empty());
            for w in (640..=1280).chain((640..1280).rev()) {
                shell.handle(0, Event::Resize(w as f32, 400., 1.));
                let (y, max) = shell.offset().unwrap();
                assert!((0.0..=max + 0.1).contains(&y));
            }
            close(&mut shell, task).await;
        }
    });
}

#[test]
fn cancel_before_connect_and_stop_after_one_final() {
    run(async {
        let f = Fixture::initialized();
        let home = f.base.path().join("client");
        let calls = Arc::new(AtomicUsize::new(0));
        for cancel in [true, false] {
            let files = Files::open(&home).unwrap();
            let (client, driver) = client(f.repo, f.instance(), files).unwrap();
            let mut s = Shell::new(client, at(f.genesis()), vec![]).unwrap();
            assert_eq!(read(&mut s).1, "Connecting to Deve…");
            let count = calls.clone();
            let task = tokio::spawn(driver.run(move |_, _| {
                if !cancel {
                    count.fetch_add(1, Ordering::Relaxed);
                }
                async move {
                    Attempt::<UnixStream> {
                        damaged: false,
                        result: Err(ConnectError::Final("StoreCorrupt".into())),
                    }
                }
            }));
            if !cancel {
                until(&mut s, |_, status| status.contains("StoreCorrupt")).await;
                assert_eq!(s.next_wake(), None);
            }
            close(&mut s, task).await;
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        Files::open(home).unwrap();
    });
}

#[test]
fn disk_and_text_waits_cancel_and_backup_survives_a_refused_close() {
    run(async {
        let mut f = Fixture::initialized();
        let (front, _seen) = common::relay::behind(&mut f, |text| {
            if common::relay::method(text) == "hello" {
                common::relay::Fate::Pass
            } else {
                common::relay::Fate::Hold
            }
        });
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (mut shell, task) = window(&front, doc);
        until(&mut shell, |_, msg| msg == "Loading the document…").await;
        close(&mut shell, task).await;
        drop(shell);
        Files::open(front.base.path().join("client")).unwrap();

        let home = f.base.path().join("client");
        desktop::seed(&f, author, &home, at(doc)).await;
        common::mode(&home, 0o500);
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |_, msg| {
            msg == "Reading or saving local backups…"
        })
        .await;
        common::mode(&home, 0o700);
        close(&mut shell, task).await;
        drop(shell);
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |text, _| text == "body").await;
        common::mode(&home, 0o500);
        shell.handle(0, Event::Close);
        let effect = poll_fn(|cx| shell.poll(0, cx).map_or(Poll::Pending, Poll::Ready)).await;
        assert_eq!(effect, Effect::Stay);
        assert!(read(&mut shell).1.contains("close again"));
        common::mode(&home, 0o700);
        close(&mut shell, task).await;
        drop(shell);
        let saved = Files::open(home).unwrap().saved(f.repo, at(doc)).unwrap();
        assert_eq!(saved.texts.len(), 1);
        assert_eq!(saved.texts[0].words[0].come, "previous");
    });
}

fn display(shell: &mut Shell) {
    for p in shell.panels().to_vec() {
        if !p.dirty {
            continue;
        }
        if let Some(r) = p.frame {
            let w = r.width.round() as u32;
            let mut pixels = vec![0; w as usize * r.height.round() as usize * 4];
            shell.draw(p.id, &mut pixels, w).unwrap();
        }
        shell.presented(p.id);
    }
}
#[test]
fn each_mode_finishes_and_the_last_frame_wins() {
    use deve_shell::{Mode::*, PanelId};
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut author, "**body**").await;
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |t, _| !t.is_empty()).await;
        shell.handle(0, Event::Mode(Split));
        let mut pixels = vec![0; 480 * 572 * 4];
        for id in [PanelId::Body, PanelId::Right] {
            shell.draw(id, &mut pixels, 480).unwrap();
        }
        splice(&f, &mut author, 3, node(doc), last, (8, 0), "!").await;
        until(&mut shell, |t, _| t.ends_with('!')).await;
        for id in [PanelId::Body, PanelId::Right] {
            shell.presented(id);
            assert!(shell.panels()[id as usize].dirty);
        }
        assert_eq!(shell.lines().collect::<Vec<_>>(), ["**body**!", "body!"]);
        shell.draw(PanelId::Body, &mut pixels, 480).unwrap();
        for (i, m) in [Preview, Live, Source, Split].into_iter().enumerate() {
            let now = i as u64 * 11000;
            shell.handle(now, Event::Mode(m));
            shell.presented(PanelId::Body);
            assert!(shell.marked());
            shell.poll(now + 10000, &mut Context::from_waker(Waker::noop()));
            display(&mut shell);
            assert!(!shell.marked());
            assert_eq!(shell.next_wake(), None);
        }
        close(&mut shell, task).await;
    });
}
