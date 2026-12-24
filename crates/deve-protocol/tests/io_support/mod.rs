#![allow(dead_code)]
use deve_model::{RepoId, SignerKey, wire::*};
use deve_protocol::{parts::Payload, server::*};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;
pub const HTTP: &str = "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: deve.v1\r\n\r\n";
pub const HELLO: &str = r#"{"jsonrpc":"2.0","id":"h","method":"hello","params":{"version":1,"client":{"name":"","version":""},"required_capabilities":[]}}"#;
pub const STATUS: &str = r#"{"jsonrpc":"2.0","id":"s","method":"repo.status","params":{}}"#;

pub fn context() -> Context {
    Context {
        repo: RepoId([9; 32]),
        instance: Bytes(vec![0xff]),
        host_key: SignerKey([1; 32]),
        root_key: SignerKey([2; 32]),
        challenge: Bytes32([7; 32]),
    }
}
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

pub enum Job {
    Open(Ticket),
    Bind(Ticket, SignerKey),
    Proof(SignerKey, [u8; 99], Signature),
    Call(Ticket),
    Finish(Ticket, Payload),
    Free,
    Closed,
}
/// The store's fatal cause, as a test sets it.
pub type Cause = Arc<OnceLock<ErrorCode>>;
pub struct Fake(mpsc::Sender<Job>, Cause);
pub fn host() -> (Fake, mpsc::Receiver<Job>) {
    failing(Cause::default())
}
/// [host], whose store fails when the test sets `cause`.
pub fn failing(cause: Cause) -> (Fake, mpsc::Receiver<Job>) {
    let (tx, rx) = mpsc::channel(32);
    (Fake(tx, cause), rx)
}
impl Host for Fake {
    fn verify(&mut self, key: SignerKey, msg: &[u8; 99], sig: &Signature) -> bool {
        self.0.try_send(Job::Proof(key, *msg, sig.clone())).unwrap();
        sig.0[0] == 1
    }
    fn open(&mut self, t: Ticket) {
        self.0.try_send(Job::Open(t)).unwrap();
    }
    fn bind(&mut self, t: Ticket, k: SignerKey) {
        self.0.try_send(Job::Bind(t, k)).unwrap();
    }
    fn call(&mut self, t: Ticket, _: &str, c: Call<'_>) {
        assert_eq!(t.method(), Some(c.method()));
        self.0.try_send(Job::Call(t)).unwrap();
    }
    fn finish(&mut self, t: Ticket, p: Payload) {
        self.0.try_send(Job::Finish(t, p)).unwrap();
    }
    fn pull(&mut self, _: deve_protocol::server::Pull) {
        unreachable!("these tests open no stream");
    }
    fn applied(
        &mut self,
        _: &deve_model::wire::Token,
        _: deve_model::BranchId,
        _: deve_protocol::server::StreamScope,
    ) -> Option<u64> {
        None
    }
    fn reply_free(&mut self) {
        self.0.try_send(Job::Free).unwrap();
    }
    fn closed(&mut self) {
        let _ = self.0.try_send(Job::Closed);
    }
    fn failed(&self) -> Option<ErrorCode> {
        self.1.get().copied()
    }
}
pub fn masked(op: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![op];
    match body.len() {
        n @ 0..=125 => v.push(128 | n as u8),
        n @ 126..=65535 => {
            v.push(254);
            v.extend((n as u16).to_be_bytes());
        }
        n => {
            v.push(255);
            v.extend((n as u64).to_be_bytes());
        }
    }
    v.extend([0; 4]);
    v.extend(body);
    v
}
