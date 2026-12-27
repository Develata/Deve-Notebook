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
    use deve_shell::Role;
    use libtest_mimic::Trial;
    use std::{
        cell::Cell,
        fs,
        rc::Rc,
        time::{Duration, Instant},
    };

    pub fn trials() -> Vec<Trial> {
        vec![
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
            let rev = splice(&f, &mut p, 2, node(doc), doc, (0, 0), "中文").await;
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
            doc,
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
            let footer = 639 * 960 * 4;
            assert_eq!(&pixels[footer..footer + 4], &[244, 241, 235, 255]);
            assert_eq!(app.glyphs(), 2);
            common::async_test(async {
                splice(&f, &mut peer(&f).await, 3, doc, rev, (0, 0), "!").await;
            });
            wait(&app, Role::TextRun, "!中文");
            app.display();
            assert!(app.pixels().unwrap()[..footer] != pixels[..footer]);
            assert_eq!(spawner.pids().len(), 1);
            close(app);
        }
    }

    fn opening() {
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
        common::mode(&home, 0o700);
        close(app);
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
        app.visibility(false, false, 1.);
        assert_eq!(app.activity().0, 0);
        close(app);
    }
}
