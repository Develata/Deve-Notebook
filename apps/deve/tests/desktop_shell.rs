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
use deve_shell::{
    Command::*, Direction::*, Effect, Event, Mode, Motion, PanelId, Role, Shell, Unit,
};
use std::{
    future::poll_fn,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
};
use tokio::{net::UnixStream, task::JoinHandle};

#[cfg(feature = "owner")]
#[test]
fn guest_init_without_a_terminal() {
    use common::{cli::at_terminal, owner::*, writes::*};
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.device = f.base.path().join("new-device");
        let mut cmd = owner(&f, &["init"], &["--passphrase-fd", "100"]);
        at_terminal(&mut cmd, None);
        let mut random = [0u8; 32];
        getrandom::getrandom(&mut random).unwrap();
        let pass = format!(
            "{:032x}{:032x}",
            u128::from_ne_bytes(random[..16].try_into().unwrap()),
            u128::from_ne_bytes(random[16..].try_into().unwrap())
        );
        inherits(&mut cmd, 100, holding(&format!("{pass}\n")));
        let card = with_card(&mut cmd);
        let told = tells(cmd);
        assert_eq!(told.exit, 0);
        let repo = told.last["result"]["repo"].as_str().unwrap();
        f.repo = deve_model::RepoId(std::array::from_fn(|i| {
            u8::from_str_radix(&repo[2 * i..2 * i + 2], 16).unwrap()
        }));
        assert!(!card.recv_timeout(common::WAIT).unwrap().is_empty());
        assert!(root_path(&f).is_file());
        end_host(&f).await;
    });
}

fn at(doc: OpId) -> Address {
    Address {
        branch: BranchId::MAIN,
        doc: node(doc),
    }
}

fn window(f: &Fixture, doc: OpId) -> (Shell, JoinHandle<()>) {
    let (app, task) = connected(f);
    let mut s = Shell::new(app, at(doc), vec![]).unwrap();
    // The original pane fixtures use the full window width.
    s.handle(0, Event::Key(deve_shell::KeyPress::Sidebar));
    (s, task)
}

fn connected(f: &Fixture) -> (deve_client::Client, JoinHandle<()>) {
    connect_at(f, f.base.path().join("client"))
}
fn connect_at(f: &Fixture, home: std::path::PathBuf) -> (deve_client::Client, JoinHandle<()>) {
    let path = f.socket();
    let files = Files::open(home).unwrap();
    let (app, driver) = client(f.repo, f.instance(), files).unwrap();
    let task = tokio::spawn(driver.run(move |repo, store| {
        let path = path.clone();
        async move {
            let result = match UnixStream::connect(path).await {
                Ok(io) => {
                    let mut p = Peer::connect(io, &HostLimits::default(), repo, store.clone())
                        .await
                        .unwrap();
                    assert!(matches!(
                        p.call(&hello(repo, store)).await.unwrap(),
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
    (app, task)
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
    until_time(s, 0, done).await
}
async fn until_time(s: &mut Shell, now: u64, done: impl Fn(&str, &str) -> bool) {
    let mut calls = 0;
    poll_fn(|cx| {
        calls += 1;
        assert!(calls <= 512);
        s.poll(now, cx);
        let (text, msg) = read(s);
        if done(&text, &msg) {
            return Poll::Ready(());
        }
        if s.next_wake() == Some(now) {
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
        let mut f = Fixture::initialized();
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
        refused(&mut shell, "Offline");
        let restarted = f.start();
        until(&mut shell, |_, status| status == "Saved").await;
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
        f.device = other;
        let _host = f.start();
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |text, msg| {
            !text.is_empty() && msg.contains("AuthorNotBound")
        })
        .await;
        refused(&mut shell, "AuthorNotBound");
        assert_eq!(read(&mut shell).0, "first\nsecond!");
        close(&mut shell, task).await;
    });
}

#[test]
fn unreadable_backup_does_not_hide_a_lost_connection() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let home = f.base.path().join("client");
        desktop::seed(&f, author, &home, at(doc)).await;
        let path = std::fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|s| s == "bak"))
            .unwrap();
        std::fs::write(&path, b"unknown format").unwrap();
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |_, msg| msg.contains("could not be read")).await;
        shell.handle(0, Event::Insert("z".into()));
        assert_eq!(read(&mut shell).1, "Saving…");
        shell.handle(0, Event::Front(false));
        until(&mut shell, |_, msg| msg.contains("could not be read")).await;
        shell.handle(0, Event::Insert("x".repeat((1 << 20) + 1)));
        assert!(read(&mut shell).1.contains("too large"));
        drop(host);
        until(&mut shell, |_, msg| msg.contains("Offline")).await;
        close(&mut shell, task).await;
        assert_eq!(std::fs::read(path).unwrap(), b"unknown format");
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
        until(&mut shell, |_, msg| msg == "Saved").await;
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
            let (app, task) = connected(&f);
            let mut shell = Shell::new(app, at(doc), vec![]).unwrap();
            until(&mut shell, |_, msg| msg == "Saved").await;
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
        let (doc, last) = make_doc(&f, &mut author, "body").await;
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
        close(&mut shell, task).await;
        common::mode(&home, 0o700);
        drop(shell);
        let (mut shell, task) = window(&f, doc);
        until(&mut shell, |text, _| text == "body").await;
        common::mode(&home, 0o500);
        shell.handle(0, Event::Close);
        let effect = poll_fn(|cx| shell.poll(0, cx).map_or(Poll::Pending, Poll::Ready)).await;
        assert_eq!(effect, Effect::Stay);
        assert!(read(&mut shell).1.contains("close again"));
        common::mode(&home, 0o700);
        let (mut peer, _) = host.client().await;
        splice(&f, &mut peer, 3, node(doc), last, (4, 0), "!").await;
        until(&mut shell, |text, _| text == "body!").await;
        assert!(read(&mut shell).1.contains("close again"));
        drop(peer);
        drop(host);
        tokio::time::timeout(
            common::WAIT,
            until(&mut shell, |_, msg| {
                msg.contains("Text may be stale (Offline)")
            }),
        )
        .await
        .unwrap();
        assert!(read(&mut shell).1.contains("close again"));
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
        shell.presented(p);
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
        let old = shell.panels().to_vec();
        let mut pixels = vec![0; 480 * 572 * 4];
        for id in [PanelId::Body, PanelId::Right] {
            shell.draw(id, &mut pixels, 480).unwrap();
        }
        splice(&f, &mut author, 3, node(doc), last, (8, 0), "!").await;
        until(&mut shell, |t, _| t.ends_with('!')).await;
        for id in [PanelId::Body, PanelId::Right] {
            shell.presented(old[id as usize]);
            assert!(shell.panels()[id as usize].dirty);
        }
        assert_eq!(
            shell.lines().take(2).collect::<Vec<_>>(),
            ["**body**!", "body!"]
        );
        let body = shell.panels()[0];
        shell.draw(PanelId::Body, &mut pixels, 480).unwrap();
        for (i, m) in [Preview, Live, Source, Split].into_iter().enumerate() {
            let now = i as u64 * 11000;
            shell.handle(now, Event::Mode(m));
            shell.presented(body);
            assert!(shell.marked());
            shell.poll(now + 10000, &mut Context::from_waker(Waker::noop()));
            display(&mut shell);
            assert!(!shell.marked());
            assert_eq!(shell.next_wake(), None);
        }
        close(&mut shell, task).await;
    });
}

fn refused(s: &mut Shell, reason: &str) {
    let original = read(s).0;
    s.handle(0, Event::Command(SelectAll));
    for event in [
        Event::Insert("wrong".into()),
        Event::Command(Delete(Unit::Cluster, Back)),
        Event::Command(Delete(Unit::Word, Forward)),
        Event::Command(Enter),
        Event::Command(Cut),
        Event::Command(Paste),
        Event::Command(Undo),
        Event::Command(Redo),
    ] {
        s.handle(0, event);
        assert!(s.poll(0, &mut Context::from_waker(Waker::noop())).is_none());
        let (t, msg) = read(s);
        assert_eq!(t, original);
        assert!(msg.contains(reason), "{msg}");
    }
}
#[test]
fn writing_saves_deletions_and_undo_only_on_receipt() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "tail").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Mode(Mode::Preview));
        refused(&mut s, "Preview");
        s.handle(0, Event::Mode(Mode::Source));
        s.handle(0, Event::Command(Move(Motion::Left, false)));
        s.handle(0, Event::Insert("字".into()));
        assert_eq!(read(&mut s), ("字tail".into(), "Saving…".into()));
        s.handle(0, Event::Front(false));
        until(&mut s, |_, m| m == "Saved").await;
        for (c, expected) in [
            (Delete(Unit::Cluster, Back), "tail"),
            (Undo, "字tail"),
            (Redo, "tail"),
        ] {
            assert!(s.enabled(c));
            s.handle(0, Event::Command(c));
            assert_eq!(read(&mut s).1, "Saving…");
            s.handle(0, Event::Front(false));
            until(&mut s, |_, m| m == "Saved").await;
            assert_eq!(read(&mut s).0, expected);
        }
        close(&mut s, task).await;
    })
}

#[path = "desktop_shell/crash.rs"]
mod crash;
use deve_shell::{Answer, Call};
fn ime(s: &mut Shell, c: Call) -> Answer {
    s.input(0, s.target(), c)
}
fn mark(s: &mut Shell, w: &str) {
    ime(s, Call::Key);
    assert_eq!(ime(s, Call::Mark(w.into(), 1..1, None)), Answer::Done);
}
fn commit(s: &mut Shell, w: &str) {
    ime(s, Call::Insert(w.into(), None));
}
fn refuse(s: &mut Shell, w: &str) {
    mark(s, "a");
    ime(s, Call::Insert(w.into(), Some(0..2)));
    assert_eq!(s.refused().last(), Some(w));
}
fn late(s: &mut Shell) {
    let before = read(s);
    let count = s.refused().len();
    for c in [
        Call::Insert("late".into(), None),
        Call::Mark("late".into(), 0..0, None),
        Call::Unmark,
    ] {
        assert_eq!(ime(s, c), Answer::None);
    }
    assert_eq!(read(s), before);
    assert_eq!(s.refused().len(), count);
}
#[test]
fn composition_candidate_rect() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, long_text()).await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Scroll(0., 3000.));
        assert!(s.offset().unwrap().0 > 500.);
        mark(&mut s, "ni");
        let Answer::Rect(r, Some(span)) = ime(&mut s, Call::Rect(Some(0..2))) else {
            panic!("no candidate rectangle");
        };
        assert_eq!(span, 0..2);
        let frame = s.panels()[PanelId::Field as usize].frame.unwrap();
        assert!(r.y >= frame.y && r.y < frame.y + frame.height);
        assert!(s.caret().is_some());
        // The first part of a long preedit has scrolled out of the field.
        let word = "a".repeat(5000);
        ime(&mut s, Call::Mark(word, 5000..5000, None));
        let Answer::Rect(end, _) = ime(&mut s, Call::Rect(None)) else {
            panic!("no preedit caret");
        };
        assert_eq!(ime(&mut s, Call::At(end.x, end.y)), Answer::Index(5000));
        ime(&mut s, Call::Mark(String::new(), 0..0, None));
        close(&mut s, t).await;
    });
}

#[test]
fn discard_requires_a_visible_refusal() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        mark(&mut s, "ni");
        drop(a);
        drop(host);
        until(&mut s, |_, m| m.contains("paused")).await;
        assert!(!s.enabled(DiscardRefused));
        s.handle(0, Event::Command(DiscardRefused));
        assert_eq!(ime(&mut s, Call::Marked), Answer::Range(0..2));
        commit(&mut s, "你");
        assert_eq!(s.refused().next(), Some("你"));
        close(&mut s, t).await;
    });
}

#[test]
fn discard_updates_backup() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        mark(&mut s, "abc");
        ime(&mut s, Call::Insert("甲".into(), Some(1..2)));
        assert_eq!(read(&mut s).0, "body");
        assert_eq!(s.refused().next(), Some("甲"));
        refuse(&mut s, "乙");
        s.handle(0, Event::Invoke(deve_shell::MenuAction::Kept));
        for word in ["甲", "乙"] {
            assert!(
                s.accessibility()
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(word))
            );
        }
        let backups = std::rc::Rc::new(std::cell::Cell::new(0));
        let log = backups.clone();
        s.observe_handoff(move |request| {
            if let deve_editor::Request::Backup(kept) = request {
                assert_eq!(kept.len(), 1);
                assert!(!kept[0].perhaps && kept[0].edit.is_none());
                assert_eq!(kept[0].words[0].come, "乙");
                log.set(log.get() + 1);
            }
        });
        s.handle(0, Event::Command(DiscardRefused));
        assert_eq!(backups.get(), 1);
        assert!(
            s.accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("乙"))
        );
        assert!(
            !s.accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("甲"))
        );
        close(&mut s, t).await;
    });
}

#[test]
fn discard_during_leave() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        refuse(&mut s, "留");
        s.handle(0, Event::Insert("z".into()));
        s.handle(0, Event::Close);
        assert_eq!(ime(&mut s, Call::Key), Answer::None);
        assert!(!s.enabled(DiscardRefused));
        s.handle(0, Event::Command(DiscardRefused));
        assert_eq!(s.refused().next(), Some("留"));
        assert_eq!(decision(&mut s, 1).await, Effect::Quit);
        t.await.unwrap();
    });
}

#[test]
fn discard_after_backup_failure() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        let home = f.base.path().join("client");
        common::mode(&home, 0o500);
        refuse(&mut s, "你好");
        until(&mut s, |_, m| {
            m.contains("Retrying the local backup") || m == "Saved"
        })
        .await;
        assert!(read(&mut s).1.contains("Retrying the local backup"));
        assert!(!s.enabled(DiscardRefused));
        common::mode(&home, 0o700);
        close(&mut s, t).await;
    });
}

#[test]
fn composition_exact_commit() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Mode(Mode::Split));
        mark(&mut s, "字");
        ime(&mut s, Call::Unmark);
        assert_eq!(read(&mut s).0, "字body");
        mark(&mut s, "a\nb");
        s.handle(0, Event::Press(600., 55., 1, false));
        assert_eq!(read(&mut s).0, "字a\nbbody");
        assert!(read(&mut s).1.contains("Preview"));
        assert!(!s.enabled(Paste));
        close(&mut s, t).await;
    });
}

#[test]
fn put_has_own_undo() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        refuse(&mut s, "b");
        s.handle(0, Event::Insert("a".into()));
        s.handle(0, Event::Command(PutRefused));
        assert_eq!(read(&mut s).0, "abbody");
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Command(Undo));
        until(&mut s, |_, m| m == "Saved").await;
        assert_eq!(read(&mut s).0, "abody");
        close(&mut s, t).await;
    });
}

#[test]
fn put_reports_handoff_failure() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app.clone(), at(doc), vec![]).unwrap();
        until(&mut s, |_, m| m == "Saved").await;
        refuse(&mut s, "b");
        s.handle(0, Event::Insert("a".into()));
        // Putting back flushes the earlier typing with the new backup.
        // After shutdown the client can still take the backup alone.
        app.shutdown();
        s.handle(0, Event::Command(PutRefused));
        assert_eq!(read(&mut s).0, "abbody");
        assert!(read(&mut s).1.contains("Not saved"));
        assert!(!s.enabled(Paste));
        close(&mut s, task).await;
    });
}

#[test]
fn composition_focus_and_late_calls() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        assert_eq!(ime(&mut s, Call::Selected), Answer::None);
        assert_eq!(ime(&mut s, Call::Text(0..1)), Answer::None);
        mark(&mut s, "中a😀be\u{301}文");
        assert_ne!(read(&mut s).1, "Saved");
        s.handle(0, Event::Front(false));
        assert_eq!(ime(&mut s, Call::Marked), Answer::Range(0..8));
        assert_eq!(
            ime(&mut s, Call::Command("deleteBackward:".into())),
            Answer::None
        );
        for i in 0..=8 {
            let r = if i == 3 { 2..4 } else { i..i };
            let Answer::Rect(rect, Some(actual)) = ime(&mut s, Call::Rect(Some(i..i))) else {
                panic!("missing {i}")
            };
            assert_eq!(r, actual);
            assert!(matches!(
                ime(&mut s, Call::At(rect.x, rect.y)),
                Answer::Index(_)
            ));
        }
        let layer = s.panels()[PanelId::Field as usize].frame.unwrap();
        s.handle(0, Event::Press(layer.x + 1., layer.y + 1., 1, false));
        assert_eq!(read(&mut s).0, "body");
        ime(&mut s, Call::Mark(String::new(), 0..0, None));
        assert_eq!(read(&mut s).1, "Saved");
        ime(&mut s, Call::Key);
        assert_eq!(read(&mut s).1, "Saved");
        mark(&mut s, "甲");
        s.handle(0, Event::Command(Edge(Forward, false)));
        late(&mut s);
        mark(&mut s, "乙");
        s.handle(0, Event::Press(41., 220., 2, false));
        late(&mut s);
        assert_eq!(read(&mut s).0, "甲body乙");
        mark(&mut s, "丙");
        s.handle(0, Event::Mode(Mode::Source));
        late(&mut s);
        let old = s.target();
        close(&mut s, t).await;
        late(&mut s);
        drop(s);
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        for call in [
            Call::Key,
            Call::Insert("late".into(), None),
            Call::Unmark,
            Call::Mark("x".into(), 0..1, None),
        ] {
            assert_eq!(s.input(0, old, call), Answer::None);
        }
        mark(&mut s, "字");
        s.poll(10_000, &mut Context::from_waker(Waker::noop()));
        assert_eq!(s.next_wake(), None);
        close(&mut s, t).await;
    });
}
#[test]
fn composition_survives_empty_mark_in_pause() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        mark(&mut s, "ni");
        drop(a);
        drop(host);
        until(&mut s, |_, m| m.contains("paused")).await;
        ime(&mut s, Call::Mark(String::new(), 0..0, None));
        ime(&mut s, Call::Unmark);
        commit(&mut s, "你");
        commit(&mut s, "ignored");
        assert_eq!(s.refused().collect::<Vec<_>>(), ["你"]);
        let body = s.panels()[PanelId::Body as usize].frame.unwrap();
        let drawer = s.panels()[PanelId::Recovery as usize].frame.unwrap();
        assert_eq!(drawer.width, 320.);
        if drawer.x + drawer.width >= 900. {
            assert!(body.x + body.width <= drawer.x)
        }
        assert!(!s.enabled(PutRefused));
        assert_eq!(
            ime(&mut s, Call::Mark("拒".into(), 0..0, None)),
            Answer::None
        );
        assert_eq!(s.take_discard(), Some(s.target()));
        let _host = f.start();
        until(&mut s, |_, m| m.contains("Not saved")).await;
        refuse(&mut s, "好");
        assert!(matches!(clipboard(&mut s,CopyRefused),Some(Effect::Write(_,w)) if w=="你"));
        s.handle(0, Event::Command(PutRefused));
        assert_eq!(s.refused().collect::<Vec<_>>(), ["好"]);
        s.handle(0, Event::Command(DiscardRefused));
        assert!(!s.enabled(PutRefused));
        until(&mut s, |_, m| m == "Saved").await;
        assert_eq!(read(&mut s).0, "你body");
        close(&mut s, t).await;
    })
}
#[test]
fn empty_callbacks_leave_the_commit_open() {
    run(async {
        for call in [
            Call::Insert(String::new(), None),
            Call::Command("cancelOperation:".into()),
            Call::Command("moveLeft:".into()),
        ] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut a, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut a, "body").await;
            let (mut s, t) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            mark(&mut s, "ni");
            drop(a);
            drop(host);
            until(&mut s, |_, m| m.contains("paused")).await;
            ime(&mut s, Call::Mark(String::new(), 0..0, None));
            ime(&mut s, call.clone());
            commit(&mut s, "你");
            assert_eq!(s.refused().collect::<Vec<_>>(), ["你"], "{call:?}");
            close(&mut s, t).await;
        }
    });
}

#[test]
fn composition_too_large_to_put_stays_available() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        mark(&mut s, "a");
        let long = "x".repeat((1 << 20) + 1);
        assert_eq!(
            ime(&mut s, Call::Mark(long.clone(), 0..0, None)),
            Answer::None
        );
        assert_eq!(ime(&mut s, Call::Marked), Answer::Range(0..1));
        commit(&mut s, &long);
        s.handle(0, Event::Command(PutRefused));
        assert_eq!(s.refused().next(), Some(long.as_str()));
        assert_eq!(read(&mut s).0, "body");
        s.handle(0, Event::Command(DiscardRefused));
        close(&mut s, t).await;
    })
}

#[test]
fn putting_back_supersedes_a_due_backup() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        refuse(&mut s, "汉");
        s.handle(0, Event::Insert("a".into()));
        let snapshots = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = snapshots.clone();
        s.observe_handoff(move |request| {
            if let deve_editor::Request::Backup(kept) = request {
                log.borrow_mut().push(
                    kept.iter()
                        .flat_map(|k| &k.words)
                        .any(|w| w.come.contains('汉')),
                );
            }
        });
        s.handle(1500, Event::Command(PutRefused));
        assert_eq!(*snapshots.borrow(), [true]);
        close(&mut s, t).await;
    })
}

#[test]
fn refused_survives_close_and_disk_failure() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut a, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut a, "body").await;
        let (mut s, t) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        refuse(&mut s, "你好");
        let home = f.base.path().join("client");
        common::mode(&home, 0o500);
        s.handle(0, Event::Close);
        assert_eq!(decision(&mut s, 1).await, Effect::Stay);
        assert!(read(&mut s).1.contains("close again"));
        assert!(!s.enabled(DiscardRefused));
        assert!(matches!(clipboard(&mut s,CopyRefused),Some(Effect::Write(_,w)) if w=="你好"));
        common::mode(&home, 0o700);
        close(&mut s, t).await;
        drop(s);
        let saved = Files::open(home).unwrap().saved(f.repo, at(doc)).unwrap();
        assert_eq!(saved.texts[0].words[0].come, "你好");
    })
}
#[test]
fn composition_click_uses_old_picture() {
    run(async {
        for y in [38.5, 110.] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut a, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut a, "abcdefghijklmno\nsecond line").await;
            let (mut s, t) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            s.handle(0, Event::Mode(Mode::Source));
            s.handle(0, Event::Press(110., y, 1, false));
            s.handle(0, Event::Release);
            s.handle(0, Event::Insert("|".into()));
            let expected = read(&mut s).0;
            s.handle(0, Event::Front(false));
            until(&mut s, |_, m| m == "Saved").await;
            s.handle(0, Event::Command(Undo));
            until(&mut s, |_, m| m == "Saved").await;
            s.handle(0, Event::Command(Edge(Back, false)));
            let long = "word ".repeat(45);
            mark(&mut s, &long);
            s.handle(0, Event::Press(110., y, 2, false));
            s.handle(0, Event::Drag(400., 200.));
            s.handle(0, Event::Insert("|".into()));
            assert_eq!(
                read(&mut s).0.replace('\n', ""),
                format!("{long}{expected}").replace('\n', "")
            );
            close(&mut s, t).await;
        }
    })
}
#[test]
fn composition_remote_steps() {
    run(async {
        for (at, expect) in [(0, "!aXde"), (5, "aXde!"), (2, "aXde")] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut a, _) = host.client().await;
            let (doc, last) = make_doc(&f, &mut a, "abcde").await;
            let (mut s, t) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            for extend in [false, true, true] {
                s.handle(0, Event::Command(Move(Motion::Next, extend)));
            }
            mark(&mut s, "x");
            splice(&f, &mut a, 3, node(doc), last, (at, 0), "!").await;
            until(&mut s, |w, _| w.contains('!')).await;
            commit(&mut s, "X");
            assert_eq!(read(&mut s).0, expect);
            close(&mut s, t).await;
        }
    })
}
#[test]
fn composition_quit_in_both_orders() {
    use common::relay::*;
    run(async {
        for first in [false, true] {
            for case in 0..3 {
                let mut f = Fixture::initialized();
                let (mut front, _) = behind(&mut f, move |m| {
                    if method(m) == "undo.intent" {
                        Fate::Hold
                    } else {
                        Fate::Pass
                    }
                });
                let host = f.start();
                let (mut a, _) = host.client().await;
                let (doc, _) = make_doc(&f, &mut a, "body").await;
                if case != 2 {
                    front.run = f.run.clone();
                }
                let (mut s, t) = window(&front, doc);
                until(&mut s, |_, m| m == "Saved").await;
                if case == 2 {
                    s.handle(0, Event::Insert("z".into()));
                    s.handle(0, Event::Front(false));
                    until(&mut s, |_, m| m == "Saved").await;
                    s.handle(0, Event::Command(Undo));
                }
                mark(&mut s, "汉");
                let mut host = Some(host);
                if case == 1 {
                    drop(a);
                    drop(host.take());
                    until(&mut s, |_, m| m.contains("paused")).await;
                }
                if first {
                    commit(&mut s, "汉");
                }
                s.handle(0, Event::Close);
                if !first {
                    late(&mut s);
                }
                if case == 2 {
                    assert_eq!(decision(&mut s, 1000).await, Effect::Stay);
                    if !first {
                        late(&mut s);
                    }
                    assert!(s.enabled(Paste));
                    display(&mut s);
                    s.handle(1001, Event::Close);
                }
                assert_eq!(
                    decision(&mut s, if case == 2 { 2001 } else { 1 }).await,
                    Effect::Quit
                );
                t.await.unwrap();
                drop(s);
                if case == 1 {
                    host = Some(f.start());
                }
                front.run = f.run.clone();
                let (app, task) = connected(&front);
                let mut d = app.open(at(doc), true).unwrap();
                let start = d.start().await.unwrap();
                let count = start.text.to_string().matches('汉').count();
                assert_eq!(count, usize::from(case == 0));
                assert_eq!(
                    count
                        + start
                            .earlier
                            .iter()
                            .flat_map(|k| &k.words)
                            .map(|w| w.come.matches('汉').count())
                            .sum::<usize>(),
                    1
                );
                drop(d);
                app.shutdown();
                task.await.unwrap();
                drop(host);
            }
        }
    })
}
#[test]
fn typing_does_not_scan() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        let _ = s.scan();
        for i in 1..=10 {
            s.handle(i, Event::Insert("x".into()));
        }
        s.handle(11, Event::Front(false));
        until_time(&mut s, 1500, |_, m| m == "Saved").await;
        assert_eq!(s.scan(), None);
        close(&mut s, task).await;
    })
}
#[test]
fn dismiss_only_second_record() {
    use deve_model::{
        IntentId,
        request::{Command, CommandBase},
        wire::Call,
    };
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        for (i, name) in [(1, "one.md"), (3, "two.md")] {
            let doc = make(&f, &mut author, i, NodeKind::Doc, NodeId::ROOT, name, &[]).await;
            let (mut s, task) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            let trash = Command::TreeDelete {
                node: node(doc),
                base: CommandBase {
                    branch: BranchId::MAIN,
                    base: [doc].into(),
                    intent: IntentId([(i + 1) as u8; 16]),
                },
            };
            let call = Call::Command(common::host::command(&f, (i + 1) as u8, trash));
            common::reads::committed(author.call(&call).await.unwrap());
            s.handle(0, Event::Insert(name.into()));
            s.handle(0, Event::Front(false));
            until(&mut s, |_, m| m.contains("draft")).await;
            close(&mut s, task).await;
        }
        let files = Files::open(f.base.path().join("client")).unwrap();
        let before = files.overview().unwrap();
        assert_eq!(before.rejected.len(), 2);
        let first = before.rejected[0].record.path();
        let second = before.rejected[1].record.path();
        deve_shell::Scan::Dismiss(second.into()).run(&files);
        assert!(first.exists());
        assert!(!second.exists());
    })
}
#[test]
fn writing_to_trash_reports_the_draft_or_lost_undo() {
    use deve_model::{
        IntentId,
        request::{Command, CommandBase},
        wire::Call,
    };
    run(async {
        for (undo, leaving) in [(false, false), (true, false), (true, true)] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut author, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut author, "tail").await;
            let (mut s, task) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            if undo {
                s.handle(0, Event::Insert("word".into()));
                s.handle(0, Event::Front(false));
                until(&mut s, |_, m| m == "Saved").await;
            }
            let trash = Command::TreeDelete {
                node: node(doc),
                base: CommandBase {
                    branch: BranchId::MAIN,
                    base: [doc].into(),
                    intent: IntentId([3; 16]),
                },
            };
            let call = Call::Command(common::host::command(&f, 3, trash));
            common::reads::committed(author.call(&call).await.unwrap());
            if undo {
                s.handle(0, Event::Command(Undo));
                if leaving {
                    s.handle(0, Event::Close);
                    assert_eq!(decision(&mut s, 1).await, Effect::Stay);
                }
            } else {
                s.handle(0, Event::Insert("draft".into()));
                s.handle(0, Event::Front(false));
            }
            until(&mut s, |_, m| m != "Saving…").await;
            let (text, msg) = read(&mut s);
            assert!(
                msg.contains("MovedToTrash") || msg.contains("TargetTrashed"),
                "{msg}"
            );
            if undo {
                assert!(msg.contains("Undo"), "{msg}");
                assert_eq!(text, "wordtail");
            } else {
                assert!(msg.contains("Not saved") && msg.contains("draft"), "{msg}");
                assert_eq!(text, "tail");
            }
            assert!(!s.enabled(Paste));
            s.handle(0, Event::Insert("more".into()));
            assert_eq!(read(&mut s).0, text);
            if undo {
                // Reading accessibility does not present the refused intent.
                s.handle(2, Event::Close);
                assert_eq!(decision(&mut s, 2).await, Effect::Stay);
                display(&mut s);
            }
            close(&mut s, task).await;
            drop(s);
            if !undo {
                let files = Files::open(f.base.path().join("client")).unwrap();
                let saved = files.saved(f.repo, at(doc)).unwrap();
                assert_eq!(saved.texts[0].words[0].come, "draft");
                inventory_picture(&files, "refusal");
                assert_eq!(files.saved(f.repo, at(doc)).unwrap().texts, saved.texts);
            }
        }
    })
}

#[test]
fn writing_follows_confirmed_undo_and_redo() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, long_text()).await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Insert("word".into()));
        s.handle(0, Event::Front(false));
        until(&mut s, |_, m| m == "Saved").await;
        for command in [Undo, Redo] {
            s.handle(0, Event::Command(Edge(Forward, false)));
            assert!(s.offset().unwrap().0 > 0.);
            s.handle(0, Event::Command(command));
            until(&mut s, |_, m| m == "Saved").await;
            assert!(s.caret().is_some());
            assert_eq!(s.offset().unwrap().0, 0.);
        }
        close(&mut s, task).await;
    })
}

#[test]
fn writing_brings_caret_but_remote_insert_keeps_its_line() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut author, {
            static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            TEXT.get_or_init(|| "top\n\n".repeat(80))
        })
        .await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Front(true));
        s.handle(0, Event::Command(Edge(Forward, false)));
        assert!(s.offset().unwrap().0 > 0.);
        for _ in 0..4 {
            s.handle(0, Event::Command(Move(Motion::Up, false)));
        }
        for _ in 0..10 {
            if s.next_wake() != Some(0) {
                break;
            }
            s.poll(0, &mut Context::from_waker(Waker::noop()));
        }
        let caret = s.caret().unwrap();
        display(&mut s);
        assert_eq!(s.next_wake(), Some(500));
        splice(&f, &mut author, 3, node(doc), last, (0, 0), "before\n\n").await;
        let old = s.offset().unwrap().0;
        poll_fn(|cx| {
            s.poll(0, cx);
            if s.offset().unwrap().0 > old {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        for _ in 0..10 {
            if s.next_wake() != Some(0) {
                break;
            }
            s.poll(0, &mut Context::from_waker(Waker::noop()));
        }
        assert_eq!(s.next_wake(), Some(500));
        assert_eq!(s.caret(), Some(caret));
        display(&mut s);
        s.poll(500, &mut Context::from_waker(Waker::noop()));
        assert_eq!(
            s.panels()
                .iter()
                .filter(|p| p.dirty)
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            [PanelId::Caret]
        );
        s.handle(500, Event::Front(false));
        assert!(s.panels()[3].frame.is_none());
        close(&mut s, task).await;
    })
}
#[test]
fn writing_deferred_formula_paints_the_last_edit() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "$x$").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Command(Move(Motion::Right, false)));
        s.handle(10, Event::Insert("a".into()));
        s.handle(30, Event::Insert("b".into()));
        assert_eq!(read(&mut s).0, "$abx$");
        let due = s.next_wake().unwrap();
        assert!(due > 30 && due <= 130, "{due}");
        display(&mut s);
        s.poll(due, &mut Context::from_waker(Waker::noop()));
        assert!(s.panels()[0].dirty);
        assert!(s.next_wake().is_none_or(|t| t > due));
        s.handle(due, Event::Front(false));
        until_time(&mut s, due, |_, m| m == "Saved").await;
        close(&mut s, task).await;
    })
}
#[test]
fn pointer_lost_front_releases_held_text() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut author, "body").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Press(41., 50., 1, false));
        s.handle(1, Event::Drag(81., 50.));
        assert_eq!(s.next_wake(), Some(10001));
        splice(&f, &mut author, 3, node(doc), last, (0, 0), "new ").await;
        poll_fn(|cx| {
            s.poll(1, cx);
            if s.next_wake() == Some(10000) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        assert_eq!(read(&mut s).0, "body");
        s.handle(2, Event::Front(false));
        assert!(s.next_wake().unwrap() <= 2);
        s.poll(2, &mut Context::from_waker(Waker::noop()));
        assert_eq!(read(&mut s).0, "new body");
        close(&mut s, task).await;
    })
}
#[test]
fn pointer_stops_on_mode_change_and_session_end() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app.clone(), at(doc), vec![]).unwrap();
        until(&mut s, |_, m| m == "Saved").await;
        for end in [false, true] {
            let left = s.panels()[0].frame.unwrap().x;
            s.handle(0, Event::Press(left + 41., 50., 1, false));
            s.handle(0, Event::Drag(352., 800.));
            assert_eq!(s.next_wake(), Some(32));
            if end {
                app.shutdown();
                until(&mut s, |_, m| m.contains("ClientShutdown")).await;
            } else {
                s.handle(0, Event::Mode(Mode::Source));
            }
            s.handle(0, Event::Drag(88., 800.));
            assert_eq!(s.next_wake(), Some(10000));
        }
        close(&mut s, task).await;
    })
}

#[test]
fn pointer_preview_focus_and_edge_timer() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, long_text()).await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Mode(Mode::Split));
        let caret = s.caret().unwrap();
        s.handle(0, Event::Press(600., 55., 2, false));
        refused(&mut s, "Preview");
        assert_eq!(s.caret(), Some(caret));
        s.handle(0, Event::Press(43., 51., 1, false));
        s.handle(0, Event::Drag(88., 800.));
        assert!(s.next_wake().unwrap() <= 32);
        s.poll(32, &mut Context::from_waker(Waker::noop()));
        assert!(s.offset().unwrap().0 > 0.);
        s.handle(32, Event::Release);
        for _ in 0..200 {
            if s.next_wake() != Some(32) {
                break;
            }
            s.poll(32, &mut Context::from_waker(Waker::noop()));
        }
        assert_eq!(s.next_wake(), Some(10032));
        close(&mut s, task).await;
    })
}
fn clipboard(s: &mut Shell, c: deve_shell::Command) -> Option<Effect> {
    s.handle(0, Event::Command(c));
    s.poll(0, &mut Context::from_waker(Waker::noop()))
}

#[test]
fn clipboard_waits_for_the_same_selection_and_version() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut author, "**body**").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        assert_eq!(clipboard(&mut s, Copy), None);
        s.handle(0, Event::Mode(Mode::Preview));
        s.handle(0, Event::Command(SelectAll));
        let Some(Effect::Write(id, text)) = clipboard(&mut s, Copy) else {
            panic!()
        };
        assert_eq!(text, "**body**");
        s.handle(0, Event::Taken(id, true));
        s.handle(0, Event::Mode(Mode::Source));
        for i in 0..4 {
            s.handle(0, Event::Command(SelectAll));
            let Some(Effect::Write(id, text)) = clipboard(&mut s, Cut) else {
                panic!()
            };
            assert_eq!(read(&mut s).0, text);
            if i == 1 {
                s.handle(0, Event::Command(Edge(Back, false)));
                s.handle(0, Event::Command(Move(Motion::Right, true)));
                assert!(s.enabled(Cut));
            }
            if i == 2 {
                splice(&f, &mut author, 3, node(doc), last, (8, 0), "!").await;
                until(&mut s, |t, _| t.ends_with('!')).await;
            }
            let before = read(&mut s).0;
            s.handle(0, Event::Taken(id, i != 0));
            assert_eq!(read(&mut s).0, if i == 3 { "" } else { &before });
        }
        let Some(Effect::Read(id)) = clipboard(&mut s, Paste) else {
            panic!()
        };
        s.handle(0, Event::Mode(Mode::Preview));
        s.handle(0, Event::Pasted(id, Some("blocked".into())));
        s.handle(0, Event::Mode(Mode::Source));
        assert_eq!(read(&mut s).0, "");
        let Some(Effect::Read(old)) = clipboard(&mut s, Paste) else {
            panic!()
        };
        let Some(Effect::Read(id)) = clipboard(&mut s, Paste) else {
            panic!()
        };
        s.handle(0, Event::Pasted(old, Some("wrong".into())));
        s.handle(0, Event::Pasted(id, Some("plain".into())));
        assert_eq!(read(&mut s).0, "plain");
        until(&mut s, |_, m| m == "Saved").await;
        close(&mut s, task).await;
    })
}

async fn decision(s: &mut Shell, now: u64) -> Effect {
    let mut n = 0;
    tokio::time::timeout(
        common::WAIT,
        poll_fn(|cx| {
            n += 1;
            assert!(n < 512);
            s.poll(now, cx).map_or(Poll::Pending, Poll::Ready)
        }),
    )
    .await
    .unwrap()
}

#[test]
fn leave_drains_following_batch_and_takes_final_backup() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "").await;
        for count in 1..=2 {
            let (mut s, task) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            for _ in 1..count {
                s.handle(0, Event::Insert("a".into()));
                s.handle(0, Event::Front(false));
            }
            s.handle(0, Event::Insert("b".into()));
            s.handle(0, Event::Close);
            s.handle(1, Event::Insert("wrong".into()));
            assert_eq!(decision(&mut s, 1).await, Effect::Quit);
            task.await.unwrap();
            drop(s);
            let saved = Files::open(f.base.path().join("client"))
                .unwrap()
                .saved(f.repo, at(doc))
                .unwrap();
            assert!(saved.texts.is_empty());
            let (mut s, task) = window(&f, doc);
            until(&mut s, |_, m| m == "Saved").await;
            assert_eq!(read(&mut s).0, if count == 1 { "b" } else { "abb" });
            close(&mut s, task).await;
        }
    })
}

#[test]
fn leave_after_a_failed_send_skips_the_wait_but_keeps_the_text() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app.clone(), at(doc), vec![]).unwrap();
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Insert("word".into()));
        // The client now rejects Submit but accepts Backup. End the batch
        // before polling the terminal notification.
        mark(&mut s, "ni");
        app.shutdown();
        s.handle(0, Event::Front(false));
        assert!(read(&mut s).1.contains("Not saved"));
        assert!(!s.enabled(Paste));
        commit(&mut s, "你");
        assert_eq!(s.refused().next(), Some("你"));
        s.handle(0, Event::Close);
        assert_eq!(s.next_wake(), Some(10000));
        assert_eq!(decision(&mut s, 0).await, Effect::Quit);
        task.await.unwrap();
        drop(s);
        drop(app);
        let saved = Files::open(f.base.path().join("client"))
            .unwrap()
            .saved(f.repo, at(doc))
            .unwrap();
        assert_eq!(saved.texts[0].words[0].come, "word");
    })
}

#[test]
fn leave_warns_before_abandoning_an_undo_or_queued_redo() {
    use common::relay::*;
    run(async {
        for (redo, end) in [(false, false), (true, false), (false, true)] {
            let mut f = Fixture::initialized();
            let hold = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let slow = hold.clone();
            let arrived = Arc::new(tokio::sync::Notify::new());
            let notify = arrived.clone();
            let (front, _) = behind(&mut f, move |text| {
                if matches!(method(text).as_str(), "undo.intent" | "redo.ops")
                    && slow.load(Ordering::SeqCst)
                {
                    notify.notify_one();
                    Fate::Hold
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let (mut author, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut author, "body").await;
            let (app, task) = connected(&front);
            let mut s = Shell::new(app.clone(), at(doc), vec![]).unwrap();
            until(&mut s, |_, m| m == "Saved").await;
            s.handle(0, Event::Insert("word".into()));
            s.handle(0, Event::Front(false));
            until(&mut s, |_, m| m == "Saved").await;
            if !redo {
                s.handle(0, Event::Command(Delete(Unit::Word, Back)));
                s.handle(0, Event::Front(false));
                until(&mut s, |_, m| m == "Saved").await;
                assert_eq!(read(&mut s).0, "body");
            }
            hold.store(true, Ordering::SeqCst);
            s.handle(0, Event::Command(Undo));
            if redo {
                assert!(s.enabled(Redo));
                s.handle(0, Event::Command(Redo));
            }
            arrived.notified().await;
            if end {
                refuse(&mut s, "留");
                app.shutdown();
                until(&mut s, |_, m| m.contains("ClientShutdown")).await;
                assert!(read(&mut s).1.contains("Undo"), "{}", read(&mut s).1);
            } else {
                assert_eq!(read(&mut s).1, "Saving…");
            }
            s.handle(0, Event::Close);
            if end {
                // The delegate requested quit. Stay is synchronous here,
                // but the application has not polled for its answer yet.
                s.handle(0, Event::Command(CopyRefused));
            }
            assert_eq!(decision(&mut s, 1000).await, Effect::Stay);
            assert!(read(&mut s).1.contains("Close again"));
            let picture = s.panels()[PanelId::Status as usize];
            s.presented(picture); // no draw
            let r = picture.frame.unwrap();
            let mut pixels = vec![0; r.width as usize * r.height as usize * 4];
            s.draw(picture.id, &mut pixels, r.width as u32).unwrap();
            s.handle(1000, Event::Resize(1024., 640., 1.));
            s.presented(picture); // stale
            s.handle(1001, Event::Close);
            assert_eq!(decision(&mut s, 2001).await, Effect::Stay);
            display(&mut s);
            s.handle(2002, Event::Close);
            if redo {
                // The queued redo cannot inherit the undo's consent.
                assert_eq!(decision(&mut s, 3002).await, Effect::Stay);
                assert!(read(&mut s).1.contains("Close again"));
                display(&mut s);
                s.handle(3003, Event::Close);
            }
            assert_eq!(
                decision(&mut s, if redo { 4003 } else { 3002 }).await,
                Effect::Quit,
                "redo={redo}, end={end}"
            );
            task.await.unwrap();
        }
    })
}

#[test]
fn leave_deadline_and_pause_keep_the_letter() {
    use common::relay::*;
    run(async {
        for cut in [false, true] {
            let mut f = Fixture::initialized();
            let arrived = Arc::new(tokio::sync::Notify::new());
            let notify = arrived.clone();
            let (front, _) = behind(&mut f, move |text| {
                if method(text) == "doc.edit" {
                    notify.notify_one();
                    if cut { Fate::Cut } else { Fate::Hold }
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let (mut author, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut author, "body").await;
            let (mut s, task) = window(&front, doc);
            until(&mut s, |_, m| m == "Saved").await;
            let Some(Effect::Read(id)) = clipboard(&mut s, Paste) else {
                panic!()
            };
            s.handle(0, Event::Insert("z".into()));
            s.handle(100, Event::Close);
            arrived.notified().await;
            s.handle(101, Event::Close);
            s.handle(102, Event::Pasted(id, Some("wrong".into())));
            assert_eq!(read(&mut s).0, "zbody");
            if !cut {
                assert_eq!(s.poll(1099, &mut Context::from_waker(Waker::noop())), None);
                assert_eq!(s.next_wake(), Some(1100));
            }
            assert_eq!(
                decision(&mut s, if cut { 103 } else { 1100 }).await,
                Effect::Quit
            );
            task.await.unwrap();
            drop(s);
            let home = front.base.path().join("client");
            let saved = Files::open(&home).unwrap().saved(f.repo, at(doc)).unwrap();
            assert_eq!(saved.texts[0].words[0].come, "z");
            let (mut s, task) = window(&front, doc);
            until(&mut s, |_, m| m.contains("Not saved")).await;
            assert_eq!(read(&mut s).0, "body");
            close(&mut s, task).await;
        }
    })
}
#[test]
fn leave_disk_refusal_preserves_copy_and_retry() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        let home = f.base.path().join("client");
        s.handle(0, Event::Insert("x".into()));
        common::mode(&home, 0o500);
        s.handle(0, Event::Close);
        assert_eq!(decision(&mut s, 1000).await, Effect::Stay);
        assert!(read(&mut s).1.contains("close again"));
        s.handle(1000, Event::Insert("wrong".into()));
        s.handle(1000, Event::Command(SelectAll));
        s.handle(1000, Event::Command(Copy));
        assert!(
            matches!(s.poll(1000,&mut Context::from_waker(Waker::noop())),Some(Effect::Write(_,t)) if t=="xbody")
        );
        common::mode(&home, 0o700);
        s.handle(1001, Event::Close);
        assert_eq!(decision(&mut s, 2001).await, Effect::Quit);
        task.await.unwrap();
    })
}
#[test]
fn accepted_letters_survive_random_closes() {
    use common::relay::*;
    use std::sync::atomic::AtomicBool;
    run(async {
        let mut seed = 0x6b02_2695_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for round in 0..8 {
            let mut f = Fixture::initialized();
            let slow = Arc::new(AtomicBool::new(false));
            let hold = slow.clone();
            let (front, _) = behind(&mut f, move |text| {
                if method(text) == "doc.edit" && hold.load(Ordering::SeqCst) {
                    Fate::Hold
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let (mut other, _) = host.client().await;
            let (doc, last) = make_doc(&f, &mut other, "").await;
            let (mut s, task) = window(&front, doc);
            until(&mut s, |_, m| m == "Saved").await;
            splice(&f, &mut other, 2, node(doc), last, (0, 0), "R").await;
            until(&mut s, |t, _| t == "R").await;
            drop(other);
            let mut active_host = if round % 3 == 0 {
                drop(host);
                until(&mut s, |_, m| m.contains("paused")).await;
                let host = f.start();
                until(&mut s, |_, m| m == "Saved").await;
                host
            } else {
                host
            };
            let mut expected = String::from("R");
            for i in 0..(3 + next() % 8) {
                let mode =
                    [Mode::Live, Mode::Source, Mode::Split, Mode::Preview][next() as usize % 4];
                s.handle(0, Event::Mode(mode));
                s.handle(0, Event::Command(Edge(Forward, false)));
                let ch = char::from_u32(0x410 + i).unwrap();
                let before = expected.clone();
                let action = next() % 6;
                if action == 0 && expected.len() > 1 {
                    s.handle(0, Event::Command(Delete(Unit::Cluster, Back)));
                    if mode != Mode::Preview {
                        expected.pop();
                    }
                } else {
                    if action >= 3 && mode != Mode::Preview {
                        mark(&mut s, &ch.to_string());
                        match action {
                            3 => commit(&mut s, &ch.to_string()),
                            4 => s.handle(0, Event::Press(5., 300., 1, false)),
                            _ => {
                                ime(&mut s, Call::Mark("".into(), 0..0, None));
                                ime(&mut s, Call::Key);
                            }
                        }
                    } else if action == 1 && mode != Mode::Preview {
                        let Some(Effect::Read(id)) = clipboard(&mut s, Paste) else {
                            panic!()
                        };
                        s.handle(0, Event::Pasted(id, Some(ch.to_string())));
                    } else {
                        s.handle(0, Event::Insert(ch.to_string()));
                    }
                    if mode != Mode::Preview && action != 5 {
                        expected.push(ch);
                    }
                }
                assert_eq!(read(&mut s).0, expected);
                s.handle(0, Event::Mode(Mode::Source));
                s.handle(0, Event::Front(false));
                until(&mut s, |_, m| m == "Saved").await;
                if action == 2 && before != expected {
                    s.handle(0, Event::Command(Undo));
                    until(&mut s, |_, m| m == "Saved").await;
                    expected = before;
                    assert_eq!(read(&mut s).0, expected);
                }
            }
            if round % 3 == 1 {
                mark(&mut s, "候");
                drop(active_host);
                until(&mut s, |_, m| m.contains("paused")).await;
                commit(&mut s, "候");
                assert_eq!(s.refused().next(), Some("候"));
                active_host = f.start();
                until(&mut s, |_, m| m.contains("Not saved")).await;
                s.handle(0, Event::Command(Edge(Forward, false)));
                s.handle(0, Event::Command(PutRefused));
                expected.push('候');
                until(&mut s, |_, m| m == "Saved").await;
            }
            let _host = active_host;
            let delayed = next() % 2 == 0;
            slow.store(delayed, Ordering::SeqCst);
            s.handle(0, Event::Command(Edge(Forward, false)));
            for i in 0..1 + next() % 5 {
                let ch = char::from_u32(0x4e00 + i).unwrap();
                s.handle(0, Event::Insert(ch.to_string()));
                expected.push(ch);
                if next() % 2 == 0 {
                    s.handle(0, Event::Front(false));
                }
            }
            assert_eq!(read(&mut s).0, expected);
            s.handle(0, Event::Close);
            assert_eq!(
                decision(&mut s, if delayed { 1000 } else { 1 }).await,
                Effect::Quit
            );
            task.await.unwrap();
            drop(s);
            slow.store(false, Ordering::SeqCst);
            // Offline inspection marks everything "perhaps". Only opening
            // against the host can tell which records really have the mark.
            let (app, task) = connected(&front);
            let mut opening = app.open(at(doc), true).unwrap();
            let start = opening.start().await.unwrap();
            let actual = start.text.to_string();
            if !delayed {
                assert_eq!(expected, actual);
                assert!(start.earlier.is_empty());
            }
            for ch in expected.chars() {
                let mut copies = 0;
                for kept in &start.earlier {
                    for word in &kept.words {
                        let count = word.come.matches(ch).count();
                        if count != 0 && actual.contains(ch) {
                            assert!(kept.perhaps, "round {round}, unmarked {ch}");
                        }
                        copies += count;
                    }
                }
                let present = actual.matches(ch).count();
                assert!(
                    present <= 1 && copies <= 1 && present + copies >= 1,
                    "round {round}, {ch}: {present}/{copies}"
                );
            }
            opening.close(start.earlier).await.unwrap();
            app.shutdown();
            task.await.unwrap();
        }
    })
}
#[test]
fn writing_list_pointer_and_oversize_paste() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "- one").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Mode(Mode::Source));
        s.handle(0, Event::Command(Edge(Forward, false)));
        s.handle(0, Event::Command(Enter));
        s.handle(0, Event::Insert("two".into()));
        s.handle(0, Event::Front(false));
        until(&mut s, |_, m| m == "Saved").await;
        assert_eq!(read(&mut s).0, "- one\n- two");
        s.handle(0, Event::Press(64., 49., 3, false));
        s.handle(0, Event::Release);
        let Some(Effect::Write(id, line)) = clipboard(&mut s, Copy) else {
            panic!()
        };
        assert_eq!(line, "- one\n");
        s.handle(0, Event::Taken(id, true));
        let Some(Effect::Read(id)) = clipboard(&mut s, Paste) else {
            panic!()
        };
        s.handle(0, Event::Pasted(id, Some("x".repeat((1 << 20) + 1))));
        assert_eq!(read(&mut s).0, "- one\n- two");
        assert!(read(&mut s).1.contains("too large"));
        let Some(Effect::Write(id, _)) = clipboard(&mut s, Cut) else {
            panic!()
        };
        s.handle(0, Event::Mode(Mode::Preview));
        s.handle(0, Event::Taken(id, true));
        s.handle(0, Event::Mode(Mode::Source));
        assert_eq!(read(&mut s).0, "- one\n- two");
        close(&mut s, task).await;
    })
}

#[test]
fn caret_survives_surface_eviction_and_scale_change() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "hello").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Front(true));
        display(&mut s);
        s.handle(0, Event::Resize(960., 640., 2.));
        assert!(s.panels()[3].dirty);
        let mut cx = Context::from_waker(Waker::noop());
        s.poll(9_900, &mut cx);
        s.poll(10_000, &mut cx);
        assert_eq!(s.next_wake(), None);
        assert!(s.panels()[3].frame.is_some());
        close(&mut s, task).await;
    })
}
#[test]
fn leave_late_commit_is_filtered_on_reopen() {
    use common::relay::*;
    use std::sync::{Mutex, mpsc};
    run(async {
        // The relay owns the complete request. Release it a second
        // after the deadline, even though the writing client has gone.
        let mut f = Fixture::initialized();
        let (release, gate) = mpsc::channel();
        let gate = Mutex::new(Some(gate));
        let received = Arc::new(tokio::sync::Notify::new());
        let notify = received.clone();
        let (front, _) = behind(&mut f, move |text| {
            if method(text) == "doc.edit"
                && let Some(wait) = gate.lock().unwrap().take()
            {
                notify.notify_one();
                let time = wait.recv_timeout(common::WAIT).unwrap();
                assert_eq!(time, 2000);
            }
            Fate::Pass
        });
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (mut witness, observer) = window(&f, doc);
        until(&mut witness, |_, m| m == "Saved").await;
        let (mut s, task) = window(&front, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Insert("late".into()));
        s.handle(0, Event::Close);
        received.notified().await;
        assert_eq!(s.poll(999, &mut Context::from_waker(Waker::noop())), None);
        assert_eq!(decision(&mut s, 1000).await, Effect::Quit);
        task.await.unwrap();
        drop(s);
        let home = front.base.path().join("client");
        let saved = Files::open(&home).unwrap().saved(f.repo, at(doc)).unwrap();
        assert_eq!(saved.texts[0].words[0].come, "late");
        release.send(2000).unwrap();
        until_time(&mut witness, 2000, |text, _| text == "latebody").await;
        close(&mut witness, observer).await;
        let (mut s, task) = window(&front, doc);
        until(&mut s, |t, _| !t.is_empty()).await;
        assert_eq!(read(&mut s), ("latebody".into(), "Saved".into()));
        close(&mut s, task).await;
        drop(s);
        assert!(
            Files::open(home)
                .unwrap()
                .saved(f.repo, at(doc))
                .unwrap()
                .texts
                .is_empty()
        );
    })
}
#[test]
fn stale_presentation_cannot_cancel_removing_the_preview() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "text").await;
        let (mut s, task) = window(&f, doc);
        until(&mut s, |_, m| m == "Saved").await;
        s.handle(0, Event::Mode(Mode::Split));
        display(&mut s);
        s.handle(0, Event::Press(550., 50., 1, false));
        assert!(!s.panels()[0].dirty, "preview click dirtied source");
        s.handle(0, Event::Command(SelectAll));
        let mut pixels = vec![0; 480 * 572 * 4];
        let picture = s.panels()[1];
        s.draw(PanelId::Right, &mut pixels, 480).unwrap();
        s.handle(0, Event::Mode(Mode::Live));
        s.presented(picture);
        assert!(s.panels()[1].dirty);
        display(&mut s);
        assert!(!s.marked());
        close(&mut s, task).await;
    })
}

// The CLI's output module is private. Compile just its pure conversion
// functions so the test exercises both implementations without exporting CLI internals.
#[test]
fn every_scalar_agrees_with_terminal_except_desktop_invisibles() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("terminal");
    let source = include_str!("../src/cli/output.rs");
    let functions =
        &source[source.find("pub fn printable(").unwrap()..source.find("#[cfg(test)]").unwrap()];
    let mut compiler = Command::new("rustc")
        .args(["--edition=2024", "-Adead_code", "-", "-o"])
        .arg(&exe)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = compiler.stdin.take().unwrap();
    input.write_all(functions.as_bytes()).unwrap();
    input
        .write_all(
            br#"
        fn main(){
            let all:String=(char::MIN..=char::MAX).collect();
            print!("{}",printable(&all));
        }
    "#,
        )
        .unwrap();
    drop(input);
    assert!(compiler.wait().unwrap().success());
    let result = Command::new(exe).output().unwrap();
    assert!(result.status.success());
    let expected = String::from_utf8(result.stdout)
        .unwrap()
        .replace('\n', r"\u{a}")
        .replace('\t', r"\u{9}");
    let mut expected = expected;
    // Desktop single-line controls and link hints also spell zero-width
    // characters and Unicode line and paragraph separators.
    for c in ('\u{200b}'..='\u{200d}')
        .chain('\u{2028}'..='\u{2029}')
        .chain('\u{2060}'..='\u{206f}')
        .chain(['\u{feff}'])
    {
        expected = expected.replace(c, &c.escape_unicode().to_string());
    }
    let all: String = (char::MIN..=char::MAX).collect();
    assert!(deve_shell::printable(&all) == expected);
}

async fn widget(s: &mut Shell, role: Role, name: &str) {
    let mut calls = 0;
    poll_fn(|cx| {
        calls += 1;
        assert!(calls <= 2048, "waiting for {name}");
        s.poll(0, cx);
        if s.accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == role && n.label() == Some(name))
        {
            return Poll::Ready(());
        }
        if s.next_wake() == Some(0) {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}

#[test]
fn pressed_row_follows_id() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut author, "body").await;
        let dir = make(
            &f,
            &mut author,
            3,
            NodeKind::Dir,
            NodeId::ROOT,
            "B",
            &[last],
        )
        .await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        widget(&mut s, Role::TreeItem, "B").await;
        s.handle(0, Event::Press(34., 90., 1, false));
        make(&f, &mut author, 4, NodeKind::Dir, NodeId::ROOT, "A", &[dir]).await;
        widget(&mut s, Role::TreeItem, "A").await;
        s.handle(0, Event::Release);
        let ax = s.accessibility();
        let focused = &ax.nodes.iter().find(|(id, _)| *id == ax.focus).unwrap().1;
        assert_eq!(focused.label(), Some("B"));
        assert_eq!(focused.is_expanded(), Some(true));
        display(&mut s);
        s.handle(0, Event::Key(deve_shell::KeyPress::Escape));
        until(&mut s, |text, _| text == "body").await;
        close(&mut s, task).await;
    })
}

fn open_row(s: &mut Shell, i: usize) {
    s.handle(0, Event::CommandPress(50., 90. + 26. * i as f32));
    s.handle(0, Event::Release);
}
async fn active_tab(s: &mut Shell, name: &str) {
    let mut calls = 0;
    poll_fn(|cx| {
        assert!(s.subscriptions() <= 4);
        calls += 1;
        assert!(calls <= 1024, "opening {name}");
        s.poll(0, cx);
        if s.accessibility().nodes.iter().any(|(_, n)| {
            n.role() == Role::Tab && n.label() == Some(name) && n.is_selected() == Some(true)
        }) && read(s).1 == "Saved"
        {
            return Poll::Ready(());
        }
        if s.next_wake() == Some(0) {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}
const TITLES: [&str; 8] = ["A", "B", "C", "D", "E", "F", "G", "H"];
#[test]
fn eight_tabs_keep_named_ranges_and_top_lines() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let mut docs = vec![];
        let mut base = vec![];
        let text = Box::leak(
            (0..90)
                .map(|i| format!("**paragraph{i}**\n\n"))
                .collect::<String>()
                .into_boxed_str(),
        );
        for (i, title) in TITLES.iter().enumerate() {
            let n = 10 * i as u16;
            let doc = make(&f, &mut p, n + 1, NodeKind::Doc, NodeId::ROOT, title, &base).await;
            let last = splice(&f, &mut p, n + 2, node(doc), doc, (0, 0), text).await;
            base = vec![last];
            docs.push((doc, last))
        }
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(docs[0].0), vec![]).unwrap();
        widget(&mut s, Role::TreeItem, "H").await;
        let mut tops = vec![];
        let initial = s.target();
        for (i, title) in TITLES.iter().enumerate() {
            open_row(&mut s, i);
            active_tab(&mut s, title).await;
            assert_eq!(s.subscriptions(), (i + 2).min(4));
            if i == 0 {
                assert_eq!(initial, s.target())
            }
            s.handle(0, Event::Mode(Mode::Source));
            s.handle(0, Event::Command(SelectAll));
            s.handle(0, Event::Scroll(0., -100000.));
            s.handle(0, Event::Scroll(0., 400. + i as f32 * 100.));
            tops.push(read(&mut s).0.lines().next().unwrap().to_string());
        }
        assert_eq!(
            s.input(0, initial, Call::Insert("late".into(), None)),
            Answer::None
        );
        for (i, (doc, last)) in docs.into_iter().enumerate() {
            let n = i as u16 * 10;
            let last = splice(&f, &mut p, n + 3, node(doc), last, (0, 0), "!").await;
            splice(&f, &mut p, n + 4, node(doc), last, (5, 0), "~").await;
        }
        for (i, title) in TITLES.iter().enumerate() {
            open_row(&mut s, i);
            active_tab(&mut s, title).await;
            if i == 0 {
                assert_ne!(initial, s.target())
            }
            assert!(s.offset().unwrap().0 > 100.);
            assert_eq!(read(&mut s).0.lines().next().unwrap(), tops[i], "{i}");
            let Some(Effect::Write(ticket, value)) = clipboard(&mut s, Copy) else {
                panic!("selection {i}")
            };
            assert_eq!(value, format!("{}~{}", &text[..4], &text[4..]), "{i}");
            s.handle(0, Event::Taken(ticket, true));
        }
        close(&mut s, task).await;
    })
}
#[test]
fn refused_text_pins_a_place_and_wait_can_be_cancelled() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let mut docs = vec![];
        for (i, title) in TITLES[..4].iter().enumerate() {
            let base = docs.last().copied().into_iter().collect::<Vec<_>>();
            docs.push(
                make(
                    &f,
                    &mut p,
                    1 + i as u16,
                    NodeKind::Doc,
                    NodeId::ROOT,
                    title,
                    &base,
                )
                .await,
            )
        }
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(docs[0]), vec![]).unwrap();
        widget(&mut s, Role::TreeItem, "D").await;
        for (i, title) in TITLES[..3].iter().enumerate() {
            open_row(&mut s, i);
            active_tab(&mut s, title).await;
            refuse(&mut s, title);
        }
        open_row(&mut s, 3);
        for _ in 0..4 {
            s.poll(0, &mut Context::from_waker(Waker::noop()));
        }
        assert!(
            s.accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Cancel Opening"))
        );
        s.handle(0, Event::Key(deve_shell::KeyPress::Escape));
        for (i, title) in TITLES[..3].iter().enumerate() {
            open_row(&mut s, i);
            assert_eq!(s.refused().next(), Some(*title));
        }
        close(&mut s, task).await;
    })
}

#[path = "desktop_shell/tree.rs"]
mod tree;
#[test]
fn desktop_drafts_without_layout() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut peer, "body").await;
        let home = f.base.path().join("client");
        desktop::seed(&f, peer, &home, at(doc)).await;
        drop(host);
        let files = Files::open(home).unwrap();
        let fonts = deve_shell::Fonts::new(vec![]).unwrap();
        let mut shell = fonts.start_page(
            deve_shell::Lang {
                locale: deve_shell::Locale::En,
                platform: deve_shell::Platform::Macos,
            },
            str::cmp,
        );
        shell.welcome(vec![], false);
        for job in [
            deve_shell::Scan::Refresh,
            deve_shell::Scan::Read(f.repo, at(doc)),
        ] {
            let f = files.clone();
            let result = tokio::task::spawn_blocking(move || job.run(&f))
                .await
                .unwrap();
            shell.inventory(None, std::sync::Arc::new(result));
        }
        let tree = shell.accessibility();
        for label in [
            "previous",
            "Copy · Kept texts 1 · previous",
            "May be in the document already",
        ] {
            assert!(
                tree.nodes.iter().any(|(_, n)| n.label() == Some(label)),
                "{label}"
            )
        }
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, n)| n.label().is_some_and(|s| s.starts_with("Discard")))
        );
    });
}
fn inventory_picture(files: &Files, case: &str) {
    use deve_shell::{Font, Fonts, Lang, Locale, Platform, Scan};
    use std::io::Write;
    let output = std::env::var_os("DEVE_RECOVERY_PICTURES").map(std::path::PathBuf::from);
    let faces = std::env::var_os("DEVE_SHELL_FONT")
        .into_iter()
        .map(|p| Font {
            data: Arc::new(std::fs::read(p).unwrap()),
            index: 0,
        })
        .collect();
    let fonts = Fonts::new(faces).unwrap();
    let snapshot = Arc::new(Scan::Refresh.run(files));
    for (locale, lang) in [(Locale::En, "en"), (Locale::ZhCn, "zh")] {
        let mut s = fonts.start_page(
            Lang {
                locale,
                platform: Platform::Macos,
            },
            str::cmp,
        );
        s.welcome(vec![], false);
        s.handle(0, Event::Resize(1140., 660., 1.));
        s.inventory(None, snapshot.clone());
        for (dark, theme) in [(false, "light"), (true, "dark")] {
            s.handle(0, Event::Appearance(dark, false));
            let p = s.panels()[PanelId::Recovery as usize];
            let r = p.frame.unwrap();
            let mut pixels = vec![0; 4 * r.width as usize * r.height as usize];
            s.draw(p.id, &mut pixels, r.width as u32).unwrap();
            s.presented(p);
            if let Some(dir) = &output {
                let mut out = std::io::BufWriter::new(
                    std::fs::File::create(dir.join(format!("{lang}-{theme}-{case}.ppm"))).unwrap(),
                );
                writeln!(out, "P6\n{} {}\n255", r.width, r.height).unwrap();
                for pixel in pixels.chunks_exact(4) {
                    out.write_all(&pixel[..3]).unwrap();
                }
            }
        }
        if locale == Locale::En {
            if case == "refusal" {
                assert!(
                    s.accessibility()
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some("Dismiss"))
                );
                let records = files.rejected().unwrap();
                assert_eq!(records.len(), 1);
                let r = s
                    .accessibility()
                    .nodes
                    .into_iter()
                    .find(|(_, n)| n.label() == Some("Dismiss"))
                    .unwrap()
                    .1
                    .bounds()
                    .unwrap();
                s.handle(
                    1,
                    Event::Press(r.x0 as f32 + 4., r.y0 as f32 + 4., 1, false),
                );
                let job = s.scan().unwrap();
                assert_eq!(job, Scan::Dismiss(records[0].path().into()));
                job.run(files);
                assert!(files.rejected().unwrap().is_empty());
            } else {
                assert!(
                    s.accessibility()
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some("once"))
                );
            }
        }
    }
}
