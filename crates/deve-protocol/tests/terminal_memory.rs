//! What a client keeps once a subscription or the session is over. No other
//! test shares the allocator.
#![allow(unsafe_code)]
#[path = "support/counting.rs"]
mod counting;
use counting::LIVE;
use deve_model::{
    ActorId, BranchId, NodeId, OpId, RepoId, SignerKey,
    json::{Encode, Outgoing},
    wire::*,
};
use deve_protocol::{client::Session, limits::HostLimits};
use std::{borrow::Cow, sync::atomic::Ordering::Relaxed};

const REPO: RepoId = RepoId([9; 32]);

fn feed(s: &mut Session, push: &Push<'_>) {
    assert!(
        s.receive(&Outgoing::Push(push).to_json())
            .unwrap()
            .is_none()
    );
}

fn version() -> Version {
    let id = OpId([1; 32]);
    let mut bytes = 1u32.to_be_bytes().to_vec();
    bytes.extend(id.0);
    Version {
        count: 1,
        fingerprint: deve_model::request::record_checksum(&bytes),
        frontier_ref: [1; 16],
        heads: Some(vec![id]),
    }
}

/// A session with one document stream whose empty snapshot has been taken.
fn caught_up() -> Session {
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
    let begin = Push::SnapshotBegin(SnapshotBegin {
        subscription: 1,
        message: 1,
        version: version(),
    });
    let end = Push::SnapshotEnd(SnapshotEnd {
        subscription: 1,
        message: 2,
        parts: 0,
        bytes: begin.staged_bytes(),
        cursor: Bytes(vec![1]),
        fingerprint: version().fingerprint,
    });
    feed(&mut s, &begin);
    feed(&mut s, &end);
    assert!(s.event().is_some());
    s
}

/// A part of a commit that inserts `text`.
fn insert(part: u32, text: &str) -> Push<'_> {
    Push::StreamPart(StreamPart {
        subscription: 1,
        message: 3 + u64::from(part),
        part,
        content: ChangeContent::Text(vec![TextChange::Insert(InsertChange {
            pos: 0,
            op: OpId([5; 32]),
            offset: 0,
            len: text.len() as u32,
            author: ActorId([4; 32]),
            text: Cow::Borrowed(text),
        })]),
    })
}

/// A reset frees the events it drops and the room they stood in, and a session
/// that a fault has closed frees what it had staged.
#[test]
fn a_reset_and_a_closed_session_free_what_they_held() {
    let mut s = caught_up();
    let before = LIVE.load(Relaxed);
    for n in 0..4_000 {
        let end = Push::CommitEnd(CommitEnd {
            subscription: 1,
            message: 3 + n,
            parts: 0,
            cursor: Bytes(vec![1]),
            version: version(),
        });
        feed(&mut s, &end);
    }
    let held = LIVE.load(Relaxed) - before;
    assert!(held > 512 << 10, "{held}");
    feed(
        &mut s,
        &Push::StreamReset(StreamReset {
            subscription: 1,
            message: 4_003,
            code: ErrorCode::CursorInvalidEvicted,
            detail: SnapshotLimit { limit: None },
        }),
    );
    let left = LIVE.load(Relaxed).saturating_sub(before);
    assert!(left < 4 << 10, "{left} bytes left of {held}");

    let mut s = caught_up();
    let before = LIVE.load(Relaxed);
    let text = "x".repeat(4 << 10);
    for part in 0..64 {
        feed(&mut s, &insert(part, &text));
    }
    let held = LIVE.load(Relaxed) - before;
    assert!(held > 256 << 10, "{held}");
    // The same part again: a message number out of order closes the session.
    let again = Outgoing::Push(&insert(0, "a")).to_json();
    assert!(s.receive(&again).is_err());
    assert!(s.closed());
    let left = LIVE.load(Relaxed).saturating_sub(before);
    assert!(left < 4 << 10, "{left} bytes left of {held}");
}
