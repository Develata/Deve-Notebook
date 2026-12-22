//! What a write's settlement gives besides its receipt: the next base (P6,
//! O5) and the log's report of slow anchor checks (S1 §11).
#![cfg(all(unix, feature = "testkit"))]
#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    host::{command, grant::AUTHOR, run},
    reads::{Peer, committed, make, node},
};
use deve_app::{
    device::DeviceKey,
    host::{VersionLimits, fingerprint},
};
use deve_core::DeviceSigner;
use deve_model::{
    Anchor, BranchId, Frontier, IntentId, NodeId, NodeKind, Op, OpId, Payload, Target,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
    wire::*,
};
use deve_protocol::client::Response;
use std::{
    collections::BTreeSet,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

fn base(n: u8, heads: &[OpId]) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        base: heads.iter().copied().collect(),
        intent: IntentId([n; 16]),
    }
}

/// Command `n` of this file: the fixture's own writes have the low IDs.
fn numbered(f: &Fixture, n: u8, cmd: Command<'static>) -> CommandCall<'static> {
    command(f, 100 + n, cmd)
}

/// Send one command, which commits: its receipt and its next base.
async fn settle(peer: &mut Peer, call: &CommandCall<'static>) -> (Receipt, Option<NextBase>) {
    match peer.call(&Call::Command(call.clone())).await.unwrap() {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(receipt),
            next_base,
        })) => {
            assert_eq!(receipt.state, ReceiptState::Committed, "{receipt:?}");
            (*receipt, next_base)
        }
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// Command `n` and its resend: the op it made, and its next base, the same
/// both times and naming the same held set.
async fn version(f: &Fixture, peer: &mut Peer, n: u8, cmd: Command<'static>) -> (OpId, Vec<OpId>) {
    let call = numbered(f, n, cmd);
    let (receipt, first) = settle(peer, &call).await;
    let (again, resent) = settle(peer, &call).await;
    assert_eq!(receipt.ops[0].op, again.ops[0].op);
    assert_eq!(first, resent);
    let Some(NextBase::Version(version)) = first else {
        panic!("command {n}: {first:?}")
    };
    let heads = version.heads.expect("few heads come with the version");
    assert_eq!(version.count as usize, heads.len());
    assert_eq!(version.fingerprint, fingerprint(&heads));
    (receipt.ops[0].op, heads)
}

#[test]
fn every_command_but_an_alias_answers_a_next_base_that_the_next_one_commits_on() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let parent = NodeId::ROOT;
        let (dir, at) = version(
            &f,
            &mut c,
            1,
            Command::DirCreate {
                parent,
                base: base(1, &[]),
                name: "d",
            },
        )
        .await;
        let (doc_op, at) = version(
            &f,
            &mut c,
            2,
            Command::DocCreate {
                parent,
                base: base(2, &at),
                name: "a",
            },
        )
        .await;
        let doc = node(doc_op);
        let (_, at) = version(
            &f,
            &mut c,
            3,
            Command::TreeRename {
                node: doc,
                base: base(3, &at),
                name: "b",
            },
        )
        .await;
        let (_, at) = version(
            &f,
            &mut c,
            4,
            Command::TreeMove {
                node: doc,
                base: base(4, &at),
                dst: node(dir),
            },
        )
        .await;
        let typed = EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text: "héllo",
        }]);
        let (_, at) = version(
            &f,
            &mut c,
            5,
            Command::DocEdit {
                doc,
                base: base(5, &at),
                merge: false,
                input: typed,
            },
        )
        .await;
        let (_, after) = version(
            &f,
            &mut c,
            6,
            Command::AnchorCreate {
                base: base(6, &at),
                name: "v",
                message: "m",
            },
        )
        .await;
        // An anchor's next base is the version it names.
        assert_eq!(after, at);
        let (undo, at) = version(
            &f,
            &mut c,
            7,
            Command::UndoIntent {
                base: base(7, &after),
                target_author: AUTHOR,
                target_intent: IntentId([5; 16]),
            },
        )
        .await;
        let (_, at) = version(
            &f,
            &mut c,
            8,
            Command::RedoOps {
                base: base(8, &at),
                targets: BTreeSet::from([undo]),
            },
        )
        .await;
        let (_, at) = version(
            &f,
            &mut c,
            9,
            Command::TreeDelete {
                node: doc,
                base: base(9, &at),
            },
        )
        .await;
        let (_, at) = version(
            &f,
            &mut c,
            10,
            Command::TreeRestore {
                node: doc,
                base: base(10, &at),
                dst: parent,
            },
        )
        .await;
        version(
            &f,
            &mut c,
            11,
            Command::TreeRename {
                node: doc,
                base: base(11, &at),
                name: "c",
            },
        )
        .await;
        // An alias write is not on a version, and answers none.
        let other = BranchId([7; 16]);
        let put = Command::BranchAliasPut {
            name: "draft",
            expected: None,
            to: other,
            intent: IntentId([12; 16]),
        };
        let removed = Command::BranchAliasRemove {
            name: "draft",
            expected: other,
            intent: IntentId([13; 16]),
        };
        for (n, cmd) in [(12, put), (13, removed)] {
            let call = numbered(&f, n, cmd);
            assert_eq!(settle(&mut c, &call).await.1, None);
            assert_eq!(settle(&mut c, &call).await.1, None);
        }
    });
}

async fn heads_of(peer: &mut Peer, frontier_ref: FrontierRef) -> Vec<OpId> {
    let call = Call::FrontierHeads(FrontierHeads {
        frontier_ref,
        page: 0,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::FrontierHeads(reply)) => reply.heads,
        other => panic!("expected heads, got {other:?}"),
    }
}

#[test]
fn a_next_base_too_wide_to_hold_still_brings_its_receipt() {
    run(async {
        let f = Fixture::initialized();
        // The slots and, over them, room for one head.
        let host = f.start_with(|config, _| {
            config.reads.versions.bytes = VersionLimits::default().bytes - (32 << 20) + 32;
        });
        let (mut c, _) = host.client().await;
        let doc = NodeKind::Doc;
        let a = make(&f, &mut c, 1, doc, NodeId::ROOT, "a", &[]).await;
        let b = make(&f, &mut c, 2, doc, NodeId::ROOT, "b", &[]).await;
        // An edit of `a` on its creation does not reach `b`: two heads.
        let edit = numbered(
            &f,
            1,
            Command::DocEdit {
                doc: node(a),
                base: base(1, &[a]),
                merge: false,
                input: EditInput::Splices(vec![Splice {
                    pos: 0,
                    len: 0,
                    text: "x",
                }]),
            },
        );
        let (receipt, held) = settle(&mut c, &edit).await;
        let Some(NextBase::Version(held)) = held else {
            panic!("one head fits: {held:?}")
        };
        let mut both = [receipt.ops[0].op, b];
        both.sort_unstable();
        // An anchor's next base is its base: here the two heads.
        let anchor = numbered(
            &f,
            2,
            Command::AnchorCreate {
                base: base(2, &both),
                name: "both",
                message: "",
            },
        );
        let too_wide = Some(NextBase::Unavailable(Unavailable { count: 2 }));
        let (first, next) = settle(&mut c, &anchor).await;
        assert_eq!(next, too_wide);
        let (again, next) = settle(&mut c, &anchor).await;
        assert_eq!(next, too_wide);
        assert_eq!(first.ops[0].op, again.ops[0].op);
        // A set that cannot fit drops nothing that is held.
        assert_eq!(
            heads_of(&mut c, held.frontier_ref).await,
            [receipt.ops[0].op]
        );
    });
}

/// The seconds one anchor check appears to take.
static STEP: AtomicU64 = AtomicU64::new(0);
static TICKS: AtomicU64 = AtomicU64::new(0);

/// A clock that moves `STEP` seconds between two looks, as long as `STEP`
/// does not fall.
fn ticking() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    static NOW: AtomicU64 = AtomicU64::new(0);
    TICKS.fetch_add(1, Ordering::SeqCst);
    let step = STEP.load(Ordering::SeqCst);
    let seconds = NOW.fetch_add(step, Ordering::SeqCst) + step;
    *START.get_or_init(Instant::now) + Duration::from_secs(seconds)
}

/// An anchor over `at` that the device signed itself, as a whole op.
fn signed_anchor(f: &Fixture, at: &[OpId], name: &str) -> Vec<u8> {
    let key = DeviceKey::open(&f.device).unwrap();
    let frontier: Frontier = at.iter().copied().collect();
    let op = Op {
        rules: deve_ledger::RULES_V1,
        repo: f.repo,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: key.public_key(),
        author: AUTHOR,
        grant: Some(f.genesis()),
        intent: IntentId([90; 16]),
        parents: Frontier::root(),
        auth_deps: frontier.clone(),
        payload: Payload::Anchor(Anchor {
            name: name.into(),
            message: "".into(),
            frontier,
        }),
    };
    let body = deve_ledger::encode(&op);
    deve_ledger::encode_frame(&body, &key.sign_op_body(&body).unwrap())
}

#[test]
fn an_anchor_check_over_two_seconds_is_logged_and_the_request_settles() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|_, env| env.anchor_clock = ticking);
        let (mut c, _) = host.client().await;
        let anchor = |n, name, at: &[OpId]| {
            numbered(
                &f,
                n,
                Command::AnchorCreate {
                    base: base(n, at),
                    name,
                    message: "",
                },
            )
        };
        let reports = || -> Vec<String> {
            let log = f.log();
            let lines = log.lines().filter(|l| l.starts_with("anchor_check "));
            lines.map(str::to_owned).collect()
        };
        STEP.store(3, Ordering::SeqCst);
        let create = numbered(
            &f,
            1,
            Command::DocCreate {
                parent: NodeId::ROOT,
                base: base(1, &[]),
                name: "a",
            },
        );
        let at = [settle(&mut c, &create).await.0.ops[0].op];
        // No anchor, no check.
        assert_eq!(TICKS.load(Ordering::SeqCst), 0);
        assert!(reports().is_empty());
        let slow = anchor(2, "slow", &at);
        settle(&mut c, &slow).await;
        let expected = format!("anchor_check request={} total_ms=3000", "66".repeat(16));
        assert_eq!(reports(), std::slice::from_ref(&expected));
        // A resend checks nothing, and reports nothing again.
        settle(&mut c, &slow).await;
        assert_eq!(reports(), std::slice::from_ref(&expected));
        // A signed entry is timed the same way.
        let call = Call::EntrySubmit(f.entry(90, &signed_anchor(&f, &at, "signed")));
        committed(c.call(&call).await.unwrap());
        let signed = format!("anchor_check request={} total_ms=3000", "5a".repeat(16));
        assert_eq!(reports(), [expected.clone(), signed.clone()]);
        // Two seconds are not over two seconds.
        STEP.store(2, Ordering::SeqCst);
        let ticks = TICKS.load(Ordering::SeqCst);
        settle(&mut c, &anchor(3, "quick", &at)).await;
        assert!(TICKS.load(Ordering::SeqCst) > ticks, "the check was timed");
        assert_eq!(reports(), [expected.clone(), signed.clone()]);
        // It is the total of a settlement that counts: one entry of two
        // anchors, each check of two seconds.
        let frames = ["one", "two"].map(|name| signed_anchor(&f, &at, name));
        let refs = [frames[0].as_slice(), frames[1].as_slice()];
        let mut both = f.entry(91, refs[0]);
        both.digest = RequestV1::signed_entry(f.repo, &refs).unwrap().digest();
        both.frames = Frames::new(refs).unwrap();
        committed(c.call(&Call::EntrySubmit(both)).await.unwrap());
        let total = format!("anchor_check request={} total_ms=4000", "5b".repeat(16));
        assert_eq!(reports(), [expected, signed, total]);
    });
}
