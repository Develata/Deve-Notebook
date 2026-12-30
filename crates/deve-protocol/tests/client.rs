//! Client validation and a real local round trip through both drivers.
mod io_support;
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, OpId, RepoId, SignerKey,
    json::{Encode, Outgoing},
    request::{Command, CommandBase, CommandV1, RequestV1, record_checksum},
    wire::*,
};
use deve_protocol::{
    client::{Client, Failure, Response, Session},
    limits::HostLimits,
    parts::{Identity, UploadPlan},
    server::{self, Admission, Completion},
};
use io_support::*;

fn hello() -> Call<'static> {
    Call::Hello(Hello {
        client: ClientInfo {
            name: "test".into(),
            version: "1".into(),
        },
        version: 1,
        required_capabilities: Default::default(),
        repo: context().repo,
        instance: context().instance,
        descriptor: None,
    })
}
fn greeting() -> Reply<'static> {
    let c = context();
    Reply::Hello(HelloResult {
        repo: c.repo,
        instance: c.instance,
        host_key: c.host_key,
        author: Some(ActorId([5; 32])),
        challenge: c.challenge,
        version: 1,
        capabilities: Default::default(),
        limits: HostLimits::default().wire,
    })
}
fn ready() -> Session {
    let mut s = Session::new(context().repo, context().instance);
    s.start(&hello()).unwrap();
    s.receive(&Outgoing::Result("1", &greeting()).to_json())
        .unwrap();
    s
}
fn check(call: Call<'_>, reply: Reply<'_>, ok: bool) {
    let mut s = ready();
    s.start(&call).unwrap();
    let r = Outgoing::Result("2", &reply).to_json();
    assert_eq!(s.receive(&r).is_ok(), ok, "{r:.400}");
    assert_eq!(s.closed(), !ok);
}
#[test]
fn the_host_and_its_author_are_known_since_hello() {
    let s = Session::new(context().repo, context().instance);
    assert_eq!((s.host_key(), s.author()), (None, None));
    let s = ready();
    assert_eq!(s.host_key(), Some(context().host_key));
    assert_eq!(s.author(), Some(ActorId([5; 32])));
}
/// The binding replaces the key and author together. The host pin stays.
#[test]
fn bind_replaces_the_key_and_the_author_together() {
    for (key, author) in [
        (context().host_key, Some(ActorId([5; 32]))),
        (SignerKey([9; 32]), None),
        (SignerKey([9; 32]), Some(ActorId([6; 32]))),
    ] {
        let mut s = ready();
        s.bind(key, |_| Some(Signature([1; 64]))).unwrap();
        let bound = Reply::SessionBind(SessionBindResult { key, author });
        s.receive(&Outgoing::Result("2", &bound).to_json()).unwrap();
        assert_eq!(s.host_key(), Some(context().host_key));
        assert_eq!(s.author(), author);
    }
    let mut s = ready();
    s.bind(SignerKey([8; 32]), |_| Some(Signature([1; 64])))
        .unwrap();
    let wrong = Reply::SessionBind(SessionBindResult {
        key: SignerKey([9; 32]),
        author: Some(ActorId([6; 32])),
    });
    assert!(matches!(
        s.receive(&Outgoing::Result("2", &wrong).to_json()),
        Err(Failure::Protocol)
    ));
    assert!(s.closed());
}
#[test]
fn correlation() {
    let status = Reply::RepoStatus(RepoStatusResult {
        repo: context().repo,
        instance: context().instance,
        state: RepoState::Initialized,
        readable_versions: vec![1],
    });
    // Both answers are otherwise valid for this method. An independent
    // failure in the body must not mask a missing ID check.
    let fatal = Error::StoreIo(FatalDetail { outcome: None });
    for bad in [
        Outgoing::Result("3", &status).to_json(),
        Outgoing::Error(Some("3"), &fatal).to_json(),
        Outgoing::Result("2", &greeting()).to_json(),
        Outgoing::Error(Some("2"), &Error::NotInitialized(Empty {})).to_json(),
        Outgoing::Error(None, &Error::ParseError(Empty {})).to_json(),
        "{".into(),
    ] {
        let mut s = ready();
        let call = Call::RepoStatus(Empty {});
        s.start(&call).unwrap();
        assert!(s.start(&call).is_err());
        assert!(matches!(s.receive(&bad), Err(Failure::Protocol)));
        assert!(s.start(&call).is_err());
    }
    let mut s = ready();
    assert!(
        s.receive(&Outgoing::Result("1", &greeting()).to_json())
            .is_err()
    );
    let mut s = ready();
    assert!(matches!(
        s.bind(context().host_key, |_| None),
        Err(Failure::Signing)
    ));
    s.bind(context().host_key, |_| Some(Signature([1; 64])))
        .unwrap();
    let wrong = Reply::SessionBind(SessionBindResult {
        key: context().host_key,
        author: None,
    });
    assert!(s.receive(&Outgoing::Result("2", &wrong).to_json()).is_err());
}

#[test]
fn a_host_of_another_version() {
    for (sent, supported, understood) in [
        (1, &[2][..], true),
        (1, &[2, 3], true),
        (2, &[1], true),
        // No host refuses the version that it says it speaks.
        (1, &[1], false),
        (1, &[1, 2], false),
        (2, &[1, 2], false),
    ] {
        let Call::Hello(mut call) = hello() else {
            unreachable!()
        };
        call.version = sent;
        let answer = Error::IncompatibleClient(IncompatibleDetail {
            reason: IncompatibleReason::Version(SupportedVersions {
                supported: supported.to_vec(),
            }),
        });
        let mut s = Session::new(context().repo, context().instance);
        s.start(&Call::Hello(call)).unwrap();
        let text = Outgoing::Error(Some("1"), &answer).to_json();
        match s.receive(&text) {
            Ok(Some(Response::Error(error))) => assert!(understood && error == answer, "{text}"),
            Err(Failure::Protocol) => assert!(!understood, "{text}"),
            other => panic!("{text}: {other:?}"),
        }
        assert!(s.closed(), "the host closes after it");
    }
}

fn version() -> Version {
    Version {
        count: 0,
        frontier_ref: [0; 16],
        fingerprint: record_checksum(&[0; 4]),
        heads: Some(vec![]),
    }
}
fn status() -> Call<'static> {
    Call::RequestStatus(RequestStatus {
        request_id: [0; 16],
        digest: [0; 32],
    })
}
fn receipt() -> Receipt {
    Receipt {
        repo: context().repo,
        creating_key: context().host_key,
        request_id: [0; 16],
        digest: [0; 32],
        state: ReceiptState::Committed,
        op_count: 1,
        detail_tag: 0,
        detail_bytes: 0,
        fingerprint: [0; 32],
        ops: vec![OpEntry {
            op: OpId([7; 32]),
            new: true,
        }],
        detail: Some(Bytes(vec![])),
    }
}
fn command(alias: bool) -> Call<'static> {
    let intent = IntentId([5; 16]);
    let command = if alias {
        Command::BranchAliasRemove {
            name: "dev",
            expected: BranchId::MAIN,
            intent,
        }
    } else {
        Command::DirCreate {
            parent: NodeId::ROOT,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: Frontier::root(),
                intent,
            },
            name: "dir",
        }
    };
    Call::Command(CommandCall {
        creating_key: context().host_key,
        request_id: [0; 16],
        digest: [0; 32],
        repo: context().repo,
        method_version: 1,
        command: CommandV1::new(ActorId([5; 32]), command).unwrap(),
    })
}

#[test]
fn versions_and_pages() {
    for (n, heads, valid) in [
        (64, Some(64), true),
        (64, None, false),
        (65, None, true),
        (65, Some(64), false),
        (1, Some(0), false),
    ] {
        let v = Version {
            count: n,
            fingerprint: record_checksum(
                &[
                    &n.to_be_bytes()[..],
                    &(0..u64::from(n))
                        .flat_map(|i| OpId::from_u64(i).0)
                        .collect::<Vec<_>>(),
                ]
                .concat(),
            ),
            heads: heads.map(|k| (0..k).map(OpId::from_u64).collect()),
            ..version()
        };
        check(
            Call::IdentityGrants(IdentityGrants {
                at: At::Tip,
                grantee: None,
                page: None,
            }),
            Reply::IdentityGrants(IdentityGrantsResult {
                version: version(),
                governance: v,
                rows: vec![],
                next: None,
            }),
            valid,
        );
    }
    check(
        Call::TreeList(TreeList {
            branch: BranchId::MAIN,
            at: At::Tip,
            parent: NodeId::ROOT,
            page: None,
        }),
        Reply::TreeList(TreeListResult {
            version: version(),
            nodes: vec![],
            next: Some(Bytes(vec![1])),
        }),
        false,
    );
    check(
        Call::ViewInclusion(ViewInclusion {
            at: At::Tip,
            branch: BranchId::MAIN,
            ops: vec![OpId([0; 32])],
        }),
        Reply::ViewInclusion(ViewInclusionResult {
            version: version(),
            answers: vec![Inclusion {
                visible: true,
                state: InclusionState::Unknown,
            }],
        }),
        false,
    );
    check(
        Call::RequestDetail(RequestDetail {
            request_id: [0; 16],
            digest: [0; 32],
            fingerprint: [0; 32],
            section: 1,
            page: 1,
        }),
        Reply::RequestDetail(RequestDetailResult {
            content: DetailPage::Detail(Bytes(vec![1])),
        }),
        false,
    );
    let mut s = ready();
    s.start(&Call::TreeResolve(TreeResolve {
        branch: BranchId::MAIN,
        at: At::Tip,
        root: TreeRoot::Root,
        components: ["missing"].into_iter().collect(),
        page: None,
    }))
    .unwrap();
    let e = Error::PathNotFound(Box::new(PathFailure {
        version: Version {
            heads: None,
            ..version()
        },
        parent: NodeId::ROOT,
        component: 0,
    }));
    assert!(
        s.receive(&Outgoing::Error(Some("2"), &e).to_json())
            .is_err()
    );
}

#[test]
fn receipts_and_bases() {
    for (n, len, valid) in [
        (0, None, false),
        (0, Some(0), true),
        (65536, None, false),
        (65536, Some(65536), true),
        (1, Some(0), false),
        (65537, None, true),
        (65537, Some(65537), false),
    ] {
        let r = Receipt {
            detail_bytes: n,
            detail: len.map(|k| Bytes(vec![1; k])),
            ..receipt()
        };
        check(
            status(),
            Reply::RequestStatus(RequestStatusResult {
                outcome: StatusOutcome::Receipt(Box::new(r)),
            }),
            valid,
        );
    }
    for alias in [false, true] {
        for has in [false, true] {
            check(
                command(alias),
                Reply::Command(WriteAnswer {
                    outcome: WriteOutcome::Receipt(Box::new(receipt())),
                    next_base: has.then(|| NextBase::Version(version())),
                }),
                has != alias,
            );
        }
    }
    let mut r = receipt();
    r.request_id[0] = 5;
    check(
        status(),
        Reply::RequestStatus(RequestStatusResult {
            outcome: StatusOutcome::Receipt(Box::new(r)),
        }),
        false,
    );
}

#[test]
fn fatal_outcome() {
    for settling in [false, true] {
        for has in [false, true] {
            let mut s = ready();
            let call = if settling { command(false) } else { status() };
            s.start(&call).unwrap();
            let e = Error::StoreIo(FatalDetail {
                outcome: has.then_some(FatalOutcome::Unknown),
            });
            let r = Outgoing::Error(Some("2"), &e).to_json();
            assert_eq!(
                matches!(s.receive(&r), Ok(Some(Response::Error(_)))),
                has == settling
            );
            assert!(s.closed());
        }
    }
}

#[cfg(unix)]
fn over_pair(f: impl Future<Output = ()>) {
    runtime().block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(10), f)
            .await
            .unwrap()
    });
}

#[cfg(unix)]
#[test]
fn reject_before_connect() {
    use deve_protocol::transport::Error as TransportError;
    over_pair(async {
        let limits = HostLimits::default();
        let (io, other) = tokio::net::UnixStream::pair().unwrap();
        server::reject(other, &limits).await.unwrap();
        let result = Client::connect(io, &limits, context().repo, context().instance).await;
        assert!(
            matches!(result, Err(Failure::Transport(TransportError::Busy))),
            "{:?}",
            result.err()
        );

        // Neither a broken pipe alone nor another HTTP error means Busy.
        use tokio::io::AsyncWriteExt;
        for response in ["", "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n"] {
            let (io, mut other) = tokio::net::UnixStream::pair().unwrap();
            other.write_all(response.as_bytes()).await.unwrap();
            drop(other);
            let result = Client::connect(io, &limits, context().repo, context().instance).await;
            assert!(matches!(
                result,
                Err(Failure::Transport(TransportError::Socket(_)))
            ));
        }
    });
}

#[cfg(unix)]
#[test]
fn local_size() {
    over_pair(async {
        let (io, other) = tokio::net::UnixStream::pair().unwrap();
        let (tx, rx) = server::channel();
        let (h, mut jobs) = host();
        let permit = Admission::new(HostLimits::default())
            .unwrap()
            .reserve()
            .unwrap();
        let task = tokio::spawn(server::serve(other, permit, context(), h, rx));
        let mut limits = HostLimits::default();
        limits.wire.message_bytes = 1024;
        let mut c = Client::connect(io, &limits, context().repo, context().instance)
            .await
            .unwrap();
        let host = async {
            let Some(Job::Open(t)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!(t.id(), "1");
            tx.send(Completion::Opened(t, None)).unwrap();
            assert!(matches!(jobs.recv().await, Some(Job::Proof(..))));
            let Some(Job::Bind(t, _)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!(t.id(), "2");
            tx.send(Completion::Bound(t, Some(ActorId([7; 32]))))
                .unwrap();
        };
        let peer = async {
            let Call::Hello(mut big) = hello() else {
                unreachable!()
            };
            big.client.name = "x".repeat(1024).into();
            assert!(matches!(
                c.call(&Call::Hello(big)).await,
                Err(Failure::Size)
            ));
            assert!(matches!(
                c.call(&hello()).await.unwrap(),
                Response::Result(Reply::Hello(_))
            ));
            // The peer's advertised limit is larger. A local refusal must
            // still leave the ID and the right to bind untouched.
            let write = Call::EntrySubmit(EntrySubmit {
                creating_key: context().host_key,
                request_id: [0; 16],
                digest: [0; 32],
                repo: context().repo,
                frames: Frames::new([&[0; 1024][..]]).unwrap(),
            });
            assert!(matches!(c.call(&write).await, Err(Failure::Size)));
            assert!(matches!(
                c.bind(context().host_key, |_| Some(Signature([1; 64])))
                    .await
                    .unwrap(),
                Response::Result(Reply::SessionBind(_))
            ));
        };
        futures_util::future::join(host, peer).await;
        tx.send(Completion::Close(None)).unwrap();
        task.await.unwrap().unwrap();
    });
}

/// Whoever waits for an answer learns why the host ended the connection instead.
#[cfg(unix)]
#[test]
fn a_close_says_why() {
    use deve_protocol::transport::Error as TransportError;
    over_pair(async {
        for (cause, code, reason) in [
            (None, 1001, ""),
            (Some(ErrorCode::StoreCorrupt), 1011, "StoreCorrupt"),
            (Some(ErrorCode::StoreIo), 1011, "StoreIo"),
        ] {
            let (io, other) = tokio::net::UnixStream::pair().unwrap();
            let limits = HostLimits::default();
            let (tx, rx) = server::channel();
            let (h, mut jobs) = host();
            let permit = Admission::new(limits.clone()).unwrap().reserve().unwrap();
            let task = tokio::spawn(server::serve(other, permit, context(), h, rx));
            let mut c = Client::connect(io, &limits, context().repo, context().instance)
                .await
                .unwrap();
            let host = async {
                let Some(Job::Open(t)) = jobs.recv().await else {
                    panic!()
                };
                tx.send(Completion::Opened(t, None)).unwrap();
                assert!(matches!(jobs.recv().await, Some(Job::Call(..))));
                if let Some(cause) = cause {
                    tx.send(Completion::Halt(Some(cause))).unwrap();
                }
                tx.send(Completion::Close(cause)).unwrap();
            };
            let peer = async {
                c.call(&hello()).await.unwrap();
                match c.call(&status()).await {
                    Err(Failure::Transport(TransportError::PeerClosed {
                        code: found,
                        reason: said,
                    })) => assert_eq!((found, said.as_str()), (code, reason)),
                    other => panic!("{other:?}"),
                }
                assert!(matches!(c.call(&status()).await, Err(Failure::State)));
            };
            futures_util::future::join(host, peer).await;
            task.await.unwrap().unwrap();
        }
    });
}

#[cfg(unix)]
#[test]
fn identity_mismatch() {
    over_pair(async {
        for (repo, instance) in [
            (RepoId([0; 32]), context().instance),
            (context().repo, Bytes(vec![])),
        ] {
            let (io, other) = tokio::net::UnixStream::pair().unwrap();
            let limits = HostLimits::default();
            let (tx, rx) = server::channel();
            let (h, mut jobs) = host();
            let task = tokio::spawn(server::serve(
                other,
                Admission::new(limits.clone()).unwrap().reserve().unwrap(),
                context(),
                h,
                rx,
            ));
            let mut c = Client::connect(io, &limits, repo, instance).await.unwrap();
            let host = async {
                let Some(Job::Open(t)) = jobs.recv().await else {
                    panic!()
                };
                tx.send(Completion::Opened(t, None)).unwrap();
                assert!(matches!(jobs.recv().await, Some(Job::Closed)));
            };
            let peer = async {
                assert!(matches!(c.call(&hello()).await, Err(Failure::Identity)));
                assert!(matches!(c.call(&status()).await, Err(Failure::State)));
            };
            futures_util::future::join(host, peer).await;
            let _ = task.await.unwrap();
        }
    });
}

#[cfg(unix)]
#[test]
fn unix_bind_and_uploads() {
    over_pair(async {
        let (io, other) = tokio::net::UnixStream::pair().unwrap();
        let mut limits = HostLimits::default();
        limits.wire.part_bytes = 8;
        limits.wire.request_bytes = 512;
        let (tx, rx) = server::channel();
        let (h, mut jobs) = host();
        let admission = Admission::new(limits.clone()).unwrap();
        let task = tokio::spawn(server::serve(
            other,
            admission.reserve().unwrap(),
            context(),
            h,
            rx,
        ));
        let mut c = Client::connect(io, &limits, context().repo, context().instance)
            .await
            .unwrap();
        let key = SignerKey([3; 32]);
        let proof = deve_model::session::proof_message(context().repo, &context().challenge.0, key);
        let req = RequestV1::signed_entry(context().repo, &[b"first", b"last"]).unwrap();
        let plan = UploadPlan::write(key, [2; 16], &req).unwrap();
        let frontier = Frontier::from([OpId([5; 32])]);
        let registration = UploadPlan::frontier(&frontier).unwrap();
        let host = async {
            let Some(Job::Open(t)) = jobs.recv().await else {
                panic!()
            };
            tx.send(Completion::Opened(t, Some(ActorId([5; 32]))))
                .unwrap();
            let Some(Job::Proof(k, msg, sig)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!((k, msg, sig), (key, proof, Signature([1; 64])));
            let Some(Job::Bind(t, k)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!(k, key);
            tx.send(Completion::Bound(t, Some(ActorId([6; 32]))))
                .unwrap();
            let Some(Job::Finish(t, p)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!(
                p.identity(),
                Identity::Write {
                    creating_key: key,
                    request_id: [2; 16],
                    digest: req.digest()
                }
            );
            assert_eq!(p.bytes(), req.encode());
            drop(p);
            let reply = Reply::WriteFinish(WriteAnswer {
                outcome: WriteOutcome::Waiting(Waiting {
                    count: 1,
                    judgment: [7; 16],
                }),
                next_base: None,
            });
            tx.send(Completion::Answer(t.answer(Ok(&reply)).ok().unwrap()))
                .unwrap();
            assert!(matches!(jobs.recv().await, Some(Job::Free)));
            let Some(Job::Finish(t, p)) = jobs.recv().await else {
                panic!()
            };
            let bytes = [&1u32.to_be_bytes()[..], &[5; 32]].concat();
            let digest = record_checksum(&bytes);
            assert_eq!(p.identity(), Identity::Frontier(digest));
            assert_eq!(p.bytes(), bytes);
            drop(p);
            let reply = Reply::FrontierFinish(FrontierFinishResult {
                version: Version {
                    count: 1,
                    heads: Some(vec![OpId([5; 32])]),
                    fingerprint: digest,
                    ..version()
                },
            });
            tx.send(Completion::Answer(t.answer(Ok(&reply)).ok().unwrap()))
                .unwrap();
            tx.send(Completion::Close(None)).unwrap();
        };
        let peer = async {
            assert!(matches!(
                c.call(&hello()).await.unwrap(),
                Response::Result(Reply::Hello(_))
            ));
            let response = c
                .bind(key, |m| {
                    assert_eq!(m, &proof);
                    Some(Signature([1; 64]))
                })
                .await
                .unwrap();
            let Response::Result(Reply::SessionBind(bound)) = response else {
                panic!()
            };
            assert_eq!(bound.author, Some(ActorId([6; 32])));
            assert_eq!(c.author(), bound.author);
            assert_eq!(c.host_key(), Some(context().host_key));
            let wrong = UploadPlan::write(context().host_key, [2; 16], &req).unwrap();
            assert!(!c.connected_to(context().repo, &context().instance));
            assert!(matches!(
                c.upload(&wrong).await.unwrap(),
                Response::Error(Error::CreatingKeyMismatch(_))
            ));
            assert!(matches!(
                c.upload(&plan).await.unwrap(),
                Response::Result(Reply::WriteFinish(_))
            ));
            assert!(matches!(
                c.upload(&registration).await.unwrap(),
                Response::Result(Reply::FrontierFinish(_))
            ));
        };
        futures_util::future::join(host, peer).await;
        task.await.unwrap().unwrap();
        assert_eq!(admission.available_payload(), limits.wire.assemblies_bytes);
    });
}

#[test]
fn isolated_edit_still_loses_the_connection_on_undecodable_bytes() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            Message,
            handshake::server::{Request, Response as HttpResponse},
        },
    };
    runtime().block_on(async {
        let (io, other) = tokio::io::duplex(4096);
        let server = async {
            let mut ws = accept_hdr_async(other, |_: &Request, mut r: HttpResponse| {
                r.headers_mut()
                    .insert("Sec-WebSocket-Protocol", "deve.v1".parse().unwrap());
                Ok(r)
            })
            .await
            .unwrap();
            let mut bad = receipt();
            bad.digest[0] ^= 1;
            let answer = Reply::RequestStatus(RequestStatusResult {
                outcome: StatusOutcome::Receipt(Box::new(bad)),
            });
            for text in [
                Outgoing::Result("1", &greeting()).to_json(),
                Outgoing::Result("2", &answer).to_json(),
                "{".to_owned(),
            ] {
                assert!(ws.next().await.unwrap().unwrap().is_text());
                ws.send(Message::text(text)).await.unwrap();
            }
        };
        let client = async {
            let mut c = Client::connect(
                io,
                &HostLimits::default(),
                context().repo,
                context().instance,
            )
            .await
            .unwrap();
            c.call(&hello()).await.unwrap();
            c.isolate_edit_errors();
            assert!(matches!(
                c.call(&status()).await,
                Err(Failure::Contradiction)
            ));
            assert!(matches!(c.call(&status()).await, Err(Failure::Protocol)));
            assert!(matches!(c.call(&status()).await, Err(Failure::State)));
        };
        futures_util::future::join(server, client).await;
    });
}

#[test]
fn upload_progress() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            Message,
            handshake::server::{Request, Response as HttpResponse},
        },
    };
    runtime().block_on(async {
        let (io, s) = tokio::io::duplex(4096);
        let server = async {
            let mut ws = accept_hdr_async(s, |_: &Request, mut r: HttpResponse| {
                r.headers_mut()
                    .insert("Sec-WebSocket-Protocol", "deve.v1".parse().unwrap());
                Ok(r)
            })
            .await
            .unwrap();
            let Reply::Hello(mut h) = greeting() else {
                panic!()
            };
            h.limits.part_bytes = 8;
            h.limits.request_bytes = 512;
            for (id, reply) in [
                ("1", Reply::Hello(h)),
                (
                    "2",
                    Reply::FrontierBegin(Upload {
                        upload_id: 1,
                        received: 0,
                    }),
                ),
                ("3", Reply::FrontierPart(Received { received: 2 })),
            ] {
                assert!(ws.next().await.unwrap().unwrap().is_text());
                ws.send(Message::text(Outgoing::Result(id, &reply).to_json()))
                    .await
                    .unwrap();
            }
            assert!(!matches!(ws.next().await, Some(Ok(Message::Text(_)))));
        };
        let client = async {
            let mut c = Client::connect(
                io,
                &HostLimits::default(),
                context().repo,
                context().instance,
            )
            .await
            .unwrap();
            c.call(&hello()).await.unwrap();
            let plan = UploadPlan::frontier(&Frontier::from([OpId([5; 32])])).unwrap();
            assert!(matches!(c.upload(&plan).await, Err(Failure::Protocol)));
        };
        futures_util::future::join(server, client).await;
    });
}

#[test]
fn one_round_per_turn_and_no_plan_substitution() {
    runtime().block_on(async {
        let (io, other) = tokio::io::duplex(4096);
        let mut limits = HostLimits::default();
        limits.wire.part_bytes = 8;
        limits.wire.request_bytes = 512;
        let (tx, rx) = server::channel();
        let (h, mut jobs) = host();
        let permit = Admission::new(limits.clone()).unwrap().reserve().unwrap();
        let server = tokio::spawn(server::serve(other, permit, context(), h, rx));
        let mut c = Client::connect(io, &limits, context().repo, context().instance)
            .await
            .unwrap();
        let plan = UploadPlan::frontier(&Frontier::from([OpId([5; 32])])).unwrap();
        let other = UploadPlan::frontier(&Frontier::root()).unwrap();
        let digest = record_checksum(&[&1u32.to_be_bytes()[..], &[5; 32]].concat());
        assert_eq!(plan.identity(), Identity::Frontier(digest));
        assert_eq!(plan.bytes().len(), 36);
        let host = async {
            let Some(Job::Open(t)) = jobs.recv().await else {
                panic!()
            };
            tx.send(Completion::Opened(t, None)).unwrap();
            let Some(Job::Call(t)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!(t.id(), "4"); // hello, begin, part, other document
            let status = Reply::RequestStatus(RequestStatusResult {
                outcome: StatusOutcome::Unknown,
            });
            tx.send(Completion::Answer(t.answer(Ok(&status)).ok().unwrap()))
                .unwrap();
            assert!(matches!(jobs.recv().await, Some(Job::Free)));
            let Some(Job::Finish(t, p)) = jobs.recv().await else {
                panic!()
            };
            assert_eq!(t.id(), "9");
            assert_eq!(p.bytes(), plan.bytes());
            drop(p);
            let reply = Reply::FrontierFinish(FrontierFinishResult {
                version: Version {
                    count: 1,
                    heads: Some(vec![OpId([5; 32])]),
                    fingerprint: digest,
                    ..version()
                },
            });
            tx.send(Completion::Answer(t.answer(Ok(&reply)).ok().unwrap()))
                .unwrap();
            tx.send(Completion::Close(None)).unwrap();
        };
        let peer = async {
            assert!(!c.connected_to(context().repo, &context().instance));
            c.call(&hello()).await.unwrap();
            assert!(c.connected_to(context().repo, &context().instance));
            assert!(!c.connected_to(RepoId([0; 32]), &context().instance));
            assert!(!c.connected_to(context().repo, &Bytes(vec![])));
            for turn in 0..6 {
                assert!(c.upload_step(&plan).await.unwrap().is_none());
                if turn == 1 {
                    assert!(matches!(c.upload_step(&other).await, Err(Failure::State)));
                    assert!(matches!(
                        c.call(&status()).await,
                        Ok(Response::Result(Reply::RequestStatus(_)))
                    ));
                }
            }
            assert!(matches!(
                c.upload_step(&plan).await,
                Ok(Some(Response::Result(Reply::FrontierFinish(_))))
            ));
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            futures_util::future::join(host, peer),
        )
        .await
        .unwrap();
        server.await.unwrap().unwrap();
    });
}
