//! Product writer and reader checks using synthetic engine callers.
#![cfg(all(feature = "store", feature = "testkit"))]

mod bootstrap;
mod codes;
#[path = "../common/mod.rs"]
mod common;
mod details;
#[path = "../harness/mod.rs"]
mod harness;
mod reader;
#[path = "../support/mod.rs"]
mod support;
mod transaction;
mod view_updates;

use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{Options, Receipt, ReceiptState, Settlement, Store};
use deve_model::request::RequestV1;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use support::{key, repo};

const CLOCK: deve_ledger::store::Clock<'static> = &|| Some(100);

struct Database(PathBuf);

impl Database {
    fn create() -> (Self, Store) {
        Self::with(Options::default())
    }

    fn with(mut options: Options<'_>) -> (Self, Store) {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = loop {
            let path = std::env::temp_dir().join(format!(
                "deve-command-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => break Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{e}"),
            }
        };
        options.entropy = entropy;
        let store =
            Store::create(&dir.0, &harness::descriptor(), repo("R1"), options, CLOCK).unwrap();
        (dir, store)
    }

    fn restart(&self, store: Store) -> Store {
        store.close().unwrap();
        Store::open(&self.0, repo("R1"), Options::default(), CLOCK).unwrap()
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn entropy(out: &mut [u8]) -> std::io::Result<()> {
    out.fill(0x42);
    Ok(())
}

fn request(author: &str, id: u8) -> RequestKey {
    RequestKey {
        creating_key: key(author),
        request_id: [id; 16],
    }
}

fn digest(frames: &[&[u8]]) -> [u8; 32] {
    RequestV1::signed_entry(repo("R1"), frames)
        .unwrap()
        .digest()
}

fn entry(store: &mut Store, key: RequestKey, frames: &[&[u8]]) -> Settlement {
    store
        .settle_entry(key, repo("R1"), digest(frames), frames, CLOCK)
        .unwrap()
}

type TableSnapshot = Vec<(&'static str, Vec<(Vec<u8>, Vec<u8>)>)>;

fn tables(store: &Store) -> TableSnapshot {
    [
        "meta",
        "ops",
        "dag_log",
        "pending_frames",
        "requests",
        "request_chunks",
        "rejected_seen",
        "aliases",
        "docs",
        "waiting",
        "grants_by_grantee",
        "revocations_by_grant",
        "control_levels",
        "heads",
        "counters",
        "delivery",
        "reach_L_op",
        "reach_R_op",
        "reach_L_node",
        "reach_R_node",
        "reach_L_chain",
        "reach_R_chain",
        "reach_L_revoke",
        "claim_ops",
        "heights",
        "history_order",
        "intents",
    ]
    .into_iter()
    .map(|name| (name, store.table_rows(name).unwrap()))
    .collect()
}

fn receipt(answer: Settlement) -> Receipt {
    let Settlement::Receipt(receipt) = answer else {
        panic!("expected receipt, got {answer:?}");
    };
    receipt
}

fn committed(answer: Settlement) -> Receipt {
    let receipt = receipt(answer);
    assert_eq!(receipt.state, ReceiptState::Committed);
    receipt
}

fn rejected(answer: Settlement, expected: &str) -> Receipt {
    let receipt = receipt(answer);
    let ReceiptState::Rejected { code, .. } = &receipt.state else {
        panic!("expected rejection, got {receipt:?}");
    };
    assert_eq!(code, expected);
    receipt
}
