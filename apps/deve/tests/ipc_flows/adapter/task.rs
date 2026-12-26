//! A checkbox recovered across a real host kill, a rename and reuse
//! of its old name. The new stream must start with a whole snapshot.
use super::*;
use common::{
    doomed::{Barrier, Doomed, arm},
    faults::op_count,
};
use deve_editor::CaretTo;
use deve_ledger::store::codec::{Detail, Overlap, RangeReason, decode_detail};
use std::sync::Arc;
use tokio::sync::watch;

/// Forward a real insertion by a different author on another device.
/// This leaves the host device its own default author after restart.
async fn foreign_prefix(
    f: &Fixture,
    peer: &mut Peer,
    doc: OpId,
    parent: OpId,
    text: &str,
) -> (ActorId, OpId) {
    let (device, key) = common::recovery::other_key(f);
    assert_ne!(key, f.key());
    let (author, grant) = second_author(f, peer, key).await;
    assert_ne!(author, AUTHOR);
    let frame = signed_insert(
        f,
        &device,
        (author, grant, [grant].into()),
        doc,
        [parent].into(),
        0,
        text,
    );
    let submit = Call::EntrySubmit(f.entry(51, &frame));
    (author, committed(peer.call(&submit).await.unwrap()))
}

async fn reuse_task_name(f: &Fixture, reader: &mut Peer, doc: OpId) -> (OpId, usize) {
    let rename = Command::TreeRename {
        node: node(doc),
        base: base(5, &[doc]),
        name: "kept.md",
    };
    let renamed = send(f, reader, 5, rename).await;
    let other = make(
        f,
        reader,
        6,
        NodeKind::Doc,
        NodeId::ROOT,
        "one.md",
        &renamed,
    )
    .await;
    assert_ne!(doc, other);
    (other, renamed.len() + 1)
}

fn check_overlap(receipt: &Receipt) {
    assert_eq!(receipt.state, ReceiptState::Committed);
    assert_eq!(receipt.op_count, 2);
    let bytes = &receipt.detail.as_ref().expect("inline overlap").0;
    assert_eq!(receipt.detail_bytes, bytes.len() as u64);
    assert_eq!(
        decode_detail(receipt.detail_tag, bytes).unwrap(),
        Detail::Overlaps(vec![
            Overlap {
                splice_index: 0,
                lo: 3,
                hi: 3,
                reason: RangeReason::GapBroken,
            },
            Overlap {
                splice_index: 0,
                lo: 3,
                hi: 4,
                reason: RangeReason::RunBroken,
            }
        ])
    );
}
async fn undo_task_edit(
    f: &Fixture,
    writer: &mut Peer,
    n: u8,
    heads: Frontier,
    target_intent: IntentId,
) {
    let undo = Command::UndoIntent {
        base: CommandBase {
            branch: BranchId::MAIN,
            base: heads,
            intent: IntentId([n; 16]),
        },
        target_author: AUTHOR,
        target_intent,
    };
    assert_eq!(send(f, writer, n, undo).await.len(), 1);
}

pub(super) async fn exercise() {
    const SOURCE: &str = "- [ ] 竹🌱";
    const CHECKED: &str = "- [x] 竹🌱";
    const PREFIX: &str = "前🌱\n\n";
    const MERGED: &str = "前🌱\n\n- [x] 竹🌱";

    for barrier in [Barrier::BeforeCommit, Barrier::AfterCommit] {
        let f = Fixture::initialized();
        let host = f.start();
        let doc = make_doc(&f, &mut host.client().await.0, SOURCE).await;
        drop(host);
        let before = op_count(&f);
        // Doomed serves at the original runtime directory. Put the
        // relay on its own socket and expire the old cursor on resume.
        let mut front = Fixture::empty();
        front.store = f.store.clone();
        assert_eq!(front.repo, f.repo);
        let bytes = Arc::new(AtomicUsize::new(0));
        let count = bytes.clone();
        let (installed, mut latest) = watch::channel(None);
        let traffic = relay::relay(&front, &f.run, move |s| match method(s).as_str() {
            "stream.resume" => relay::answered(s, &Error::CursorInvalidEvicted(Empty {})),
            "doc.edit" => Fate::Count(count.clone()),
            "stream.ack" => {
                let call = deve_model::json::parse_call(s).unwrap().unwrap();
                if let Call::StreamAck(ack) = call
                    .method(true)
                    .unwrap()
                    .decode(Default::default(), &mut Scratch::default())
                    .unwrap()
                    && let Some(cursor) = ack.applied_cursor
                {
                    installed.send_replace(Some(cursor));
                }
                Fate::Pass
            }
            _ => Fate::Pass,
        });
        let child = Doomed::start(&f, barrier);
        let mut reader = dial(f.socket(), f.repo, f.instance()).await.ok().unwrap();
        let app = Shell::new(&front);
        let mut s = app.open(doc, 64, true).await;
        assert_eq!(s.view(), SOURCE);

        let typed = document(&mut reader, At::Tip, doc).await.1[0].0;
        let plan = s
            .editor
            .frame()
            .unwrap()
            .document
            .set_checked(2..5, true)
            .unwrap();
        s.editor.apply_plan(1, &plan, CaretTo::Carried).unwrap();
        assert_eq!(s.editor.view().to_string(), CHECKED);

        let requests = s.editor.requests();
        let edit = sent(requests.clone());

        // Remove the very space the checkbox replaces. With merge off
        // this is a conflict. S2 still requires a real Delete with merge on.
        let erase = Command::DocEdit {
            doc: node(doc),
            base: base(3, &[typed]),
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 3,
                len: 1,
                text: "",
            }]),
        };
        let [removed] = send(&f, &mut reader, 3, erase).await.try_into().unwrap();
        let (author, prefix) = foreign_prefix(&f, &mut reader, doc, removed, PREFIX).await;

        // Let the driver queue every competing push without advancing
        // the editor's base. The command follows the last ACK's reply.
        let tip = common::streams::Follower::open(reader, Scope::Doc(node(doc))).await;
        tokio::time::timeout(
            common::WAIT,
            latest.wait_for(|c| c.as_ref() == Some(&tip.cursor)),
        )
        .await
        .unwrap()
        .unwrap();
        drop(tip);
        arm(&f);
        s.now = 2;
        s.send(requests);
        kill_at(child, barrier).await;
        s.paused().await;
        assert_eq!(bytes.load(Ordering::SeqCst), 0, "no reply byte");
        assert!(matches!(s.editor.access(), Access::Paused(_)));

        assert_eq!(s.editor.confirmed().text().to_string(), SOURCE);
        assert_eq!(s.editor.view().to_string(), CHECKED);
        let marks = s.editor.pending_text();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0], Pos(3)..Pos(4));
        assert!(s.editor.requests().is_empty());

        let messages = writes(&traffic, "doc.edit");
        assert_eq!(messages.len(), 1);
        let mut scratch = Scratch::default();
        let cmd = decode(&messages[0], &mut scratch);
        let (original_id, original_digest) = (cmd.request_id, cmd.digest);
        let check_intent = intent(&cmd);
        let host = f.start();
        let (mut reader, hello) = host.client().await;
        assert_eq!(hello.host_key, f.key());
        assert_eq!(hello.author, Some(AUTHOR));

        let (other, tree_ops) = reuse_task_name(&f, &mut reader, doc).await;
        let durable = barrier == Barrier::AfterCommit;
        let prior = document(&mut reader, At::Tip, doc).await;
        let unchecked = format!("{PREFIX}- [] 竹🌱");
        assert_eq!(prior.0, if durable { MERGED } else { unchecked.as_str() });

        let prior = lookup(&mut reader, original_id, original_digest).await;
        assert_eq!(prior == StatusOutcome::Unknown, !durable);
        s.now = 3;
        app.allow(1);
        let (delivered, changes) = answer(&mut s).await;
        s.settled(MERGED).await;
        let receipt = *receipt(&mut reader, &cmd, 2).await;
        if durable {
            assert_eq!(prior, StatusOutcome::Receipt(Box::new(receipt.clone())));
        }
        check_overlap(&receipt);
        let replay = writes(&traffic, "doc.edit");
        assert_eq!(replay.len(), if durable { 1 } else { 2 });
        assert_eq!(bytes.load(Ordering::SeqCst) > 0, !durable);
        assert_eq!(cmd, decode(replay.last().unwrap(), &mut Scratch::default()));
        assert_eq!(writes(&traffic, "request.status").len(), 1);
        assert_eq!(writes(&traffic, "stream.open").len(), 2);

        let [delete, insert] = &receipt.ops[..] else {
            panic!("one deletion and one insertion")
        };

        assert_ne!(delete.op, insert.op);
        assert_ne!(delete.op, removed);
        // Independently verify both ops at the version being installed.
        let saved = document(&mut reader, At::Tip, doc).await;
        assert_eq!(saved.0, MERGED);
        for op in [delete.op, insert.op] {
            let at = At::Frontier(saved.2.clone());
            assert_eq!(
                inclusion(&mut reader, at, op).await.0,
                InclusionState::Included
            );
        }
        assert_eq!(
            saved.1,
            [
                (prefix, 0, 4, author),
                (typed, 0, 3, AUTHOR),
                (insert.op, 0, 1, AUTHOR),
                (typed, 4, 4, AUTHOR),
            ]
        );
        let answer = Answer {
            edit: edit.id,
            names: vec![names(insert.op, 0, 1)],
            place: None,
        };
        // The checkbox is already on screen. Only the prefix is new.

        assert_eq!(delivered, answer);
        assert_eq!(
            changes.splices(),
            [deve_editor::Splice {
                at: Pos(0),
                len: 0,
                text: PREFIX.into()
            }]
        );

        let proofs = writes(&traffic, "view.inclusion");
        let proof = deve_model::json::parse_call(proofs.last().unwrap())
            .unwrap()
            .unwrap();
        let Call::ViewInclusion(proof) = proof
            .method(true)
            .unwrap()
            .decode(Default::default(), &mut Scratch::default())
            .unwrap()
        else {
            panic!("expected proof")
        };
        assert_eq!(proof.at, At::Frontier(saved.2.clone()));
        assert_eq!(proof.ops, [delete.op, insert.op]);
        assert_eq!(s.editor.access(), &Access::ReadWrite);
        assert_eq!(s.editor.view().to_string(), MERGED);
        assert_eq!(s.editor.selection(), Selection::caret(Pos(12)));
        assert!(s.editor.pending().next().is_none());
        assert!(s.editor.drafts().is_empty());

        // The task is still parsed, and setting it again is a no-op.
        let start = PREFIX.len() + 2;
        let again = s
            .editor
            .frame()
            .unwrap()
            .document
            .set_checked(start..start + 3, true)
            .unwrap();
        assert!(
            s.editor
                .apply_plan(5, &again, CaretTo::Carried)
                .unwrap()
                .is_identity()
        );
        assert!(s.editor.requests().is_empty());

        s.close().await;
        app.stop().await;
        drop(reader);
        drop(host);

        // One competing erase, grant and prefix, the rename and reuse,
        // and precisely one two-op check.
        assert_eq!(op_count(&f), before + 3 + tree_ops + 2);

        let host = f.start();
        let (mut reader, hello) = host.client().await;
        assert_eq!(hello.host_key, f.key());
        assert_eq!(hello.author, Some(AUTHOR));
        let StatusOutcome::Receipt(stored) =
            lookup(&mut reader, original_id, original_digest).await
        else {
            panic!("no receipt for the original request after reopening")
        };
        assert_eq!(stored.as_ref(), &receipt);
        let entries = list(&mut reader, NodeId::ROOT).await;
        assert!(entries.contains(&(node(doc), "kept.md".into())));
        assert!(entries.contains(&(node(other), "one.md".into())));
        assert_eq!(document(&mut reader, At::Tip, doc).await, saved);
        let (text, runs, _) = document(&mut reader, At::Tip, other).await;
        assert!(text.is_empty() && runs.is_empty());

        // Undo the other connection's erase first. The check's own
        // Delete still hides the space until we undo the check too.
        let (mut writer, _) = host.client().await;
        undo_task_edit(&f, &mut writer, 7, saved.2, IntentId([3; 16])).await;
        let (text, runs, heads) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, MERGED);
        assert_eq!(runs, saved.1);
        undo_task_edit(&f, &mut writer, 8, heads, check_intent).await;
        let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, format!("{PREFIX}{SOURCE}"));
        assert_eq!(runs, [(prefix, 0, 4, author), (typed, 0, 8, AUTHOR)]);
    }
}
