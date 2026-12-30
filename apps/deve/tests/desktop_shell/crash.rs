//! The writer runs on a current-thread runtime. Parking in the handoff
//! freezes the transport but leaves the client's independent disk worker alive.
use super::*;
use std::{env, fs, os::unix::process::CommandExt, process::Command, time::Instant};

fn published(home: &std::path::Path) -> Vec<u8> {
    fs::read_dir(home)
        .unwrap()
        .flatten()
        .find_map(|e| {
            let p = e.path();
            (p.extension()?.to_str()? == "bak").then(|| fs::read(p).unwrap())
        })
        .unwrap_or_default()
}

fn stop() {
    println!("at boundary");
    std::thread::park_timeout(common::WAIT);
    panic!("parent did not kill writer");
}

async fn writer(stage: String) {
    let base = std::path::PathBuf::from(env::var_os("WRITER_BASE").unwrap());
    let mut f = Fixture::empty();
    f.store = base.join("store");
    f.run = base.join("run");
    f.device = base.join("device");
    let doc = OpId(fs::read(base.join("doc")).unwrap().try_into().unwrap());
    let home = base.join("client");
    let (app, _task) = connect_at(&f, home.clone());
    let mut s = Shell::new(app, at(doc), vec![]).unwrap();
    until(&mut s, |_, m| m == "Saved").await;
    refuse(&mut s, "汉");
    let mut initial = vec![];
    common::until(Instant::now() + common::WAIT, || {
        initial = published(&home);
        !initial.is_empty()
    });
    if stage == "ordinary" {
        s.handle(0, Event::Insert("ordinary".into()));
        s.poll(1500, &mut Context::from_waker(Waker::noop()));
        common::until(Instant::now() + common::WAIT, || {
            published(&home) != initial
        });
        stop();
    }
    let backed = std::cell::Cell::new(false);
    let sent = stage == "sent";
    s.observe_handoff(move |request| match request {
        deve_editor::Request::Backup(_) => {
            if stage == "before" {
                stop();
            }
            backed.set(true);
        }
        deve_editor::Request::Submit { .. } => {
            assert!(backed.get(), "submit before backup");
            if stage == "between" {
                common::until(Instant::now() + common::WAIT, || {
                    published(&home) != initial
                });
                stop();
            }
        }
        _ => {}
    });
    s.handle(0, Event::Command(PutRefused));
    assert!(sent);
    // The driver may send but the shell never takes the answer.
    tokio::time::timeout(common::WAIT, std::future::pending::<()>())
        .await
        .unwrap();
}

#[test]
fn crash_during_put_and_ordinary_backup() {
    run(async {
        if let Ok(stage) = env::var("WRITER_STAGE") {
            return writer(stage).await;
        }
        for stage in ["before", "between", "sent", "ordinary"] {
            let f = Fixture::initialized();
            let host = f.start();
            let (mut author, _) = host.client().await;
            let (doc, _) = make_doc(&f, &mut author, "body").await;
            fs::write(f.base.path().join("doc"), doc.0).unwrap();
            let mut child = Command::new(env::current_exe().unwrap());
            child
                .arg0("deve-ipc-test")
                .args([
                    "--exact",
                    "crash::crash_during_put_and_ordinary_backup",
                    "--nocapture",
                ])
                .env("WRITER_STAGE", stage)
                .env("WRITER_BASE", f.base.path())
                .stdout(std::process::Stdio::piped());
            let mut child = child.spawn().unwrap();
            if stage == "sent" {
                let (app, t) = connect_at(&f, f.base.path().join("observer"));
                let mut s = Shell::new(app, at(doc), vec![]).unwrap();
                tokio::time::timeout(common::WAIT, until(&mut s, |w, _| w == "汉body"))
                    .await
                    .unwrap();
                close(&mut s, t).await;
            } else {
                use std::io::BufRead;
                let lines = std::io::BufReader::new(child.stdout.take().unwrap());
                assert!(
                    lines.lines().take(20).any(|l| l.unwrap() == "at boundary"),
                    "{stage}"
                );
            }
            child.kill().unwrap();
            assert!(!child.wait().unwrap().success());
            let (app, t) = connected(&f);
            let mut d = app.open(at(doc), true).unwrap();
            let start = d.start().await.unwrap();
            let in_text = start.text.to_string().matches('汉').count();
            let mut copies = 0;
            for k in start.earlier {
                for w in k.words {
                    let n = w.come.matches('汉').count();
                    if n != 0 {
                        copies += n;
                        assert!(in_text == 0 || k.perhaps);
                    }
                }
            }
            if stage == "sent" {
                // The host published the edit. Its receipt may not yet have
                // retired the one uncertain backup checked above.
                assert_eq!(in_text, 1);
                assert!(copies <= 1);
            } else {
                assert_eq!((in_text, copies), (0, 1), "{stage}");
            }
            drop(d);
            app.shutdown();
            t.await.unwrap();
        }
    })
}
