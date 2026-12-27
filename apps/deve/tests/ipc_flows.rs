//! Whole flows over IPC: a change by one connection, read by another.
#![cfg(all(unix, feature = "testkit"))]
#[path = "ipc_flows/client/mod.rs"]
mod client;
#[allow(dead_code)]
mod common;
// Keep the six names used by the existing IPC acceptance rows.
#[path = "ipc_flows/adapter/mod.rs"]
mod editor;

use common::{
    Fixture,
    host::{
        command,
        grant::{AUTHOR, grant_op, signed},
        run,
    },
    reads::{Peer, committed, make, node, splice},
};
use deve_app::device::DeviceKey;
use deve_core::DeviceSigner;
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Frontier, IntentId, NodeId, NodeKind, Op, OpId,
    Payload, Target,
    request::{Command, CommandBase, EditInput, Splice},
    wire::*,
};
use deve_protocol::client::Response;

fn base(n: u8, heads: &[OpId]) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        base: heads.iter().copied().collect(),
        intent: IntentId([n; 16]),
    }
}

/// The ops of command `n`, which commits.
async fn send(f: &Fixture, peer: &mut Peer, n: u8, cmd: Command<'static>) -> Vec<OpId> {
    let call = Call::Command(command(f, n, cmd));
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(receipt),
            ..
        })) => {
            assert_eq!(receipt.state, ReceiptState::Committed, "{receipt:?}");
            receipt.ops.iter().map(|op| op.op).collect()
        }
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// The nodes of a directory at the tip, as `(id, name)`.
async fn list(peer: &mut Peer, parent: NodeId) -> Vec<(NodeId, String)> {
    let call = Call::TreeList(TreeList {
        branch: BranchId::MAIN,
        at: At::Tip,
        parent,
        page: None,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::TreeList(reply)) => {
            assert_eq!(reply.next, None);
            reply
                .nodes
                .iter()
                .map(|n| (n.id, n.name.to_string()))
                .collect()
        }
        other => panic!("expected a listing, got {other:?}"),
    }
}

type Runs = Vec<(OpId, u32, u32, ActorId)>;

/// A document's text and runs at `at`, and the heads of that version.
async fn document(peer: &mut Peer, at: At, doc: OpId) -> (String, Runs, Frontier) {
    let call = Call::ViewGet(ViewGet {
        branch: BranchId::MAIN,
        at,
        scope: Scope::Doc(node(doc)),
        page: None,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::ViewGet(reply)) => {
            assert_eq!(reply.next, None);
            let heads = reply.version.heads.expect("few heads");
            let [ViewPart::Doc(part)] = &reply.parts[..] else {
                panic!("one document")
            };
            let runs = part.runs.iter();
            (
                part.text.to_string(),
                runs.map(|r| (r.op, r.offset, r.len, r.author)).collect(),
                heads.into_iter().collect(),
            )
        }
        other => panic!("expected a view, got {other:?}"),
    }
}

#[test]
fn a_move_from_a_stale_base_keeps_a_concurrent_rename() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut renamer, _) = host.client().await;
        let (mut mover, _) = host.client().await;
        let dir = make(&f, &mut renamer, 1, NodeKind::Dir, NodeId::ROOT, "d", &[]).await;
        let doc = make(
            &f,
            &mut renamer,
            2,
            NodeKind::Doc,
            NodeId::ROOT,
            "a",
            &[dir],
        )
        .await;
        // Both write on the tree as the document was made.
        let rename = Command::TreeRename {
            node: node(doc),
            base: base(3, &[doc]),
            name: "b",
        };
        send(&f, &mut renamer, 3, rename).await;
        let moved = Command::TreeMove {
            node: node(doc),
            base: base(4, &[doc]),
            dst: node(dir),
        };
        send(&f, &mut mover, 4, moved).await;
        let (mut reader, _) = host.client().await;
        assert_eq!(
            list(&mut reader, node(dir)).await,
            [(node(doc), "b".to_string())]
        );
        assert_eq!(
            list(&mut reader, NodeId::ROOT).await,
            [(node(dir), "d".to_string())]
        );
    });
}

#[test]
fn a_deleted_document_is_restored_by_id_into_another_directory() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut writer, _) = host.client().await;
        let (mut reader, _) = host.client().await;
        let dir = make(&f, &mut writer, 1, NodeKind::Dir, NodeId::ROOT, "d", &[]).await;
        let doc = make(&f, &mut writer, 2, NodeKind::Doc, NodeId::ROOT, "a", &[dir]).await;
        let id = node(doc);
        let text = splice(&f, &mut writer, 3, id, doc, (0, 0), "kept").await;
        let delete = Command::TreeDelete {
            node: id,
            base: base(4, &[text]),
        };
        let deleted = send(&f, &mut writer, 4, delete).await;
        assert_eq!(
            list(&mut reader, NodeId::TRASH).await,
            [(id, "a".to_string())]
        );
        assert_eq!(
            list(&mut reader, NodeId::ROOT).await,
            [(node(dir), "d".to_string())]
        );
        let restore = Command::TreeRestore {
            node: id,
            base: base(5, &deleted),
            dst: node(dir),
        };
        send(&f, &mut writer, 5, restore).await;
        assert_eq!(list(&mut reader, NodeId::TRASH).await, []);
        assert_eq!(
            list(&mut reader, NodeId::ROOT).await,
            [(node(dir), "d".to_string())]
        );
        assert_eq!(list(&mut reader, node(dir)).await, [(id, "a".to_string())]);
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "kept");
    });
}

/// A second author of this device, by a grant of its own after the genesis.
/// Returns the author and the grant.
async fn second_author(
    f: &Fixture,
    peer: &mut Peer,
    grantee: deve_model::SignerKey,
) -> (ActorId, OpId) {
    let actor = ActorId([4; 32]);
    let mut op = grant_op(f.repo, grantee, 50, [f.genesis()].into());
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!()
    };
    grant.authors = vec![AuthorEntry {
        actor,
        kind: ActorKind::Person,
        label: "Bob".into(),
    }];
    let submit = Call::EntrySubmit(f.entry(50, &signed(&op)));
    (actor, committed(peer.call(&submit).await.unwrap()))
}

#[test]
fn an_edit_its_undo_and_its_redo_keep_the_characters_and_their_author() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        // Bound to the one author the device has now.
        let (mut writer, _) = host.client().await;
        let (mut reader, _) = host.client().await;
        let doc = make(&f, &mut writer, 1, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let id = node(doc);
        // Another author types the text that the edit changes.
        let key = DeviceKey::open(&f.device).unwrap();
        let (other, grant) = second_author(&f, &mut writer, key.public_key()).await;
        let deps = (other, grant, [doc, grant].into());
        let frame = signed_insert(&f, &key, deps, doc, Frontier::root(), 0, "abc");
        let submit = Call::EntrySubmit(f.entry(51, &frame));
        let typed = committed(writer.call(&submit).await.unwrap());
        // "b" becomes "XY": a deletion and an insertion under one intent.
        let edit = Command::DocEdit {
            doc: id,
            base: base(3, &[typed]),
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 1,
                len: 1,
                text: "XY",
            }]),
        };
        let edited = send(&f, &mut writer, 3, edit).await;
        let (text, after, heads) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, "aXYc");
        let inserted = after[1].0;
        assert!(edited.contains(&inserted));
        let kept = [(typed, 0, 1, other), (typed, 2, 1, other)];
        assert_eq!(after, [kept[0], (inserted, 0, 2, AUTHOR), kept[1]]);

        let undo = Command::UndoIntent {
            base: CommandBase {
                branch: BranchId::MAIN,
                base: heads,
                intent: IntentId([4; 16]),
            },
            target_author: AUTHOR,
            target_intent: IntentId([3; 16]),
        };
        let undone = send(&f, &mut writer, 4, undo).await;
        let (text, runs, heads) = document(&mut reader, At::Tip, doc).await;
        // The restored "b" is the character that was typed, still its author's
        // and not the one's who undid.
        assert_eq!(text, "abc");
        assert_eq!(runs, [(typed, 0, 3, other)]);

        let redo = Command::RedoOps {
            base: CommandBase {
                branch: BranchId::MAIN,
                base: heads,
                intent: IntentId([5; 16]),
            },
            targets: undone.into_iter().collect(),
        };
        send(&f, &mut writer, 5, redo).await;
        let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!((text.as_str(), runs), ("aXYc", after));
    });
}

/// An insert in `doc` signed by the device holding the grant.
fn signed_insert(
    f: &Fixture,
    key: &DeviceKey,
    (author, grant, auth_deps): (ActorId, OpId, Frontier),
    doc: OpId,
    parents: Frontier,
    pos: u32,
    text: &str,
) -> Vec<u8> {
    let op = Op {
        rules: deve_ledger::RULES_V1,
        repo: f.repo,
        target: Target::Doc(node(doc)),
        branch: BranchId::MAIN,
        signer: key.public_key(),
        author,
        grant: Some(grant),
        intent: IntentId([9; 16]),
        parents,
        auth_deps,
        payload: Payload::Insert {
            pos,
            text: text.into(),
        },
    };
    let body = deve_ledger::encode(&op);
    deve_ledger::encode_frame(&body, &key.sign_op_body(&body).unwrap())
}

async fn inclusion(peer: &mut Peer, at: At, op: OpId) -> (InclusionState, bool) {
    let call = Call::ViewInclusion(ViewInclusion {
        branch: BranchId::MAIN,
        at,
        ops: vec![op],
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::ViewInclusion(reply)) => {
            let [answer] = &reply.answers[..] else {
                panic!("one answer")
            };
            (answer.state.clone(), answer.visible)
        }
        other => panic!("expected inclusion, got {other:?}"),
    }
}

#[test]
fn a_signed_edit_goes_from_unknown_to_included() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut writer, _) = host.client().await;
        let (mut reader, _) = host.client().await;
        let doc = make(&f, &mut writer, 1, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let typed = splice(&f, &mut writer, 2, node(doc), doc, (0, 0), "abc").await;
        let (_, _, heads) = document(&mut reader, At::Tip, doc).await;
        let then = At::Frontier(heads);
        let grant = (AUTHOR, f.genesis(), Frontier::root());
        let key = DeviceKey::open(&f.device).unwrap();
        let frame = signed_insert(&f, &key, grant, doc, [typed].into(), 3, "!");
        let edit = deve_ledger::op_id(deve_ledger::parse_frame(&frame).unwrap().body);
        let unknown = inclusion(&mut reader, then.clone(), edit).await;
        assert_eq!(unknown.0, InclusionState::Unknown);
        let submit = Call::EntrySubmit(f.entry(90, &frame));
        assert_eq!(committed(writer.call(&submit).await.unwrap()), edit);
        assert_eq!(
            inclusion(&mut reader, then.clone(), edit).await,
            (InclusionState::CommittedAfter, true)
        );
        assert_eq!(
            inclusion(&mut reader, At::Tip, edit).await,
            (InclusionState::Included, true)
        );
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, "abc!");
        assert_eq!(document(&mut reader, then, doc).await.0, "abc");
    });
}

#[test]
#[ignore = "the host process of the editor recovery test"]
fn killed_host_child() {
    common::doomed::child();
}
