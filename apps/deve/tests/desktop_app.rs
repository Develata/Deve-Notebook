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
    #[cfg(target_os = "macos")]
    if std::env::var_os("DEVE_HIDDEN_CHILD").is_some() {
        cases::child();
        return;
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
            Trial::test("two_windows_vote", || {
                two_windows("vote");
                Ok(())
            }),
            Trial::test("two_windows_write", || {
                two_windows("write");
                Ok(())
            }),
            Trial::test("two_windows_duplicate", || {
                two_windows("duplicate");
                Ok(())
            }),
            Trial::test("desktop_accessibility", || {
                desktop_accessibility();
                Ok(())
            }),
            Trial::test("desktop_remote_image", || {
                desktop_remote_image();
                Ok(())
            }),
            Trial::test("desktop_finder", || {
                desktop_finder();
                Ok(())
            }),
            Trial::test("desktop_drop", || {
                desktop_drop();
                Ok(())
            }),
            Trial::test("desktop_drafts", || {
                desktop_drafts();
                Ok(())
            }),
            Trial::test("desktop_logout_busy", || {
                let (f, p, doc, _) = page();
                let app = start(options(&f, &p, doc), &Rc::default());
                settled(&app, "page.md");
                app.insert("latest", None);
                app.close();
                assert!(app.logout_cancelled());
                app.display();
                let named = app.tree().nodes.iter().any(|(_, n)| {
                    n.label()
                        .is_some_and(|label| label.contains("Log out") && label.contains("page.md"))
                });
                until(&app, || app.done());
                assert!(named, "refusing window must identify the busy text");
                Ok(())
            }),
            Trial::test("desktop_newer_layout", || {
                let (f, p, doc, _) = page();
                let opts = options(&f, &p, doc);
                let dir = opts.root.join("desktop");
                fs::create_dir_all(&dir).unwrap();
                common::mode(&dir, 0o700);
                let file = dir.join("layout.json");
                let bytes = br#"{"version":2,"unknown":true}"#;
                fs::write(&file, bytes).unwrap();
                let app = Application::new(opts, false, || 0).unwrap();
                app.visibility(true, true, 1.);
                wait(&app, Role::Button, "Open Folder…");
                app.finder_path(&f.store);
                until(&app, || app.inventoried());
                let mut app = app;
                app.pick(0);
                close(app);
                assert_eq!(fs::read(file).unwrap(), bytes);
                assert!(!dir.join("layout.broken.json").exists());
                Ok(())
            }),
            Trial::test("desktop_layout", || {
                desktop_layout();
                Ok(())
            }),
            Trial::test("desktop_one_process", || {
                desktop_one_process();
                Ok(())
            }),
            Trial::test("desktop_version", || {
                desktop_version();
                Ok(())
            }),
            Trial::test("desktop_connection", || {
                desktop_connection();
                Ok(())
            }),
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

    fn subprocess(o: &Options, kind: &str) -> std::process::Command {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.env("DEVE_HIDDEN_CHILD", kind)
            .env("DEVE_TEST_ROOT", &o.root)
            .env("DEVE_TEST_CLI", &o.program)
            .env("DEVE_TEST_RUN", o.runtime.as_ref().unwrap())
            .env("DEVE_TEST_STORE", &o.store)
            .env(
                "DEVE_TEST_DOC",
                serde_json::to_string(&o.doc.unwrap().0).unwrap(),
            );
        cmd
    }
    pub fn child() {
        let get = |k| std::path::PathBuf::from(std::env::var_os(k).unwrap());
        let opts = Options {
            root: get("DEVE_TEST_ROOT"),
            program: get("DEVE_TEST_CLI"),
            runtime: Some(get("DEVE_TEST_RUN")),
            store: get("DEVE_TEST_STORE"),
            doc: Some(NodeId(
                serde_json::from_str(&std::env::var("DEVE_TEST_DOC").unwrap()).unwrap(),
            )),
        };
        let home = opts.root.join("desktop/client");
        let app = match Application::new(opts, false, || 0) {
            Ok(a) => a,
            Err("Deve is running") => {
                eprintln!("Deve is running");
                std::process::exit(1)
            }
            Err(e) => panic!("{e}"),
        };
        assert_eq!(std::env::var("DEVE_HIDDEN_CHILD").unwrap(), "kill");
        wait(&app, Role::TextRun, "中文");
        app.visibility(true, true, 1.);
        app.key();
        app.mark("a");
        app.insert("unpublished", Some((0, 2)));
        until(&app, || {
            fs::read_dir(&home).unwrap().flatten().any(|e| {
                e.path().extension().is_some_and(|x| x == "bak")
                    && fs::read(e.path())
                        .unwrap_or_default()
                        .windows(11)
                        .any(|s| s == b"unpublished")
            })
        });
        // Lose the replacement, even on a fast disk. The prior published
        // text must survive both confirmed discard and process death.
        press(&app, "Discard");
        wait(
            &app,
            Role::Button,
            "Discard for good · Kept texts 1 · unpublished",
        );
        common::mode(&home, 0o500);
        press(&app, "Discard for good");
        assert!(
            !app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("unpublished"))
        );
        fs::write(home.parent().unwrap().join("ready"), []).unwrap();
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            app.turn(Duration::from_millis(50))
        }
        panic!("kill not received")
    }
    fn desktop_one_process() {
        let (f, p, doc, _) = page();
        let o = options(&f, &p, doc);
        let app = start(o.clone(), &Rc::default());
        let home = o.root.join("desktop/client");
        let files = || {
            fs::read_dir(&home)
                .unwrap()
                .flatten()
                .map(|e| (e.file_name(), fs::read(e.path()).unwrap()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let before = files();
        let result = subprocess(&o, "lock").output().unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains("Deve is running"));
        assert_eq!(before, files());
        assert_eq!(body(&app), "中文");
        assert!(app.shortcut("W", 13));
        until(&app, || app.done())
    }
    fn check_damaged_layouts(dir: &std::path::Path, repo: deve_model::RepoId, doc: NodeId) {
        use deve_shell::{Fonts, Lang, Locale, Platform, Scan};
        let files = deve_client::Files::open(dir.join("client")).unwrap();
        let at = deve_client::Address {
            doc,
            branch: BranchId::MAIN,
        };
        let fonts = Fonts::new(vec![]).unwrap();
        let good = br#"{"version":1,"windows":[],"recent":[]}"#;
        let wrong = br#"{"version":1,"windows":false,"recent":[]}"#;
        for bytes in (0..good.len())
            .map(|i| good[..i].to_vec())
            .chain([wrong.to_vec(), vec![0; 1_048_577]])
        {
            fs::write(dir.join("layout.json"), &bytes).unwrap();
            assert_eq!(deve_desktop::restored_windows(dir), 0);
            assert_eq!(fs::read(dir.join("layout.broken.json")).unwrap(), bytes);
            let mut s = fonts.start_page(
                Lang {
                    locale: Locale::En,
                    platform: Platform::Macos,
                },
                str::cmp,
            );
            s.welcome(vec![], false);
            let job = Scan::Read(repo, at);
            s.inventory(None, std::sync::Arc::new(job.run(&files)));
            assert!(
                s.accessibility()
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some("unpublished"))
            );
        }
    }
    fn desktop_drafts() {
        let (f, p, doc, _) = page();
        cli(&f, &p);
        let mut o = options(&f, &p, doc);
        let dir = o.root.join("desktop");
        let mut child = subprocess(&o, "kill").spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !dir.join("ready").exists() {
            assert!(child.try_wait().unwrap().is_none(), "child exited");
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("backup deadline")
            }
            std::thread::yield_now()
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        p.end();
        common::mode(&dir.join("client"), 0o700);
        check_damaged_layouts(&dir, f.repo, doc);
        fs::write(dir.join("layout.json"), b"{").unwrap();
        o.store.clear();
        o.doc = None;
        o.program = f.base.path().join("absent");
        let app = Application::new(o, false, || 0).unwrap();
        app.visibility(true, true, 1.);
        until(&app, || app.inventoried());
        assert!(
            app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Button && n.label() == Some("Read"))
        );
        assert_eq!(fs::read(dir.join("layout.broken.json")).unwrap(), b"{");
        press(&app, "Read");
        wait(&app, Role::Label, "unpublished");
        wait(&app, Role::Label, "May be in the document already");
        press(&app, "Copy");
        assert_eq!(app.clipboard().as_deref(), Some("unpublished"));
        close(app)
    }
    fn press(app: &Application, title: &str) {
        app.display();
        let r = app
            .tree()
            .nodes
            .into_iter()
            .find(|(_, n)| {
                n.role() == Role::Button
                    && n.label()
                        .is_some_and(|name| name.split(" · Kept texts ").next() == Some(title))
            })
            .unwrap()
            .1
            .bounds()
            .unwrap();
        app.click((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2., 1);
    }
    fn desktop_layout() {
        let (f, p, doc, _) = page();
        let mut o = options(&f, &p, doc);
        let app = start(o.clone(), &Rc::default());
        menu(&app, View(Mode::Split));
        let path = o.root.join("desktop/layout.json");
        app.close();
        until(&app, || {
            app.done() && fs::read_to_string(&path).is_ok_and(|j| j.contains("\"mode\":3"))
        });
        drop(app);
        let json = fs::read_to_string(path).unwrap();
        assert!(!json.contains("中文") && !json.contains("page.md"));
        o.store.clear();
        o.doc = None;
        // Add another pinned repository, with no open tabs, then
        // open a third window using the real menu.
        let other = Fixture::of_another_repository();
        configure(&f, &other.store, &other.repo.0);
        let mut layout: serde_json::Value = serde_json::from_str(&json).unwrap();
        let mut win = layout["windows"][0].clone();
        win["repo"] = serde_json::json!(other.repo.0);
        win["path"] = serde_json::json!(
            other
                .store
                .canonicalize()
                .unwrap()
                .as_os_str()
                .as_encoded_bytes()
        );
        win["front"] = serde_json::Value::Null;
        win["tabs"] = serde_json::json!([]);
        layout["windows"].as_array_mut().unwrap().push(win);
        fs::write(
            o.root.join("desktop/layout.json"),
            serde_json::to_vec(&layout).unwrap(),
        )
        .unwrap();
        let clock = Rc::new(Cell::new(0));
        let app = start(o, &clock);
        app.display();
        assert!(app.preview_pixels().is_some());
        assert_eq!(app.windows().len(), 2);
        menu(&app, Repository);
        assert_eq!(app.windows().len(), 3);
        app.visibility(false, false, 1.);
        clock.set(11000);
        app.tick();
        await_idle(&app);
        let before = app.windows();
        assert_eq!(app.activity().1, None);
        let end = Instant::now() + Duration::from_millis(400);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            app.turn(left)
        }
        assert_eq!(before, app.windows());
        menu(&app, Quit);
        until(&app, || app.windows().iter().all(|x| x.1));
    }
    fn two_windows(case: &str) {
        let (f, p, doc, _) = page();
        let mut other = Fixture::of_another_repository();
        other.device = root(&f).join("device");
        other.grant_in(other.open());
        configure(&f, &other.store, &other.repo.0);
        let now = Rc::new(Cell::new(0));
        let opts = options(&f, &p, doc);
        let home = opts.root.join("desktop/client");
        let mut app = start(opts, &now);
        app.finder_path(&other.store);
        until(&app, || app.windows().len() == 2 && app.inventoried());
        app.pick(1);
        app.visibility(true, true, 1.);
        app.display();
        create(&app, true, "second");
        settled(&app, "second");
        wait(&app, Role::Tab, "second");
        wait(&app, Role::Status, "Saved");
        app.insert("sibling", None);
        app.front(false);
        wait(&app, Role::Status, "Saved");
        app.front(true);
        let opening = app.opening();
        if case == "duplicate" {
            let attempts = app.window_attempts();
            app.finder_path(&f.store);
            assert_eq!(app.window_attempts(), attempts, "another window attempted");
            assert_eq!(app.windows().len(), 2, "one window per repository");
            let text = body(&app);
            menu(&app, Quit);
            until(&app, || app.windows().iter().all(|w| w.1));
            assert_eq!(text, "sibling");
            return;
        }
        app.pick(0);
        app.insert("edit", None);
        app.front(false);
        wait(&app, Role::Status, "Saved");
        app.front(true);
        let parked = f.base.path().join("parked");
        fs::rename(&p.exe, &parked).unwrap();
        // No dispatch between stopping the host and submitting Undo.
        p.end();
        if case == "vote" {
            menu(&app, Edit(Undo));
        } else {
            app.insert("pending", None);
            common::mode(&home, 0o500);
        }
        wait(&app, Role::Button, "Try now");
        app.pick(1);
        wait(&app, Role::Button, "Try now");
        app.pick(0);
        menu(&app, Quit);
        now.set(1100);
        app.tick();
        until(&app, || {
            status(&app).contains(if case == "vote" {
                "Undo"
            } else {
                "Backup failed"
            })
        });
        common::mode(&home, 0o700);
        app.pick(1);
        if case == "write" {
            until(&app, || {
                assert_eq!(app.windows().len(), 2, "lost the sibling");
                !app.done() && app.opening() != opening
            });
        } else {
            assert!(!app.done());
            assert_eq!(app.opening(), opening);
            assert_ne!(status(&app), "Closing…");
        }
        if case == "write" {
            wait(&app, Role::Button, "Try now");
            assert!(!status(&app).is_empty());
            until(&app, || status(&app).contains("missing"));
        }
        fs::rename(parked, &p.exe).unwrap();
        app.display();
        if app
            .tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Try now"))
        {
            press(&app, "Try now");
        }
        wait(&app, Role::Status, "Saved");
        app.click(430., 120., 1);
        app.key();
        app.insert("again", None);
        assert!(body(&app).contains("again"));
        assert!(body(&app).contains("sibling"));
        app.pick(0);
        app.display();
        menu(&app, Quit);
        until(&app, || app.windows().iter().all(|w| w.1));
    }
    fn desktop_version() {
        use common::relay::{self, Fate};
        use deve_model::wire::{Error, IncompatibleDetail, IncompatibleReason, SupportedVersions};
        let (mut f, p, doc, _) = page();
        let old = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag = old.clone();
        let (front, seen) = relay::behind(&mut f, move |raw| {
            if flag.load(std::sync::atomic::Ordering::SeqCst) && relay::method(raw) == "hello" {
                relay::answered(
                    raw,
                    &Error::IncompatibleClient(IncompatibleDetail {
                        reason: IncompatibleReason::Version(SupportedVersions {
                            supported: vec![2],
                        }),
                    }),
                )
            } else {
                Fate::Pass
            }
        });
        cli(&f, &p);
        let mut opts = options(&f, &p, doc);
        opts.runtime = Some(front.run.clone());
        let app = Application::new(opts, false, || 0).unwrap();
        app.visibility(true, true, 1.);
        until(&app, || status(&app).contains("ten minutes"));
        assert_eq!(seen.methods(), ["hello"]);
        app.appearance(true, true);
        old.store(false, std::sync::atomic::Ordering::SeqCst);
        press(&app, "Try now");
        wait(&app, Role::TextRun, "中文");
        app.display();
        let dark = app
            .pixels()
            .unwrap()
            .chunks_exact(4)
            .filter(|p| p[..3] == [35, 35, 33])
            .count();
        close(app);
        assert!(dark > 10000, "lost dark appearance");
    }
    fn desktop_connection() {
        for kill in [true, false] {
            let (f, p, doc, _) = page();
            let app = start(options(&f, &p, doc), &Rc::default());
            // Make the outage observable however quickly the launcher retries.
            let parked = f.base.path().join("parked");
            fs::rename(&p.exe, &parked).unwrap();
            app.insert("before", None);
            if kill {
                p.end()
            } else {
                common::async_test(async { common::writes::end_host(&f).await })
            }
            app.front(false);
            until(&app, || {
                status(&app).contains("missing") || status(&app).contains("paused")
            });
            assert_eq!(body(&app), "before中文");
            wait(&app, Role::Button, "Try now");
            fs::rename(parked, &p.exe).unwrap();
            press(&app, "Try now");
            wait(&app, Role::Status, "Saved");
            assert_eq!(body(&app), "before中文");
            close(app);
            let app = Application::new(options(&f, &p, doc), false, || 0).unwrap();
            wait(&app, Role::TextRun, "before中文");
            close(app)
        }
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
        p.call(&common::host::hello(f.repo, f.instance()))
            .await
            .unwrap();
        p
    }

    fn until(app: &Application, mut done: impl FnMut() -> bool) {
        // A hang guard, not a speed check: it can cover the start of a host process.
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(
                Instant::now() < deadline,
                "desktop deadline {:?} {:?}",
                app.windows(),
                app.tree()
                    .nodes
                    .iter()
                    .map(|(_, n)| (n.role(), n.label(), n.value()))
                    .collect::<Vec<_>>()
            );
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
        // Acknowledging a tree notice does not dispose of the separate
        // rejection record. Only check the button in the status bar.
        let notice = || {
            app.tree().nodes.iter().any(|(_, n)| {
                n.label() == Some("Dismiss") && n.bounds().is_some_and(|r| r.y0 >= 610.)
            })
        };
        until(&app, notice);
        app.display();
        app.click(900., 625., 1);
        until(&app, || !notice());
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
    fn desktop_accessibility() {
        let (f, p, doc, _) = page();
        let app = start(options(&f, &p, doc), &Rc::default());
        app.display();
        app.command("moveRight:");
        app.display();
        assert_eq!(app.ax_built(), 0);
        assert!(app.ax_children() > 0);
        assert!(app.ax_built() > 0);
        let tree = app.tree();
        assert!(tree.nodes.iter().any(|(_, n)| n.role() == Role::Tree));
        let area = &tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::MultilineTextInput)
            .unwrap()
            .1;
        assert_eq!(area.text_selection().unwrap().focus.character_index, 1);
        let before = app.ax_built();
        app.command("moveLeft:");
        app.display();
        let active = app.ax_built() - before;
        assert_eq!(active, app.tree().nodes.len());
        eprintln!("AX nodes for one arrow key before activation 0, after {active}");
        assert!(app.ax_children() > 0);
        assert!(app.ax_press("Toggle Sidebar"));
        until(&app, || {
            !app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::TreeItem)
        });
        // A refused commit supplies a real, multi-page recovery record.
        app.key();
        app.mark("a");
        app.insert(&"line\n".repeat(80), Some((0, 2)));
        let press_named = |prefix: &str| {
            app.display();
            let title = app
                .tree()
                .nodes
                .into_iter()
                .find_map(|(_, n)| {
                    let label = n.label()?;
                    (n.role() == Role::Button && label.starts_with(prefix))
                        .then(|| label.to_owned())
                })
                .unwrap();
            assert!(app.ax_press(&title));
        };
        wait(&app, Role::Label, "line");
        press_named("Discard ·");
        wait(&app, Role::Button, "Next page of kept texts");
        press_named("Next page of kept texts");
        wait(&app, Role::Button, "Previous page of kept texts");
        press_named("Previous page of kept texts");
        until(&app, || {
            !app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Previous page of kept texts"))
        });
        assert_eq!(body(&app), "中文");
        close(app)
    }
    fn desktop_remote_image() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let server = || {
            let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            l.set_nonblocking(true).unwrap();
            l
        };
        let first = server();
        let second = server();
        let url = format!("http://{}/one", first.local_addr().unwrap());
        let dest = format!("http://{}/three", second.local_addr().unwrap());
        let (f, p, doc, _) = page_with(format!("中文\n\n![red]({url})").leak());
        let app = start(options(&f, &p, doc), &Rc::default());
        menu(&app, View(Mode::Preview));
        let button = |url: &str| format!("Load · {url}");
        let visible = |url: &str| {
            app.display();
            app.tree()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some(button(url).as_str()))
        };
        let answer = |listener: &TcpListener, path: &str, redirect: Option<&str>| {
            let mut client = None;
            until(&app, || {
                client = listener.accept().ok();
                client.is_some()
            });
            let (mut client, _) = client.unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            client
                .set_write_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut bytes = vec![];
            for byte in std::io::BufReader::new(&mut client).take(8192).bytes() {
                bytes.push(byte.unwrap());
                if bytes.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.starts_with(&format!("GET {path} ")));
            assert!(!text.to_ascii_lowercase().contains("\r\ncookie:"));
            if let Some(to) = redirect {
                write!(client,"HTTP/1.1 302 Found\r\nLocation: {to}\r\nSet-Cookie: private=yes; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            } else {
                let gif=b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
                write!(client,"HTTP/1.1 200 OK\r\nContent-Type: image/gif\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",gif.len()).unwrap();
                client.write_all(gif).unwrap()
            }
        };
        until(&app, || visible(&url));
        assert!(first.accept().is_err());
        press(&app, &button(&url));
        answer(&first, "/one", Some("/two"));
        answer(&first, "/two", Some(&dest));
        until(&app, || {
            assert!(second.accept().is_err(), "silent redirect");
            visible(&dest)
        });
        press(&app, &button(&dest));
        answer(&second, "/three", None);
        until(&app, || {
            app.display();
            app.pixels().is_some_and(|p| {
                p.chunks_exact(4)
                    .any(|c| c == [255, 0, 0, 255] || c == [0, 0, 255, 255])
            })
        });
        assert!(!visible(&dest));
        close(app)
    }
    fn desktop_finder() {
        let (f, p, doc, _) = page();
        let other = Fixture::of_another_repository();
        configure(&f, &other.store, &other.repo.0);
        let app = start(options(&f, &p, doc), &Rc::default());
        app.finder_path(&other.store);
        app.finder_path(&f.store);
        until(&app, || app.windows().len() == 2 && app.inventoried());
        assert_eq!(body(&app), "中文");
        menu(&app, Quit);
        until(&app, || app.windows().iter().all(|w| w.1));
    }
    fn desktop_drop() {
        let (f, p, doc, _) = page();
        let other = Fixture::of_another_repository();
        configure(&f, &other.store, &other.repo.0);
        let app = start(options(&f, &p, doc), &Rc::default());
        let file = f.base.path().join("not a folder.md");
        fs::write(&file, "text").unwrap();
        assert_eq!(app.drop_path(&file), [false; 3]);
        assert_eq!(app.drop_paths(&[&f.store, &other.store]), [false; 3]);
        assert_eq!(app.drop_path(&f.store), [true; 3]);
        assert_eq!(app.windows().len(), 1);
        assert_eq!(app.drop_path(&other.store), [true; 3]);
        until(&app, || app.windows().len() == 2 && app.inventoried());
        assert_eq!(body(&app), "中文");
        menu(&app, Quit);
        until(&app, || app.windows().iter().all(|w| w.1));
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

    fn await_idle(app: &Application) {
        until(app, || app.inventoried());
        // Consume any already signaled source whose reply was drained by
        // an earlier callback. No sleep and no advancing the app clock.
        for _ in 0..64 {
            let before = app.windows();
            app.turn(Duration::ZERO);
            if app.inventoried() && before == app.windows() {
                return;
            }
        }
        panic!("startup never settled")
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
        // A real inventory reply is work. Drain all startup requests
        // before checking for an unrequested wake.
        await_idle(&app);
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
