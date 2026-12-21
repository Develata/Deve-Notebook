//! The protocol borrows input for one callback. Only owned jobs cross to
//! the writer. Flights retains the byte charge until handoff.
use super::{
    Point,
    engine::{Job, Queue},
    read, write,
};
use deve_model::{
    SignerKey,
    session::TAG_LOCAL_SESSION,
    wire::{Call, Empty, Error, Signature},
};
use deve_protocol::{
    parts::{Identity, Payload},
    server::{Host, Ticket},
};

pub(super) struct Connection {
    pub conn: u64,
    pub queue: Queue,
    pub closed: bool,
}
impl Connection {
    fn unimplemented(&self, ticket: Ticket) -> Job {
        Job::Refuse(self.conn, ticket, Error::MethodNotFound(Empty {}))
    }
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
            Call::Hello(_) | Call::SessionBind(_) => {
                unreachable!("handshake belongs to the session")
            }
            Call::WriteBegin(_)
            | Call::WritePart(_)
            | Call::WriteFinish(_)
            | Call::WriteAbort(_)
            | Call::FrontierBegin(_)
            | Call::FrontierPart(_)
            | Call::FrontierFinish(_)
            | Call::FrontierAbort(_) => unreachable!("uploads belong to the session assembler"),
            Call::Command(c) => write::command(self.conn, ticket, self.queue.repo, c),
            Call::EntrySubmit(e) => write::entry(self.conn, ticket, self.queue.repo, e),
            Call::RequestStatus(s) => Job::RequestStatus(self.conn, ticket, s),
            Call::RequestDetail(d) => Job::RequestDetail(self.conn, ticket, d),
            Call::RequestMissing(m) => Job::Missing(self.conn, ticket, m),
            Call::RepoStatus(_) => Job::Status(self.conn, ticket),
            Call::IdentityGrants(g) => Job::Read(self.conn, ticket, read::Call::IdentityGrants(g)),
            Call::FrontierHeads(h) => Job::Read(self.conn, ticket, read::Call::FrontierHeads(h)),
            Call::ViewInclusion(i) => Job::Read(self.conn, ticket, read::Call::ViewInclusion(i)),
            Call::TreeList(l) => Job::Read(self.conn, ticket, read::Call::TreeList(l)),
            Call::TreeResolve(r) => Job::Read(self.conn, ticket, read::Call::TreeResolve(r)),
            Call::ViewGet(g) => Job::Read(self.conn, ticket, read::Call::ViewGet(g)),
            Call::ViewCheckout(c) => Job::Read(self.conn, ticket, read::Call::ViewCheckout(c)),
            Call::HistoryList(h) => Job::Read(self.conn, ticket, read::Call::HistoryList(h)),
            Call::AnchorList(a) => {
                let call = read::Call::AnchorList {
                    branch: a.branch,
                    at: a.at,
                    name: a.name.map(Into::into),
                    page: a.page,
                };
                Job::Read(self.conn, ticket, call)
            }
            Call::BranchAliasList(l) => {
                Job::Read(self.conn, ticket, read::Call::BranchAliasList(l))
            }
            Call::BranchAliasResolve(r) => {
                let call = read::Call::BranchAliasResolve(r.name.into());
                Job::Read(self.conn, ticket, call)
            }
            // Part 7.
            Call::StreamOpen(_)
            | Call::StreamResume(_)
            | Call::StreamAck(_)
            | Call::StreamClose(_) => self.unimplemented(ticket),
        });
    }
    fn finish(&mut self, ticket: Ticket, payload: Payload) {
        self.submit(match payload.identity() {
            Identity::Write { .. } => write::finish(self.conn, ticket, self.queue.repo, payload),
            Identity::Frontier(_) => Job::FrontierFinish(self.conn, ticket, payload),
        });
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
