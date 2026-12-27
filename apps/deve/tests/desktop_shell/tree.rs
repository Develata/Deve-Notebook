use super::*;
use deve_shell::KeyPress as K;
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
fn records(f: &Fixture) -> usize {
    Files::open(f.base.path().join("client"))
        .unwrap()
        .commands(f.repo)
        .unwrap()
        .entries
        .len()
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
