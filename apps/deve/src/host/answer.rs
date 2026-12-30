//! The protocol borrows input for one callback. Only owned jobs cross to
//! the writer. Flights retains the byte charge until handoff. `hello` is
//! answered here, from the session the writer published; one that finds the
//! store failed is the writer's to answer.
use super::{
    Point,
    engine::{Opening, Queue, Work},
    read,
    stream::Binding,
    write,
};
use deve_model::{
    BranchId, SignerKey,
    session::TAG_LOCAL_SESSION,
    wire::{Call, Error, Signature, StopCause, Token},
};
use deve_protocol::{
    parts::{Identity, Payload},
    server::{Completion, Host, Pull, Sender, StreamScope, Ticket},
};
use tokio::sync::watch;

pub(super) struct Connection {
    pub conn: u64,
    pub queue: Queue,
    pub closed: bool,
    pub binding: Binding,
    pub hello: watch::Receiver<Opening>,
    /// Until `hello` is answered.
    pub opening: Option<Sender>,
}
impl Connection {
    fn submit(&self, job: Work) {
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
        let tx = self.opening.take().expect("one hello");
        let session = *self.hello.borrow();
        match session {
            Ok(session) => {
                // The driver that called is the receiver.
                let sent = tx.send(Completion::Opened(ticket, session.author()));
                debug_assert!(sent.is_ok(), "{sent:?}");
                self.submit(Work::Open(self.conn, session));
            }
            // Through the writer, which may not have registered this
            // connection yet: it says the cause first and the answer after.
            Err(cause) => {
                let error = Error::StoreStopped(StopCause { cause });
                self.submit(Work::Refuse(self.conn, ticket, error));
            }
        }
    }
    fn bind(&mut self, ticket: Ticket, key: SignerKey) {
        self.submit(Work::Bind(self.conn, ticket, key));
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
            Call::RequestStatus(s) => Work::RequestStatus(self.conn, ticket, s),
            Call::RequestDetail(d) => Work::RequestDetail(self.conn, ticket, d),
            Call::RequestMissing(m) => Work::Missing(self.conn, ticket, m),
            Call::RepoStatus(_) => Work::Status(self.conn, ticket),
            Call::FolderAttach(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Attach(item))
            }
            Call::FolderDetach(_) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Detach)
            }
            Call::FolderStatus(_) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Status)
            }
            Call::FolderScan(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Scan(item))
            }
            Call::FolderResume(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Resume(item))
            }
            Call::FolderRestore(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Restore(item))
            }
            Call::FolderMove(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Move(item))
            }
            Call::FolderKept(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Kept(item))
            }
            Call::FolderExport(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Export(item))
            }
            Call::FolderDiscard(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Discard(item))
            }
            Call::FolderCandidates(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Candidates(item))
            }
            Call::FolderCandidateShow(item) => Work::Folder(
                self.conn,
                ticket,
                super::folder::Request::CandidateShow(item),
            ),
            Call::FolderMarks(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Marks(item))
            }
            Call::FolderMarkShow(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::MarkShow(item))
            }
            Call::FolderMarkClear(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::MarkClear(item))
            }
            Call::FolderProblems(item) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Problems(item))
            }
            Call::FolderForget(req) => {
                Work::Folder(self.conn, ticket, super::folder::Request::Forget(req))
            }
            call @ (Call::IdentityGrants(_)
            | Call::FrontierHeads(_)
            | Call::ViewInclusion(_)
            | Call::TreeList(_)
            | Call::TreeResolve(_)
            | Call::ViewGet(_)
            | Call::ViewCheckout(_)
            | Call::HistoryList(_)
            | Call::AnchorList(_)
            | Call::BranchAliasList(_)
            | Call::BranchAliasResolve(_)) => {
                let call = read::Call::owned(call).expect("a read method");
                Work::Read(self.conn, ticket, call)
            }
            Call::StreamResume(s) => Work::Resume(self.conn, ticket, s),
            Call::StreamOpen(_) | Call::StreamAck(_) | Call::StreamClose(_) => {
                unreachable!("the session keeps the streams")
            }
        });
    }
    fn pull(&mut self, pull: Pull) {
        self.submit(Work::Pull(self.conn, pull));
    }
    fn applied(&mut self, cursor: &Token, branch: BranchId, scope: StreamScope) -> Option<u64> {
        self.binding.applied(cursor, branch, scope)
    }
    fn finish(&mut self, ticket: Ticket, payload: Payload) {
        self.submit(match payload.identity() {
            Identity::Write { .. } => write::finish(self.conn, ticket, self.queue.repo, payload),
            Identity::Frontier(_) => Work::FrontierFinish(self.conn, ticket, payload),
        });
    }
    fn reply_free(&mut self) {
        self.queue.send(Work::ReplyFree(self.conn));
    }
    fn draining(&self) -> bool {
        self.queue.draining.get()
    }
    fn refused(&mut self) {
        self.queue.hooks.reached(Point::Dropped);
    }
    fn closed(&mut self) {
        if !self.closed {
            self.closed = true;
            self.queue.send(Work::Closed(self.conn));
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
