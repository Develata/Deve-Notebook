//! Version references: registration, its bound and a next base beyond it
//! (S2 §5.6; P6, "Versions, pages and tokens").
#![cfg(all(unix, feature = "testkit"))]
#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    host::{command, result, run},
    reads::{Peer, make, node, splice},
};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, NodeKind, OpId,
    request::{Command, CommandBase},
    wire::*,
};
use deve_protocol::{client::Response, parts::UploadPlan};
use sha2::{Digest as _, Sha256};

/// The version that registering `heads` with no reference from the host gives.
async fn register(peer: &mut Peer, heads: &Frontier) -> Version {
    let plan = UploadPlan::frontier(heads).unwrap();
    match peer.upload(&plan).await.unwrap() {
        Response::Result(Reply::FrontierFinish(reply)) => reply.version,
        other => panic!("expected a registration, got {other:?}"),
    }
}

/// Every head a reference names, page by page.
async fn heads_of(peer: &mut Peer, frontier_ref: FrontierRef, count: usize) -> Vec<OpId> {
    let mut heads = Vec::with_capacity(count);
    for page in 0..count.div_ceil(1024) {
        let call = Call::FrontierHeads(FrontierHeads {
            frontier_ref,
            page: page.try_into().unwrap(),
        });
        match peer.call(&call).await.unwrap() {
            Response::Result(Reply::FrontierHeads(reply)) => heads.extend(reply.heads),
            other => panic!("expected heads, got {other:?}"),
        }
    }
    heads
}

/// Every document at `at`: its text.
async fn texts(peer: &mut Peer, at: At, docs: &[OpId]) -> Vec<String> {
    let mut wanted: Vec<_> = docs.iter().map(|&doc| node(doc)).collect();
    wanted.sort_unstable();
    let call = Call::ViewGet(ViewGet {
        branch: BranchId::MAIN,
        at,
        scope: Scope::Docs(wanted),
        page: None,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::ViewGet(reply)) => {
            assert_eq!(reply.next, None);
            let parts = reply.parts.iter();
            parts
                .map(|part| match part {
                    ViewPart::Doc(doc) => doc.text.to_string(),
                    ViewPart::Tree(_) => panic!("documents only"),
                })
                .collect()
        }
        other => panic!("expected a view, got {other:?}"),
    }
}

/// Three documents, each typed into on its own creation: three concurrent
/// heads. Returns the documents, each one's head, and the heads in order.
async fn three_heads(f: &Fixture, peer: &mut Peer) -> (Vec<OpId>, Vec<OpId>, Vec<OpId>) {
    let mut docs: Vec<OpId> = Vec::new();
    for (n, name) in [(1, "a"), (2, "b"), (3, "c")] {
        let base: Vec<OpId> = docs.last().copied().into_iter().collect();
        docs.push(make(f, peer, n, NodeKind::Doc, NodeId::ROOT, name, &base).await);
    }
    let mut typed = Vec::new();
    for (n, (&doc, text)) in (4..).zip(docs.iter().zip(["one", "two", "three"])) {
        typed.push(splice(f, peer, n, node(doc), doc, (0, 0), text).await);
    }
    let mut heads = typed.clone();
    heads.sort_unstable();
    (docs, typed, heads)
}

#[test]
fn an_aborted_registration_is_gone_and_a_whole_one_reads_the_set() {
    run(async {
        let f = Fixture::initialized();
        // Parts of 64 bytes: three heads are 100 bytes, two parts.
        let host = f.start_with(|config, _| {
            config.limits.wire.part_bytes = 64;
            config.limits.wire.request_bytes = 4096;
        });
        let (mut c, _) = host.client().await;
        let (docs, typed, heads) = three_heads(&f, &mut c).await;
        let set: Frontier = heads.iter().copied().collect();
        let mut bytes = 3u32.to_be_bytes().to_vec();
        heads.iter().for_each(|id| bytes.extend_from_slice(&id.0));

        let (mut raw, _) = host.connected().await;
        let begin = Call::FrontierBegin(FrontierBegin {
            digest: Sha256::digest(&bytes).into(),
            total_bytes: bytes.len() as u64,
            part_count: 2,
        });
        raw.call("b", &begin).await;
        let text = raw.text().await;
        let Reply::FrontierBegin(upload) = result(&text, "b", Method::FrontierBegin) else {
            panic!("{text}")
        };
        let upload_id = upload.upload_id;
        let data = [&bytes[..64], &bytes[64..]].map(common::upload::base64);
        let part = |index: u32| {
            Call::FrontierPart(FrontierPart {
                upload_id,
                index,
                data: PartData::new(&data[index as usize]),
            })
        };
        let finish = Call::FrontierFinish(FrontierFinish { upload_id });
        raw.call("p0", &part(0)).await;
        let text = raw.text().await;
        result(&text, "p0", Method::FrontierPart);
        let abort = Call::FrontierAbort(FrontierAbort { upload_id });
        raw.call("a", &abort).await;
        let text = raw.text().await;
        result(&text, "a", Method::FrontierAbort);
        for (id, call) in [("p1", part(1)), ("f", finish)] {
            raw.call(id, &call).await;
            raw.error(Some(id), Error::UnknownUpload(Empty {})).await;
        }

        // The document typed into after the set was fixed.
        splice(&f, &mut c, 7, node(docs[0]), typed[0], (0, 0), "not ").await;
        let version = register(&mut c, &set).await;
        assert_eq!(version.count, 3);
        assert_eq!(heads_of(&mut c, version.frontier_ref, 3).await, heads);
        let at = At::FrontierRef(version.frontier_ref);
        let read = texts(&mut c, at, &docs).await;
        assert_eq!(read, texts(&mut c, At::Frontier(set), &docs).await);
        let mut sorted = read.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, ["one", "three", "two"]);
    });
}

#[test]
fn a_set_of_the_most_heads_is_registered_and_read_back() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let heads: Vec<OpId> = (0..524_287u32)
            .map(|n| {
                let mut id = [0x5c; 32];
                id[..4].copy_from_slice(&n.to_be_bytes());
                OpId(id)
            })
            .collect();
        let set: Frontier = heads.iter().copied().collect();
        let version = register(&mut c, &set).await;
        assert_eq!(version.count, 524_287);
        assert_eq!(version.heads, None);
        let read = heads_of(&mut c, version.frontier_ref, heads.len()).await;
        assert!(read == heads, "{} heads read back", read.len());
    });
}

#[test]
fn a_next_base_beyond_the_registration_bound_is_read_by_the_hosts_reference() {
    run(async {
        let f = Fixture::initialized();
        // A bound of 128 heads; the product's is 524,287 by the same rule,
        // `(request_bytes - 4) / 32`. Over 64, no answer carries the heads.
        let host = f.start_with(|config, _| config.limits.wire.request_bytes = 4 + 32 * 128);
        let (mut c, _) = host.client().await;
        // 129 documents, each typed into on its own creation: 129 concurrent
        // heads.
        let (mut docs, mut heads) = (Vec::new(), Vec::new());
        for n in 1..=129 {
            let name = String::leak(format!("d{n}"));
            let doc = make(&f, &mut c, n, NodeKind::Doc, NodeId::ROOT, name, &[]).await;
            heads.push(splice(&f, &mut c, 1000 + n, node(doc), doc, (0, 0), "x").await);
            docs.push(doc);
        }
        heads.sort_unstable();
        let set: Frontier = heads.iter().copied().collect();
        // An anchor's next base is its base.
        let anchor = Command::AnchorCreate {
            base: CommandBase {
                branch: BranchId::MAIN,
                base: set.clone(),
                intent: IntentId([7; 16]),
            },
            name: "wide",
            message: "",
        };
        let answer = c
            .call(&Call::Command(command(&f, 200, anchor)))
            .await
            .unwrap();
        let Response::Result(Reply::Command(WriteAnswer {
            next_base: Some(NextBase::Version(version)),
            ..
        })) = answer
        else {
            panic!("expected a version, got {answer:?}")
        };
        assert_eq!((version.count, version.heads), (129, None));
        // A client with no reference must register the set: refused as it
        // begins.
        let (mut raw, _) = host.connected().await;
        let begin = Call::FrontierBegin(FrontierBegin {
            digest: [9; 32],
            total_bytes: 4 + 32 * 129,
            part_count: 1,
        });
        raw.call("w", &begin).await;
        raw.error(Some("w"), Error::FrontierTooWide(HeadLimit { limit: 128 }))
            .await;
        assert_eq!(heads_of(&mut c, version.frontier_ref, 129).await, heads);
        let at = At::FrontierRef(version.frontier_ref);
        assert_eq!(texts(&mut c, at, &docs).await, vec!["x"; 129]);
    });
}
