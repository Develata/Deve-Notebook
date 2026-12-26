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
