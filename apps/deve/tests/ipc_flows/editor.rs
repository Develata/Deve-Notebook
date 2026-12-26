//! A real Editor on one side, the Unix host, ledger and a separate reader on
//! the other. Only this fixture translates the small requests here.
//! Each editor revision names exactly the heads seen by that reader.
use super::*;
use crate::common::host::{Host, lookup};
use deve_editor::{
    Action, Answer, EditId, Editor, Half, HostEvent, Name, NameRun, Names, Pos, Request, Revision,
    RunId, Selection, Start, StepId, Text,
};
use std::collections::BTreeMap;

/// A test captures the request before choosing when to deliver it.
#[derive(Debug)]
struct Edit {
    id: EditId,
    base: Revision,
    step: StepId,
    action: Action,
}

fn sent(editor: &mut Editor) -> Edit {
    let mut sent = editor
        .requests()
        .into_iter()
        .filter_map(|request| match request {
            Request::Submit {
                edit,
                base,
                step,
                action,
            } => Some(Edit {
                id: edit,
                base,
                step,
                action,
            }),
            Request::Backup(_) => None,
            other => panic!("unexpected {other:?}"),
        });
    let edit = sent.next().expect("a submission");
    assert!(sent.next().is_none());
    edit
}

fn intent(step: StepId) -> IntentId {
    // This session has its own namespace apart from the document's creation.
    let mut bytes = [0xe1; 16];
    bytes[8..].copy_from_slice(&step.0.to_be_bytes());
    IntentId(bytes)
}

fn names(op: OpId, offset: u32, len: u32) -> NameRun {
    NameRun::new(
        Name {
            run: RunId(op.0),
            offset,
        },
        len,
    )
    .unwrap()
}

struct Session<'a> {
    fixture: &'a Fixture,
    writer: Peer,
    reader: Peer,
    doc: OpId,
    bases: Vec<Frontier>,
    undos: BTreeMap<StepId, OpId>,
    editor: Editor,
}

async fn snapshot(reader: &mut Peer, doc: OpId) -> (Text, Names, Frontier) {
    let (s, runs, heads) = document(reader, At::Tip, doc).await;
    let runs = runs
        .into_iter()
        .map(|(op, offset, len, _)| names(op, offset, len));
    (
        s.as_str().try_into().unwrap(),
        Names::new(runs).unwrap(),
        heads,
    )
}

impl<'a> Session<'a> {
    async fn open(
        fixture: &'a Fixture,
        host: &Host<'_>,
        initial: &'static str,
        max_edit: usize,
    ) -> Self {
        let (mut writer, _) = host.client().await;
        let (mut reader, _) = host.client().await;
        let doc = make(
            fixture,
            &mut writer,
            1,
            NodeKind::Doc,
            NodeId::ROOT,
            "one.md",
            &[],
        )
        .await;
        if !initial.is_empty() {
            splice(fixture, &mut writer, 2, node(doc), doc, (0, 0), initial).await;
        }
        let (text, names, heads) = snapshot(&mut reader, doc).await;
        assert_eq!(text.to_string(), initial);
        let mut start = Start::new(Revision(0), text, names);
        start.max_edit = max_edit;
        let mut editor = Editor::open(start, 0).unwrap();
        editor.select(0, Selection::caret(Pos(editor.view().len())));
        Self {
            fixture,
            writer,
            reader,
            doc,
            bases: vec![heads],
            undos: BTreeMap::new(),
            editor,
        }
    }

    fn call<'e>(&self, edit: &'e Edit) -> CommandCall<'e> {
        let base = CommandBase {
            branch: BranchId::MAIN,
            base: self.bases[edit.base.0 as usize].clone(),
            intent: intent(edit.step),
        };
        let cmd = match &edit.action {
            Action::Splices(edits) => Command::DocEdit {
                base,
                doc: node(self.doc),
                merge: true,
                input: EditInput::Splices(
                    edits
                        .iter()
                        .map(|s| Splice {
                            pos: s.at.0,
                            len: s.len,
                            text: &s.text,
                        })
                        .collect(),
                ),
            },
            Action::Undo(step) => Command::UndoIntent {
                base,
                target_author: AUTHOR,
                target_intent: intent(*step),
            },
            Action::Redo(undo) => Command::RedoOps {
                base,
                targets: [self.undos[undo]].into(),
            },
        };
        let mut call = command(self.fixture, 0, cmd);
        call.request_id = [0xe1; 16];
        call.request_id[8..].copy_from_slice(&edit.id.0.to_be_bytes());
        call
    }

    /// The editor does not see the answer until the test gives it a snapshot.
    async fn commit(&mut self, edit: &Edit) -> Answer {
        let call = self.call(edit);
        let (id, digest) = (call.request_id, call.digest);
        let op = committed(self.writer.call(&Call::Command(call)).await.unwrap());
        let StatusOutcome::Receipt(receipt) = lookup(&mut self.reader, id, digest).await else {
            panic!("missing receipt")
        };
        assert_eq!(receipt.state, ReceiptState::Committed);
        assert_eq!(receipt.op_count, receipt.ops.len() as u64);
        assert_eq!(receipt.ops[0].op, op);
        if let Action::Splices(edits) = &edit.action
            && edits.len() > 1
        {
            // The only compound edit here replaces four delimiters. S2 §2.2
            // builds right to left, each Delete followed by one short Insert.
            // Predict names from this receipt, independently of the view.
            assert_eq!(receipt.op_count, 8);
            assert_eq!(edits.len(), 4);
            assert!(edits.iter().all(|s| s.len == 2 && s.text == "$"));
            let added = receipt
                .ops
                .chunks_exact(2)
                .rev()
                .map(|pair| names(pair[1].op, 0, 1))
                .collect();
            return Answer {
                edit: edit.id,
                names: added,
                place: None,
            };
        }
        assert_eq!(receipt.op_count, 1);
        let mut inserted = vec![];
        match &edit.action {
            Action::Splices(edits) => {
                let [one] = &edits[..] else {
                    panic!("one splice")
                };
                if !one.text.is_empty() {
                    assert_eq!(one.len, 0);
                    inserted.push(names(op, 0, one.text.chars().count() as u32));
                }
            }
            Action::Undo(_) => {
                if let Some(previous) = self.undos.insert(edit.step, op) {
                    assert_eq!(previous, op, "a retry must return the very same Undo");
                }
            }
            Action::Redo(_) => {}
        }
        Answer {
            edit: edit.id,
            names: inserted,
            place: None,
        }
    }

    async fn show(
        &mut self,
        now: u64,
        answer: Option<Answer>,
        expected: &str,
    ) -> deve_editor::Changes {
        let (text, names, heads) = snapshot(&mut self.reader, self.doc).await;
        assert_eq!(text.to_string(), expected, "the second connection");
        let revision = Revision(self.bases.len() as u64);
        self.bases.push(heads);
        let changes = self.editor.take(
            now,
            HostEvent::Snapshot {
                revision,
                text,
                names,
                answer,
            },
        );
        assert_eq!(self.editor.revisions(), (revision, revision));
        assert!(self.editor.closed().is_none());
        changes
    }
}

/// E1-B10. Whether the response has been delivered matters more than
/// whether the host has already committed the second batch.
#[derive(Clone, Copy, Debug)]
enum Order {
    Seen,
    CommittedButUnseen,
    AfterUndo,
}

#[test]
fn the_undo_base_decides_whether_an_abandoned_batch_is_covered() {
    run(async {
        for order in [Order::Seen, Order::CommittedButUnseen, Order::AfterUndo] {
            let f = Fixture::initialized();
            let host = f.start();
            let mut s = Session::open(&f, &host, "ab", 1).await;
            // Two edits of one step, split by the host limit.
            s.editor.insert(0, "c").unwrap();
            s.editor.insert(0, "d").unwrap();
            s.editor.end_step(0);
            let first = sent(&mut s.editor);
            let answer = s.commit(&first).await;
            s.show(0, Some(answer), "abc").await;
            let late = sent(&mut s.editor);
            assert_eq!(late.step, first.step);
            assert_ne!(late.id, first.id);
            s.editor.give_up(0);
            assert_eq!(s.editor.view().to_string(), "abc");
            assert!(matches!(&s.editor.requests()[..],
                [Request::Abandon { edit }, Request::Backup(file)]
                    if *edit == late.id && file.len() == 1 && file[0].perhaps));
            if !matches!(order, Order::AfterUndo) {
                let late_answer = s.commit(&late).await;
                if matches!(order, Order::Seen) {
                    s.show(0, Some(late_answer), "abcd").await;
                }
            }
            assert!(s.editor.undo(0).unwrap());
            let undo = sent(&mut s.editor);
            assert_eq!(undo.action, Action::Undo(first.step));
            let covered = matches!(order, Order::Seen);
            assert_eq!(undo.base, Revision(if covered { 2 } else { 1 }));
            let answer = s.commit(&undo).await;
            if matches!(order, Order::AfterUndo) {
                s.commit(&late).await;
            }
            let expected = if covered { "ab" } else { "abd" };
            s.show(0, Some(answer), expected).await;
            assert_eq!(s.editor.view().to_string(), expected, "{order:?}");
            assert_eq!(s.editor.drafts()[0].perhaps().unwrap().words()[0].come, "d");
            assert!(s.editor.redo(0).unwrap());
            let redo = sent(&mut s.editor);
            assert_eq!(redo.action, Action::Redo(undo.step));
            let answer = s.commit(&redo).await;
            s.show(0, Some(answer), "abcd").await;
            assert_eq!(s.editor.view().to_string(), "abcd");
        }
    });
}

/// All delimiters change in one intent. A second connection adds a prefix
/// after the editor prepares the edit and before the host commits it.
#[test]
fn a_formula_command_keeps_the_other_authors_text_through_undo_redo_and_reopen() {
    const SOURCE: &str = r"字 \(a🦀\) and \(b\) end";
    const CONVERTED: &str = "字 $a🦀$ and $b$ end";
    const EDITED: &str = "前字 $a🦀$ and $b$ end";
    const RESTORED: &str = r"前字 \(a🦀\) and \(b\) end";
    run(async {
        let f = Fixture::initialized();
        let (doc, after, at) = {
            let host = f.start();
            let mut s = Session::open(&f, &host, "", 4).await;
            let key = DeviceKey::open(&f.device).unwrap();
            let (other, grant) = second_author(&f, &mut s.writer, key.public_key()).await;
            let deps = (other, grant, [s.doc, grant].into());
            let frame = signed_insert(&f, &key, deps, s.doc, Frontier::root(), 0, SOURCE);
            let typed = committed(
                s.writer
                    .call(&Call::EntrySubmit(f.entry(51, &frame)))
                    .await
                    .unwrap(),
            );
            s.show(0, None, SOURCE).await;
            s.editor.select(
                0,
                Selection {
                    anchor: Pos(6),
                    head: Pos(4),
                },
            );
            let plan = s
                .editor
                .frame()
                .unwrap()
                .document
                .convert_delimiters(None)
                .unwrap();
            s.editor
                .apply_plan(1, &plan, deve_editor::CaretTo::Carried)
                .unwrap();
            assert_eq!(s.editor.view().to_string(), CONVERTED);
            assert_eq!(
                s.editor.selection(),
                Selection {
                    anchor: Pos(5),
                    head: Pos(3)
                }
            );
            let edit = sent(&mut s.editor);
            let Action::Splices(splices) = &edit.action else {
                panic!("expected splices")
            };
            let positions: Vec<_> = splices
                .iter()
                .map(|e| (e.at.0, e.len, e.text.as_str()))
                .collect();
            assert_eq!(
                positions,
                [(2, 2, "$"), (6, 2, "$"), (13, 2, "$"), (16, 2, "$")]
            );
            let prefix = splice(&f, &mut s.reader, 73, node(s.doc), typed, (0, 0), "前").await;
            let answer = s.commit(&edit).await;
            let inserted = answer.names.clone();
            s.show(2, Some(answer), EDITED).await;
            assert_eq!(s.editor.view().to_string(), EDITED);
            assert_eq!(
                s.editor.selection(),
                Selection {
                    anchor: Pos(6),
                    head: Pos(4)
                }
            );

            let (_, after, _) = document(&mut s.reader, At::Tip, s.doc).await;
            assert_eq!(after[0], (prefix, 0, 1, AUTHOR));
            let kept = after
                .iter()
                .filter(|r| r.0 == typed)
                .copied()
                .collect::<Vec<_>>();
            let expected = [(0, 2), (4, 2), (8, 5), (15, 1), (18, 4)]
                .map(|(off, len)| (typed, off, len, other));
            assert_eq!(kept, expected);
            assert_eq!(after.len(), 10);
            let ink: Vec<_> = after
                .iter()
                .skip(2)
                .step_by(2)
                .map(|&(op, off, len, _)| names(op, off, len))
                .collect();
            assert_eq!(ink, inserted);
            assert!(
                after
                    .iter()
                    .skip(2)
                    .step_by(2)
                    .all(|r| r.1 == 0 && r.2 == 1 && r.3 == AUTHOR)
            );

            assert!(s.editor.undo(3).unwrap());
            let undo = sent(&mut s.editor);
            assert_eq!(undo.action, Action::Undo(edit.step));
            let answer = s.commit(&undo).await;
            s.show(4, Some(answer), RESTORED).await;
            assert_eq!(s.editor.view().to_string(), RESTORED);
            assert!(!s.editor.can_undo());
            let (_, original, _) = document(&mut s.reader, At::Tip, s.doc).await;
            assert_eq!(original, [(prefix, 0, 1, AUTHOR), (typed, 0, 22, other)]);
            assert!(s.editor.redo(5).unwrap());
            let redo = sent(&mut s.editor);
            assert_eq!(redo.action, Action::Redo(undo.step));
            let answer = s.commit(&redo).await;
            s.show(6, Some(answer), EDITED).await;
            let (text, redone, heads) = document(&mut s.reader, At::Tip, s.doc).await;
            assert_eq!((text.as_str(), &redone), (EDITED, &after));
            (s.doc, after, heads)
        };
        let host = f.start();
        let (mut reader, _) = host.client().await;
        assert_eq!(
            document(&mut reader, At::Tip, doc).await,
            (EDITED.into(), after, at)
        );
    });
}

#[test]
fn a_late_prefix_and_a_restored_suffix_survive_reopening_the_ledger() {
    run(async {
        let f = Fixture::initialized();
        let (doc, runs, heads) = {
            let host = f.start();
            let mut s = Session::open(&f, &host, "", 3).await;
            s.editor.insert(0, "hel").unwrap();
            s.editor.end_step(0);
            let first = sent(&mut s.editor);
            s.editor.insert(0, "lo").unwrap();
            s.editor.give_up(0);
            let draft = s.editor.drafts()[0].id();
            let requests = s.editor.requests();
            assert!(
                matches!(&requests[..], [Request::Abandon { .. }, Request::Backup(file)]
                if file.len() == 2 && file[0].perhaps && !file[1].perhaps)
            );
            let late = s.commit(&first).await;
            s.show(0, Some(late), "hel").await;
            s.editor.put_back(0, draft, Half::Rest).unwrap();
            assert_eq!(s.editor.view().to_string(), "hello");
            let rest = sent(&mut s.editor);
            let answer = s.commit(&rest).await;
            s.show(0, Some(answer), "hello").await;
            assert_eq!(s.editor.view().to_string(), "hello");
            assert_eq!(
                s.editor.drafts()[0].perhaps().unwrap().words()[0].come,
                "hel"
            );
            let (_, runs, heads) = document(&mut s.reader, At::Tip, s.doc).await;
            assert_eq!(runs.len(), 2);
            (s.doc, runs, heads)
        };
        let host = f.start();
        let (mut after, _) = host.client().await;
        let reopened = document(&mut after, At::Tip, doc).await;
        assert_eq!(reopened, ("hello".into(), runs, heads));
    });
}

#[test]
fn an_undo_resent_after_losing_the_reply_is_redone_by_its_returned_id() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut s = Session::open(&f, &host, "a", 64).await;
        s.editor.insert(0, "乙🌱").unwrap();
        s.editor.end_step(0);
        let first = sent(&mut s.editor);
        let answer = s.commit(&first).await;
        s.show(0, Some(answer), "a乙🌱").await;
        let (_, runs, _) = document(&mut s.reader, At::Tip, s.doc).await;

        assert!(s.editor.undo(0).unwrap());
        let undo = sent(&mut s.editor);
        // Withhold the answer from the editor. The adapter resends the same
        // request on a new connection and the host must name the original op.
        let _lost = s.commit(&undo).await;
        assert_eq!(s.editor.view().to_string(), "a乙🌱");
        s.writer = host.client().await.0;
        let retried = s.commit(&undo).await;
        s.show(0, Some(retried), "a").await;
        assert_eq!(s.editor.view().to_string(), "a");
        assert!(s.editor.redo(0).unwrap());
        let redo = sent(&mut s.editor);
        assert_eq!(redo.action, Action::Redo(undo.step));
        let answer = s.commit(&redo).await;
        s.show(0, Some(answer), "a乙🌱").await;
        let (_, restored, _) = document(&mut s.reader, At::Tip, s.doc).await;
        assert_eq!(restored, runs);
        assert_eq!(s.editor.view().to_string(), "a乙🌱");
    });
}

/// The last held write outlives its client. The scheduler is stopped in a
/// status call on that connection, so another connection can ask for the
/// request before the writer takes it. No race against a sleep is needed.
#[test]
fn a_skipped_deletion_leaves_the_real_queued_insert_first_in_the_backup() {
    use crate::common::{host::result, streams::Watch};
    use deve_app::host::Point;
    use std::sync::Arc;

    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let host = f.start_with(|_, env| env.hooks = Arc::new(watch.clone()));
        let mut s = Session::open(&f, &host, "a", 16).await;
        s.editor.select(0, Selection::caret(Pos(0)));
        s.editor.insert(0, "p").unwrap();
        s.editor.end_step(0);
        let first = sent(&mut s.editor);
        s.editor.delete(0, Pos(1), Pos(2)).unwrap();
        s.editor.insert(0, "b").unwrap();
        s.editor.end_step(0);
        s.editor.tick(1000);
        let old = s.editor.requests();
        assert!(matches!(&old[..], [Request::Backup(file)] if file.len() == 3));

        // The deletion is now redundant. It has no request at the host.
        let at = *s.bases[0].iter().next().unwrap();
        splice(&f, &mut s.reader, 3, node(s.doc), at, (0, 1), "").await;
        let answer = s.commit(&first).await;
        s.show(1100, Some(answer), "p").await;
        let requests = s.editor.requests();
        let [
            Request::Backup(file),
            Request::Submit {
                edit,
                base,
                step,
                action,
            },
        ] = &requests[..]
        else {
            panic!("the replacement file must go before the submission: {requests:?}")
        };
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].edit, Some(*edit));
        assert_eq!(file[0].words[0].come, "b");
        let pending = Edit {
            id: *edit,
            base: *base,
            step: *step,
            action: action.clone(),
        };
        let command = s.call(&pending);
        let (request_id, digest) = (command.request_id, command.digest);
        let (mut recovery, _) = host.connected().await;
        let (mut dying, _) = host.connected().await;
        let release = watch.hold(Point::Status);
        let before = watch.count(Point::Status);
        dying.call("hold", &Call::RepoStatus(Empty {})).await;
        watch.until(Point::Status, before + 1).await;
        let before = watch.count(Point::Queued);
        dying.call("write", &Call::Command(command)).await;
        watch.until(Point::Queued, before + 1).await;
        let gone = watch.count(Point::Disconnected);
        drop(dying);
        watch.until(Point::Disconnected, gone + 1).await;
        let status = Call::RequestStatus(RequestStatus { request_id, digest });
        recovery.call("recover", &status).await;
        watch.until(Point::Queued, before + 2).await;
        release.send(()).unwrap();
        let text = recovery.text().await;
        let Reply::RequestStatus(found) = result(&text, "recover", status.method()) else {
            panic!("expected a status")
        };
        assert_eq!(found.outcome, StatusOutcome::Unknown);
        // The first unknown entry can arrive even after this answer.
        let StatusOutcome::Receipt(receipt) = lookup(&mut s.reader, request_id, digest).await
        else {
            panic!("the write should outlive its client")
        };
        assert_eq!(receipt.state, ReceiptState::Committed);
        let (after, runs, _) = document(&mut s.reader, At::Tip, s.doc).await;
        assert_eq!(after, "pb");
        assert_eq!(runs.last().unwrap().0, receipt.ops[0].op);
    });
}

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

async fn interrupt_check(
    f: &Fixture,
    call: &Call<'_>,
    barrier: common::doomed::Barrier,
    word: &str,
) {
    use crate::common::{
        doomed::{Doomed, arm},
        host::raw_to,
    };

    let child = Doomed::start(f, barrier);
    let mut raw = raw_to(f).await;
    arm(f);
    raw.call("check", call).await;
    assert_eq!(child.said(), word);
    drop(child);
    assert!(raw.rest().await.is_empty(), "no reply byte");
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

async fn recover_check(f: &Fixture, call: &Call<'_>, durable: bool) -> Receipt {
    use crate::common::recovery::{Unresolved, recover};
    use deve_ledger::store::codec::{Detail, Overlap, RangeReason, decode_detail};

    // Ask for the original request. Only an unknown needs a resend.
    let write = Unresolved::call(f.key(), call);
    let found = recover(f, &write, None).await.unwrap();
    match &found.step.status {
        Some(StatusOutcome::Unknown) => assert!(!durable),
        Some(StatusOutcome::Receipt(r)) => {
            assert!(durable);
            assert_eq!(r.as_ref(), found.receipt());
        }
        other => panic!("unexpected status: {other:?}"),
    }
    assert_eq!(found.step.answer.is_none(), durable);
    let receipt = found.receipt();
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
    receipt.clone()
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

/// Lose the answer to a real syntax command. Before the editor reconnects,
/// another client gives the original name to a different document.
#[test]
fn a_lost_task_check_recovers_once_on_the_renamed_document() {
    use crate::common::{
        doomed::Barrier,
        faults::{op_count, request},
    };
    use deve_editor::{Access, CaretTo, Code};

    const SOURCE: &str = "- [ ] 竹🌱";
    const CHECKED: &str = "- [x] 竹🌱";
    const PREFIX: &str = "前🌱\n\n";
    const MERGED: &str = "前🌱\n\n- [x] 竹🌱";

    run(async {
        for (barrier, word) in [
            (Barrier::BeforeCommit, "commit before BeforeCommit"),
            (Barrier::AfterCommit, "commit after Published"),
        ] {
            let f = Fixture::initialized();
            let host = f.start();
            let mut s = Session::open(&f, &host, SOURCE, 64).await;
            let doc = s.doc;
            let typed = document(&mut s.reader, At::Tip, doc).await.1[0].0;
            let plan = s
                .editor
                .frame()
                .unwrap()
                .document
                .set_checked(2..5, true)
                .unwrap();
            s.editor.apply_plan(1, &plan, CaretTo::Carried).unwrap();
            assert_eq!(s.editor.view().to_string(), CHECKED);
            let edit = sent(&mut s.editor);
            let call = Call::Command(s.call(&edit));
            let (original_id, original_digest) = request(&call);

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
            let [removed] = send(&f, &mut s.reader, 3, erase).await.try_into().unwrap();
            let (author, prefix) = foreign_prefix(&f, &mut s.reader, doc, removed, PREFIX).await;
            drop(s.reader);
            drop(s.writer);
            drop(host);
            let before = op_count(&f);

            interrupt_check(&f, &call, barrier, word).await;
            let paused = Access::Paused(Code::from("offline"));
            s.editor.take(2, HostEvent::Access(paused.clone()));
            assert_eq!(s.editor.access(), &paused);
            assert_eq!(s.editor.confirmed().text().to_string(), SOURCE);
            assert_eq!(s.editor.view().to_string(), CHECKED);
            let marks = s.editor.pending_text();
            assert_eq!(marks.len(), 1);
            assert_eq!(marks[0], Pos(3)..Pos(4));
            assert!(s.editor.requests().is_empty());

            let host = f.start();
            let (reader, hello) = host.client().await;
            assert_eq!(hello.host_key, f.key());
            assert_eq!(hello.author, Some(AUTHOR));
            s.reader = reader;
            s.writer = host.client().await.0;
            let (other, tree_ops) = reuse_task_name(&f, &mut s.reader, doc).await;
            let durable = barrier == Barrier::AfterCommit;
            let prior = document(&mut s.reader, At::Tip, doc).await;
            let unchecked = format!("{PREFIX}- [] 竹🌱");
            assert_eq!(prior.0, if durable { MERGED } else { unchecked.as_str() });

            let receipt = recover_check(&f, &call, durable).await;
            let [delete, insert] = &receipt.ops[..] else {
                panic!("one deletion and one insertion")
            };

            assert_ne!(delete.op, insert.op);
            assert_ne!(delete.op, removed);
            // Independently verify both ops at the version being installed.
            let saved = document(&mut s.reader, At::Tip, doc).await;
            assert_eq!(saved.0, MERGED);
            for op in [delete.op, insert.op] {
                let at = At::Frontier(saved.2.clone());
                assert_eq!(
                    inclusion(&mut s.reader, at, op).await.0,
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
            let changes = s.show(3, Some(answer), MERGED).await;
            assert_eq!(
                changes.splices(),
                [deve_editor::Splice {
                    at: Pos(0),
                    len: 0,
                    text: PREFIX.into()
                }]
            );
            assert_eq!(s.bases.last(), Some(&saved.2));
            s.editor.take(4, HostEvent::Access(Access::ReadWrite));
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
            drop(s);
            drop(host);

            // The rename, the new document and exactly one two-op check.
            assert_eq!(op_count(&f), before + tree_ops + 2);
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
            undo_task_edit(&f, &mut writer, 8, heads, intent(edit.step)).await;
            let (text, runs, _) = document(&mut reader, At::Tip, doc).await;
            assert_eq!(text, format!("{PREFIX}{SOURCE}"));
            assert_eq!(runs, [(prefix, 0, 4, author), (typed, 0, 8, AUTHOR)]);
        }
    });
}
