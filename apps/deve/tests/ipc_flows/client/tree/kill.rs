//! Separate processes, not cancelled futures. The lost request is read
//! from disk by a fresh client that did not make it.
use super::*;
use common::Running;
use deve_client::{FileError, Files};
use deve_model::json::Scratch;
use std::{
    env,
    io::{BufRead, BufReader, Write},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    process::Command as Process,
};

#[test]
fn client_tree_command_once() {
    run(async {
        for barrier in [Barrier::BeforeCommit, Barrier::AfterCommit] {
            let f = Fixture::initialized();
            let before = faults::op_count(&f);
            let host = Doomed::start(&f, barrier);
            let app = Shell::new(&f);
            let mut t = open(&app).await;
            doomed::arm(&f);
            let id = t
                .submit(create(NodeId::ROOT, NodeKind::Dir, "once"))
                .unwrap();
            given(&mut t, id).await;
            kill_at(host, barrier).await;
            app.attempting(2).await;
            assert_eq!(
                app.files.commands(f.repo).unwrap().entries[0].state,
                TreeState::Open
            );
            let host = f.start();
            let mut p = peer(&host).await;
            assert_eq!(
                read_tree(&mut p).await.nodes.len(),
                usize::from(barrier == Barrier::AfterCommit)
            );
            app.allow(1);
            let TreeState::Done(node) = ended(&mut t, id).await.state else {
                panic!("missing committed ID")
            };
            take_until(&mut t, |t| t.node(node).is_some()).await;
            assert_eq!(t.nodes().len(), 1);
            agrees(&t, &mut p).await;
            t.shown(id).unwrap();
            t.close().await.unwrap();
            assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
            app.stop().await;
            drop(p);
            drop(host);
            assert_eq!(faults::op_count(&f), before + 1);
        }
        kill_client().await;
    });
}

const CHILD: &str = "DEVE_CLIENT_TREE_TEST_HOME";

#[test]
#[ignore = "child process killed by client_tree_command_once"]
fn tree_client_child() {
    let Some(home) = env::var_os(CHILD) else {
        return;
    };
    let desc = common::descriptor();
    let repo = deve_ledger::repo_id(&desc.root_key, &desc.nonce);
    let store = Bytes(
        env::var_os("DEVE_TREE_TEST_STORE")
            .unwrap()
            .as_bytes()
            .to_owned(),
    );
    let socket = PathBuf::from(env::var_os("DEVE_TREE_TEST_SOCKET").unwrap());
    common::async_test_within(common::WAIT, async {
        let app = Shell::connect(repo, store, socket, home);
        let mut t = open(&app).await;
        let id = t
            .submit(create(NodeId::ROOT, NodeKind::Doc, "new"))
            .unwrap();
        given(&mut t, id).await;
        app.attempting(2).await;
        assert_eq!(
            app.files.commands(repo).unwrap().entries[0].state,
            TreeState::Open
        );
        println!("\n@lost");
        std::io::stdout().flush().unwrap();
        std::future::pending::<()>().await;
    });
}

fn child(f: &Fixture) -> Running {
    let mut command = Process::new(env::current_exe().unwrap());
    command
        .args([
            "--ignored",
            "--exact",
            "client::tree::kill::tree_client_child",
            "--nocapture",
        ])
        .env(CHILD, f.base.path().join("client"))
        .env("DEVE_TREE_TEST_STORE", f.store.canonicalize().unwrap())
        .env("DEVE_TREE_TEST_SOCKET", f.socket());
    let mut child = Running::spawn(command);
    let stdout = child.child().stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().take(32) {
            if line.unwrap() == "@lost" {
                let _ = send.send(());
                break;
            }
        }
    });
    receive.recv_timeout(common::WAIT).unwrap();
    child
}

async fn kill_client() {
    let mut f = Fixture::initialized();
    let (front, traffic) = behind(&mut f, |s| {
        if method(s) == "doc.create" {
            Fate::Lose
        } else {
            Fate::Pass
        }
    });
    let host = f.start();
    let mut p = peer(&host).await;
    let dir = make(&f, &mut p, 3, NodeKind::Dir, NodeId::ROOT, "elsewhere", &[]).await;
    let home = front.base.path().join("client");
    let mut child = child(&front);
    assert!(matches!(Files::open(&home), Err(FileError::Locked)));
    let messages = traffic.messages();
    let mut scratch = Scratch::default();
    let sent = decode(
        messages.iter().find(|s| method(s) == "doc.create").unwrap(),
        &mut scratch,
    );
    let r = receipt(&mut p, &sent, 1).await;
    let created = node(r.ops[0].op);
    child.child().kill().unwrap();
    assert!(!child.child().wait().unwrap().success());
    drop(child);

    let prior = Files::open(&home).unwrap().commands(f.repo).unwrap();
    assert_eq!(prior.entries.len(), 1);
    assert_eq!(prior.entries[0].id, sent.request_id);
    assert_eq!(prior.entries[0].state, TreeState::Open);
    let rename = send(
        &f,
        &mut p,
        4,
        Command::TreeRename {
            node: created,
            base: base(4, &[r.ops[0].op]),
            name: "moved",
        },
    )
    .await;
    send(
        &f,
        &mut p,
        5,
        Command::TreeMove {
            node: created,
            base: base(5, &rename),
            dst: node(dir),
        },
    )
    .await;

    // The first restart receives the end but closes before acknowledging
    // its presentation. The next restart must still offer that same ID.
    for show in [false, true] {
        let app = Shell::new(&front);
        let mut t = app.client.tree(BranchId::MAIN).unwrap();
        if !show {
            assert_eq!(given(&mut t, sent.request_id).await, prior.entries[0]);
        }
        let end = ended(&mut t, sent.request_id).await;
        assert_eq!(end.state, TreeState::Done(created));
        assert_eq!(end.command, prior.entries[0].command);
        snapshot(&mut t).await;
        assert_eq!(t.nodes().len(), 2);
        let doc = t.node(created).unwrap();
        assert_eq!(doc.name, "moved");
        assert_eq!(doc.parent, node(dir));
        agrees(&t, &mut p).await;
        if show {
            t.shown(end.id).unwrap();
        }
        t.close().await.unwrap();
        let entries = app.files.commands(f.repo).unwrap().entries;
        assert_eq!(entries, if show { vec![] } else { vec![end] });
        drop(t);
        app.stop().await;
    }
    let calls = traffic.methods();
    assert_eq!(calls.iter().filter(|m| *m == "doc.create").count(), 1);
    assert_eq!(calls.iter().filter(|m| *m == "request.status").count(), 1);
    let opens: Vec<_> = calls
        .iter()
        .enumerate()
        .filter(|(_, m)| *m == "stream.open")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(opens.len(), 3);
    assert!(calls.iter().position(|m| m == "request.status").unwrap() < opens[1]);
}
