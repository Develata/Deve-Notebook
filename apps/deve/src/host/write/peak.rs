//! D76: one I/O thread, from the complete text through the retained write.
#![allow(unsafe_code)]

use super::*;
use deve_model::{
    json::{Encode, Outgoing},
    wire::{Bytes, Bytes32, Call, Frames, MESSAGE_BYTES, Signature},
};
use deve_protocol::{
    limits::DECODE_PEAK_BYTES,
    parts::Payload,
    server::{Admission, Context, Host, Input, Session},
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Forward unchanged pointers and layouts. The default realloc counts
// both blocks during growth. Only the synchronous test thread enables counting.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && PEAK.get() != 0 {
            let live = LIVE.get() + layout.size();
            LIVE.set(live);
            PEAK.set(PEAK.get().max(live));
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if PEAK.get() != 0 {
            LIVE.set(LIVE.get().saturating_sub(layout.size()));
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

const REPO: RepoId = RepoId([1; 32]);
const KEY: SignerKey = SignerKey([2; 32]);

// Let Session parse, decode and issue a real Ticket. Keep the job on this
// thread so its canonical bytes remain charged when we read the counters.
#[derive(Default)]
struct Capture(Option<Job>);

impl Host for Capture {
    fn open(&mut self, ticket: Ticket) {
        self.0 = Some(Job::Open(1, ticket));
    }
    fn call(&mut self, ticket: Ticket, _: &str, call: Call<'_>) {
        let Call::EntrySubmit(e) = call else {
            unreachable!()
        };
        self.0 = Some(super::entry(1, ticket, REPO, e));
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
    fn reply_free(&mut self) {}
    fn closed(&mut self) {}
}

fn ready() -> Session<Capture> {
    let permit = Admission::new(Default::default())
        .unwrap()
        .reserve()
        .unwrap();
    let context = Context {
        repo: REPO,
        host_key: KEY,
        instance: Bytes(vec![]),
        root_key: SignerKey([3; 32]),
        challenge: Bytes32([4; 32]),
    };
    let mut session = Session::new(permit, context, Capture::default()).unwrap();
    let hello = r#"{"jsonrpc":"2.0","id":"h","method":"hello","params":{"version":1,"client":{"name":"","version":""},"required_capabilities":[]}}"#;
    session.receive(0, Input::Text(hello)).unwrap();
    let Some(Job::Open(_, ticket)) = session.host_mut().0.take() else {
        panic!()
    };
    session.opened(ticket, None).unwrap();
    session.take_reply().unwrap();
    session
}

fn message() -> (String, usize) {
    let call = |count| {
        let frames = Frames::new(std::iter::repeat_n(&[][..], count)).unwrap();
        let bytes = RequestV1::encode_signed_entry(REPO, frames.iter()).unwrap();
        Call::EntrySubmit(EntrySubmit {
            repo: REPO,
            creating_key: KEY,
            request_id: [3; 16],
            digest: Sha256::new()
                .chain_update(TAG_REQUEST_DIGEST)
                .chain_update(bytes)
                .finalize()
                .into(),
            frames,
        })
    };
    let room = MESSAGE_BYTES - Outgoing::Call("1", &call(1)).encoded_len();
    // Each extra frame costs a comma and two quotes. Fill the remainder in the ID.
    let count = 1 + room / 3;
    let id = "1".repeat(1 + room % 3);
    let text = Outgoing::Call(&id, &call(count)).to_json();
    assert_eq!(text.len(), MESSAGE_BYTES);
    (text, count)
}

#[test]
fn empty_frames_decode_peak() {
    PEAK.set(1);
    let mut session = ready();
    let (text, count) = message();
    let base = LIVE.get();
    PEAK.set(base);
    session.receive(1, Input::Text(&text)).unwrap();
    let peak = PEAK.replace(0) - base;
    let live = LIVE.get() - base;
    let Some(Job::Write {
        bytes,
        kind: Kind::Entry,
        ..
    }) = &session.host_mut().0
    else {
        panic!("expected a retained entry write")
    };
    eprintln!(
        "frames={count} text={} retained={} live={live} peak={peak} limit={DECODE_PEAK_BYTES}",
        text.len(),
        bytes.len()
    );
    assert_eq!(bytes.len(), bytes.capacity());
    assert!(live >= bytes.len());
    assert!(
        peak as u64 <= DECODE_PEAK_BYTES,
        "peak={peak} limit={DECODE_PEAK_BYTES}"
    );
}
