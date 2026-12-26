//! Each call goes through the driver's client session and its method-specific checks.
use super::*;
use deve_ledger::store::codec::{
    self, Detail, Form, Outcome, Position, RequestRecord, TreePositions,
};

impl Peer {
    async fn status(&mut self, request_id: RequestId, digest: Digest) -> StatusOutcome {
        let call = Call::RequestStatus(RequestStatus { request_id, digest });
        match self.call(&call).await {
            Response::Result(Reply::RequestStatus(r)) => r.outcome,
            other => panic!("{other:?}"),
        }
    }

    async fn detail(&mut self, d: RequestDetail) -> Result<DetailPage, Error<'_>> {
        match self.call(&Call::RequestDetail(d)).await {
            Response::Result(Reply::RequestDetail(r)) => Ok(r.content),
            Response::Error(e) => Err(e),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn status_committed_and_rejected_commands_match_the_write_receipts() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut first = db.connect(&worker, 1).await;
        let grant = db.entry(1, &db.grant(1, Frontier::root()));
        committed(&first.write(&Call::EntrySubmit(grant)).await);
        first.disconnect().await;

        let mut peer = db.connect(&worker, 2).await;
        let create = db.command(
            2,
            Command::DocCreate {
                parent: NodeId::ROOT,
                name: "doc",
                base: base(2),
            },
        );
        let delete = db.command(
            3,
            Command::TreeDelete {
                node: NodeId([9; 32]),
                base: base(3),
            },
        );
        for (call, accepted) in [(create, true), (delete, false)] {
            let write = peer.write(&call).await;
            let WriteOutcome::Receipt(r) = write.outcome else {
                panic!()
            };
            assert_eq!(r.state == ReceiptState::Committed, accepted);
            assert_eq!(write.next_base.is_some(), accepted);
            // The client decodes a status result strictly, including absence of next_base.
            assert_eq!(
                peer.status(r.request_id, r.digest).await,
                StatusOutcome::Receipt(r)
            );
        }
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn unknown_claim_and_digest_conflict() {
    run(async {
        let db = Db::new();
        let worker = db.worker();
        let mut peer = db.connect(&worker, 1).await;
        let genesis = db.grant(1, Frontier::root());
        committed(&peer.write(&Call::EntrySubmit(db.entry(1, &genesis))).await);
        let parent = db.grant(2, [op_id(&genesis)].into());
        let child = db.entry(3, &db.grant(3, [op_id(&parent)].into()));
        let d = RequestDetail {
            request_id: child.request_id,
            digest: child.digest,
            fingerprint: [0; 32],
            section: 1,
            page: 0,
        };
        assert_eq!(
            peer.status(d.request_id, d.digest).await,
            StatusOutcome::Unknown
        );
        assert_eq!(
            peer.detail(d.clone()).await,
            Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
        );
        waiting(&mut peer, &child, 1).await;
        assert_eq!(
            peer.status(d.request_id, d.digest).await,
            StatusOutcome::Waiting
        );
        assert_eq!(
            peer.detail(d.clone()).await,
            Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
        );
        let mut conflict = d;
        conflict.digest[0] ^= 1;
        assert_eq!(
            peer.status(conflict.request_id, conflict.digest).await,
            StatusOutcome::RequestConflict
        );
        assert_eq!(
            peer.detail(conflict).await,
            Err(Error::RequestConflict(Empty {}))
        );
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn ops_pages_check_proof_bounds_and_session_key() {
    run(async {
        let db = Db::new();
        let mut engine = db.engine(db.store());
        let (r, [a, b, c]) = paged_entry(&db, &mut engine);
        let worker = db.start(engine, Arc::new(|| Some(1)), Arc::new(()));
        let mut peer = db.connect(&worker, 1).await;
        let d = RequestDetail {
            request_id: r.key.request_id,
            digest: r.digest,
            fingerprint: r.fingerprint,
            section: 1,
            page: 1,
        };
        let mut conflict = d.clone();
        conflict.digest[0] ^= 1;
        assert_eq!(
            peer.status(d.request_id, conflict.digest).await,
            StatusOutcome::RequestConflict
        );
        assert_eq!(
            peer.detail(conflict).await,
            Err(Error::RequestConflict(Empty {}))
        );
        let mut stale = d.clone();
        stale.fingerprint[0] ^= 1;
        assert_eq!(
            peer.detail(stale).await,
            Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
        );
        for page in [0, 3, u64::MAX] {
            assert_eq!(
                peer.detail(RequestDetail { page, ..d.clone() }).await,
                Err(Error::InvalidParams(InvalidParamsDetail {
                    field: "page".into(),
                    rule: ParamRule::NoSuchPage,
                }))
            );
        }
        let mut expected = vec![OpEntry { op: a, new: false }; 1024];
        expected[0] = OpEntry { op: b, new: true };
        assert_eq!(peer.detail(d.clone()).await, Ok(DetailPage::Ops(expected)));
        assert_eq!(
            peer.detail(RequestDetail {
                page: 2,
                ..d.clone()
            })
            .await,
            Ok(DetailPage::Ops(vec![OpEntry { op: c, new: true }]))
        );
        let other = DeviceKey::open_or_create(&db.dir.path().join("other")).unwrap();
        let proof = peer
            .client
            .bind(other.public_key(), |m| {
                Some(Signature(other.sign(Domain::LocalSession, m).unwrap()))
            })
            .await
            .unwrap();
        assert!(matches!(proof, Response::Result(Reply::SessionBind(_))));
        assert_eq!(
            peer.status(d.request_id, d.digest).await,
            StatusOutcome::Unknown
        );
        assert_eq!(
            peer.detail(d).await,
            Err(Error::PageCursorInvalidReceiptChanged(Empty {}))
        );
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn large_rejected_detail_is_paged_from_zero() {
    run(async {
        let db = Db::new();
        let mut store = db.store();
        let key = RequestKey {
            creating_key: db.context.host_key,
            request_id: [7; 16],
        };
        let detail = Detail::TreePositions(
            (1..=300)
                .map(|i| TreePositions {
                    node: NodeId::from_u64(i),
                    base: None,
                    current: Some(Position {
                        parent: NodeId::ROOT,
                        name: "a".repeat(250),
                    }),
                })
                .collect(),
        );
        let (_, bytes) = codec::encode_detail(&detail).unwrap();
        let record = RequestRecord {
            form: Form::Command,
            digest: [8; 32],
            outcome: Outcome::Rejected {
                code: "NameExists".into(),
                failing: None,
                detail,
            },
            received: None,
        };
        store.write_test_record(key, &record).unwrap();
        let worker = db.start(db.engine(store), Arc::new(|| Some(1)), Arc::new(()));
        let mut peer = db.connect(&worker, 1).await;
        let StatusOutcome::Receipt(r) = peer.status(key.request_id, record.digest).await else {
            panic!()
        };
        assert!(r.detail_bytes > 65_536 && r.detail.is_none());
        assert_eq!(r.detail_bytes, bytes.len() as u64);
        for (page, expected) in bytes.chunks(65_536).enumerate() {
            let d = RequestDetail {
                request_id: r.request_id,
                digest: r.digest,
                fingerprint: r.fingerprint,
                section: 2,
                page: page as u64,
            };
            assert_eq!(
                peer.detail(d).await,
                Ok(DetailPage::Detail(Bytes(expected.to_vec())))
            );
        }
        peer.disconnect().await;
        worker.queue.wait_idle().await;
        worker.shutdown().unwrap();
    });
}

#[test]
fn corrupt_inline_page_stops_both_reads_without_a_write_outcome() {
    run(async {
        for status_first in [true, false] {
            let db = Db::new();
            let mut store = db.store();
            let key = RequestKey {
                creating_key: db.context.host_key,
                request_id: [1; 16],
            };
            let record = RequestRecord {
                form: Form::Command,
                digest: [2; 32],
                outcome: Outcome::Committed {
                    ops: vec![codec::ReceiptOp {
                        id: OpId::from_u64(1),
                        new: true,
                    }],
                    detail: Detail::Created(NodeId::from_u64(2)),
                },
                received: None,
            };
            store.write_test_record(key, &record).unwrap();
            let fingerprint = codec::encode(&record).unwrap().fingerprint.unwrap();
            // Even an inline page is validated before the ledger masks it.
            store
                .test_edit_raw_row("request_chunks", &key.chunk_key(Section::Ops, 0), None)
                .unwrap();
            // A write holds the engine until both reads are queued: a call
            // sent after the cause is not taken.
            let (clock, running, release) = held_clock();
            let (events, mut reached) = tokio::sync::mpsc::unbounded_channel();
            let mut worker = db.start(db.engine(store), clock, Arc::new(Events(events)));
            let mut peer = db.connect(&worker, 1).await;
            let mut other = db.connect(&worker, 2).await;
            let mut holder = db.connect(&worker, 3).await;
            let write = Call::EntrySubmit(db.entry(2, &db.grant(2, Frontier::root())));
            let held = tokio::task::spawn_local(async move {
                committed(&holder.write(&write).await);
                holder
            });
            running.await.unwrap();
            while reached.try_recv().is_ok() {}
            let read = |status: bool| {
                if status {
                    Call::RequestStatus(RequestStatus {
                        request_id: key.request_id,
                        digest: record.digest,
                    })
                } else {
                    Call::RequestDetail(RequestDetail {
                        request_id: key.request_id,
                        digest: record.digest,
                        fingerprint,
                        section: 1,
                        page: 0,
                    })
                }
            };
            let (first, second) = (read(status_first), read(!status_first));
            let first = tokio::task::spawn_local(async move {
                assert!(matches!(
                    peer.call(&first).await,
                    Response::Error(Error::StoreCorrupt(FatalDetail { outcome: None }))
                ));
                peer
            });
            assert_eq!(reached.recv().await, Some(Point::Queued));
            let second = tokio::task::spawn_local(async move {
                assert!(matches!(
                    other.call(&second).await,
                    Response::Error(Error::StoreStopped(StopCause {
                        cause: ErrorCode::StoreCorrupt
                    }))
                ));
                other
            });
            assert_eq!(reached.recv().await, Some(Point::Queued));
            release.send(()).unwrap();
            held.await.unwrap().disconnect().await;
            first.await.unwrap().disconnect().await;
            second.await.unwrap().disconnect().await;
            (&mut worker.stopped).await.unwrap();
            worker.queue.wait_idle().await;
            assert!(matches!(
                worker.shutdown(),
                Err(StoreError::StoreCorrupt(_))
            ));
        }
    });
}
