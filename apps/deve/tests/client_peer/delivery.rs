use super::peer::*;
use deve_editor::{Answer, EditId, HostEvent, Request, Revision};
use deve_model::{OpId, wire::*};
use deve_protocol::server::{Completion, Cursor, Resumed, Ticket};

fn accept(p: &Peer, t: Ticket, q: RequestStatus, ops: Vec<OpId>) {
    let r = Receipt {
        repo: REPO,
        creating_key: KEY,
        request_id: q.request_id,
        digest: q.digest,
        op_count: ops.len() as u64,
        state: ReceiptState::Committed,
        detail_tag: 0,
        detail_bytes: 0,
        detail: Some(Bytes(vec![])),
        fingerprint: [6; 32],
        ops: ops
            .into_iter()
            .map(|op| OpEntry { op, new: false })
            .collect(),
    };
    p.answer(
        t,
        Ok(&Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(Box::new(r)),
            next_base: Some(NextBase::Version(version(&[]))),
        })),
    );
}

#[test]
fn contradictory_commit_or_proof_ends_only_one_edit() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        for n in 1..=2 {
            submit(&mut d, n, "word");
            let (t, q) = p.command().await;
            if n == 1 {
                accept(&p, t, q, vec![]);
            } else {
                let id = OpId([5; 32]);
                accept(&p, t, q, vec![id]);
                let Job::View(t, v) = p.next().await else {
                    panic!()
                };
                assert_eq!(v.ops, [id]);
                assert_eq!(v.at, At::Frontier(Default::default()));
                p.answer(
                    t,
                    Ok(&Reply::ViewInclusion(ViewInclusionResult {
                        version: version(&[id]),
                        answers: vec![Inclusion {
                            visible: false,
                            state: InclusionState::Included,
                        }],
                    })),
                );
            }
            let event = d.next().await;
            assert!(
                matches!(event, Some(HostEvent::Unknown { edit, .. }) if edit == EditId(n)),
                "{event:?}"
            );
        }
        assert!(!p.task.is_finished());
        test.quiet();
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

async fn inclusion(p: &mut Peer, ids: &[OpId], heads: &[OpId], states: &[InclusionState]) {
    let Job::View(t, v) = p.next().await else {
        panic!("view.inclusion expected")
    };
    assert_eq!(v.ops, ids);
    assert_eq!(v.at, At::Frontier(heads.iter().copied().collect()));
    let answers = states
        .iter()
        .map(|s| Inclusion {
            visible: false,
            state: s.clone(),
        })
        .collect();
    p.answer(
        t,
        Ok(&Reply::ViewInclusion(ViewInclusionResult {
            version: version(heads),
            answers,
        })),
    );
}

async fn insert(p: &mut Peer, n: u8, text: &str) {
    p.tip.send(u64::from(n)).unwrap();
    let Job::Pull(req) = p.next().await else {
        panic!("expected live pull")
    };
    let Cursor::Live { at, .. } = req.cursor else {
        panic!("expected live")
    };
    assert_eq!(at.number, u64::from(n - 1));
    let subscription = req.subscription;
    let message = req.message;
    let push = Push::StreamPart(StreamPart {
        subscription,
        message,
        part: 0,
        content: ChangeContent::Text(vec![TextChange::Insert(InsertChange {
            pos: 0,
            op: OpId([n; 32]),
            offset: 0,
            len: text.chars().count() as u32,
            author: AUTHOR,
            text: text.into(),
        })]),
    });
    let staged = push.staged_bytes();
    let after = pos(n.into());
    let end = Push::CommitEnd(CommitEnd {
        subscription,
        message: message + 1,
        parts: 1,
        cursor: Bytes(vec![n]),
        version: version(&[OpId([n; 32])]),
    });
    p.send(Completion::Pages(
        subscription,
        vec![
            page(
                push,
                Cursor::CommitEnd {
                    next: after,
                    parts: 1,
                    staged,
                },
                None,
            ),
            page(
                end,
                Cursor::Live {
                    at: after,
                    change: 0,
                    scalars: 0,
                    part: 0,
                    staged: 0,
                },
                Some(after.number),
            ),
        ],
    ));
}

async fn applied(p: &mut Peer, n: u8) {
    let Job::Applied(q) = p.next().await else {
        panic!("applied after all pages")
    };
    assert_eq!(q.0, [n]);
}

#[test]
fn a_stalled_queue_resumes_at_the_crossing_commit() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        let chunk = "x".repeat(1 << 20);
        for n in 2..=9 {
            insert(&mut p, n, &chunk).await;
            applied(&mut p, n).await;
        }
        advance(0).await;
        p.tip.send(10).unwrap();
        advance(0).await;
        test.quiet();
        assert!(p.jobs.is_empty(), "the full subscription is still active");
        for n in 1..=9 {
            let Some(HostEvent::Changed {
                from,
                to,
                changes,
                answer: None,
            }) = d.next().await
            else {
                panic!("missing commit")
            };
            assert_eq!((from, to), (Revision(n - 1), Revision(n)));
            assert_eq!(changes.len_after(), (n as u32) << 20);
            if n == 1 {
                let Job::Resume(t, q) = p.next().await else {
                    panic!("missing resume")
                };
                assert_eq!(q.cursor.0, [9]);
                assert_eq!(
                    q.frontier_fingerprint,
                    version(&[OpId([9; 32])]).fingerprint
                );
                p.send(Completion::Resumed(
                    t,
                    Ok(Resumed {
                        branch: q.branch,
                        scope: q.scope,
                        window_bytes: q.window_bytes,
                        from: pos(9),
                    }),
                ));
                insert(&mut p, 10, &chunk).await;
                applied(&mut p, 10).await;
            }
        }
        assert!(d.try_next().is_none());
        d.close(vec![]).await.unwrap();
        test.finish().await;
    })
}

#[test]
fn a_resync_ignores_a_commit_already_queued_behind_the_gap() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        let op = OpId([3; 32]);
        submit(&mut d, 1, "x");
        let (t, q) = p.command().await;
        accept(&p, t, q, vec![op]);
        inclusion(&mut p, &[op], &[], &[InclusionState::Unknown]).await;
        insert(&mut p, 2, "y").await;
        inclusion(&mut p, &[op], &[OpId([2; 32])], &[InclusionState::Unknown]).await;
        applied(&mut p, 2).await;
        insert(&mut p, 3, "x").await;
        inclusion(&mut p, &[op], &[op], &[InclusionState::Included]).await;
        applied(&mut p, 3).await;

        // The first event does not fit the editor. The second is already
        // in the mailbox. The editor will ignore every intervening delta.
        assert!(matches!(
            d.next().await,
            Some(HostEvent::Changed { answer: None, .. })
        ));
        d.send(Request::Resync {
            edit: Some(EditId(1)),
        })
        .unwrap();
        assert!(matches!(
            d.try_next(),
            Some(HostEvent::Changed { answer: None, .. })
        ));
        let open = p.pull().await;
        p.opened(open, version(&[op]));
        inclusion(&mut p, &[op], &[op], &[InclusionState::Included]).await;
        let Some(HostEvent::Snapshot {
            answer: Some(a),
            revision,
            ..
        }) = d.next().await
        else {
            panic!("lost the edit in the gap")
        };
        assert_eq!(a.edit, EditId(1));
        applied(&mut p, 3).await;
        d.send(Request::Submit {
            edit: EditId(2),
            base: revision,
            step: deve_editor::StepId(2),
            action: deve_editor::Action::Splices(vec![deve_editor::Splice {
                at: deve_editor::Pos(0),
                len: 0,
                text: String::new(),
            }]),
        })
        .unwrap();
        let (t, q) = p.command().await;
        accept(&p, t, q, vec![]);
        assert!(matches!(
            d.next().await,
            Some(HostEvent::Changed {
                answer: Some(Answer {
                    edit: EditId(2),
                    ..
                }),
                ..
            })
        ));
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn every_op_page_precedes_the_inclusion_query() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        let count = 1025;
        insert(&mut p, 2, &"a".repeat(1025)).await;
        assert!(matches!(
            d.next().await,
            Some(HostEvent::Changed {
                to: Revision(1),
                ..
            })
        ));
        applied(&mut p, 2).await;
        let cuts = (0..count)
            .map(|i| deve_editor::Splice {
                at: deve_editor::Pos(i),
                len: 0,
                text: "x".into(),
            })
            .collect();
        d.send(Request::Submit {
            edit: EditId(1),
            base: Revision(1),
            step: deve_editor::StepId(1),
            action: deve_editor::Action::Splices(cuts),
        })
        .unwrap();
        let (t, q) = p.command().await;
        let ids: Vec<_> = (0..u64::from(count)).map(OpId::from_u64).collect();
        let ops = |s: &[OpId]| s.iter().map(|&op| OpEntry { op, new: false }).collect();
        let r = Receipt {
            repo: REPO,
            creating_key: KEY,
            request_id: q.request_id,
            digest: q.digest,
            op_count: count.into(),
            state: ReceiptState::Committed,
            detail_tag: 0,
            detail_bytes: 0,
            detail: Some(Bytes(vec![])),
            fingerprint: [6; 32],
            ops: ops(&ids[..1024]),
        };
        p.answer(
            t,
            Ok(&Reply::Command(WriteAnswer {
                outcome: WriteOutcome::Receipt(Box::new(r)),
                next_base: Some(NextBase::Version(version(&[]))),
            })),
        );
        let Job::Detail(t, r) = p.next().await else {
            panic!("second page missing")
        };
        assert_eq!(
            r,
            RequestDetail {
                request_id: q.request_id,
                digest: q.digest,
                fingerprint: [6; 32],
                section: 1,
                page: 1
            }
        );
        p.answer(
            t,
            Ok(&Reply::RequestDetail(RequestDetailResult {
                content: DetailPage::Ops(ops(&ids[1024..])),
            })),
        );
        let mut states = vec![InclusionState::Included; 1025];
        states[1024] = InclusionState::CommittedAfter;
        inclusion(&mut p, &ids, &[OpId([2; 32])], &states).await;
        advance(0).await;
        assert!(d.try_next().is_none());
        insert(&mut p, 3, "x").await;
        states[1024] = InclusionState::Included;
        inclusion(&mut p, &ids, &[OpId([3; 32])], &states).await;
        let Some(HostEvent::Changed {
            answer: Some(a), ..
        }) = d.next().await
        else {
            panic!("answer missing")
        };
        assert_eq!(a.names.len(), 1025);
        assert_eq!(a.names[0].first().run.0, ids[1024].0);
        applied(&mut p, 3).await;
        d.close(vec![]).await.unwrap();
        test.finish().await;
    });
}

#[test]
fn a_split_receipt_needs_history_or_ends_unknown() {
    use deve_model::Frontier;
    for allowed in [true, false] {
        run(async {
            let mut test = Test::new();
            let (mut d, mut p) = test.started().await;
            let ids = [OpId([4; 32]), OpId([5; 32])];
            submit(&mut d, 1, "字🦀x");
            let (t, q) = p.command().await;
            accept(&p, t, q, ids.to_vec());
            inclusion(
                &mut p,
                &ids,
                &[],
                &[InclusionState::Included, InclusionState::Included],
            )
            .await;
            let Job::History(t, q) = p.next().await else {
                panic!("history needed")
            };
            assert_eq!(q.doc, DOC.doc);
            assert_eq!(q.at, At::Frontier(Frontier::root()));
            assert_eq!(q.page, None);
            let filter = q.filter.unwrap();
            assert_eq!(filter.author, Some(AUTHOR));
            let intent = filter.intent.unwrap();
            if allowed {
                let row = |op_id, text: &'static str| HistoryRow {
                    op_id,
                    branch: DOC.branch,
                    author: AUTHOR,
                    signer: KEY,
                    grant: OpId([8; 32]),
                    intent,
                    received_ms_local: None,
                    parents: Frontier::root(),
                    auth_deps: Frontier::root(),
                    payload: HistoryPayload::Insert(InsertPayload {
                        pos: 0,
                        text: text.into(),
                    }),
                    more: false,
                };
                let page = |row, next| {
                    Reply::HistoryList(HistoryListResult {
                        version: version(&[]),
                        rows: vec![row],
                        next,
                    })
                };
                p.answer(t, Ok(&page(row(ids[1], "🦀x"), Some(Bytes(vec![1])))));
                let Job::History(t, q) = p.next().await else {
                    panic!("second history page")
                };
                assert_eq!(q.page, Some(Bytes(vec![1])));
                assert!(d.try_next().is_none());
                p.answer(t, Ok(&page(row(ids[0], "字"), None)));
                let Some(HostEvent::Changed {
                    answer: Some(a), ..
                }) = d.next().await
                else {
                    panic!("missing answer")
                };
                assert_eq!(a.names.len(), 2);
                assert_eq!((a.names[0].len(), a.names[1].len()), (1, 2));
            } else {
                p.answer(t, Err(&Error::UnknownAnchor(Empty {})));
                assert!(
                    matches!(d.next().await,Some(HostEvent::Unknown{edit:EditId(1),code}) if code.as_str()=="UnknownAnchor")
                );
            }
            d.close(vec![]).await.unwrap();
            test.finish().await;
        })
    }
}

#[test]
fn no_op_duplicate_and_ignored_answer_in_a_gap() {
    run(async {
        let mut test = Test::new();
        let (mut d, mut p) = test.started().await;
        submit(&mut d, 1, "");
        let (t, q) = p.command().await;
        accept(&p, t, q, vec![]);
        assert!(matches!(
            d.next().await,
            Some(HostEvent::Changed {
                from: Revision(0),
                to: Revision(0),
                answer: Some(Answer {
                    edit: EditId(1),
                    ..
                }),
                ..
            })
        ));
        let op = OpId([2; 32]);
        submit(&mut d, 2, "x");
        let (t, q) = p.command().await;
        accept(&p, t, q, vec![op]);
        inclusion(&mut p, &[op], &[], &[InclusionState::Unknown]).await;
        advance(0).await;
        assert!(d.try_next().is_none());
        insert(&mut p, 2, "x").await;
        inclusion(&mut p, &[op], &[op], &[InclusionState::Included]).await;
        let Some(HostEvent::Changed {
            from: Revision(0),
            to: Revision(1),
            answer: Some(a),
            ..
        }) = d.next().await
        else {
            panic!("missing commit answer")
        };
        assert_eq!(a.edit, EditId(2));
        assert_eq!(a.names.len(), 1);
        applied(&mut p, 2).await;
        d.send(Request::Resync { edit: Some(a.edit) }).unwrap();
        let open = p.pull().await;
        p.opened(open, version(&[op]));
        inclusion(&mut p, &[op], &[op], &[InclusionState::Included]).await;
        let Some(HostEvent::Snapshot {
            revision: Revision(2),
            answer: Some(repeated),
            ..
        }) = d.next().await
        else {
            panic!("missing second answer")
        };
        assert_eq!(repeated.edit, a.edit);
        assert_eq!(repeated.names, a.names);
        applied(&mut p, 2).await;
        d.close(vec![]).await.unwrap();
        test.finish().await;
    })
}
