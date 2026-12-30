//! What a client keeps past a version without heads. No other test shares the
//! allocator.
#![allow(unsafe_code)]
#[path = "support/counting.rs"]
mod counting;
use counting::LIVE;
use deve_model::{
    BranchId, NodeId, RepoId, SignerKey,
    json::{Encode, Outgoing},
    wire::*,
};
use deve_protocol::{client::Session, limits::HostLimits};
use std::sync::atomic::Ordering::Relaxed;

const REPO: RepoId = RepoId([9; 32]);

fn feed(s: &mut Session, text: &str) {
    assert!(s.receive(text).unwrap().is_none());
}

/// A window of short deletes, the change that grows most when it is decoded.
#[test]
fn what_follows_a_held_end_is_kept_in_wire_form() {
    let mut s = Session::new(REPO, Bytes(vec![255]));
    let hello = Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "t".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
        repo: REPO,
        instance: Bytes(vec![255]),
        descriptor: None,
    });
    s.start(&hello).unwrap();
    let greeting = Reply::Hello(HelloResult {
        repo: REPO,
        instance: Bytes(vec![255]),
        host_key: SignerKey([1; 32]),
        author: None,
        challenge: Bytes32([7; 32]),
        version: 1,
        capabilities: Default::default(),
        limits: HostLimits::default().wire,
    });
    s.receive(&Outgoing::Result("1", &greeting).to_json())
        .unwrap();
    s.start(&Call::StreamOpen(StreamOpen {
        branch: BranchId([0; 16]),
        scope: Scope::Doc(NodeId([6; 32])),
        window_bytes: 2 << 20,
    }))
    .unwrap();
    let granted = Reply::StreamOpen(Subscription {
        subscription: 1,
        window_bytes: 2 << 20,
    });
    s.receive(&Outgoing::Result("2", &granted).to_json())
        .unwrap();
    // The snapshot of an empty document whose version lists no heads: the
    // subscription holds after it.
    let version = Version {
        count: 65,
        fingerprint: [2; 32],
        frontier_ref: [1; 16],
        heads: None,
    };
    let begin = Push::SnapshotBegin(SnapshotBegin {
        subscription: 1,
        message: 1,
        version: version.clone(),
    });
    let end = Push::SnapshotEnd(SnapshotEnd {
        subscription: 1,
        message: 2,
        parts: 0,
        bytes: begin.staged_bytes(),
        cursor: Bytes(vec![1]),
        fingerprint: version.fingerprint,
    });
    feed(&mut s, &Outgoing::Push(&begin).to_json());
    feed(&mut s, &Outgoing::Push(&end).to_json());
    let delete = TextChange::Delete(deve_model::wire::DeletePayload { pos: 0, len: 1 });
    let mut texts = Vec::new();
    let mut sent = 0;
    for part in 0.. {
        let push = Push::StreamPart(StreamPart {
            subscription: 1,
            message: 3 + u64::from(part),
            part,
            content: ChangeContent::Text(vec![delete.clone(); 2_000]),
        });
        let text = Outgoing::Push(&push).to_json();
        if sent + text.len() > 2 << 20 {
            break;
        }
        sent += text.len();
        texts.push(text);
    }
    assert!(sent > 1 << 20, "{sent}");
    let before = LIVE.load(Relaxed);
    for text in &texts {
        feed(&mut s, text);
    }
    let kept = LIVE.load(Relaxed) - before;
    assert!(kept <= sent + sent / 4, "{kept} bytes kept of {sent} sent");
}
