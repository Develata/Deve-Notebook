//! Reads through the deployed host: versions, references and pages.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    host::{
        command, entry,
        grant::{AUTHOR, grant_op, signed},
        result, run,
    },
    pages::{MOST_PAGES, Pages},
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Frontier, IntentId, NodeId, OpId, Payload,
    SignerKey,
    request::{Command, CommandBase},
    wire::*,
};
use deve_protocol::{
    client::{Client, Response},
    parts::UploadPlan,
};
use sha2::{Digest as _, Sha256};
use tokio::net::UnixStream;

type Peer = Client<UnixStream>;

async fn refused(peer: &mut Peer, call: &Call<'_>, expected: Error<'_>) {
    match peer.call(call).await.unwrap() {
        Response::Error(e) => assert_eq!(e, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

fn invalid(field: &'static str, rule: ParamRule) -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: field.into(),
        rule,
    })
}

fn inclusion_call(branch: BranchId, at: At, ops: &[OpId]) -> Call<'static> {
    Call::ViewInclusion(ViewInclusion {
        branch,
        at,
        ops: ops.to_vec(),
    })
}

async fn inclusion(peer: &mut Peer, at: At, ops: &[OpId]) -> ViewInclusionResult {
    let call = inclusion_call(BranchId::MAIN, at, ops);
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::ViewInclusion(r)) => r,
        other => panic!("expected an inclusion answer, got {other:?}"),
    }
}

async fn register(peer: &mut Peer, ids: &[OpId]) -> Version {
    let heads: Frontier = ids.iter().copied().collect();
    let plan = UploadPlan::frontier(&heads).unwrap();
    match peer.upload(&plan).await.unwrap() {
        Response::Result(Reply::FrontierFinish(r)) => r.version,
        other => panic!("expected a registration, got {other:?}"),
    }
}

async fn heads_page(peer: &mut Peer, fref: FrontierRef, page: u32) -> Vec<OpId> {
    let call = Call::FrontierHeads(FrontierHeads {
        frontier_ref: fref,
        page,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::FrontierHeads(r)) => r.heads,
        other => panic!("expected heads, got {other:?}"),
    }
}

/// The id of the one op a committed write made.
fn committed(response: Response<'_>) -> OpId {
    match response {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        }))
        | Response::Result(Reply::EntrySubmit(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        })) => {
            assert_eq!(r.state, ReceiptState::Committed);
            r.ops[0].op
        }
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// A new document named `name`, written on `base`; request `n` is its own.
async fn create_on(f: &Fixture, peer: &mut Peer, n: u8, name: &'static str, base: &[OpId]) -> OpId {
    let call = command(
        f,
        n,
        Command::DocCreate {
            parent: NodeId::ROOT,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: base.iter().copied().collect(),
                intent: IntentId([n; 16]),
            },
            name,
        },
    );
    committed(peer.call(&Call::Command(call)).await.unwrap())
}

#[test]
fn a_view_inclusion_names_its_version_and_every_refusal_leaves_the_host_serving() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let genesis = f.genesis();
        let a = create_on(&f, &mut c, 2, "one", &[]).await;
        let b = create_on(&f, &mut c, 3, "two", &[a]).await;
        let ghost = OpId([0xEE; 32]);

        let tip = inclusion(&mut c, At::Tip, &[genesis, a, b, ghost]).await;
        assert_eq!(tip.version.count, 1);
        assert_eq!(tip.version.heads, Some(vec![b]));
        assert_eq!(
            tip.answers
                .iter()
                .map(|x| (x.state.clone(), x.visible))
                .collect::<Vec<_>>(),
            [
                (InclusionState::Included, false),
                (InclusionState::Included, true),
                (InclusionState::Included, true),
                (InclusionState::Unknown, false),
            ]
        );

        // An older cut has not seen the second creation yet.
        let old = inclusion(&mut c, At::Frontier([a].into()), &[a, b]).await;
        assert_eq!(old.version.heads, Some(vec![a]));
        assert_eq!(old.answers[0].state, InclusionState::Included);
        assert_eq!(old.answers[1].state, InclusionState::CommittedAfter);
        assert_ne!(old.version.frontier_ref, tip.version.frontier_ref);
        assert_ne!(old.version.fingerprint, tip.version.fingerprint);

        // The reference stands for exactly that set, and a second answer at
        // the same cut names the same reference.
        let by_ref = inclusion(&mut c, At::FrontierRef(old.version.frontier_ref), &[b]).await;
        assert_eq!(by_ref.version, old.version);
        assert_eq!(by_ref.answers[0].state, InclusionState::CommittedAfter);
        let again = inclusion(&mut c, At::Tip, &[]).await;
        assert_eq!(again.version, tip.version);

        // Each refusal is the client's, and the next call is served.
        let cases: [(Call<'_>, Error<'_>); 4] = [
            (
                inclusion_call(BranchId::MAIN, At::FrontierRef([0xAA; 16]), &[]),
                Error::FrontierRefExpired(Empty {}),
            ),
            (
                inclusion_call(BranchId::MAIN, At::Anchor(ghost), &[]),
                Error::UnknownAnchor(Empty {}),
            ),
            (
                inclusion_call(BranchId::MAIN, At::Frontier([ghost].into()), &[]),
                Error::UnknownBase(Empty {}),
            ),
            // The genesis is admitted but is no head of a document branch.
            (
                inclusion_call(BranchId::MAIN, At::Frontier([genesis].into()), &[]),
                Error::UnknownBase(Empty {}),
            ),
        ];
        for (call, error) in cases {
            refused(&mut c, &call, error).await;
            assert_eq!(inclusion(&mut c, At::Tip, &[]).await.version, tip.version);
        }
    });
}

#[test]
fn a_frontier_registers_without_a_trace_and_pages_its_heads() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let a = create_on(&f, &mut c, 2, "one", &[]).await;
        let b = create_on(&f, &mut c, 3, "two", &[a]).await;

        // The set of the tip registered by upload is the one a read issued.
        let issued = inclusion(&mut c, At::Tip, &[]).await.version;
        assert_eq!(issued.heads, Some(vec![b]));
        let uploaded = register(&mut c, &[b]).await;
        assert_eq!(uploaded, issued);

        // A set apart from every cut is a version of the client's making.
        let one = register(&mut c, &[a]).await;
        assert_eq!(one.count, 1);
        assert_ne!(one.frontier_ref, issued.frontier_ref);
        assert_eq!(one.heads, Some(vec![a]));
        assert_eq!(heads_page(&mut c, one.frontier_ref, 0).await, [a]);
        assert_eq!(heads_page(&mut c, issued.frontier_ref, 0).await, [b]);
        // Order does not matter at the wire; the registry keeps the set sorted.
        let mut pair = [a, b];
        pair.sort();
        let both = register(&mut c, &pair).await;
        assert_eq!(both.count, 2);
        assert_eq!(heads_page(&mut c, both.frontier_ref, 0).await, pair);
        // A read answers with the version it read, not with the reference it
        // was given: `b` follows `a`, so the two heads read as the one.
        let normal = inclusion(&mut c, At::FrontierRef(both.frontier_ref), &[a, b]).await;
        assert_eq!(normal.version, issued);
        refused(
            &mut c,
            &Call::FrontierHeads(FrontierHeads {
                frontier_ref: one.frontier_ref,
                page: 1,
            }),
            invalid("page", ParamRule::NoSuchPage),
        )
        .await;
        refused(
            &mut c,
            &Call::FrontierHeads(FrontierHeads {
                frontier_ref: [0xAA; 16],
                page: 0,
            }),
            Error::FrontierRefExpired(Empty {}),
        )
        .await;

        // The reference is read as the set, and the read checks it as it
        // checks the heads written out.
        let read = inclusion(&mut c, At::FrontierRef(one.frontier_ref), &[a, b]).await;
        assert_eq!(read.version, one);
        assert_eq!(read.answers[0].state, InclusionState::Included);
        assert_eq!(read.answers[1].state, InclusionState::CommittedAfter);
    });
}

/// A table's name and its sorted rows, if the store holds the table.
type Snapshot = Vec<(&'static str, Option<Vec<(Vec<u8>, Vec<u8>)>>)>;

const TABLES: [&str; 25] = [
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "requests",
    "request_chunks",
    "rejected_seen",
    "aliases",
    "heights",
    "history_order",
    "intents",
    "docs",
    "waiting",
    "grants_by_grantee",
    "revocations_by_grant",
    "control_levels",
    "heads",
    "counters",
    "delivery",
    "claim_ops",
    "reach_L_op",
    "reach_R_op",
    "reach_L_node",
    "reach_R_node",
    "reach_L_chain",
];

/// Every row of every table, opened apart from the host: the rows a registration
/// or a read must leave as they were. A table the store does not hold yet is
/// recorded as absent.
fn rows(f: &Fixture) -> Snapshot {
    let store = f.open();
    let all = TABLES
        .iter()
        .map(|name| (*name, store.table_rows(name).ok()))
        .collect();
    store.close().unwrap();
    all
}

#[test]
fn registering_and_reading_through_a_reference_leaves_the_store_as_it_was() {
    run(async {
        let f = Fixture::initialized();
        let (a, b);
        {
            let host = f.start();
            let (mut c, _) = host.client().await;
            a = create_on(&f, &mut c, 2, "one", &[]).await;
            b = create_on(&f, &mut c, 3, "two", &[a]).await;
        }
        // The baseline is a host that is started, greeted and stopped.
        {
            let host = f.start();
            host.client().await;
        }
        let before = rows(&f);
        // The comparison below is not vacuous: most tables exist and hold rows.
        let held = before
            .iter()
            .filter(|(_, r)| r.as_ref().is_some_and(|r| !r.is_empty()));
        assert!(held.count() >= 8);
        {
            let host = f.start();
            let (mut c, _) = host.client().await;
            let one = register(&mut c, &[a]).await;
            let both = register(&mut c, &[a, b]).await;
            heads_page(&mut c, both.frontier_ref, 0).await;
            inclusion(&mut c, At::FrontierRef(one.frontier_ref), &[a, b]).await;
            grants(&mut c, At::FrontierRef(both.frontier_ref), None, None).await;
        }
        let after = rows(&f);
        for ((name, was), (_, now)) in before.iter().zip(&after) {
            assert_eq!(was, now, "table {name}");
        }
        let store = f.open();
        assert_eq!(store.test_read().unwrap().ops().unwrap().len(), 3);
        assert_eq!(store.table_rows("requests").unwrap().len(), 3);
        store.close().unwrap();
    });
}

#[test]
fn a_reference_is_gone_when_the_host_restarts() {
    run(async {
        let f = Fixture::initialized();
        let fref;
        {
            let host = f.start();
            let (mut c, _) = host.client().await;
            let a = create_on(&f, &mut c, 2, "one", &[]).await;
            fref = register(&mut c, &[a]).await.frontier_ref;
            assert_eq!(heads_page(&mut c, fref, 0).await, [a]);
        }
        let host = f.start();
        let (mut c, _) = host.client().await;
        refused(
            &mut c,
            &inclusion_call(BranchId::MAIN, At::FrontierRef(fref), &[]),
            Error::FrontierRefExpired(Empty {}),
        )
        .await;
        refused(
            &mut c,
            &Call::FrontierHeads(FrontierHeads {
                frontier_ref: fref,
                page: 0,
            }),
            Error::FrontierRefExpired(Empty {}),
        )
        .await;
    });
}

#[test]
fn an_upload_that_is_not_a_frontier_is_refused_by_its_own_content() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let a = OpId([1; 32]);
        let b = OpId([2; 32]);
        let bytes = |count: u32, ids: &[OpId]| {
            let mut bytes = count.to_be_bytes().to_vec();
            for id in ids {
                bytes.extend_from_slice(&id.0);
            }
            bytes
        };
        let digest = |bytes: &[u8]| -> Digest { Sha256::digest(bytes).into() };
        // Each body is sent whole in one part; `claimed` is the digest said
        // at begin, which finish checks against the bytes.
        let cases = [
            // The count in the body is not the count the length gives.
            (bytes(2, &[a]), None, invalid("heads", ParamRule::Mismatch)),
            // Equal heads and heads in the wrong order are not a set.
            (bytes(2, &[a, a]), None, invalid("heads", ParamRule::Order)),
            (bytes(2, &[b, a]), None, invalid("heads", ParamRule::Order)),
            // The digest said is not the digest of the bytes: the host says
            // what the bytes hash to.
            (
                bytes(1, &[a]),
                Some([9; 32]),
                Error::DigestMismatch(ComputedDigest {
                    computed: digest(&bytes(1, &[a])),
                }),
            ),
        ];
        for (n, (body, claimed, error)) in cases.into_iter().enumerate() {
            let claimed = claimed.unwrap_or_else(|| digest(&body));
            let id = format!("f{n}");
            raw.call(
                &id,
                &Call::FrontierBegin(FrontierBegin {
                    digest: claimed,
                    total_bytes: body.len() as u64,
                    part_count: 1,
                }),
            )
            .await;
            let text = raw.text().await;
            let Reply::FrontierBegin(upload) = result(&text, &id, Method::FrontierBegin) else {
                panic!("{text}")
            };
            let data = common::upload::base64(&body);
            raw.call(
                &id,
                &Call::FrontierPart(FrontierPart {
                    upload_id: upload.upload_id,
                    index: 0,
                    data: PartData::new(&data),
                }),
            )
            .await;
            raw.text().await;
            raw.call(
                &id,
                &Call::FrontierFinish(FrontierFinish {
                    upload_id: upload.upload_id,
                }),
            )
            .await;
            raw.error(Some(&id), error).await;
        }
        // Every refusal leaves the host able to register a set.
        let (mut c, _) = host.client().await;
        assert_eq!(register(&mut c, &[a]).await.count, 1);
    });
}

fn grants_call(at: At, grantee: Option<SignerKey>, page: Option<Token>) -> Call<'static> {
    Call::IdentityGrants(IdentityGrants { at, grantee, page })
}

struct Rows {
    version: Version,
    governance: Version,
    rows: Vec<(OpId, bool)>,
    next: Option<Token>,
}

async fn grants(peer: &mut Peer, at: At, grantee: Option<SignerKey>, page: Option<Token>) -> Rows {
    match peer.call(&grants_call(at, grantee, page)).await.unwrap() {
        Response::Result(Reply::IdentityGrants(r)) => Rows {
            version: r.version,
            governance: r.governance,
            rows: r.rows.iter().map(|row| (row.op_id, row.more)).collect(),
            next: r.next,
        },
        other => panic!("expected grants, got {other:?}"),
    }
}

#[test]
fn identity_grants_lists_the_root_grant_and_reads_it_back_as_authored() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let genesis = f.genesis();

        let page = grants(&mut c, At::Tip, None, None).await;
        assert_eq!(page.rows, [(genesis, false)]);
        assert_eq!(page.next, None);
        assert_eq!(page.version.heads, Some(vec![genesis]));
        // One cut, one reference: the governance version is the version.
        assert_eq!(page.governance, page.version);

        let call = grants_call(At::Tip, None, None);
        let Response::Result(Reply::IdentityGrants(r)) = c.call(&call).await.unwrap() else {
            panic!("grants")
        };
        let GrantPayload::Grant(grant) = &r.rows[0].payload else {
            panic!("the root grant")
        };
        assert_eq!(grant.grantee, f.key());
        assert_eq!(grant.authors.len(), 1);
        assert_eq!(grant.authors[0].actor, AUTHOR);
        assert_eq!(grant.authors[0].label.as_ref(), "Alice");
        assert!(grant.main);
        assert_eq!(grant.label.as_ref(), "device");

        // A grantee that holds nothing has no rows, and the root's own grant
        // is found by its grantee.
        let nobody = SignerKey([0x77; 32]);
        let none = grants(&mut c, At::Tip, Some(nobody), None).await;
        assert!(none.rows.is_empty());
        let mine = grants(&mut c, At::Tip, Some(f.key()), None).await;
        assert_eq!(mine.rows, [(genesis, false)]);
    });
}

#[test]
fn identity_grants_pages_resume_inside_a_row_and_every_token_is_checked() {
    run(async {
        let f = Fixture::initialized();
        // One unit a page: a row is cut at every element and scalar.
        let host = f.start_with(|config, _| config.reads.units.grants = 1);
        let (mut c, _) = host.client().await;
        let genesis = f.genesis();
        let second = committed(c.call(&Call::EntrySubmit(entry(&f, 3))).await.unwrap());

        let mut pages = Pages::new(MOST_PAGES);
        let first = grants(&mut c, At::Tip, None, None).await;
        let at = At::FrontierRef(first.version.frontier_ref);
        let mut tokens = Vec::new();
        let (mut rows, mut next) = (first.rows, first.next);
        pages.follow(next.as_ref());
        while let Some(token) = next.take() {
            tokens.push(token.clone());
            let page = grants(&mut c, at.clone(), None, Some(token)).await;
            assert_eq!(
                page.version, first.version,
                "a continuation keeps its version"
            );
            rows.extend(page.rows);
            next = page.next;
            pages.follow(next.as_ref());
        }
        // The first grant is one unit; the second has a parent and an author.
        assert_eq!(
            rows,
            [(genesis, false), (second, true), (second, false)],
            "every row, in listing order, with its tail marked"
        );
        assert_eq!(tokens.len(), 2);
        let token = tokens[0].clone();
        let version = first.version.clone();
        let by_set = At::Frontier([second].into());
        // A grant beside the second: the repository now has two heads, and the
        // token's position is a place in both listings.
        let third = committed(c.call(&Call::EntrySubmit(entry(&f, 4))).await.unwrap());

        // The order of refusals: the shape of `at`, then the token itself,
        // then the heads.
        let cases: [(Call<'_>, Error<'_>); 9] = [
            // A continuation is bound to its heads: Tip and an anchor are not.
            (
                grants_call(At::Tip, None, Some(token.clone())),
                invalid("at", ParamRule::Value),
            ),
            (
                grants_call(At::Anchor(genesis), None, Some(token.clone())),
                invalid("at", ParamRule::Value),
            ),
            // A reference that is gone.
            (
                grants_call(At::FrontierRef([0xAA; 16]), None, Some(token.clone())),
                Error::FrontierRefExpired(Empty {}),
            ),
            // The token is for another query: a grantee changes the query.
            (
                grants_call(at.clone(), Some(f.key()), Some(token.clone())),
                invalid("page", ParamRule::Token),
            ),
            // Not a token at all, and a token one byte short.
            (
                grants_call(at.clone(), None, Some(Bytes(vec![1, 2, 3]))),
                invalid("page", ParamRule::Token),
            ),
            (
                grants_call(
                    at.clone(),
                    None,
                    Some(Bytes(token.0[..token.0.len() - 1].to_vec())),
                ),
                invalid("page", ParamRule::Token),
            ),
            // Heads that are not the token's version, whether the position
            // is a place in their listing (a larger set) or not (a smaller).
            (
                grants_call(At::Frontier([genesis].into()), None, Some(token.clone())),
                invalid("page", ParamRule::Token),
            ),
            (
                grants_call(
                    At::Frontier([second, third].into()),
                    None,
                    Some(token.clone()),
                ),
                invalid("page", ParamRule::Token),
            ),
            // Heads that the repository does not hold, and no token.
            (
                grants_call(At::Frontier([OpId([0xEE; 32])].into()), None, None),
                Error::UnknownBase(Empty {}),
            ),
        ];
        for (call, error) in cases {
            refused(&mut c, &call, error).await;
        }
        // The same token is served at the same heads written out, and with a
        // reference to them.
        let again = grants(&mut c, by_set, None, Some(token.clone())).await;
        assert_eq!(again.version.fingerprint, version.fingerprint);
        let again = grants(&mut c, at, None, Some(token)).await;
        assert_eq!(again.version, version);
    });
}

/// A grant of `authors` authors with the longest labels, so that its row is wide.
fn wide_grant(f: &Fixture, n: u8, authors: u8) -> EntrySubmit {
    let mut op = grant_op(f.repo, f.key(), n, [f.genesis()].into());
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!("a grant")
    };
    grant.authors = (0..authors)
        .map(|i| AuthorEntry {
            actor: ActorId([i + 10; 32]),
            kind: ActorKind::Person,
            label: "x".repeat(128),
        })
        .collect();
    f.entry(n, &signed(&op))
}

#[test]
fn a_page_too_large_for_a_message_is_asked_again_with_fewer_units() {
    run(async {
        let f = Fixture::initialized();
        // A page that asks for everything: only the message can cut it.
        let host = f.start_with(|config, _| {
            config.reads.units.grants = 1 << 20;
            // The least a host accepts: the rows are more than this.
            config.limits.wire.message_bytes = 256 << 10;
        });
        let (mut c, hello) = host.client().await;
        let mut want = vec![f.genesis()];
        for n in 3..83 {
            let call = Call::EntrySubmit(wide_grant(&f, n, 20));
            want.push(committed(c.call(&call).await.unwrap()));
        }
        want.sort();

        let first = grants(&mut c, At::Tip, None, None).await;
        let at = At::FrontierRef(first.version.frontier_ref);
        let mut pages = Pages::new(MOST_PAGES);
        let mut count = 1;
        let (mut got, mut next) = (first.rows, first.next);
        assert!(next.is_some(), "the repository is more than a message");
        pages.follow(next.as_ref());
        while let Some(token) = next.take() {
            let page = grants(&mut c, at.clone(), None, Some(token)).await;
            got.extend(page.rows);
            next = page.next;
            pages.follow(next.as_ref());
            count += 1;
        }
        assert!(count > 1 && count < want.len(), "{count} pages");
        // Each grant is whole in one fragment or ends in exactly one.
        let ends: Vec<OpId> = got
            .iter()
            .filter(|(_, more)| !more)
            .map(|(id, _)| *id)
            .collect();
        let mut ends = ends;
        ends.sort();
        assert_eq!(ends, want);
        let _ = hello;
    });
}

#[test]
fn an_answer_with_two_versions_keeps_both_references_alive_or_is_refused() {
    run(async {
        let f = Fixture::initialized();
        let genesis = f.genesis();
        let (a, b);
        {
            let host = f.start();
            let (mut c, _) = host.client().await;
            a = create_on(&f, &mut c, 2, "one", &[]).await;
            b = create_on(&f, &mut c, 3, "two", &[a]).await;
        }
        // The grants a cut can see are not the cut: two sets, two references.
        {
            let host = f.start();
            let (mut c, _) = host.client().await;
            let page = grants(&mut c, At::Frontier([b].into()), None, None).await;
            assert_eq!(page.version.heads, Some(vec![b]));
            assert_eq!(page.governance.heads, Some(vec![genesis]));
            assert_ne!(page.version.frontier_ref, page.governance.frontier_ref);
            assert_eq!(heads_page(&mut c, page.version.frontier_ref, 0).await, [b]);
            assert_eq!(
                heads_page(&mut c, page.governance.frontier_ref, 0).await,
                [genesis]
            );
        }
        // One slot holds only one: the answer cannot name both, so it is
        // refused, and the host serves the next call.
        let host = f.start_with(|config, _| config.reads.versions.entries = 1);
        let (mut c, _) = host.client().await;
        refused(
            &mut c,
            &grants_call(At::Frontier([b].into()), None, None),
            Error::ResourceExhaustedVersions(Empty {}),
        )
        .await;
        assert_eq!(grants(&mut c, At::Tip, None, None).await.rows.len(), 1);
    });
}
/// A token that passes its checksum with a position nobody could have been
/// given: the checksum has no key, so any bytes can be sealed. `real` supplies
/// the query; `version` is the fingerprint of the heads the token names.
fn forged(real: &Token, version: Digest, position: &[u8]) -> Token {
    let mut body = real.0[..2 + 32].to_vec();
    body.extend_from_slice(&version);
    body.push(1);
    body.extend_from_slice(position);
    let mut sealed = Sha256::new();
    sealed.update(b"deve-notebook.token\0");
    sealed.update(&body);
    body.extend_from_slice(&sealed.finalize()[..16]);
    Bytes(body)
}

#[test]
fn a_position_that_does_not_parse_is_judged_after_the_heads_it_names() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| config.reads.units.grants = 1);
        let (mut c, _) = host.client().await;
        let genesis = f.genesis();
        committed(c.call(&Call::EntrySubmit(entry(&f, 3))).await.unwrap());
        let first = grants(&mut c, At::Tip, None, None).await;
        let real = first.next.expect("one unit a page");
        // A history position: height, op, field, offset. Field 9 is no field.
        let mut position = vec![0; 8];
        position.extend_from_slice(&genesis.0);
        position.push(9);
        position.extend_from_slice(&[0; 4]);
        let ours = deve_app::host::fingerprint(&first.version.heads.clone().unwrap());
        let ghost = OpId([0xEE; 32]);
        let theirs = deve_app::host::fingerprint(&[ghost]);

        // The heads are the repository's: the token is the fault.
        refused(
            &mut c,
            &grants_call(
                At::FrontierRef(first.version.frontier_ref),
                None,
                Some(forged(&real, ours, &position)),
            ),
            invalid("page", ParamRule::Token),
        )
        .await;
        // The heads are not: that is the answer, as for any token of theirs.
        refused(
            &mut c,
            &grants_call(
                At::Frontier([ghost].into()),
                None,
                Some(forged(&real, theirs, &position)),
            ),
            Error::PageCursorInvalidFrontierUnknown(Empty {}),
        )
        .await;
        // And a refusal leaves the host serving.
        assert_eq!(grants(&mut c, At::Tip, None, None).await.rows.len(), 1);
    });
}
