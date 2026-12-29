//! Synchronous host tests. The counter covers just this thread, with a signed
//! net change so a drop can be measured separately from the allocation.
#![allow(unsafe_code)]

use super::{engine::Work, write};
use deve_model::{
    RepoId, SignerKey,
    wire::{Bytes, Bytes32, Call, Signature},
};
use deve_protocol::{
    limits::HostLimits,
    parts::Payload,
    server::{Admission, Context, Host, Input, Pull, Session, Ticket},
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Count {
    pub net: isize,
    pub peak: usize,
}

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
thread_local! {
    static COUNT: Cell<Option<Count>> = const { Cell::new(None) };
}

fn change(bytes: isize) {
    if let Some(mut count) = COUNT.get() {
        count.net = count.net.saturating_add(bytes);
        count.peak = count.peak.max(count.net.max(0) as usize);
        COUNT.set(Some(count));
    }
}

// SAFETY: Forward unchanged pointers and layouts. The default realloc counts
// both blocks during growth. Counting uses only a constant-initialized Cell.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            change(layout.size() as isize);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        change(-(layout.size() as isize));
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub(super) fn count<T>(f: impl FnOnce() -> T) -> (T, Count) {
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            COUNT.set(None);
        }
    }
    assert!(COUNT.get().is_none());
    let _stop = Stop;
    COUNT.set(Some(Count::default()));
    (f(), COUNT.get().unwrap())
}

pub(super) const REPO: RepoId = RepoId([1; 32]);
pub(super) const KEY: SignerKey = SignerKey([2; 32]);

// Let Session parse, decode and issue a real Ticket. Keep the job on this
// thread so its bytes remain charged. A stream test answers the pull itself.
#[derive(Default)]
pub(super) struct Capture {
    pub job: Option<Work>,
    pub ticket: Option<Ticket>,
    pub pull: Option<Pull>,
}

impl Host for Capture {
    fn open(&mut self, ticket: Ticket) {
        self.ticket = Some(ticket);
    }
    fn call(&mut self, ticket: Ticket, _: &str, call: Call<'_>) {
        self.job = Some(match call {
            Call::EntrySubmit(e) => write::entry(1, ticket, REPO, e),
            Call::Command(c) => write::command(1, ticket, REPO, c),
            Call::StreamResume(_) => {
                self.ticket = Some(ticket);
                return;
            }
            _ => unreachable!(),
        });
    }
    fn verify(&mut self, _: SignerKey, _: &[u8; 99], _: &Signature) -> bool {
        unreachable!()
    }
    fn bind(&mut self, _: Ticket, _: SignerKey) {
        unreachable!()
    }
    fn finish(&mut self, _: Ticket, _: Payload) {
        unreachable!()
    }
    fn pull(&mut self, pull: Pull) {
        assert!(self.pull.replace(pull).is_none());
    }
    fn applied(
        &mut self,
        _: &deve_model::wire::Token,
        _: deve_model::BranchId,
        _: deve_protocol::server::StreamScope,
    ) -> Option<u64> {
        unreachable!()
    }
    fn reply_free(&mut self) {}
    fn closed(&mut self) {}
}

pub(super) fn ready(limits: HostLimits) -> Session<Capture> {
    let permit = Admission::new(limits).unwrap().reserve().unwrap();
    let context = Context {
        repo: REPO,
        host_key: KEY,
        instance: Bytes(vec![]),
        root_key: SignerKey([3; 32]),
        challenge: Bytes32([4; 32]),
    };
    let mut session = Session::new(permit, context, Capture::default()).unwrap();
    let hello = r#"{"jsonrpc":"2.0","id":"h","method":"hello","params":{"version":1,"client":{"name":"","version":""},"required_capabilities":[],"repo":"0101010101010101010101010101010101010101010101010101010101010101","instance":""}}"#;
    session.receive(0, Input::Text(hello)).unwrap();
    let ticket = session.host_mut().ticket.take().unwrap();
    session.opened(ticket, None).unwrap();
    session.take_reply().unwrap();
    session
}
