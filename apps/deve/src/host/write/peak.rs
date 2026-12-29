//! D76: one I/O thread, from the complete text through the retained write.

use super::*;
pub(super) use crate::host::test_probe::{KEY, REPO};
use crate::host::test_probe::{count as allocations, ready};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId,
    json::{Encode, Outgoing},
    request::{Command, CommandBase, CommandV1, EditInput, RequestForm, Splice},
    wire::{Call, CommandCall, Frames, MESSAGE_BYTES},
};
use deve_protocol::{limits::DECODE_PEAK_BYTES, server::Input};

pub(super) fn capture(call: &Call<'_>) -> Work {
    let mut session = ready(Default::default());
    let text = Outgoing::Call("1", call).to_json();
    session.receive(1, Input::Text(&text)).unwrap();
    session.host_mut().job.take().unwrap()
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
    let mut session = ready(Default::default());
    let (text, count) = message();
    let (_, used) = allocations(|| session.receive(1, Input::Text(&text)).unwrap());
    let peak = used.peak;
    let live = usize::try_from(used.net).unwrap();
    let Some(Work::Write {
        source: Source::Bytes(bytes),
        ..
    }) = &session.host_mut().job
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
        let mut session = ready(Default::default());
        let (_, used) = allocations(|| session.receive(1, Input::Text(text)).unwrap());
        let peak = used.peak;
        let Some(Work::Write {
            source: Source::Bytes(bytes),
            ..
        }) = &session.host_mut().job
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
