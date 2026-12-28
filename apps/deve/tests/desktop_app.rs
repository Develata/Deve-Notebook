//! Main-thread AppKit harness. Never activate, order in, or enter NSApp.run.
#[cfg(target_os = "macos")]
#[allow(dead_code)]
mod common;
#[cfg(target_os = "macos")]
#[path = "common/desktop.rs"]
mod desktop;

fn main() {
    // SAFETY: only this isolated test process, before starting any threads.
    #[cfg(target_os = "macos")]
    #[allow(unsafe_code)]
    unsafe {
        libc::umask(0o077);
    }
    let mut args = libtest_mimic::Arguments::from_args();
    args.test_threads = Some(1);
    #[cfg(target_os = "macos")]
    let tests = cases::trials();
    #[cfg(not(target_os = "macos"))]
    let tests = vec![];
    libtest_mimic::run(&args, tests).exit();
}

#[cfg(target_os = "macos")]
mod cases {
    use super::{
        common::{
            self, Fixture,
            cli::{configure, root},
            reads::{Peer, make, node, splice},
            spawned::Spawner,
        },
        desktop,
    };
    use deve_desktop::{Application, Options};
    use deve_model::{BranchId, NodeId, NodeKind, OpId};
    use deve_shell::{
        Command::*,
        MenuAction::{self, *},
        Mode, Role,
    };
    use libtest_mimic::Trial;
    use std::{
        cell::Cell,
        fs,
        rc::Rc,
        time::{Duration, Instant},
    };

    pub fn trials() -> Vec<Trial> {
        vec![
            Trial::test("desktop_outline", || {
                desktop_outline();
                Ok(())
            }),
            Trial::test("desktop_commands", || {
                desktop_commands();
                Ok(())
            }),
            Trial::test("desktop_theme", || {
                desktop_theme();
                Ok(())
            }),
            Trial::test("desktop_link", || {
                desktop_link();
                Ok(())
            }),
            Trial::test("desktop_tree", || {
                desktop_tree();
                Ok(())
            }),
            Trial::test("desktop_tree_resend", || {
                desktop_tree_resend();
                Ok(())
            }),
            Trial::test("desktop_tabs", || {
                desktop_tabs();
                Ok(())
            }),
            Trial::test("desktop_last_frame", || {
                desktop_last_frame();
                Ok(())
            }),
            Trial::test("made_input_traces", || {
                made_input_traces();
                Ok(())
            }),
            Trial::test("desktop_typing", || {
                desktop_typing();
                Ok(())
            }),
            Trial::test("desktop_clipboard", || {
                desktop_clipboard();
                Ok(())
            }),
            Trial::test("desktop_modes", || {
                desktop_modes();
                Ok(())
            }),
            Trial::test("desktop_read_only", || {
                desktop_read_only();
                Ok(())
            }),
            Trial::test("desktop_saved", || {
                desktop_saved();
                Ok(())
            }),
            Trial::test("desktop_leave", || {
                desktop_leave();
                Ok(())
            }),
            Trial::test("desktop_open_document", || {
                open_document();
                Ok(())
            }),
            Trial::test("desktop_opening", || {
                opening();
                Ok(())
            }),
            Trial::test("desktop_idle", || {
                idle();
                Ok(())
            }),
        ]
    }

    fn page() -> (Fixture, Spawner, NodeId, OpId) {
        page_with("中文")
    }
    fn page_with(text: &'static str) -> (Fixture, Spawner, NodeId, OpId) {
        let mut f = Fixture::initialized();
        configure(&f, &f.store, &f.repo.0);
        let device = root(&f).join("device");
        fs::rename(&f.device, &device).unwrap();
        f.device = device;
        let mut data = None;
        common::async_test(async {
            let host = f.start();
            let (mut p, _) = host.client().await;
            let doc = make(&f, &mut p, 1, NodeKind::Doc, NodeId::ROOT, "page.md", &[]).await;
            let rev = splice(&f, &mut p, 2, node(doc), doc, (0, 0), text).await;
            data = Some((node(doc), rev));
        });
        let (doc, rev) = data.unwrap();
        let spawner = Spawner::new(f.base.path());
        (f, spawner, doc, rev)
    }

    fn options(f: &Fixture, spawner: &Spawner, doc: NodeId) -> Options {
        Options {
            root: root(f),
            program: spawner.exe.clone(),
            runtime: Some(f.run.clone()),
            store: f.store.clone(),
            doc: Some(doc),
        }
    }

    fn cli(f: &Fixture, spawner: &Spawner) {
        use deve_app::cli::{Env, run};
        let command = f.command(&["repo", "status"]);
        let env = Env {
            args: command.get_args().map(Into::into).collect(),
            exe: Ok(spawner.exe.clone()),
            store: None,
            out: Box::new(std::io::sink()),
            err: Box::new(std::io::sink()),
            ..Env::product()
        };
        assert_eq!(run(env), 0);
        assert_eq!(spawner.pids().len(), 1);
    }

    async fn peer(f: &Fixture) -> Peer {
        let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
        let mut p = Peer::connect(
            io,
            &deve_protocol::limits::HostLimits::default(),
            f.repo,
            f.instance(),
        )
        .await
        .unwrap();
        p.call(&common::host::hello()).await.unwrap();
        p
    }

    fn until(app: &Application, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !done() {
            assert!(Instant::now() < deadline, "desktop deadline");
            app.turn(Duration::from_millis(50));
        }
    }

    fn wait(app: &Application, role: Role, value: &str) {
        until(app, || {
            app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == role && n.value().or_else(|| n.label()) == Some(value))
        });
    }
    fn close(app: Application) {
        app.close();
        until(&app, || app.done());
    }

    fn start(options: Options, now: &Rc<Cell<u64>>) -> Application {
        let clock = now.clone();
        let app = Application::new(options, false, move || clock.get()).unwrap();
        wait(&app, Role::TextRun, "中文");
        app.visibility(true, true, 1.);
        app
    }
    fn status(app: &Application) -> String {
        app.tree()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Status)
            .unwrap()
            .1
            .label()
            .unwrap()
            .into()
    }
    fn body(app: &Application) -> String {
        app.tree()
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::TextRun)
            .map(|(_, n)| n.value().unwrap())
            .collect()
    }
    fn menu(app: &Application, action: MenuAction) {
        assert!(app.perform(action), "{action:?}");
    }

    fn settled(app: &Application, name: &str) {
        wait(app, Role::TreeItem, name);
        until(app, || {
            !app.tree().nodes.iter().any(|(_, n)| {
                n.role() == Role::Label && n.label().is_some_and(|s| s.contains(" · "))
            })
        });
        app.display();
    }
    fn create(app: &Application, doc: bool, name: &str) {
        app.click(if doc { 192. } else { 228. }, 55., 1);
        app.insert(name, None);
        app.binding(36, false, false);
    }
    fn desktop_tree() {
        let (f, p, doc, last) = page();
        let mut opts = options(&f, &p, doc);
        opts.doc = None;
        let app = Application::new(opts, false, || 0).unwrap();
        app.visibility(true, true, 1.);
        settled(&app, "page.md");
        assert_eq!(app.subscriptions(), 1);
        create(&app, false, "folder");
        settled(&app, "folder");
        create(&app, true, "second");
        settled(&app, "second");
        wait(&app, Role::Tab, "second");
        app.binding(48, false, false);
        for _ in 0..3 {
            app.binding(125, false, false)
        }
        app.binding(36, false, false);
        app.mark("字");
        app.insert("字", None);
        app.binding(36, false, false);
        settled(&app, "字");
        wait(&app, Role::Tab, "字");
        app.drag_row(145., 92.);
        until(&app, || {
            app.tree()
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::TreeItem)
                .count()
                == 2
        });
        app.click(40., 92., 1);
        settled(&app, "字");
        app.binding(125, false, false);
        app.binding(51, true, false);
        wait(&app, Role::Button, "Put Back");
        app.display();
        app.click(896., 625., 1);
        settled(&app, "字");
        common::async_test(async {
            make(
                &f,
                &mut peer(&f).await,
                90,
                NodeKind::Dir,
                NodeId::ROOT,
                "another",
                &[last],
            )
            .await;
        });
        settled(&app, "another");
        close(app)
    }
    fn desktop_tree_resend() {
        use common::relay::{Fate, behind, method};
        let (mut f, p, doc, last) = page();
        let (front, seen) = behind(&mut f, |s| match method(s).as_str() {
            "doc.create" => Fate::Lose,
            "request.status" => Fate::Hold,
            _ => Fate::Pass,
        });
        cli(&f, &p);
        let mut opts = options(&f, &p, doc);
        opts.runtime = Some(front.run.clone());
        let app = start(opts, &Rc::default());
        settled(&app, "page.md");
        create(&app, true, "once");
        until(&app, || {
            seen.methods().iter().any(|m| m == "request.status")
        });
        drop(app);
        common::async_test(async {
            make(
                &f,
                &mut peer(&f).await,
                90,
                NodeKind::Dir,
                NodeId::ROOT,
                "another",
                &[last],
            )
            .await;
        });
        let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
        app.visibility(true, true, 1.);
        wait(&app, Role::Tab, "once");
        settled(&app, "another");
        assert_eq!(
            app.tree()
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::TreeItem && n.label() == Some("once"))
                .count(),
            1
        );
        create(&app, true, "once");
        wait(&app, Role::Button, "Dismiss");
        app.display();
        drop(app);
        let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
        app.visibility(true, true, 1.);
        wait(&app, Role::Button, "Dismiss");
        app.display();
        app.click(900., 625., 1);
        until(&app, || {
            !app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Dismiss"))
        });
        close(app)
    }
    fn desktop_commands() {
        let (f, p, doc, _) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        settled(&app, "page.md");
        assert!(app.shortcut("k", 40));
        app.insert("PAGE", None);
        wait(&app, Role::ListBoxOption, "page.md");
        app.binding(53, false, false);
        app.mark("字");
        menu(&app, Palette(true));
        app.insert("select-all", None);
        app.binding(36, false, false);
        menu(&app, Edit(Copy));
        assert_eq!(app.clipboard().as_deref(), Some("字中文"));
        app.key();
        app.command("moveToEndOfDocument:");
        app.command("deleteToBeginningOfLine:");
        assert_eq!(body(&app), "");
        menu(&app, New(NodeKind::Doc));
        app.insert("name", None);
        assert!(!app.perform(Key(deve_shell::KeyPress::Delete)));
        app.command("deleteToBeginningOfLine:");
        app.binding(53, false, false);
        wait(&app, Role::TreeItem, "page.md");
        menu(&app, View(Mode::Preview));
        assert!(!app.perform(Edit(Paste)));
        menu(&app, Palette(true));
        app.insert("paste", None);
        app.binding(36, false, false);
        assert!(
            app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::ListBoxOption && n.is_disabled())
        );
        app.binding(53, false, false);
        close(app)
    }
    fn desktop_outline() {
        let (f, p, doc, _) = page_with("中文\n\n# First\n\n## Second\n\nend");
        let app = start(options(&f, &p, doc), &Rc::default());
        menu(&app, Outline);
        for name in ["First", "Second"] {
            wait(&app, Role::ListBoxOption, name);
        }
        app.binding(125, false, false);
        app.binding(36, false, false);
        app.insert("X", None);
        menu(&app, View(Mode::Source));
        assert!(body(&app).contains("X## Second"), "{}", body(&app));
        menu(&app, Pin);
        wait(&app, Role::ListBoxOption, "First");
        app.display();
        close(app)
    }
    fn desktop_theme() {
        let (f, p, doc, _) = page();
        let now = Rc::new(Cell::new(0));
        let app = start(options(&f, &p, doc), &now);
        settled(&app, "page.md");
        let before = app.pixels().unwrap();
        let bar = app.status_pixels().unwrap();
        let held = app.hold_surfaces();
        app.appearance(true, false);
        app.display();
        app.appearance(false, true);
        app.appearance(true, true);
        app.display();
        drop(held);
        now.set(100);
        app.tick();
        app.display();
        assert!(before != app.pixels().unwrap());
        assert!(bar != app.status_pixels().unwrap());
        assert_eq!(body(&app), "中文");
        close(app)
    }
    fn desktop_link() {
        let (f, p, doc, _) = page_with("中文\n\n[Example](https://example.org)");
        let app = start(options(&f, &p, doc), &Rc::default());
        menu(&app, View(Mode::Preview));
        let r = app
            .tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.role() == Role::TextRun && n.value() == Some("Example"))
            .unwrap()
            .1
            .bounds()
            .unwrap();
        let (x, y) = (r.x0 + 6., (r.y0 + r.y1) / 2.);
        app.click(x, y, 1);
        assert!(app.opened().is_empty());
        app.command_click(x, y);
        assert_eq!(app.opened(), ["https://example.org"]);
        close(app)
    }
    fn desktop_tabs() {
        let (f, p, doc, last) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        settled(&app, "page.md");
        menu(&app, View(Mode::Source));
        menu(&app, Edit(SelectAll));
        for title in ["a", "b", "c", "d", "e", "f", "g"] {
            create(&app, true, title);
            wait(&app, Role::Tab, title);
            wait(&app, Role::Status, "Saved");
            settled(&app, title);
            assert!(app.subscriptions() <= 4);
            app.insert(title, None);
            app.front(false);
            wait(&app, Role::Status, "Saved");
        }
        assert_eq!(app.subscriptions(), 4);
        common::async_test(async {
            let mut peer = peer(&f).await;
            let last = splice(&f, &mut peer, 90, doc, last, (0, 0), "!").await;
            splice(&f, &mut peer, 91, doc, last, (2, 0), "~").await;
        });
        app.binding(48, false, true);
        wait(&app, Role::TextRun, "!中~文");
        menu(&app, Edit(Copy));
        assert_eq!(app.clipboard().as_deref(), Some("中~文"));
        assert!(app.shortcut("w", 13));
        wait(&app, Role::TextRun, "g");
        assert!(!app.done());
        close(app)
    }
    fn desktop_last_frame() {
        let (f, p, doc, _) = page();
        let now = Rc::new(Cell::new(0));
        let app = start(options(&f, &p, doc), &now);
        app.display();
        app.insert("$x$", None);
        app.command("moveLeft:");
        app.display();
        let before = app.pixels().unwrap();
        let held = app.hold_surfaces();
        now.set(10);
        app.insert("a", None);
        now.set(30);
        app.insert("b", None);
        app.display();
        assert_eq!(app.pixels().unwrap(), before);
        assert_eq!(app.activity().1, Some(47));
        drop(held);
        now.set(47);
        app.tick();
        app.display();
        let last = app.pixels().unwrap();
        assert!(last != before);
        assert!(body(&app).contains("xab"));
        let due = app.activity().1.unwrap();
        assert!(due <= 130, "{due}");
        now.set(due);
        app.tick();
        app.display();
        assert!(last != app.pixels().unwrap());
        close(app);
    }

    fn made_input_traces() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/desktop_app/made");
        let mut traces = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        assert!(!traces.is_empty());
        if let Some(raw) = std::env::var_os("DEVE_REPLAY") {
            traces.push(raw.into());
        }
        let good = fs::read_to_string(root.join("ranges.jsonl")).unwrap();
        for bad in [
            good.replace("[4,5]", "[3,5]"),
            good.replace("😀你好", "😀错"),
        ] {
            assert_ne!(bad, good);
            let text = "中a😀be\u{301}文";
            let (f, p, doc, _) = page_with(text);
            let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
            wait(&app, Role::TextRun, text);
            assert!(app.replay(&bad).is_err(), "accepted a corrupted trace");
            close(app);
        }
        for path in traces {
            let lines = fs::read_to_string(&path).unwrap();
            let text = "中a😀be\u{301}文";
            let (f, p, doc, _) = page_with(text);
            let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
            wait(&app, Role::TextRun, text);
            app.visibility(true, true, 1.);
            app.replay(&lines)
                .unwrap_or_else(|e| panic!("{path:?} {e}"));
            if !app.done() {
                close(app);
            }
        }
    }
    fn desktop_typing() {
        let (f, p, doc, rev) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        app.command("moveRight:");
        let caret = app.caret();
        common::async_test(async {
            splice(&f, &mut peer(&f).await, 3, doc, rev, (0, 0), "!").await;
        });
        wait(&app, Role::TextRun, "!中文");
        assert!(app.caret().0 > caret.0);
        assert!(app.marked_probe());
        app.insert("bad", Some((0, 1)));
        app.command("unknown:");
        app.insert("a", None);
        app.front(false);
        wait(&app, Role::Status, "Saved");
        assert_eq!(body(&app), "!中a文");
        menu(&app, Edit(Undo));
        wait(&app, Role::Status, "Saved");
        assert_eq!(body(&app), "!中文");
        menu(&app, Edit(Redo));
        wait(&app, Role::Status, "Saved");
        close(app);
        let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
        wait(&app, Role::TextRun, "!中a文");
        close(app);
    }

    fn desktop_clipboard() {
        let (f, p, doc, _) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        assert!(!app.perform(Edit(Copy)));
        app.insert("**abc**", None);
        menu(&app, View(Mode::Preview));
        menu(&app, Edit(SelectAll));
        menu(&app, Edit(Copy));
        assert_eq!(app.clipboard().as_deref(), Some("**abc**中文"));
        menu(&app, View(Mode::Source));
        let before = Rc::new(std::cell::RefCell::new(String::new()));
        let seen = before.clone();
        app.before_write(move |tree| {
            *seen.borrow_mut() = tree
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::TextRun)
                .map(|(_, n)| n.value().unwrap())
                .collect();
        });
        menu(&app, Edit(Cut));
        assert_eq!(&*before.borrow(), "**abc**中文");
        assert_eq!(app.clipboard().as_deref(), Some("**abc**中文"));
        assert_eq!(body(&app), "");
        menu(&app, Edit(Paste));
        assert_eq!(body(&app), "**abc**中文");
        wait(&app, Role::Status, "Saved");
        close(app);
    }

    fn desktop_modes() {
        let (f, p, doc, _) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        app.insert("a", None);
        assert!(app.shortcut("/", 44));
        app.insert("b", None);
        menu(&app, View(Mode::Split));
        app.insert("c", None);
        app.display();
        assert!(app.preview_pixels().is_some());
        app.click(740., 52., 1);
        assert!(status(&app).contains("Preview"));
        app.insert("wrong", None);
        menu(&app, View(Mode::Preview));
        app.insert("wrong", None);
        app.display();
        assert!(app.preview_pixels().is_none());
        menu(&app, View(Mode::Live));
        assert_eq!(body(&app), "abc中文");
        close(app);
    }

    fn locked(app: &Application, why: &str) {
        let text = body(app);
        menu(app, Edit(SelectAll));
        menu(app, Edit(Copy));
        for action in [Cut, Paste, Undo, Redo] {
            assert!(!app.perform(Edit(action)));
        }
        for name in [
            "deleteBackward:",
            "insertNewline:",
            "cut:",
            "paste:",
            "undo:",
            "redo:",
        ] {
            app.command(name);
            assert_eq!(body(app), text);
        }
        app.insert("wrong", None);
        assert_eq!(body(app), text);
        assert!(status(app).contains(why), "{}", status(app));
    }

    fn desktop_read_only() {
        let (f, p, doc, _) = page();
        fs::rename(&f.device, f.base.path().join("original")).unwrap();
        deve_app::device::DeviceKey::open_or_create(&f.device).unwrap();
        let app = start(options(&f, &p, doc), &Rc::default());
        locked(&app, "AuthorNotBound");
        close(app);
        let (mut f, p, doc, _) = page();
        // Hold the resumed session at Access::Paused("Settling").
        // Otherwise a reconnect can finish in the middle of the assertions.
        use std::sync::atomic::{AtomicBool, Ordering};
        let cut = AtomicBool::new(false);
        let (front, _) = common::relay::behind(&mut f, move |raw| {
            match common::relay::method(raw).as_str() {
                "hello" => common::relay::Fate::Pass,
                "doc.edit" => {
                    cut.store(true, Ordering::SeqCst);
                    common::relay::Fate::Cut
                }
                _ if cut.load(Ordering::SeqCst) => common::relay::Fate::Hold,
                _ => common::relay::Fate::Pass,
            }
        });
        cli(&f, &p);
        let mut opts = options(&f, &p, doc);
        opts.runtime = Some(front.run.clone());
        let app = start(opts, &Rc::default());
        menu(&app, View(Mode::Preview));
        locked(&app, "Preview");
        menu(&app, View(Mode::Live));
        app.insert("offline", None);
        app.front(false);
        wait(&app, Role::Status, "Checking previous changes…");
        locked(&app, "Checking previous changes…");
        close(app);
    }
    fn desktop_saved() {
        let (f, p, doc, _) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        assert_eq!(status(&app), "Saved");
        app.key();
        app.mark("z");
        assert_eq!(status(&app), "Composing…");
        app.front(false);
        assert_eq!(status(&app), "Composing…");
        let before = app.notifications();
        menu(&app, View(Mode::Source));
        let after = app.notifications();
        assert_eq!(after.0, before.0 + 1);
        assert!(after.1 > before.1);
        app.insert("late", None);
        assert_eq!(body(&app), "z中文");
        let calls = app.activity().2;
        app.key();
        assert!(app.activity().2 > calls);
        app.insert("a", None);
        assert_eq!(body(&app), "za中文");
        assert_eq!(status(&app), "Saving…");
        app.front(false);
        wait(&app, Role::Status, "Saved");
        app.command("deleteBackward:");
        app.command("deleteBackward:");
        assert_eq!(status(&app), "Saving…");
        app.front(false);
        wait(&app, Role::Status, "Saved");
        assert_eq!(body(&app), "中文");
        close(app);
    }

    fn desktop_leave() {
        {
            use std::sync::atomic::{AtomicBool, Ordering};
            let (mut f, p, doc, _) = page();
            let hold = std::sync::Arc::new(AtomicBool::new(false));
            let slow = hold.clone();
            let (front, seen) = common::relay::behind(&mut f, move |raw| {
                if matches!(
                    common::relay::method(raw).as_str(),
                    "undo.intent" | "redo.ops"
                ) && slow.load(Ordering::SeqCst)
                {
                    common::relay::Fate::Hold
                } else {
                    common::relay::Fate::Pass
                }
            });
            cli(&f, &p);
            let mut opts = options(&f, &p, doc);
            opts.runtime = Some(front.run.clone());
            let now = Rc::new(Cell::new(0));
            let app = start(opts, &now);
            app.insert("word", None);
            app.front(false);
            wait(&app, Role::Status, "Saved");
            hold.store(true, Ordering::SeqCst);
            menu(&app, Edit(Undo));
            until(&app, || seen.methods().iter().any(|m| m == "undo.intent"));
            menu(&app, Quit);
            now.set(1000);
            app.tick();
            assert!(status(&app).contains("Close again"));
            assert!(!app.done());
            app.display();
            app.close();
            now.set(2000);
            app.tick();
            until(&app, || app.done());
        }
        for quit in [false, true] {
            let (f, p, doc, _) = page();
            let app = start(options(&f, &p, doc), &Rc::default());
            app.insert("z", None);
            if quit {
                menu(&app, Quit)
            } else {
                app.close()
            }
            until(&app, || app.done());
            drop(app);
            let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
            wait(&app, Role::TextRun, "z中文");
            assert_eq!(status(&app), "Saved");
            close(app);
        }
        let (mut f, p, doc, _) = page();
        let (front, seen) = common::relay::behind(&mut f, |raw| {
            if common::relay::method(raw) == "doc.edit" {
                common::relay::Fate::Hold
            } else {
                common::relay::Fate::Pass
            }
        });
        cli(&f, &p);
        let mut opts = options(&f, &p, doc);
        opts.runtime = Some(front.run.clone());
        let now = Rc::new(Cell::new(0));
        let app = start(opts, &now);
        app.insert("held", None);
        menu(&app, Quit);
        until(&app, || seen.methods().iter().any(|m| m == "doc.edit"));
        now.set(999);
        app.tick();
        assert!(!app.done());
        let home = root(&f).join("desktop/client");
        common::mode(&home, 0o500);
        now.set(1000);
        app.tick();
        until(&app, || status(&app).contains("close again"));
        assert_eq!(body(&app), "held中文");
        common::mode(&home, 0o700);
        app.close();
        now.set(2000);
        app.tick();
        until(&app, || app.done());
        drop(app);
        let saved = deve_client::Files::open(home)
            .unwrap()
            .saved(
                f.repo,
                deve_client::Address {
                    doc,
                    branch: BranchId::MAIN,
                },
            )
            .unwrap();
        assert_eq!(saved.texts[0].words[0].come, "held");
    }

    fn open_document() {
        for join in [false, true] {
            let (f, spawner, doc, rev) = page();
            if join {
                cli(&f, &spawner);
            }
            let app = Application::new(options(&f, &spawner, doc), false, || 0).unwrap();
            assert!(matches!(
                Application::new(options(&f, &spawner, doc), false, || 0),
                Err("Deve is running")
            ));
            wait(&app, Role::TextRun, "中文");
            assert_eq!(spawner.pids().len(), 1);
            assert!(app.pixels().is_none());
            app.visibility(true, true, 1.);
            app.display();
            let pixels = app.pixels().expect("presentation");
            assert!(app.flipped());
            assert_eq!(&pixels[..4], &[252, 250, 246, 255]);
            assert_eq!(&app.status_pixels().unwrap()[..4], &[244, 241, 235, 255]);
            assert_eq!(app.glyphs(), 2);
            assert!(Application::excluded(&root(&f).join("desktop/client")));
            common::async_test(async {
                splice(&f, &mut peer(&f).await, 3, doc, rev, (0, 0), "!").await;
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while body(&app) != "!中文" {
                assert!(Instant::now() < deadline, "no update during tracking");
                app.track(Duration::from_millis(50));
            }
            app.display();
            assert!(app.pixels().unwrap() != pixels);
            assert_eq!(spawner.pids().len(), 1);
            close(app);
        }
    }

    fn store_checks() {
        let (f, spawner, doc, _) = page();
        cli(&f, &spawner);
        fs::rename(&f.store, f.base.path().join("moved")).unwrap();
        let app = Application::new(options(&f, &spawner, doc), false, || 0).unwrap();
        until(&app, || {
            status(&app).contains("StoreMissing") || !body(&app).is_empty()
        });
        assert!(status(&app).contains("StoreMissing"));
        close(app);
        assert_eq!(spawner.pids().len(), 1);
    }

    fn repeated_damage() {
        // Each hello reports damage, then the missing executable ends
        // that attempt. The second report must stop retries.
        let (mut f, spawner, doc, _) = page();
        let (front, seen) =
            common::relay::behind(&mut f, |_| common::relay::Fate::Close(1011, "StoreCorrupt"));
        cli(&f, &spawner);
        let mut opts = options(&f, &spawner, doc);
        opts.runtime = Some(front.run.clone());
        opts.program = f.base.path().join("absent");
        let app = Application::new(opts, false, || 0).unwrap();
        until(&app, || {
            status(&app).contains("StoreCorrupt") || seen.methods().len() > 2
        });
        assert!(status(&app).contains("StoreCorrupt"));
        close(app);
        assert_eq!(seen.methods(), ["hello", "hello"]);
    }

    fn opening() {
        store_checks();
        repeated_damage();
        let (mut f, spawner, doc, _) = page();
        let mut opts = options(&f, &spawner, doc);
        opts.program = f.base.path().join("absent");
        let app = Application::new(opts, false, || 0).unwrap();
        wait(
            &app,
            Role::Status,
            "The deve program is missing. Put it beside deve-desktop.",
        );
        close(app);
        assert!(spawner.pids().is_empty());

        let (front, _seen) = common::relay::behind(&mut f, |text| {
            if common::relay::method(text) == "hello" {
                common::relay::Fate::Pass
            } else {
                common::relay::Fate::Hold
            }
        });
        cli(&f, &spawner);
        let mut opts = options(&f, &spawner, doc);
        opts.runtime = Some(front.run.clone());
        let app = Application::new(opts, false, || 0).unwrap();
        wait(&app, Role::Status, "Loading the document…");
        close(app);

        let home = root(&f).join("desktop/client");
        common::async_test(async {
            desktop::seed(
                &f,
                peer(&f).await,
                &home,
                deve_client::Address {
                    doc,
                    branch: BranchId::MAIN,
                },
            )
            .await;
        });
        common::mode(&home, 0o500);
        let app = Application::new(options(&f, &spawner, doc), false, || 0).unwrap();
        wait(&app, Role::Status, "Reading or saving local backups…");
        close(app);
        common::mode(&home, 0o700);
        assert_eq!(spawner.pids().len(), 1);

        let (f, spawner, doc, _) = page();
        let mut store = f.open();
        store.test_retype_table("aliases").unwrap();
        store.close().unwrap();
        let app = Application::new(options(&f, &spawner, doc), false, || 0).unwrap();
        wait(
            &app,
            Role::Status,
            "The repository is damaged (StoreCorrupt). Check it with deve check.",
        );
        assert_eq!(app.activity().1, None);
        close(app);
        assert_eq!(spawner.pids().len(), 1);
    }

    #[allow(unsafe_code)]
    fn cpu() -> Duration {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: valid process clock and writable timespec.
        assert_eq!(
            unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) },
            0
        );
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }

    fn idle() {
        let (f, spawner, doc, _) = page();
        let now = Rc::new(Cell::new(0));
        let clock = now.clone();
        let app = Application::new(options(&f, &spawner, doc), false, move || clock.get()).unwrap();
        wait(&app, Role::TextRun, "中文");
        // The two subscriptions can deliver their snapshots in either order.
        wait(&app, Role::TreeItem, "page.md");
        for _ in 0..2 {
            app.visibility(true, true, 1.);
            app.display();
        }
        assert_eq!(app.activity().0, 2);
        let held = app.hold_surfaces();
        app.visibility(true, true, 1.);
        app.display();
        assert_eq!(app.activity().1, Some(17));
        drop(held);
        now.set(17);
        app.tick();
        app.display();
        assert_eq!(app.activity().1, Some(10_000));
        now.set(10_000);
        app.tick();
        let (count, timer, calls) = app.activity();
        assert_eq!(count, 1);
        assert_eq!(timer, None);
        app.display();
        assert_eq!(app.activity().2, calls);
        let end = Instant::now() + Duration::from_secs(1);
        let start = cpu();
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            app.turn(left);
        }
        let spent = cpu() - start;
        assert_eq!(app.activity(), (count, timer, calls));
        assert!(spent < Duration::from_millis(10), "idle CPU {spent:?}");
        // A scale rounding the height to zero forces a draw error.
        app.visibility(true, true, 0.0001);
        app.display();
        assert_eq!(app.activity().1, Some(10_017));
        now.set(10_017);
        app.tick();
        app.display();
        assert_eq!(app.activity().1, Some(10_051));
        now.set(10_051);
        app.visibility(true, true, 1.);
        app.display();
        assert_eq!(app.activity().1, Some(20_051));
        app.visibility(false, false, 1.);
        assert_eq!(app.activity().0, 0);
        close(app);
    }
}
