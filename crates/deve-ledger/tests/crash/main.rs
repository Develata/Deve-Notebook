//! SIGKILL at production transaction and physical I/O boundaries.
#![cfg(all(unix, feature = "store", feature = "testkit"))]

extern crate deve_ledger as reference_crate;

#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;
#[path = "../harness/mod.rs"]
mod harness;
#[allow(dead_code)]
#[path = "../settlement/model.rs"]
mod model;
#[path = "../persistent/mod.rs"]
mod persistent;
#[path = "../support/mod.rs"]
mod support;

mod cases;
mod folder;
mod oracle;
mod protocol;
mod random;
mod tests;

use deve_ledger::store::codec::RequestKey;
use deve_model::RepoId;

fn digest_entry(repo: RepoId, frames: &[&[u8]]) -> [u8; 32] {
    deve_model::request::RequestV1::signed_entry(repo, frames)
        .unwrap()
        .digest()
}

fn request_key_bytes(key: RequestKey) -> [u8; 48] {
    key.bytes()
}
