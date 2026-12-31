//! Kill only the editor process. The host is still inside the write,
//! so it can commit without anyone receiving the reply.
use super::*;
use common::{Running, WAIT};
use deve_editor::{Half, Pos, Selection};
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, process::ExitStatusExt},
    path::PathBuf,
    process::{Command as Process, Stdio},
    thread,
};

const CHILD: &str = "DEVE_EDITOR_CHILD";

fn read<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    std::io::stdin().read_exact(&mut bytes).unwrap();
    bytes
}

async fn typing(dir: PathBuf) {
    let doc = OpId(read());
    let desc = common::descriptor();
    let repo = deve_ledger::repo_id(&desc.root_key, &desc.nonce);
    let store = dir.join("store").canonicalize().unwrap();
    let instance = Bytes(store.as_os_str().as_bytes().to_vec());
    let addr = env::var_os("DEVE_EDITOR_SOCKET").unwrap().into();
    let app = Shell::connect(repo, instance, addr, dir.join("client"));
    let mut w = app.open(doc, 64, true).await;
    w.type_step("先");
    // The parent only answers once the host has this very write.
    tokio::task::spawn_blocking(read::<1>).await.unwrap();
    w.type_step("回");
    w.editor.give_up(0);
    w.flush();
    let draft = w.editor.drafts()[0].id();
    w.editor.put_back(0, draft, Half::Rest).unwrap();
    w.flush();
    assert_eq!(w.view(), "base回");
    w.editor.select(0, Selection::caret(Pos(5)));
    // Observe three different generations on the disk. Publishing the
    // third requires the writer to finish the first two, including sync.
    for (letter, expected) in [("🦀", "回🦀先"), ("c", "回🦀c先"), ("d", "回🦀cd先")]
    {
        w.type_step(letter);
        w.now += 1100;
        w.editor.tick(w.now);
        w.flush();
        let end = time::Instant::now() + WAIT;
        let saved = loop {
            let file = app.files.saved(repo, address(doc)).unwrap();
            assert!(file.unreadable.is_empty());
            let saved: String = file
                .texts
                .iter()
                .map(|k| k.words[0].come.as_str())
                .collect();
            if saved == expected || time::Instant::now() > end {
                break saved;
            }
            time::sleep(std::time::Duration::from_millis(1)).await;
        };
        assert_eq!(saved, expected);
    }
    assert_eq!(w.view(), "base回🦀cd");
    println!("\n@ready");
    std::io::stdout().flush().unwrap();
    // No graceful shutdown or last backup. EOF also ends a stranded child.
    tokio::task::spawn_blocking(read::<1>).await.unwrap();
    unreachable!();
}

#[test]
fn editor_adapter_killed_client() {
    if let Some(dir) = env::var_os(CHILD) {
        return common::async_test(typing(dir.into()));
    }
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
                    wait.recv_timeout(WAIT).unwrap();
                },
                run,
            );
        });
        let mut reader = peer(&host).await;
        let mut cmd = Process::new(env::current_exe().unwrap());
        cmd.args(["--exact", thread::current().name().unwrap(), "--nocapture"])
            .env(CHILD, f.base.path())
            .env("DEVE_EDITOR_SOCKET", f.socket())
            .stdin(Stdio::piped());
        let mut child = Running::spawn(cmd);
        let out = child.child().stdout.take().unwrap();
        let err = child.child().stderr.take().unwrap();
        let (ready, ack) = oneshot::channel();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().take(128).map_while(Result::ok) {
                eprintln!("{line}");
            }
        });
        thread::spawn(move || {
            let mut lines = BufReader::new(out).lines().take(32).map_while(Result::ok);
            let _ = ready.send(lines.any(|s| s == "@ready"));
        });
        let mut pipe = child.child().stdin.take().unwrap();
        pipe.write_all(&doc.0).unwrap();
        time::timeout(WAIT, held).await.unwrap().unwrap();
        pipe.write_all(&[1]).unwrap();
        assert!(time::timeout(WAIT, ack).await.unwrap().unwrap());
        child.child().kill().unwrap();
        let status = child.child().wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        drop(child);
        release.send(()).unwrap();
        let saved = document(&mut reader, At::Tip, doc).await;
        assert_eq!(saved.0, "base先");
        let app = Shell::new(&f);
        let w = app.open(doc, 64, true).await;
        assert_eq!(w.view(), saved.0);
        let recovered = w
            .editor
            .earlier()
            .iter()
            .map(|k| {
                assert!(k.edit.is_none());
                let text = k.words[0].come.as_str();
                if !k.perhaps {
                    assert!(!saved.0.contains(text));
                }
                (text, k.perhaps)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            recovered,
            [("回", true), ("🦀", false), ("c", false), ("d", false)]
        );
        assert!(w.editor.pending().next().is_none());
        w.close().await;
        app.stop().await;
        assert_eq!(document(&mut reader, At::Tip, doc).await, saved);
    });
}
