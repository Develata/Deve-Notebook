//! Phase 3. The ordinary binary over its real local socket, a cold
//! host after each stop and inspection of the closed store.
#![cfg(unix)]
#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT,
    cli::{ask, bare, done, said},
    deve,
    host::signal,
    ready,
    writes::commits,
};
use std::time::Instant;

fn stop(mut host: Running) {
    signal(host.child().id() as i32, libc::SIGTERM);
    let out = host.output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
}

fn offline(f: &Fixture, word: &str) -> (i32, String, String) {
    let mut cmd = bare(f, &[word]);
    cmd.arg("--store").arg(&f.store).arg("--repo").arg(f.pin());
    said(cmd)
}

const ID: [u8; 16] = [0xa1; 16];
fn broken(f: &Fixture, value: &[u8]) {
    let mut store = f.open();
    for table in [
        "folder_files",
        "folder_publish",
        "folder_old",
        "folder_candidates",
        "folder_marks",
        "folder_kept",
        "folder_kept_bytes",
    ] {
        store.test_edit_raw_row(table, &[], None).unwrap()
    }
    store.test_edit_raw_row("folder", &ID, Some(value)).unwrap();
    store.close().unwrap();
}

#[test]
fn check_reports_the_folder_but_the_ledger_keeps_serving() {
    for (raw, code) in [
        (&[1][..], "FolderCorrupt"),
        (&[2][..], "FolderVersionUnsupported"),
    ] {
        let f = Fixture::initialized();
        broken(&f, raw);
        let (exit, out, err) = offline(&f, "check");
        assert_eq!((exit, out.as_str()), (1, ""), "{err}");
        assert!(err.starts_with(&format!("deve check: {code}")), "{err}");
        if raw == [2] {
            assert!(err.contains("newer program"))
        }
        let host = ready(&f, deve());
        commits(&f, &["doc", "create"], &["--path", "/saved"]);
        stop(host);
        let before = {
            let store = f.open();
            let ops = store.table_rows("ops").unwrap();
            store.close().unwrap();
            ops
        };
        let (exit, _, err) = offline(&f, "recover");
        assert_eq!(exit, 0, "{err}");
        let host = ready(&f, deve());
        assert!(done(ask(&f, &["tree", "resolve"], &["--path", "/saved"])).contains("id:"));
        stop(host);
        let store = f.open();
        assert_eq!(store.table_rows("ops").unwrap(), before);
        assert_eq!(
            store.table_rows("folder").unwrap(),
            [(ID.to_vec(), raw.to_vec())]
        );
        store.close().unwrap();
    }
}

fn failure(f: &Fixture, words: &[&str], args: &[&str], code: &str) -> serde_json::Value {
    let mut cmd = ask(f, words, args);
    cmd.arg("--json");
    let (exit, line, _) = common::cli::failed_line(cmd);
    assert_eq!(exit, 1, "{line}");
    assert_eq!(line["error"]["code"], code, "{line}");
    line["error"]["detail"].clone()
}

#[test]
fn status_and_retirement_of_a_damaged_binding_across_restarts() {
    let f = Fixture::initialized();
    let id = "a1".repeat(16);
    broken(&f, &[2]);
    let mut store = f.open();
    let ops = store.table_rows("ops").unwrap();
    store
        .test_edit_raw_row("folder_old", &[ID.as_slice(), &[3; 16]].concat(), Some(&[]))
        .unwrap();
    store
        .test_edit_raw_row(
            "folder_publish",
            &[ID.as_slice(), &[4; 32]].concat(),
            Some(&[1]),
        )
        .unwrap();
    store.close().unwrap();
    let status = &["folder", "status"];
    let forget = &["folder", "forget"];
    let host = ready(&f, deve());
    failure(&f, status, &[], "FolderVersionUnsupported");
    let mut noninteractive = ask(&f, forget, &[&id]);
    common::cli::at_terminal(&mut noninteractive, None);
    let why = common::cli::refused_as(noninteractive, "folder forget", "NeedsConfirmation");
    let ((exit, _, _), shown) = common::cli::asked(ask(&f, forget, &[&id]), "no\n");
    assert_eq!(exit, 1);
    for output in [shown, why] {
        assert!(output.contains(&"03".repeat(16)), "{output}");
        assert!(output.contains(&"04".repeat(32)), "{output}");
    }
    let detail = failure(&f, forget, &[&id], "NeedsConfirmation");
    assert_eq!(detail["old"].as_array().unwrap().len(), 1);
    assert_eq!(detail["publishes"].as_array().unwrap().len(), 1);
    stop(host);
    let host = ready(&f, deve());
    failure(&f, status, &[], "FolderVersionUnsupported");
    failure(&f, forget, &[&"00".repeat(16), "--yes"], "NoFolder");
    let answer = done(ask(&f, forget, &[&id, "--yes"]));
    assert!(answer.contains(&id));
    failure(&f, status, &[], "NoFolder");
    stop(host);
    assert_eq!(offline(&f, "check").0, 0);
    let host = ready(&f, deve());
    failure(&f, forget, &[&id, "--yes"], "NoFolder");
    failure(&f, status, &[], "NoFolder");
    stop(host);
    let store = f.open();
    for name in ["folder", "folder_old", "folder_publish"] {
        assert!(store.table_rows(name).unwrap().is_empty())
    }
    assert_eq!(store.table_rows("ops").unwrap(), ops);
    store.close().unwrap();
}

#[test]
fn status_names_the_author_and_forget_never_retires_an_active_id() {
    // Use a valid marker, inode and expired external grant. A live
    // worker now checks the directory before any client asks for it.
    let f = product::with_editor_lease(2);
    let path = f.base.path().join("notes");
    std::fs::create_dir(&path).unwrap();
    product::bind(&f, &path);
    let store = f.open();
    let key = store.table_rows("folder").unwrap().remove(0).0;
    let id: String = key.iter().map(|b| format!("{b:02x}")).collect();
    store.close().unwrap();
    // Damage to a *different* ID must not make this one detachable.
    let mut store = f.open();
    store
        .test_edit_raw_row("folder", &[0; 16], Some(&[1]))
        .unwrap();
    store.close().unwrap();
    let host = ready(&f, deve());
    failure(&f, &["folder", "status"], &[], "FolderCorrupt");
    failure(
        &f,
        &["folder", "forget"],
        &[&id, "--yes"],
        "FolderAlreadyAttached",
    );
    done(ask(&f, &["folder", "forget"], &[&"00".repeat(16), "--yes"]));
    stop(host);
    for _ in 0..2 {
        let host = ready(&f, deve());
        let status = common::cli::result(ask(&f, &["folder", "status"], &[]));
        assert_eq!(status["id"], id);
        assert_eq!(status["author"], "05".repeat(32));
        assert_eq!(status["code"], "FolderAuthorMissing");
        assert!(done(ask(&f, &["folder", "status"], &[])).contains("FolderAuthorMissing"));
        failure(
            &f,
            &["folder", "forget"],
            &[&id, "--yes"],
            "FolderAlreadyAttached",
        );
        stop(host);
    }
}

#[test]
fn a_rebound_session_cannot_change_the_host_binding() {
    use deve_app::device::{DeviceKey, Domain, KeyStore};
    use deve_model::wire::{Call, Empty, Error, FolderForget, Reply, SessionBindResult, Signature};
    use deve_protocol::client::Response;
    common::host::run(async {
        let f = Fixture::initialized();
        broken(&f, &[1]);
        let other = Fixture::new();
        let device = DeviceKey::open(&other.device).unwrap();
        let key = KeyStore::public_key(&device);
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let response = peer
            .bind(key, |bytes| {
                Some(Signature(device.sign(Domain::LocalSession, bytes).unwrap()))
            })
            .await
            .unwrap();
        assert!(matches!(
            response,
            Response::Result(Reply::SessionBind(SessionBindResult { author: None, .. }))
        ));
        use deve_model::wire::{
            FolderAttach, FolderCopy, FolderMarkId, FolderPath, FolderScan, FolderTarget,
        };
        for call in [
            Call::FolderAttach(FolderAttach {
                path: deve_model::wire::Bytes(
                    f.base
                        .path()
                        .join("unused")
                        .as_os_str()
                        .as_encoded_bytes()
                        .to_vec(),
                ),
                yes: true,
                expected: None,
            }),
            Call::FolderDetach(Empty {}),
            Call::FolderForget(FolderForget { id: ID, yes: true }),
            Call::FolderScan(FolderScan { full: true }),
            Call::FolderResume(FolderTarget { doc: None }),
            Call::FolderRestore(FolderTarget { doc: None }),
            Call::FolderMove(FolderPath {
                path: deve_model::wire::Bytes(b"/unused".to_vec()),
            }),
            Call::FolderDiscard(FolderCopy {
                doc: None,
                key: deve_model::wire::Bytes(b"x".to_vec()),
            }),
            Call::FolderMarkClear(FolderMarkId {
                doc: deve_model::NodeId([4; 32]),
                number: 7,
                stamp: [9; 32],
            }),
        ] {
            common::reads::refused(&mut peer, &call, Error::CommandNeedsHostSession(Empty {}))
                .await;
        }
        common::reads::refused(
            &mut peer,
            &Call::FolderStatus(Empty {}),
            Error::FolderCorrupt(Empty {}),
        )
        .await;
    })
}

#[test]
fn an_ordinary_edit_leaves_the_detached_projection_intact() {
    use deve_ledger::store::folder::{Answer, FileId, Folder, Publish, Row, Strategy};
    use deve_model::{ActorId, NodeId};
    fn encoded<R: Row>(key: R::Key, row: &R) -> Vec<u8> {
        row.encode(key).unwrap()
    }

    let f = Fixture::initialized();
    let header = Folder {
        attached: false,
        path: b"/detached".to_vec(),
        root: FileId {
            inode: 18,
            birth: None,
        },
        strategy: Strategy::Exchange,
        can_ask: true,
        identity: false,
        author: ActorId([0x98; 32]),
        halt: None,
        answer: Answer::None,
        run: [7; 16],
        next: None,
    };
    broken(&f, &encoded(ID, &header));
    let snapshot = |store: &deve_ledger::store::Store| {
        [
            "folder",
            "folder_files",
            "folder_publish",
            "folder_old",
            "folder_candidates",
            "folder_marks",
            "folder_kept",
            "folder_kept_bytes",
        ]
        .map(|name| store.table_rows(name).unwrap())
    };
    let mut store = f.open();
    let node = NodeId([0x16; 32]);
    store
        .test_edit_raw_row(
            "folder_publish",
            &[ID.as_slice(), &node.0].concat(),
            Some(&encoded((ID, node), &Publish::Remove([1; 16]))),
        )
        .unwrap();
    store.test_audit_primary().unwrap();
    let before = snapshot(&store);
    store.close().unwrap();

    // Point only the middle host at an earlier product build. Both
    // clients and the second host are always the current binary.
    let old = std::env::var_os("DEVE_TEST_PHASE2_BINARY").map(std::path::PathBuf::from);
    let host = ready(&f, old.as_deref().unwrap_or_else(|| deve()));
    commits(&f, &["doc", "create"], &["--path", "/still here"]);
    stop(host);
    let host = ready(&f, deve());
    assert!(done(ask(&f, &["tree", "resolve"], &["--path", "/still here"])).contains("id:"));
    stop(host);
    let store = f.open();
    store.test_audit_primary().unwrap();
    assert_eq!(snapshot(&store), before);
    store.close().unwrap();
}

#[path = "cli_folder/mod.rs"]
mod product;
