//! The protocol borrows input for one callback. Only tickets and fixed-size
//! values cross to the writer. Flights retains the byte charge until handoff.
use super::{
    Point,
    engine::{Job, Queue},
};
use deve_model::{
    SignerKey,
    session::TAG_LOCAL_SESSION,
    wire::{Call, Signature},
};
use deve_protocol::{
    parts::Payload,
    server::{Host, Ticket},
};

pub(super) struct Connection {
    pub conn: u64,
    pub queue: Queue,
    pub closed: bool,
}
impl Connection {
    fn submit(&self, job: Job) {
        if self.queue.draining.get() {
            self.queue.hooks.reached(Point::Dropped);
        } else {
            self.queue.send(job);
            self.queue.hooks.reached(Point::Queued);
        }
    }
}

impl Host for Connection {
    fn verify(&mut self, key: SignerKey, message: &[u8; 99], signature: &Signature) -> bool {
        let mut tagged = [0; TAG_LOCAL_SESSION.len() + 99];
        tagged[..TAG_LOCAL_SESSION.len()].copy_from_slice(TAG_LOCAL_SESSION);
        tagged[TAG_LOCAL_SESSION.len()..].copy_from_slice(message);
        deve_ledger::verify_ed25519(&tagged, &key, &signature.0).is_ok()
    }
    fn open(&mut self, ticket: Ticket) {
        self.submit(Job::Open(self.conn, ticket));
    }
    fn bind(&mut self, ticket: Ticket, key: SignerKey) {
        self.submit(Job::Bind(self.conn, ticket, key));
        if !self.queue.draining.get() {
            self.queue.hooks.reached(Point::BindQueued);
        }
    }
    fn call(&mut self, ticket: Ticket, _: &str, call: Call<'_>) {
        self.submit(match call {
            Call::Hello(_) => unreachable!("hello belongs to the session"),
            Call::RepoStatus(_) => Job::Status(self.conn, ticket),
            _ => Job::Refuse(self.conn, ticket),
        });
    }
    fn finish(&mut self, ticket: Ticket, _: Payload) {
        self.submit(Job::Refuse(self.conn, ticket));
    }
    fn reply_free(&mut self) {
        self.queue.send(Job::ReplyFree(self.conn));
    }
    fn closed(&mut self) {
        if !self.closed {
            self.closed = true;
            self.queue.send(Job::Closed(self.conn));
            self.queue.hooks.reached(Point::Disconnected);
        }
    }
}
// Cancellation can precede even the first poll of serve or Session::new.
impl Drop for Connection {
    fn drop(&mut self) {
        self.closed();
    }
}
