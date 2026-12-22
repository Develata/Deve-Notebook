//! D76: one I/O thread, from the complete text through the retained write.
#![allow(unsafe_code)]

use super::*;
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId,
    json::{Encode, Outgoing},
    request::{Command, CommandBase, CommandV1, EditInput, RequestForm, Splice},
    wire::{Bytes, Bytes32, Call, CommandCall, Frames, MESSAGE_BYTES, Signature},
};
use deve_protocol::{
    limits::DECODE_PEAK_BYTES,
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

pub(super) const REPO: RepoId = RepoId([1; 32]);
pub(super) const KEY: SignerKey = SignerKey([2; 32]);

// Let Session parse, decode and issue a real Ticket. Keep the job on this
// thread so its canonical bytes remain charged when we read the counters.
#[derive(Default)]
struct Capture(Option<Job>);

impl Host for Capture {
    fn open(&mut self, ticket: Ticket) {
        self.0 = Some(Job::Open(1, ticket));
    }
    fn call(&mut self, ticket: Ticket, _: &str, call: Call<'_>) {
        self.0 = Some(match call {
            Call::EntrySubmit(e) => super::entry(1, ticket, REPO, e),
            Call::Command(c) => super::command(1, ticket, REPO, c),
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
    fn pull(&mut self, _: deve_protocol::server::Pull) {
        unreachable!()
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

pub(super) fn capture(call: &Call<'_>) -> Job {
    let mut session = ready();
    let text = Outgoing::Call("1", call).to_json();
    session.receive(1, Input::Text(&text)).unwrap();
    session.host_mut().0.take().unwrap()
}

fn message() -> (String, usize) {
    let call = |count| {
        let frames = Frames::new(std::iter::repeat_n(&[][..], count)).unwrap();
        let bytes = RequestV1::encode_signed_entry(REPO, frames.iter()).unwrap();
        Call::EntrySubmit(EntrySubmit {
            repo: REPO,
            creating_key: KEY,
            request_id: [3; 16],
            digest: request_digest(&bytes),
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
        source: Source::Bytes(bytes),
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

/// A `doc.edit` message whose one splice text is as long as the limit allows.
fn edit_message(text: impl Fn(&str) -> String) -> String {
    let message = |filler: &str| {
        let text = text(filler);
        let command = Command::DocEdit {
            doc: NodeId([3; 32]),
            base: CommandBase {
                branch: BranchId::MAIN,
                intent: IntentId([4; 16]),
                base: Frontier::root(),
            },
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 0,
                text: &text,
            }]),
        };
        let command = CommandV1::new(ActorId([5; 32]), command).unwrap();
        let digest = RequestV1 {
            repo: REPO,
            form: RequestForm::Command(command.clone()),
        }
        .digest();
        let call = Call::Command(CommandCall {
            command,
            creating_key: KEY,
            request_id: [3; 16],
            digest,
            repo: REPO,
            method_version: 1,
        });
        Outgoing::Call("1", &call).to_json()
    };
    let mut n = MESSAGE_BYTES - message("").len();
    loop {
        let text = message(&"a".repeat(n));
        if text.len() <= MESSAGE_BYTES {
            return text;
        }
        n -= 1;
    }
}

// An escape in a splice text makes the I/O thread unescape the whole text
// before it encodes the canonical form. The widest such message, with the
// escape last, peaked at 6,289,451 bytes in the review of part 4.
#[test]
fn command_decode_peak() {
    let cases = [
        ("escape last", edit_message(|f| format!("{f}\n"))),
        ("escape first", edit_message(|f| format!("\n{f}"))),
        ("plain", edit_message(|f| f.to_owned())),
    ];
    for (name, text) in &cases {
        PEAK.set(1);
        let mut session = ready();
        let base = LIVE.get();
        PEAK.set(base);
        session.receive(1, Input::Text(text)).unwrap();
        let peak = PEAK.replace(0) - base;
        let Some(Job::Write {
            source: Source::Bytes(bytes),
            ..
        }) = &session.host_mut().0
        else {
            panic!("{name}: expected a retained command write")
        };
        eprintln!(
            "{name}: text={} retained={} peak={peak} limit={DECODE_PEAK_BYTES}",
            text.len(),
            bytes.len()
        );
        assert!(
            peak as u64 <= DECODE_PEAK_BYTES,
            "{name}: peak={peak} limit={DECODE_PEAK_BYTES}"
        );
    }
}
