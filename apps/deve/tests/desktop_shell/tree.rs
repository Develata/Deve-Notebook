use super::*;
use deve_shell::KeyPress as K;
#[test]
fn stationary_link_needs_the_presented_address() {
    run(async {
        for replace in [false, true] {
            for pressed in [false, true] {
                let f = Fixture::initialized();
                let host = f.start();
                let (mut peer, _) = host.client().await;
                let prefix = "[one](https://one.example)\n\n[two](";
                let (doc, rev) = make_doc(
                    &f,
                    &mut peer,
                    "[one](https://one.example)\n\n[two](https://two.example)\n\nend",
                )
                .await;
                let (mut s, task) = window(&f, doc);
                until(&mut s, |_, m| m == "Saved").await;
                s.handle(0, Event::Mode(Mode::Preview));
                let r = s
                    .accessibility()
                    .nodes
                    .into_iter()
                    .find(|(_, n)| n.role() == Role::TextRun && n.value() == Some("two"))
                    .unwrap()
                    .1
                    .bounds()
                    .unwrap();
                let (x, y) = (r.x0 as f32 + 4., (r.y0 + r.y1) as f32 / 2.);
                s.handle(0, Event::Hover(x, y, true));
                assert!(has(&mut s, Role::Label, "https://two.example"));
                display(&mut s);
                if pressed {
                    s.handle(0, Event::LinkDown(x, y, false))
                }
                let (span, change, next) = if replace {
                    (
                        (prefix.len() as u32, 19),
                        "https://new.example",
                        "https://new.example",
                    )
                } else {
                    (
                        (0, 0),
                        "[new](https://new.example)\n\n",
                        "https://one.example",
                    )
                };
                splice(&f, &mut peer, 4, node(doc), rev, span, change).await;
                widget(&mut s, Role::Label, next).await;
                if pressed {
                    display(&mut s)
                } else {
                    s.handle(1, Event::LinkDown(x, y, false))
                }
                s.handle(2, Event::LinkUp(x, y, true));
                assert!(!matches!(
                    s.poll(2, &mut Context::from_waker(Waker::noop())),
                    Some(Effect::Open(_))
                ));
                s.handle(3, Event::Hover(x, y, true));
                display(&mut s);
                s.handle(4, Event::LinkDown(x, y, false));
                s.handle(4, Event::LinkUp(x, y, true));
                assert_eq!(
                    s.poll(4, &mut Context::from_waker(Waker::noop())),
                    Some(Effect::Open(next.into()))
                );
                close(&mut s, task).await
            }
        }
    });
}

fn click(s: &mut Shell, x: f32, y: f32) {
    s.handle(0, Event::Press(x, y, 1, false));
    s.handle(0, Event::Release)
}
fn key(s: &mut Shell, k: K) {
    s.handle(0, Event::Key(k))
}
fn name(s: &mut Shell, text: &str) {
    let id = s.target();
    assert_eq!(
        ime(s, Call::Insert(text.into(), None)),
        Answer::Done,
        "{text}"
    );
    key(s, K::Enter);
    assert_eq!(
        s.input(0, id, Call::Insert("late".into(), None)),
        Answer::None
    )
}
fn new(s: &mut Shell, doc: bool, text: &str) {
    click(s, if doc { 190. } else { 228. }, 56.);
    name(s, text)
}
fn has(s: &mut Shell, role: Role, name: &str) -> bool {
    s.accessibility()
        .nodes
        .iter()
        .any(|(_, n)| n.role() == role && n.label() == Some(name))
}
async fn at_root(s: &mut Shell, name: &str) {
    let mut calls = 0;
    poll_fn(|cx| {
        calls += 1;
        assert!(calls <= 2048, "waiting for {name} at the root");
        s.poll(0, cx);
        let nodes = s.accessibility().nodes;
        let level = |name| {
            nodes
                .iter()
                .find(|(_, n)| n.role() == Role::TreeItem && n.label() == Some(name))
                .map(|(_, n)| n.level())
        };
        if level(name).is_some_and(|at| Some(at) == level("folder")) {
            return Poll::Ready(());
        }
        if s.next_wake() == Some(0) {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}
async fn settled(s: &mut Shell, name: &str) {
    widget(s, Role::TreeItem, name).await;
    poll_fn(|cx| {
        s.poll(0, cx);
        if s.accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Label && n.label().is_some_and(|l| l.contains(" · ")))
        {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    display(s)
}
#[test]
fn tree_field_and_drag() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut peer, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "page.md").await;
        click(&mut s, 190., 56.);
        let field = s.target();
        s.handle(0, Event::Insert("..".into()));
        key(&mut s, K::Enter);
        assert_eq!(field, s.target());
        assert!(has(
            &mut s,
            Role::Label,
            "This name cannot be used. Choose another one."
        ));
        key(&mut s, K::Escape);
        new(&mut s, false, "folder");
        settled(&mut s, "folder").await;
        new(&mut s, true, "second");
        active_tab(&mut s, "second").await;
        settled(&mut s, "second").await;
        key(&mut s, K::Down);
        key(&mut s, K::Down);
        key(&mut s, K::Down);
        key(&mut s, K::Enter);
        assert_eq!(ime(&mut s, Call::Selected), Answer::Range(0..6));
        mark(&mut s, "字");
        commit(&mut s, "字");
        key(&mut s, K::Enter);
        settled(&mut s, "字").await;
        active_tab(&mut s, "字").await;
        for cancel in [true, false] {
            s.handle(0, Event::Press(44., 145., 1, false));
            s.handle(0, Event::Drag(44., 93.));
            if cancel {
                key(&mut s, K::Escape)
            }
            s.handle(0, Event::Release);
        }
        let mut turns = 0;
        poll_fn(|cx| {
            turns += 1;
            assert!(turns < 512);
            s.poll(0, cx);
            if !has(&mut s, Role::TreeItem, "字") && !has(&mut s, Role::TreeItem, "… 字") {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        click(&mut s, 40., 91.);
        settled(&mut s, "字").await;
        key(&mut s, K::Down);
        key(&mut s, K::Delete);
        widget(&mut s, Role::Button, "Put Back").await;
        display(&mut s);
        click(&mut s, 892., 625.);
        settled(&mut s, "字").await;
        close(&mut s, task).await;
    })
}

#[test]
fn review_delete_requires_choice() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut p, "body").await;
        make(&f, &mut p, 9, NodeKind::Doc, NodeId::ROOT, "z", &[last]).await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "z").await;
        focus_row(&mut s, "page.md");
        key(&mut s, K::Delete);
        widget(&mut s, Role::Button, "Put Back").await;
        assert!(!s.enabled(Paste));
        let chosen = |s: &mut Shell| {
            s.accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::TreeItem && n.is_selected() == Some(true))
        };
        assert!(!chosen(&mut s));
        key(&mut s, K::Delete);
        assert!(has(&mut s, Role::TreeItem, "z"));
        key(&mut s, K::Down);
        assert!(chosen(&mut s));
        close(&mut s, task).await;
    });
}
#[test]
fn review_small_drag_is_click() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut p, "body").await;
        make(&f, &mut p, 9, NodeKind::Doc, NodeId::ROOT, "z", &[last]).await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "z").await;
        s.handle(0, Event::Press(40., 120., 1, false));
        s.handle(0, Event::Drag(41., 121.));
        s.handle(0, Event::Release);
        assert!(!s.navigating());
        close(&mut s, task).await;
    });
}
#[test]
fn review_late_create_keeps_target() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut p, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "page.md").await;
        until(&mut s, |_, m| m == "Saved").await;
        let target = s.target();
        new(&mut s, true, "new");
        key(&mut s, K::Escape);
        mark(&mut s, "ni");
        settled(&mut s, "new").await;
        assert!(s.marked_text());
        assert_eq!(s.target(), target);
        assert!(has(&mut s, Role::Button, "Open"));
        close(&mut s, task).await;
    });
}

/// The shell takes what it is told about its commands before it takes the tree.
/// A slow window finds the end of the creation in front of a tree without it.
#[test]
fn a_creation_that_ends_before_the_first_tree_is_opened() {
    use common::relay::{Fate, behind, method};
    run(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |s| match method(s).as_str() {
            "doc.create" => Fate::Hold,
            _ => Fate::Pass,
        });
        let host = f.start();
        let (mut author, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut author, "body").await;
        let (app, task) = connect_at(&front, f.base.path().join("client"));
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "page.md").await;
        new(&mut s, true, "once");
        while !seen.methods().iter().any(|m| m == "doc.create") {
            s.poll(
                0,
                &mut std::task::Context::from_waker(std::task::Waker::noop()),
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        drop(s);
        task.abort();
        let _ = task.await;
        assert_eq!(records(&f), 1);

        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        // Nobody asks this window until its answer, the tree without the document
        // and the change that brings it have all come.
        let (app, seer) = connect_at(&f, f.base.path().join("observer"));
        let mut watch = Shell::new(app, at(doc), vec![]).unwrap();
        widget(&mut watch, Role::TreeItem, "once").await;
        close(&mut watch, seer).await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        active_tab(&mut s, "once").await;
        close(&mut s, task).await;
    });
}

#[test]
fn offer_preserves_status_and_expires() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut p, "body").await;
        make(&f, &mut p, 9, NodeKind::Doc, NodeId::ROOT, "z", &[last]).await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "z").await;
        until(&mut s, |_, m| m == "Saved").await;
        focus_row(&mut s, "z");
        key(&mut s, K::Delete);
        widget(&mut s, Role::Button, "Put Back").await;
        key(&mut s, K::Escape);
        let bar = |s: &mut Shell| {
            let r = s.panels()[PanelId::Status as usize].frame.unwrap();
            let mut b = vec![0; r.width as usize * r.height as usize * 4];
            s.draw(PanelId::Status, &mut b, r.width as u32).unwrap();
            b
        };
        let before = bar(&mut s);
        s.handle(0, Event::Insert("b".into()));
        assert!(bar(&mut s) != before);
        s.handle(9999, Event::Wake);
        assert!(has(&mut s, Role::Button, "Put Back"));
        s.handle(10000, Event::Wake);
        assert!(!has(&mut s, Role::Button, "Put Back"));
        close(&mut s, task).await;
    });
}
#[test]
fn review_hidden_tree_needs_real_present() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut p, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "page.md").await;
        new(&mut s, false, "folder");
        widget(&mut s, Role::TreeItem, "folder").await;
        key(&mut s, K::Sidebar);
        widget(&mut s, Role::Label, "Done").await;
        display(&mut s);
        close(&mut s, task).await;
        drop(s);
        assert_eq!(records(&f), 0);
    })
}
#[test]
fn review_restore_is_explicit() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, base) = make_doc(&f, &mut p, "body").await;
        let dir = make(&f, &mut p, 3, NodeKind::Dir, NodeId::ROOT, "From", &[base]).await;
        let item = make(&f, &mut p, 4, NodeKind::Doc, node(dir), "inner", &[dir]).await;
        make(&f, &mut p, 5, NodeKind::Dir, NodeId::ROOT, "Other", &[item]).await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        let (other, t2) = connect_at(&f, f.base.path().join("observer"));
        let mut o = Shell::new(other, at(doc), vec![]).unwrap();
        for w in [&mut s, &mut o] {
            settled(w, "From").await;
        }
        click(&mut s, 40., 92.);
        focus_row(&mut s, "inner");
        key(&mut s, K::Delete);
        widget(&mut s, Role::Button, "Put Back").await;
        focus_row(&mut o, "From");
        key(&mut o, K::Delete);
        widget(&mut o, Role::Button, "Put Back").await;
        click(&mut s, 892., 625.);
        widget(&mut s, Role::Button, "Dismiss").await;
        assert!(s.accessibility().nodes.iter().any(|(_, n)| {
            n.label()
                .is_some_and(|l| l.contains("inner") && l.contains("Put Back"))
        }));
        display(&mut s);
        click(&mut s, 890., 625.);
        assert!(has(
            &mut s,
            Role::Label,
            "Choose another folder for “inner”."
        ));
        key(&mut s, K::Escape);
        click(&mut s, 40., 92.);
        assert!(!has(
            &mut s,
            Role::Label,
            "Choose another folder for “inner”."
        ));
        close(&mut o, t2).await;
        close(&mut s, task).await;
    })
}
#[test]
fn review_present_only_tree() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut p, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "page.md").await;
        new(&mut s, false, "folder");
        widget(&mut s, Role::TreeItem, "folder").await;
        key(&mut s, K::Sidebar);
        widget(&mut s, Role::Label, "Done").await;
        key(&mut s, K::Sidebar);
        let p = s.panels()[PanelId::Status as usize];
        let r = p.frame.unwrap();
        let mut b = vec![0; r.width as usize * r.height as usize * 4];
        s.draw(p.id, &mut b, r.width as u32).unwrap();
        s.presented(p);
        close(&mut s, task).await;
        drop(s);
        assert_eq!(records(&f), 1);
    })
}
#[test]
fn review_steering() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, last) = make_doc(&f, &mut p, "body").await;
        make(
            &f,
            &mut p,
            3,
            NodeKind::Doc,
            NodeId::ROOT,
            "z\u{202e}a",
            &[last],
        )
        .await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        settled(&mut s, "page.md").await;
        let safe = deve_shell::printable("z\u{202e}a");
        assert!(has(&mut s, Role::TreeItem, &safe));
        focus_row(&mut s, &safe);
        key(&mut s, K::Delete);
        widget(&mut s, Role::Button, "Put Back").await;
        assert!(
            s.accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Label
                    && n.label().is_some_and(|l| l.contains(&safe)))
        );
        close(&mut s, task).await;
    })
}
fn records(f: &Fixture) -> usize {
    Files::open(f.base.path().join("client"))
        .unwrap()
        .commands(f.repo)
        .unwrap()
        .entries
        .len()
}
#[test]
fn stay_keeps_open_tabs() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut p, "body").await;
        let (mut s, t) = window(&f, doc);
        active_tab(&mut s, "page.md").await;
        key(&mut s, K::Sidebar);
        widget(&mut s, Role::TreeItem, "page.md").await;
        let home = f.base.path().join("client");
        common::mode(&home, 0o500);
        new(&mut s, false, "given");
        s.handle(0, Event::Close);
        assert_eq!(decision(&mut s, 0).await, Effect::Stay);
        common::mode(&home, 0o700);
        assert!(has(&mut s, Role::Tab, "page.md"));
        assert_eq!(read(&mut s).0, "body");
        display(&mut s);
        close(&mut s, t).await;
    })
}
#[test]
fn quit_names_each_failed_tree_write() {
    use common::relay::{Fate, behind, method};
    run(async {
        for abandon in [false, true] {
            let mut f = Fixture::initialized();
            let arrived = Arc::new(tokio::sync::Notify::new());
            let note = arrived.clone();
            let (front, _) = behind(&mut f, move |text| {
                if method(text) == "doc.create" {
                    note.notify_one();
                    Fate::Hold
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let (mut p, _) = host.client().await;
            let _ = make_doc(&f, &mut p, "body").await;
            let (app, task) = connected(&front);
            let mut s = Shell::repository(
                app,
                BranchId::MAIN,
                None,
                vec![],
                deve_shell::Lang {
                    locale: deve_shell::Locale::En,
                    platform: deve_shell::Platform::Macos,
                },
                str::cmp,
            )
            .unwrap();
            widget(&mut s, Role::TreeItem, "page.md").await;
            let home = front.base.path().join("client");
            if abandon {
                new(&mut s, true, "held");
                arrived.notified().await;
                s.poll(10000, &mut Context::from_waker(Waker::noop()));
                assert!(has(&mut s, Role::Button, "Do Not Wait"));
            }
            common::mode(&home, 0o500);
            if abandon {
                s.handle(10000, Event::Press(900., 625., 1, false));
                s.handle(10000, Event::Release);
            } else {
                new(&mut s, true, "given");
                widget(&mut s, Role::Button, "Dismiss").await;
                new(&mut s, false, "another");
            }
            s.handle(10000, Event::Resize(640., 640., 1.));
            for name in if abandon {
                vec!["held"]
            } else {
                vec!["given", "another"]
            } {
                s.handle(10000, Event::Close);
                assert_eq!(decision(&mut s, 10000).await, Effect::Stay);
                let warning = if abandon { "Do Not Wait" } else { "New" };
                let side = s.panels()[PanelId::Sidebar as usize].frame.unwrap();
                assert!(side.y + side.height <= 610.);
                assert!(
                    s.accessibility()
                        .nodes
                        .iter()
                        .any(|(_, n)| n.role() == Role::Label
                            && n.label().is_some_and(|m| m.contains(name)
                                && m.contains(warning)
                                && m.contains("not saved")))
                );
                s.handle(10000, Event::Close);
                assert_eq!(decision(&mut s, 10000).await, Effect::Stay);
                display(&mut s);
            }
            common::mode(&home, 0o700);
            close(&mut s, task).await;
            drop(s);
            assert_eq!(records(&front), usize::from(abandon));
        }
    })
}
#[test]
fn quit_needs_each_tabs_own_frame() {
    use common::relay::{Fate, behind, method};
    run(async {
        for count in 2..=3 {
            let mut f = Fixture::initialized();
            let (front, _) = behind(&mut f, |text| {
                if method(text) == "undo.intent" {
                    Fate::Hold
                } else {
                    Fate::Pass
                }
            });
            let host = f.start();
            let (mut p, _) = host.client().await;
            let mut docs = Vec::new();
            for (i, title) in TITLES[..count].iter().enumerate() {
                let base: Vec<_> = docs.last().copied().into_iter().collect();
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
                );
            }
            let (app, task) = connected(&front);
            let mut s = Shell::new(app, at(docs[0]), vec![]).unwrap();
            widget(&mut s, Role::TreeItem, TITLES[count - 1]).await;
            for (i, title) in TITLES[..count].iter().enumerate() {
                open_row(&mut s, i);
                active_tab(&mut s, title).await;
                s.handle(0, Event::Insert((*title).into()));
                s.handle(0, Event::Front(false));
                until(&mut s, |_, m| m == "Saved").await;
            }
            for i in 0..count {
                open_row(&mut s, i);
                assert!(s.enabled(Undo));
                s.handle(0, Event::Command(Undo));
            }
            let mut now = 0;
            let mut seen = Vec::new();
            let front_tab = s.target();
            for _ in 0..count {
                s.handle(now, Event::Close);
                now += 1000;
                assert_eq!(decision(&mut s, now).await, Effect::Stay);
                assert_eq!(s.subscriptions(), count + 1);
                assert!(read(&mut s).1.contains("Close again"));
                let tab = s.target();
                if seen.is_empty() {
                    assert_eq!(tab, front_tab);
                }
                assert!(!seen.contains(&tab));
                seen.push(tab);
                display(&mut s);
            }
            // A fresh command in the last opening invalidates just its own answer.
            assert!(s.enabled(Redo));
            s.handle(now, Event::Command(Redo));
            s.handle(now, Event::Close);
            now += 1000;
            assert_eq!(decision(&mut s, now).await, Effect::Stay);
            assert_eq!(s.target(), *seen.last().unwrap());
            assert!(read(&mut s).1.contains("Close again"));
            display(&mut s);
            s.handle(now, Event::Close);
            assert_eq!(decision(&mut s, now + 1000).await, Effect::Quit);
            task.await.unwrap();
        }
    });
}
#[test]
fn refused_end_requires_frame_and_dismissal() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut p, "body").await;
        for phase in 0..3 {
            let (app, task) = connected(&f);
            let mut s = Shell::new(app, at(doc), vec![]).unwrap();
            settled(&mut s, "page.md").await;
            if phase == 0 {
                new(&mut s, true, "page.md")
            }
            widget(&mut s, Role::Button, "Dismiss").await;
            if phase != 0 {
                display(&mut s)
            }
            if phase != 1 {
                click(&mut s, 902., 626.)
            }
            assert_eq!(has(&mut s, Role::Button, "Dismiss"), phase != 2);
            close(&mut s, task).await;
            drop(s);
            assert_eq!(records(&f), usize::from(phase != 2));
        }
    })
}

// No application is launched. Stop only our isolated shell child. Its
// current-thread driver cannot send while the publishing thread syncs.
#[test]
fn command_crash_boundaries() {
    use common::relay::{Fate, behind, method};
    use std::{env, fs, os::unix::process::CommandExt, process::Command, time::Instant};
    run(async {
        if let Ok(stage) = env::var("SHELL_CRASH_STAGE") {
            let base = std::path::PathBuf::from(env::var_os("TREE_HOME").unwrap());
            let mut f = Fixture::empty();
            f.store = base.join("store");
            f.run = base.join("run");
            f.device = base.join("device");
            let doc = OpId(fs::read(base.join("doc")).unwrap().try_into().unwrap());
            let (app, _) = connect_at(&f, base.join("client"));
            let mut s = Shell::new(app, at(doc), vec![]).unwrap();
            settled(&mut s, "page.md").await;
            new(&mut s, true, "once");
            if stage == "before" {
                std::thread::park_timeout(common::WAIT);
                panic!("not stopped");
            }
            std::future::pending::<()>().await;
        }
        for stage in ["before", "sent", "committed"] {
            let mut f = Fixture::initialized();
            let (_front, seen) = behind(&mut f, move |s| match method(s).as_str() {
                "doc.create" if stage == "sent" => Fate::Hold,
                "doc.create" => Fate::Lose,
                "request.status" => Fate::Hold,
                _ => Fate::Pass,
            });
            let host = f.start();
            let (mut author, _) = host.client().await;
            let (doc, last) = make_doc(&f, &mut author, "body").await;
            fs::write(f.base.path().join("doc"), doc.0).unwrap();
            let mut cmd = Command::new(env::current_exe().unwrap());
            cmd.arg0("deve-ipc-test")
                .args(["--exact", "tree::command_crash_boundaries", "--nocapture"])
                .env("SHELL_CRASH_STAGE", stage)
                .env("TREE_HOME", f.base.path());
            let child = common::Running::spawn(cmd);
            let home = f.base.path().join("client");
            let end = Instant::now() + common::WAIT;
            if stage == "before" {
                common::until(end, || {
                    fs::read_dir(&home).is_ok_and(|mut es| {
                        es.any(|e| e.unwrap().path().extension().is_some_and(|s| s == "tree"))
                    })
                });
                assert!(!seen.methods().iter().any(|m| m == "doc.create"));
            } else {
                common::until(end, || seen.methods().iter().any(|m| m == "doc.create"));
                if stage == "committed" {
                    let (app, task) = connect_at(&f, f.base.path().join("observer"));
                    let mut watch = Shell::new(app, at(doc), vec![]).unwrap();
                    widget(&mut watch, Role::TreeItem, "once").await;
                    close(&mut watch, task).await;
                }
            }
            drop(child);
            assert_eq!(records(&f), 1, "{stage}");
            if stage == "sent" {
                inventory_picture(&Files::open(&home).unwrap(), "pending");
            }
            make(
                &f,
                &mut author,
                8,
                NodeKind::Dir,
                NodeId::ROOT,
                "elsewhere",
                &[last],
            )
            .await;
            let (app, task) = connected(&f);
            let mut s = Shell::new(app, at(doc), vec![]).unwrap();
            active_tab(&mut s, "once").await;
            settled(&mut s, "once").await;
            assert_eq!(
                s.accessibility()
                    .nodes
                    .iter()
                    .filter(|(_, n)| n.role() == Role::TreeItem && n.label() == Some("once"))
                    .count(),
                1
            );
            close(&mut s, task).await;
            drop(s);
            assert_eq!(records(&f), 0, "{stage}");
        }
    })
}

fn focus_row(s: &mut Shell, title: &str) {
    for _ in 0..40 {
        let a = s.accessibility();
        if a.nodes
            .iter()
            .any(|(id, n)| *id == a.focus && n.role() == Role::TreeItem && n.label() == Some(title))
        {
            return;
        }
        key(s, K::Tab(false));
    }
    panic!("missing control {title}");
}
fn invariant(s: &mut Shell) {
    let a = s.accessibility();
    assert_eq!(a.nodes.iter().filter(|(id, _)| *id == a.focus).count(), 1);
    assert!(s.subscriptions() <= 4)
}
#[test]
fn mixed_window_model() {
    run(async {
        for seed in [8347u32, 63351] {
            eprintln!("window seed {seed}");
            let f = Fixture::initialized();
            let mut host = f.start();
            let (mut p, _) = host.client().await;
            let mut base = vec![];
            let mut docs = vec![];
            for (i, title) in TITLES[..5].iter().chain(["Z", "folder"].iter()).enumerate() {
                let kind = if i == 6 { NodeKind::Dir } else { NodeKind::Doc };
                let id = make(&f, &mut p, 1 + i as u16, kind, NodeId::ROOT, title, &base).await;
                docs.push(id);
                base = vec![id];
            }
            drop(p);
            let (app, task) = connected(&f);
            let mut s = Shell::new(app, at(docs[0]), vec![]).unwrap();
            settled(&mut s, "Z").await;
            let mut expected = std::array::from_fn::<_, 5, _>(|_| String::new());
            let mut state = seed;
            let mut order = vec![0];
            let mut extra = "Z";
            // Shuffle a bag so even short histories cover all operations.
            let mut actions = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
            let mut pick = |n: usize| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 12) as usize % n
            };
            for i in 1..actions.len() {
                actions.swap(i, pick(i + 1));
            }
            for a in actions {
                let mut i = pick(5);
                eprintln!("seed {seed} action {a} row {i}");
                open_row(&mut s, i + 1);
                active_tab(&mut s, TITLES[i]).await;
                if !order.contains(&i) {
                    order.push(i)
                }
                if a % 3 == 0 {
                    let back = pick(2) == 0;
                    let n = order.len();
                    let at = order.iter().position(|x| *x == i).unwrap();
                    i = order[(at + if back { n - 1 } else { 1 }) % n];
                    key(&mut s, K::Cycle(back));
                    active_tab(&mut s, TITLES[i]).await;
                }
                assert_eq!(read(&mut s).0, expected[i]);
                invariant(&mut s);
                let word = format!("字{a}");
                s.handle(0, Event::Command(Edge(Forward, false)));
                s.handle(0, Event::Insert(word.clone()));
                expected[i].push_str(&word);
                s.handle(0, Event::Front(false));
                active_tab(&mut s, TITLES[i]).await;
                assert_eq!(read(&mut s).0, expected[i]);
                match a {
                    0 | 1 => {
                        focus_row(&mut s, extra);
                        key(&mut s, K::Enter);
                        extra = if extra == "Z" { "ZZ" } else { "Z" };
                        name(&mut s, extra);
                        settled(&mut s, extra).await;
                    }
                    2 => {
                        s.handle(0, Event::Press(40., 248., 1, false));
                        s.handle(0, Event::Drag(40., 92.));
                        s.handle(0, Event::Release);
                        until(&mut s, |_, m| m == "Saved").await;
                        poll_fn(|cx| {
                            s.poll(0, cx);
                            if !has(&mut s, Role::TreeItem, extra)
                                && !has(&mut s, Role::TreeItem, &format!("… {extra}"))
                            {
                                Poll::Ready(())
                            } else {
                                Poll::Pending
                            }
                        })
                        .await;
                        click(&mut s, 40., 92.);
                        settled(&mut s, extra).await;
                        s.handle(0, Event::Press(40., 119., 1, false));
                        s.handle(0, Event::Drag(40., 410.));
                        s.handle(0, Event::Release);
                        // The receipt can come before the change of the tree. The row then
                        // has no mark any more and is still in the folder.
                        at_root(&mut s, extra).await;
                        settled(&mut s, extra).await;
                        click(&mut s, 40., 92.);
                        assert!(has(&mut s, Role::TreeItem, extra));
                    }
                    3 => {
                        focus_row(&mut s, extra);
                        key(&mut s, K::Delete);
                        widget(&mut s, Role::Button, "Put Back").await;
                        display(&mut s);
                        click(&mut s, 892., 625.);
                        settled(&mut s, extra).await;
                    }
                    4 => {
                        drop(host);
                        until(&mut s, |_, m| m.contains("paused")).await;
                        host = f.start();
                        active_tab(&mut s, TITLES[i]).await;
                    }
                    10 => {
                        s.handle(0, s.binding("⌘K", false).unwrap());
                        s.handle(0, Event::Insert(TITLES[i].into()));
                        assert!(has(&mut s, Role::ListBoxOption, TITLES[i]));
                        key(&mut s, K::Enter);
                        active_tab(&mut s, TITLES[i]).await;
                    }
                    11 => {
                        let offset = s.offset();
                        s.handle(0, Event::Appearance(true, false));
                        s.handle(0, Event::Appearance(false, true));
                        assert_eq!(offset, s.offset());
                    }
                    12 | 13 => {
                        s.handle(0, Event::Insert("\n\n# Chapter\n\n[Read](#chapter)".into()));
                        s.handle(0, Event::Mode(Mode::Preview));
                        if a == 12 {
                            s.handle(0, s.binding("⇧⌘O", false).unwrap());
                            assert!(has(&mut s, Role::ListBoxOption, "Chapter"));
                            key(&mut s, K::Enter);
                        } else {
                            let r = s
                                .accessibility()
                                .nodes
                                .into_iter()
                                .find(|(_, n)| {
                                    n.role() == Role::TextRun && n.value() == Some("Read")
                                })
                                .unwrap()
                                .1
                                .bounds()
                                .unwrap();
                            let (x, y) = (r.x0 as f32 + 4., (r.y0 + r.y1) as f32 / 2.);
                            s.handle(0, Event::Hover(x, y, true));
                            assert!(s.pointing());
                            display(&mut s);
                            s.handle(0, Event::LinkDown(x, y, false));
                            s.handle(0, Event::LinkUp(x, y, true));
                            assert!(!s.pointing());
                        }
                        s.handle(0, Event::Mode(Mode::Live));
                        s.handle(0, Event::Command(SelectAll));
                        s.handle(0, Event::Insert(expected[i].clone()));
                        s.handle(0, Event::Front(false));
                        active_tab(&mut s, TITLES[i]).await;
                    }
                    5..=9 if order.len() > 1 => {
                        key(&mut s, K::Close);
                        order.retain(|&x| x != i);
                        poll_fn(|cx| {
                            s.poll(0, cx);
                            if has(&mut s, Role::Tab, TITLES[i]) {
                                Poll::Pending
                            } else {
                                Poll::Ready(())
                            }
                        })
                        .await;
                    }
                    _ => {}
                }
                invariant(&mut s);
            }
            // A single window deadline covers all three edited openings.
            for i in 0..3 {
                open_row(&mut s, i + 1);
                active_tab(&mut s, TITLES[i]).await;
                s.handle(0, Event::Command(Edge(Forward, false)));
                s.handle(0, Event::Insert("!".into()));
                expected[i].push('!');
            }
            let home = f.base.path().join("client");
            common::mode(&home, 0o500);
            s.handle(0, Event::Close);
            assert_eq!(decision(&mut s, 1000).await, Effect::Stay);
            common::mode(&home, 0o700);
            s.handle(1001, Event::Close);
            assert_eq!(decision(&mut s, 2001).await, Effect::Quit);
            task.await.unwrap();
            drop(s);
            let (app, task) = connected(&f);
            let mut s = Shell::new(app, at(docs[0]), vec![]).unwrap();
            settled(&mut s, extra).await;
            for (i, title) in TITLES[..5].iter().enumerate() {
                open_row(&mut s, i + 1);
                active_tab(&mut s, title).await;
                invariant(&mut s);
                assert_eq!(read(&mut s).0, expected[i], "seed {seed} {title}");
            }
            close(&mut s, task).await;
        }
    })
}

#[test]
fn field_clipboard_is_bound_to_one_edit() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut p, "body").await;
        let (app, task) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        active_tab(&mut s, "page.md").await;
        focus_row(&mut s, "page.md");
        key(&mut s, K::Enter);
        assert!(s.enabled(Cut));
        let Some(Effect::Write(ticket, word)) = clipboard(&mut s, Cut) else {
            panic!("field cut")
        };
        assert_eq!(word, "page.md");
        s.handle(0, Event::Taken(ticket, true));
        assert_eq!(ime(&mut s, Call::Selected), Answer::Range(0..0));
        let Some(Effect::Read(ticket)) = clipboard(&mut s, Paste) else {
            panic!("field paste")
        };
        key(&mut s, K::Escape);
        click(&mut s, 190., 56.);
        s.handle(0, Event::Pasted(ticket, Some("late".into())));
        assert_eq!(ime(&mut s, Call::Selected), Answer::Range(0..0));
        key(&mut s, K::Escape);
        assert_eq!(read(&mut s).0, "body");
        close(&mut s, task).await;
    })
}

#[test]
fn one_deadline_for_three_dirty_documents_and_tree() {
    use common::relay::{Fate, behind, method};
    run(async {
        let mut f = Fixture::initialized();
        let arrived = Arc::new(tokio::sync::Notify::new());
        let notify = arrived.clone();
        let (front, _) = behind(&mut f, move |text| {
            if method(text) == "doc.edit" {
                notify.notify_one();
                Fate::Hold
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let mut docs = vec![];
        for (i, title) in TITLES[..3].iter().enumerate() {
            let base = docs.last().copied().into_iter().collect::<Vec<_>>();
            docs.push(
                make(
                    &f,
                    &mut peer,
                    1 + i as u16,
                    NodeKind::Doc,
                    NodeId::ROOT,
                    title,
                    &base,
                )
                .await,
            );
        }
        let (app, task) = connected(&front);
        let mut s = Shell::new(app, at(docs[0]), vec![]).unwrap();
        widget(&mut s, Role::TreeItem, "C").await;
        for (i, title) in TITLES[..3].iter().enumerate() {
            open_row(&mut s, i);
            active_tab(&mut s, title).await;
        }
        // Once an edit is in flight the connection need not answer any
        // more opens. All three openings are resident before typing.
        for (i, title) in TITLES[..3].iter().enumerate() {
            open_row(&mut s, i);
            s.handle(0, Event::Insert((*title).into()));
        }
        assert_eq!(s.subscriptions(), 4);
        s.handle(100, Event::Close);
        arrived.notified().await;
        assert_eq!(s.poll(1099, &mut Context::from_waker(Waker::noop())), None);
        assert_eq!(s.subscriptions(), 4);
        assert_eq!(decision(&mut s, 1100).await, Effect::Quit);
        task.await.unwrap();
        drop(s);
        let disk = Files::open(front.base.path().join("client")).unwrap();
        for (i, doc) in docs.into_iter().enumerate() {
            let backup = disk.saved(f.repo, at(doc)).unwrap();
            assert_eq!(backup.texts[0].words[0].come, TITLES[i]);
        }
    })
}
#[test]
fn rename_survives_remote_delete_without_following_its_neighbour() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut p, _) = host.client().await;
        let (doc, base) = make_doc(&f, &mut p, "body").await;
        make(&f, &mut p, 3, NodeKind::Doc, NodeId::ROOT, "z", &[base]).await;
        let (app, t) = connected(&f);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        let (other, t2) = connect_at(&f, f.base.path().join("observer"));
        let mut o = Shell::new(other, at(doc), vec![]).unwrap();
        for w in [&mut s, &mut o] {
            active_tab(w, "page.md").await;
            focus_row(w, "page.md");
        }
        key(&mut s, K::Enter);
        s.handle(0, Event::Insert("保留".into()));
        let target = s.target();
        key(&mut o, K::Delete);
        widget(&mut o, Role::Button, "Put Back").await;
        until(&mut s, |_, m| m.contains("trash")).await;
        key(&mut s, K::Enter);
        assert_eq!(s.target(), target);
        assert_eq!(
            ime(&mut s, Call::Text(0..2)),
            Answer::Text("保留".into(), 0..2)
        );
        assert!(has(&mut s, Role::Tab, "page.md"));
        key(&mut s, K::Escape);
        assert!(has(&mut s, Role::TreeItem, "z"));
        assert!(!has(&mut s, Role::TreeItem, "保留"));
        close(&mut s, t).await;
        close(&mut o, t2).await;
    })
}

#[test]
fn only_a_durable_command_can_be_abandoned() {
    use common::relay::{Fate, behind, method};
    run(async {
        let mut f = Fixture::initialized();
        let arrived = Arc::new(tokio::sync::Notify::new());
        let note = arrived.clone();
        let (front, _) = behind(&mut f, move |text| {
            if method(text) == "doc.create" {
                note.notify_one();
                Fate::Hold
            } else {
                Fate::Pass
            }
        });
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let (doc, _) = make_doc(&f, &mut peer, "body").await;
        let (app, task) = connected(&front);
        let mut s = Shell::new(app, at(doc), vec![]).unwrap();
        active_tab(&mut s, "page.md").await;
        new(&mut s, true, "held");
        assert!(!has(&mut s, Role::Button, "Do Not Wait"));
        assert!(has(&mut s, Role::Label, "… held"));
        arrived.notified().await;
        s.poll(0, &mut Context::from_waker(Waker::noop()));
        s.poll(9999, &mut Context::from_waker(Waker::noop()));
        assert!(!has(&mut s, Role::Button, "Do Not Wait"));
        s.poll(10000, &mut Context::from_waker(Waker::noop()));
        assert!(has(&mut s, Role::Button, "Do Not Wait"));
        assert!(has(
            &mut s,
            Role::Label,
            "Deve will stop sending this command. It may still take effect."
        ));
        s.handle(10000, Event::Press(900., 625., 1, false));
        s.handle(10000, Event::Release);
        poll_fn(|cx| {
            s.poll(10000, cx);
            if has(
                &mut s,
                Role::Label,
                "No longer waiting. Deve will check the result when it reconnects.",
            ) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        close(&mut s, task).await;
    })
}
#[test]
fn link_ends_naming_before_sidebar_hides() {
    run(async {
        for width in [800., 960.] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut peer, _) = host.client().await;
            let (doc,rev)=make_doc(&f,&mut peer,"start of a text that is long enough to pass the sidebar on its way to the [other](other) end\n\nx").await;
            make(
                &f,
                &mut peer,
                3,
                NodeKind::Doc,
                NodeId::ROOT,
                "other",
                &[rev],
            )
            .await;
            let (app, task) = connected(&f);
            let mut s = Shell::new(app, at(doc), vec![]).unwrap();
            settled(&mut s, "other").await;
            until(&mut s, |_, m| m == "Saved").await;
            s.handle(0, Event::Resize(width, 640., 1.));
            click(&mut s, 192., 55.);
            s.handle(0, Event::Insert("half".into()));
            assert!(s.naming());
            let mut hit = None;
            'search: for y in (40..400).step_by(5) {
                for x in (268..width as i32).step_by(5) {
                    s.handle(0, Event::Hover(x as f32, y as f32, true));
                    if s.pointing() {
                        hit = Some((x as f32, y as f32));
                        break 'search;
                    }
                }
            }
            let (x, y) = hit.expect("link outside sidebar");
            display(&mut s);
            s.handle(1, Event::LinkDown(x, y, false));
            s.handle(2, Event::LinkUp(x, y, true));
            until(&mut s, |t, m| t.is_empty() && m == "Saved").await;
            ime(&mut s, Call::Key);
            commit(&mut s, " first line");
            ime(&mut s, Call::Key);
            key(&mut s, K::Enter);
            assert!(read(&mut s).0.starts_with(" first line"));
            assert!(!s.naming());
            if !has(&mut s, Role::TreeItem, "other") {
                click(&mut s, 92., 20.)
            }
            settled(&mut s, "half").await;
            assert!(!has(&mut s, Role::TreeItem, "half first line"));
            close(&mut s, task).await;
        }
    });
}
