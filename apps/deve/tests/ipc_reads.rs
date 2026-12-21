//! Reads through the deployed host: versions, references and pages.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    host::{
        command, entry,
        grant::{AUTHOR, grant_op, signed},
        result, run, run_within,
    },
    pages::{MOST_PAGES, Pages},
    reads::{Peer, committed, forged, invalid, make, node, refused, splice},
};
use deve_app::device::{DeviceKey, Domain, KeyStore};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Frontier, IntentId, NodeId, NodeKind, NodeRef, OpId,
    Payload, SignerKey, TreeMove,
    request::{Command, CommandBase},
    wire::*,
};
use deve_protocol::{client::Response, parts::UploadPlan};
use sha2::{Digest as _, Sha256};
use std::time::Duration;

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

#[test]
fn a_frontier_whose_length_is_no_count_of_heads_is_refused_at_begin() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut raw, _) = host.connected().await;
        let begin = |total_bytes, part_count| {
            Call::FrontierBegin(FrontierBegin {
                digest: [9; 32],
                total_bytes,
                part_count,
            })
        };
        // Not `4 + 32 × k`.
        for (n, total) in [0, 3, 5, 35, 37, 101].into_iter().enumerate() {
            let id = format!("b{n}");
            raw.call(&id, &begin(total, 1)).await;
            raw.error(Some(&id), invalid("total_bytes", ParamRule::Value))
                .await;
        }
        // One head more than a registration holds: 524,288.
        raw.call("w", &begin(4 + 32 * 524_288, 65)).await;
        let limit = HeadLimit { limit: 524_287 };
        raw.error(Some("w"), Error::FrontierTooWide(limit)).await;
        let (mut c, _) = host.client().await;
        assert_eq!(register(&mut c, &[OpId([1; 32])]).await.count, 1);
    });
}

fn gone(fref: FrontierRef) -> Call<'static> {
    Call::FrontierHeads(FrontierHeads {
        frontier_ref: fref,
        page: 0,
    })
}

#[test]
fn the_least_recently_used_versions_are_evicted_the_empty_one_included() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| config.reads.versions.entries = 3);
        let (mut c, _) = host.client().await;
        let set = |n: u8| [OpId([n; 32])];
        // Three slots: the empty set takes one like any other.
        let empty = register(&mut c, &[]).await;
        assert_eq!(empty.count, 0);
        let one = register(&mut c, &set(1)).await;
        let two = register(&mut c, &set(2)).await;
        // The fourth takes the oldest's slot.
        let three = register(&mut c, &set(3)).await;
        let expired = || Error::FrontierRefExpired(Empty {});
        refused(&mut c, &gone(empty.frontier_ref), expired()).await;
        // A use makes a ref recent: the next one evicts another.
        assert_eq!(heads_page(&mut c, one.frontier_ref, 0).await, set(1));
        let again = register(&mut c, &[]).await;
        assert_ne!(again.frontier_ref, empty.frontier_ref, "a new ref");
        refused(&mut c, &gone(two.frontier_ref), expired()).await;
        for (held, heads) in [(&one, set(1)), (&three, set(3))] {
            assert_eq!(heads_page(&mut c, held.frontier_ref, 0).await, heads);
        }
        // The same set again is the same ref, and evicts nothing.
        let same = register(&mut c, &set(1)).await;
        assert_eq!(same.frontier_ref, one.frontier_ref);
        assert_eq!(heads_page(&mut c, three.frontier_ref, 0).await, set(3));
    });
}

#[test]
fn the_heads_the_host_holds_stay_within_its_budget() {
    run(async {
        let f = Fixture::initialized();
        // Four slots, and the bytes of three heads beside them. The default
        // budget is its slots' charge and 32 MiB of heads.
        let host = f.start_with(|config, _| {
            let v = &mut config.reads.versions;
            let slot = (v.bytes - (32 << 20)) / v.entries;
            v.entries = 4;
            v.bytes = 4 * slot + 3 * 32;
        });
        let (mut c, _) = host.client().await;
        let id = |n: u8| OpId([n; 32]);
        let two = register(&mut c, &[id(1), id(2)]).await;
        let one = register(&mut c, &[id(3)]).await;
        // A slot is free but the bytes are full: the oldest set goes.
        let new = register(&mut c, &[id(4)]).await;
        refused(
            &mut c,
            &gone(two.frontier_ref),
            Error::FrontierRefExpired(Empty {}),
        )
        .await;
        assert_eq!(heads_page(&mut c, one.frontier_ref, 0).await, [id(3)]);
        assert_eq!(heads_page(&mut c, new.frontier_ref, 0).await, [id(4)]);
        // A set larger than the budget is held for nobody, and costs none
        // of the live ones.
        let wide: Frontier = [id(5), id(6), id(7), id(8)].into();
        let plan = UploadPlan::frontier(&wide).unwrap();
        let Response::Error(error) = c.upload(&plan).await.unwrap() else {
            panic!("four heads do not fit")
        };
        assert_eq!(error, Error::ResourceExhaustedVersions(Empty {}));
        assert_eq!(heads_page(&mut c, one.frontier_ref, 0).await, [id(3)]);
        assert_eq!(heads_page(&mut c, new.frontier_ref, 0).await, [id(4)]);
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
fn tree_list_call(at: At, parent: NodeId, page: Option<Token>) -> Call<'static> {
    Call::TreeList(TreeList {
        branch: BranchId::MAIN,
        at,
        parent,
        page,
    })
}

/// A listing as a test compares it: `(id, parent, name, kind)` per node.
struct Listing {
    version: Version,
    nodes: Vec<(NodeId, NodeId, String, NodeKind)>,
    next: Option<Token>,
}

async fn tree_list(peer: &mut Peer, at: At, parent: NodeId, page: Option<Token>) -> Listing {
    match peer.call(&tree_list_call(at, parent, page)).await.unwrap() {
        Response::Result(Reply::TreeList(r)) => Listing {
            version: r.version,
            nodes: r
                .nodes
                .iter()
                .map(|n| (n.id, n.parent, n.name.to_string(), n.kind))
                .collect(),
            next: r.next,
        },
        other => panic!("expected a listing, got {other:?}"),
    }
}

fn resolve_call(root: TreeRoot, components: &[&str], at: At, page: Option<Token>) -> Call<'static> {
    Call::TreeResolve(TreeResolve {
        branch: BranchId::MAIN,
        at,
        root,
        components: components.iter().copied().collect(),
        page,
    })
}

#[test]
fn a_directory_and_a_document_made_in_it_are_listed_by_another_connection() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let dir = make(&f, &mut c, 2, NodeKind::Dir, NodeId::ROOT, "d", &[]).await;
        let doc = make(&f, &mut c, 3, NodeKind::Doc, node(dir), "n", &[dir]).await;

        let (mut other, _) = host.client().await;
        let top = tree_list(&mut other, At::Tip, NodeId::ROOT, None).await;
        assert_eq!(
            top.nodes,
            [(node(dir), NodeId::ROOT, "d".to_string(), NodeKind::Dir)]
        );
        assert_eq!(top.version.heads, Some(vec![doc]));
        assert!(top.next.is_none());
        let inner = tree_list(&mut other, At::Tip, node(dir), None).await;
        assert_eq!(
            inner.nodes,
            [(node(doc), node(dir), "n".to_string(), NodeKind::Doc)]
        );
        assert_eq!(inner.version, top.version);

        // A node that is not there has no children: an empty listing, at the
        // version it was asked at, and so has a document.
        for parent in [NodeId([0x77; 32]), node(doc), NodeId::TRASH] {
            let none = tree_list(&mut other, At::Tip, parent, None).await;
            assert!(none.nodes.is_empty() && none.next.is_none());
            assert_eq!(none.version, top.version);
        }

        // The path of the document, and the root itself.
        let resolved = |r: Response<'_>| match r {
            Response::Result(Reply::TreeResolve(r)) => (r.id, r.kind, r.version),
            other => panic!("expected a node, got {other:?}"),
        };
        let found = resolved(
            other
                .call(&resolve_call(TreeRoot::Root, &["d", "n"], At::Tip, None))
                .await
                .unwrap(),
        );
        assert_eq!((found.0, found.1), (node(doc), NodeKind::Doc));
        assert_eq!(found.2, top.version);
        let root = resolved(
            other
                .call(&resolve_call(TreeRoot::Root, &[], At::Tip, None))
                .await
                .unwrap(),
        );
        assert_eq!((root.0, root.1), (NodeId::ROOT, NodeKind::Dir));
    });
}
fn path_failure(version: &Version, parent: NodeId, component: u32) -> PathFailure {
    PathFailure {
        version: version.clone(),
        parent,
        component,
    }
}

#[test]
fn a_path_is_judged_before_anything_else_and_its_failures_name_the_cut() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let dir = make(&f, &mut c, 2, NodeKind::Dir, NodeId::ROOT, "d", &[]).await;
        let inner = make(&f, &mut c, 3, NodeKind::Doc, node(dir), "n", &[dir]).await;
        let file = make(&f, &mut c, 4, NodeKind::Doc, NodeId::ROOT, "f", &[inner]).await;

        // An illegal component is the first answer, whatever else is wrong
        // with the call: a version that is gone, a token that is damaged.
        let long = "x".repeat(256);
        let illegal: [(&[&str], u32); 7] = [
            (&["d", "", "n"], 1),
            (&[".", "x"], 0),
            (&["d", "..", ""], 1),
            (&["a/b"], 0),
            (&["ok", "a\0b"], 1),
            (&["ok", "ok", &long], 2),
            (&["", "."], 0),
        ];
        for trash in [false, true] {
            for (components, index) in illegal {
                for (at, page) in [
                    (At::Tip, None),
                    (At::FrontierRef([0xAA; 16]), None),
                    (At::Tip, Some(Bytes(vec![1, 2, 3]))),
                ] {
                    refused(
                        &mut c,
                        &resolve_call(
                            if trash {
                                TreeRoot::Trash
                            } else {
                                TreeRoot::Root
                            },
                            components,
                            at,
                            page,
                        ),
                        Error::InvalidPath(PathPosition { component: index }),
                    )
                    .await;
                }
            }
        }

        // The cut the failures are judged on: what an independent listing says.
        let top = tree_list(&mut c, At::Tip, NodeId::ROOT, None).await;
        let names: Vec<_> = top.nodes.iter().map(|n| (n.2.as_str(), n.3)).collect();
        assert_eq!(names, [("d", NodeKind::Dir), ("f", NodeKind::Doc)]);
        let inside = tree_list(&mut c, At::Tip, node(dir), None).await;
        assert_eq!(inside.version, top.version);
        assert_eq!(inside.nodes.len(), 1);

        let cases: [(TreeRoot, &[&str], Error<'_>); 6] = [
            // A missing name: the directory that was searched, and the index.
            (
                TreeRoot::Root,
                &["nope"],
                Error::PathNotFound(Box::new(path_failure(&top.version, NodeId::ROOT, 0))),
            ),
            (
                TreeRoot::Root,
                &["d", "missing", "deeper"],
                Error::PathNotFound(Box::new(path_failure(&top.version, node(dir), 1))),
            ),
            // A path through a document: the document, and the index that
            // cannot be entered.
            (
                TreeRoot::Root,
                &["f", "x"],
                Error::PathNotADirectory(Box::new(path_failure(&top.version, node(file), 1))),
            ),
            (
                TreeRoot::Root,
                &["d", "n", "x", "y"],
                Error::PathNotADirectory(Box::new(path_failure(&top.version, node(inner), 2))),
            ),
            // Nothing is in the trash, and the name is searched there.
            (
                TreeRoot::Trash,
                &["d"],
                Error::PathNotFound(Box::new(path_failure(&top.version, NodeId::TRASH, 0))),
            ),
            // The cut is the one the call was made at: a set of heads.
            (
                TreeRoot::Root,
                &["nope"],
                Error::PathNotFound(Box::new(path_failure(&top.version, NodeId::ROOT, 0))),
            ),
        ];
        for (n, (root, components, error)) in cases.into_iter().enumerate() {
            let at = if n == 5 {
                At::FrontierRef(top.version.frontier_ref)
            } else {
                At::Tip
            };
            refused(&mut c, &resolve_call(root, components, at, None), error).await;
        }
        // The listings agree with what the failures named: the directory it
        // searched holds no such name, and the document holds nothing.
        let found = tree_list(&mut c, At::Tip, node(dir), None).await;
        assert!(found.nodes.iter().all(|n| n.2 != "missing"));
        assert!(
            tree_list(&mut c, At::Tip, node(file), None)
                .await
                .nodes
                .is_empty()
        );
        assert!(
            tree_list(&mut c, At::Tip, NodeId::TRASH, None)
                .await
                .nodes
                .is_empty()
        );
        // And the host serves a path that is there.
        match c
            .call(&resolve_call(TreeRoot::Root, &["d", "n"], At::Tip, None))
            .await
            .unwrap()
        {
            Response::Result(Reply::TreeResolve(r)) => assert_eq!(r.id, node(inner)),
            other => panic!("expected a node, got {other:?}"),
        }
    });
}
/// `count` more nodes of the name and kind of the node `template` made, each
/// concurrent with it: the same parents and grant, signed by the host's own
/// key. A command refuses a second node of a name, and an entry does not.
/// Request and intent numbers start at `first`.
fn namesakes(f: &Fixture, template: OpId, kinds: &[NodeKind], first: u8) -> Vec<EntrySubmit> {
    let store = f.open();
    let read = store.test_read().unwrap();
    let op = read.op(&template).unwrap().unwrap();
    drop(read);
    store.close().unwrap();
    let Payload::Move(base) = op.payload.clone() else {
        panic!("the template is a creation");
    };
    let key = DeviceKey::open(&f.device).unwrap();
    kinds
        .iter()
        .zip(first..)
        .map(|(kind, n)| {
            let op = deve_model::Op {
                intent: IntentId([n; 16]),
                payload: Payload::Move(TreeMove {
                    child: NodeRef::New(*kind),
                    ..base.clone()
                }),
                ..op.clone()
            };
            let body = deve_ledger::encode(&op);
            let signature = key.sign(Domain::OpSig, &body).unwrap();
            f.entry(n, &deve_ledger::encode_frame(&body, &signature))
        })
        .collect()
}

/// An `AmbiguousPath` answer, owned.
struct Ambiguity {
    branch: BranchId,
    version: Version,
    parent: NodeId,
    component: u32,
    name: String,
    candidates: Vec<(NodeId, NodeKind)>,
    next: Option<Token>,
}

fn ambiguity(r: Response<'_>) -> Ambiguity {
    match r {
        Response::Error(Error::AmbiguousPath(d)) => Ambiguity {
            branch: d.branch,
            version: d.version,
            parent: d.parent,
            component: d.component,
            name: d.name.to_string(),
            candidates: d.candidates.iter().map(|c| (c.id, c.kind)).collect(),
            next: d.next,
        },
        other => panic!("expected an ambiguity, got {other:?}"),
    }
}

#[test]
fn two_nodes_of_one_name_make_an_ambiguous_path_that_pages_by_its_candidates() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let first = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "same", &[]).await;
        drop(c);
        drop(host);
        let kinds = [NodeKind::Dir, NodeKind::Doc, NodeKind::Doc, NodeKind::Dir];
        let entries = namesakes(&f, first, &kinds, 20);
        // Two candidates a page.
        let host = f.start_with(|config, _| config.reads.units.nodes = 2);
        let (mut c, _) = host.client().await;
        let mut expected = vec![(node(first), NodeKind::Doc)];
        for (entry, kind) in entries.into_iter().zip(kinds) {
            let op = committed(c.call(&Call::EntrySubmit(entry)).await.unwrap());
            expected.push((node(op), kind));
        }
        expected.sort_by_key(|(id, _)| *id);

        let components = ["same", "x"];
        let top = ambiguity(
            c.call(&resolve_call(TreeRoot::Root, &components, At::Tip, None))
                .await
                .unwrap(),
        );
        assert_eq!(
            (top.branch, top.parent, top.component, top.name.as_str()),
            (BranchId::MAIN, NodeId::ROOT, 0, "same")
        );
        let version = top.version.clone();
        let at = At::FrontierRef(version.frontier_ref);
        // The ambiguity's own reference names the set its fingerprint is of.
        let named = Call::FrontierHeads(FrontierHeads {
            frontier_ref: version.frontier_ref,
            page: 0,
        });
        match c.call(&named).await.unwrap() {
            Response::Result(Reply::FrontierHeads(r)) => {
                assert_eq!(r.heads.len() as u32, version.count);
                assert_eq!(deve_app::host::fingerprint(&r.heads), version.fingerprint);
            }
            other => panic!("expected heads, got {other:?}"),
        }
        let mut seen: Vec<(NodeId, NodeKind)> = Vec::new();
        let mut tokens = Vec::new();
        let mut pages = Pages::new(MOST_PAGES);
        let mut page = top;
        loop {
            assert!(page.candidates.len() <= 2);
            seen.extend(page.candidates.iter().copied());
            pages.follow(page.next.as_ref());
            let Some(token) = page.next.take() else { break };
            tokens.push(token.clone());
            page = ambiguity(
                c.call(&resolve_call(
                    TreeRoot::Root,
                    &components,
                    at.clone(),
                    Some(token),
                ))
                .await
                .unwrap(),
            );
            assert_eq!(page.version, version, "a continuation keeps its version");
            assert_eq!((page.parent, page.component), (NodeId::ROOT, 0));
        }
        assert_eq!(seen, expected, "every candidate once, in order");
        assert_eq!(tokens.len(), 2);

        // A token is for its own path and its own heads, and for a place
        // that is one of the candidates.
        let token = tokens[0].clone();
        let other = ["same", "y"];
        let ours = deve_app::host::fingerprint(&version.heads.clone().unwrap());
        let (last, _) = expected[4];
        let mut elsewhere = 1u32.to_be_bytes().to_vec();
        elsewhere.extend_from_slice(&last.0);
        let mut ghost = 0u32.to_be_bytes().to_vec();
        ghost.extend_from_slice(&[0x55; 32]);
        let cases: [(Call<'_>, Error<'_>); 6] = [
            (
                resolve_call(TreeRoot::Root, &components, At::Tip, Some(token.clone())),
                invalid("at", ParamRule::Value),
            ),
            (
                resolve_call(TreeRoot::Root, &other, at.clone(), Some(token.clone())),
                invalid("page", ParamRule::Token),
            ),
            (
                resolve_call(
                    TreeRoot::Trash,
                    &components,
                    at.clone(),
                    Some(token.clone()),
                ),
                invalid("page", ParamRule::Token),
            ),
            // The query holds the branch, too.
            (
                Call::TreeResolve(TreeResolve {
                    branch: BranchId([0x42; 16]),
                    at: at.clone(),
                    root: TreeRoot::Root,
                    components: components.iter().copied().collect(),
                    page: Some(token.clone()),
                }),
                invalid("page", ParamRule::Token),
            ),
            // A place in the wrong component, and a node that is no candidate.
            (
                resolve_call(
                    TreeRoot::Root,
                    &components,
                    at.clone(),
                    Some(forged(&token, ours, &elsewhere)),
                ),
                invalid("page", ParamRule::Token),
            ),
            (
                resolve_call(
                    TreeRoot::Root,
                    &components,
                    at.clone(),
                    Some(forged(&token, ours, &ghost)),
                ),
                invalid("page", ParamRule::Token),
            ),
        ];
        for (call, error) in cases {
            refused(&mut c, &call, error).await;
        }
        // The token serves again at the same heads written out.
        let again = ambiguity(
            c.call(&resolve_call(
                TreeRoot::Root,
                &components,
                At::Frontier(version.heads.clone().unwrap().into_iter().collect()),
                Some(token),
            ))
            .await
            .unwrap(),
        );
        assert_eq!(again.version.fingerprint, version.fingerprint);
    });
}
/// A name that outlives the test and fills its bound.
fn long_name(n: usize) -> &'static str {
    let mut name = format!("{n:06}");
    name.extend(std::iter::repeat_n('n', 255 - name.len()));
    Box::leak(name.into_boxed_str())
}

#[test]
fn tree_list_pages_resume_in_order_and_every_token_is_checked() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| config.reads.units.nodes = 1);
        let (mut c, _) = host.client().await;
        let mut ops: Vec<OpId> = Vec::new();
        for (n, name) in ["e", "b", "d", "a", "c"].into_iter().enumerate() {
            let op = make(
                &f,
                &mut c,
                2 + n as u16,
                NodeKind::Doc,
                NodeId::ROOT,
                name,
                &ops.last().copied().into_iter().collect::<Vec<_>>(),
            )
            .await;
            ops.push(op);
        }
        let id_of = |name: &str| {
            node(
                ops[["e", "b", "d", "a", "c"]
                    .iter()
                    .position(|x| *x == name)
                    .unwrap()],
            )
        };

        // One node a page, in the order of names.
        let first = tree_list(&mut c, At::Tip, NodeId::ROOT, None).await;
        let at = At::FrontierRef(first.version.frontier_ref);
        let mut pages = Pages::new(MOST_PAGES);
        let mut names = Vec::new();
        let mut tokens = Vec::new();
        let mut page = first;
        let version = page.version.clone();
        loop {
            assert_eq!(page.nodes.len(), 1);
            names.extend(page.nodes.iter().map(|n| (n.2.clone(), n.0)));
            pages.follow(page.next.as_ref());
            let Some(token) = page.next.take() else { break };
            tokens.push(token.clone());
            page = tree_list(&mut c, at.clone(), NodeId::ROOT, Some(token)).await;
            assert_eq!(page.version, version, "a continuation keeps its version");
        }
        let want: Vec<_> = ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(|n| (n.to_string(), id_of(n)))
            .collect();
        assert_eq!(names, want);
        assert_eq!(tokens.len(), 4);

        // A token at "b": the place of the next node, with its own query.
        let token = tokens[0].clone();
        let ours = deve_app::host::fingerprint(&version.heads.clone().unwrap());
        let place = |name: &str, id: NodeId| {
            let mut p = vec![name.len() as u8];
            p.extend_from_slice(name.as_bytes());
            p.extend_from_slice(&id.0);
            p
        };
        let ghost = OpId([0xEE; 32]);
        let theirs = deve_app::host::fingerprint(&[ghost]);
        let list = |at: At, parent: NodeId, page: Token| tree_list_call(at, parent, Some(page));
        let cases: [(Call<'_>, Error<'_>); 10] = [
            // Bound to its heads: Tip and an anchor are not.
            (
                list(At::Tip, NodeId::ROOT, token.clone()),
                invalid("at", ParamRule::Value),
            ),
            (
                list(At::Anchor(ops[0]), NodeId::ROOT, token.clone()),
                invalid("at", ParamRule::Value),
            ),
            (
                list(At::FrontierRef([0xAA; 16]), NodeId::ROOT, token.clone()),
                Error::FrontierRefExpired(Empty {}),
            ),
            // Another directory, another branch, another method.
            (
                list(at.clone(), id_of("a"), token.clone()),
                invalid("page", ParamRule::Token),
            ),
            (
                Call::TreeList(TreeList {
                    branch: BranchId([0x42; 16]),
                    at: at.clone(),
                    parent: NodeId::ROOT,
                    page: Some(token.clone()),
                }),
                invalid("page", ParamRule::Token),
            ),
            (
                resolve_call(TreeRoot::Root, &[], at.clone(), Some(token.clone())),
                invalid("page", ParamRule::Token),
            ),
            // A place that is no child of the directory, or has another name.
            (
                list(
                    at.clone(),
                    NodeId::ROOT,
                    forged(&token, ours, &place("b", NodeId([0x55; 32]))),
                ),
                invalid("page", ParamRule::Token),
            ),
            (
                list(
                    at.clone(),
                    NodeId::ROOT,
                    forged(&token, ours, &place("z", id_of("c"))),
                ),
                invalid("page", ParamRule::Token),
            ),
            // A position that is no position, after the heads that it names.
            (
                list(at.clone(), NodeId::ROOT, forged(&token, ours, &[0])),
                invalid("page", ParamRule::Token),
            ),
            (
                list(
                    At::Frontier([ghost].into()),
                    NodeId::ROOT,
                    forged(&token, theirs, &place("b", id_of("b"))),
                ),
                Error::PageCursorInvalidFrontierUnknown(Empty {}),
            ),
        ];
        for (call, error) in cases {
            refused(&mut c, &call, error).await;
        }

        // The ID a client names that the repository does not hold.
        refused(
            &mut c,
            &tree_list_call(At::Frontier([ghost].into()), NodeId::ROOT, None),
            Error::UnknownBase(Empty {}),
        )
        .await;
        for at in [At::Anchor(ghost), At::Anchor(ops[0])] {
            refused(
                &mut c,
                &tree_list_call(at, NodeId::ROOT, None),
                Error::UnknownAnchor(Empty {}),
            )
            .await;
        }
        // The same token serves at the heads written out.
        let again = tree_list(
            &mut c,
            At::Frontier(version.heads.clone().unwrap().into_iter().collect()),
            NodeId::ROOT,
            Some(token),
        )
        .await;
        assert_eq!(again.version.fingerprint, version.fingerprint);
        assert_eq!(again.nodes[0].2, "b");
    });
}

#[test]
fn a_listing_of_more_than_a_message_is_asked_again_with_fewer_nodes() {
    run(async {
        let f = Fixture::initialized();
        // A page that asks for everything: only the message can cut it.
        let host = f.start_with(|config, _| {
            config.reads.units.nodes = 1 << 20;
            // The least a host accepts: 700 names at their longest are more.
            config.limits.wire.message_bytes = 256 << 10;
        });
        let (mut c, _) = host.client().await;
        let mut last: Option<OpId> = None;
        let mut made = Vec::new();
        for n in 0..720 {
            let base: Vec<OpId> = last.into_iter().collect();
            let op = make(
                &f,
                &mut c,
                2 + n as u16,
                NodeKind::Doc,
                NodeId::ROOT,
                long_name(n),
                &base,
            )
            .await;
            made.push(node(op));
            last = Some(op);
        }
        made.sort();

        let first = tree_list(&mut c, At::Tip, NodeId::ROOT, None).await;
        let at = At::FrontierRef(first.version.frontier_ref);
        assert!(first.next.is_some(), "the directory is more than a message");
        let mut pages = Pages::new(MOST_PAGES);
        let mut count = 1;
        let mut ids: Vec<NodeId> = first.nodes.iter().map(|n| n.0).collect();
        let mut next = first.next;
        pages.follow(next.as_ref());
        while let Some(token) = next.take() {
            let page = tree_list(&mut c, at.clone(), NodeId::ROOT, Some(token)).await;
            ids.extend(page.nodes.iter().map(|n| n.0));
            next = page.next;
            pages.follow(next.as_ref());
            count += 1;
        }
        assert!(count > 1 && count < 720, "{count} pages");
        // The names are in order, so ids come out by their names: every node
        // once.
        ids.sort();
        assert_eq!(ids, made);
    });
}
/// One part of a snapshot, owned: the tree as `(id, parent, name)`, or one
/// document's slice with the runs that cover it.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Tree(Vec<(NodeId, NodeId, String)>),
    Doc(NodeId, String, Vec<(OpId, u32, u32, ActorId)>),
}

/// A snapshot page, owned.
struct Shot {
    version: Version,
    parts: Vec<Part>,
    next: Option<Token>,
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Get,
    Checkout,
}

fn view_call(method: Form, at: At, scope: Scope, page: Option<Token>) -> Call<'static> {
    match method {
        Form::Get => Call::ViewGet(ViewGet {
            branch: BranchId::MAIN,
            at,
            scope,
            page,
        }),
        Form::Checkout => Call::ViewCheckout(ViewCheckout {
            branch: BranchId::MAIN,
            at,
            scope,
            page,
        }),
    }
}

fn tree_part(nodes: &[Node<'_>]) -> Part {
    Part::Tree(
        nodes
            .iter()
            .map(|n| (n.id, n.parent, n.name.to_string()))
            .collect(),
    )
}

async fn view(peer: &mut Peer, method: Form, at: At, scope: &Scope, page: Option<Token>) -> Shot {
    match peer
        .call(&view_call(method, at, scope.clone(), page))
        .await
        .unwrap()
    {
        Response::Result(Reply::ViewGet(r)) => Shot {
            version: r.version,
            parts: r
                .parts
                .iter()
                .map(|p| match p {
                    ViewPart::Tree(nodes) => tree_part(nodes),
                    ViewPart::Doc(d) => Part::Doc(
                        d.doc,
                        d.text.to_string(),
                        d.runs
                            .iter()
                            .map(|r| (r.op, r.offset, r.len, r.author))
                            .collect(),
                    ),
                })
                .collect(),
            next: r.next,
        },
        Response::Result(Reply::ViewCheckout(r)) => Shot {
            version: r.version,
            parts: r
                .parts
                .iter()
                .map(|p| match p {
                    ExportPart::Tree(nodes) => tree_part(nodes),
                    ExportPart::Doc(d) => Part::Doc(d.doc, d.text.to_string(), Vec::new()),
                })
                .collect(),
            next: r.next,
        },
        other => panic!("expected a snapshot, got {other:?}"),
    }
}
/// Two documents with text, one of them in a directory: `(dir, a, b)`, with
/// the op of each edit.
struct Texts {
    dir: NodeId,
    a: NodeId,
    b: NodeId,
    hello: OpId,
    world: OpId,
}

async fn two_texts(f: &Fixture, c: &mut Peer) -> Texts {
    let dir = make(f, c, 2, NodeKind::Dir, NodeId::ROOT, "d", &[]).await;
    let a = make(f, c, 3, NodeKind::Doc, node(dir), "a", &[dir]).await;
    let b = make(f, c, 4, NodeKind::Doc, NodeId::ROOT, "b", &[a]).await;
    let hello = splice(f, c, 5, node(a), a, (0, 0), "héllo").await;
    let world = splice(f, c, 6, node(b), b, (0, 0), "world").await;
    Texts {
        dir: node(dir),
        a: node(a),
        b: node(b),
        hello,
        world,
    }
}

/// The documents' parts of a whole snapshot, in ID order.
fn docs_of(mut ids: Vec<NodeId>) -> Scope {
    ids.sort();
    Scope::Docs(ids)
}

fn by_id(mut parts: Vec<(NodeId, Part)>) -> Vec<Part> {
    parts.sort_by_key(|(id, _)| *id);
    parts.into_iter().map(|(_, part)| part).collect()
}

#[test]
fn a_snapshot_shows_the_tree_and_each_document_of_its_scope_at_one_version() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        // A document that has no text yet is one empty part.
        let t = two_texts(&f, &mut c).await;
        let (mut other, _) = host.client().await;

        let mut tree = vec![
            (t.dir, NodeId::ROOT, "d".to_string()),
            (t.a, t.dir, "a".to_string()),
            (t.b, NodeId::ROOT, "b".to_string()),
        ];
        tree.sort_by_key(|n| n.0);
        let a_part = Part::Doc(t.a, "héllo".into(), vec![(t.hello, 0, 5, AUTHOR)]);
        let b_part = Part::Doc(t.b, "world".into(), vec![(t.world, 0, 5, AUTHOR)]);
        let ghost = NodeId([0x09; 32]);
        let ghost_part = Part::Doc(ghost, String::new(), Vec::new());
        let bare = |part: &Part| match part {
            Part::Doc(id, text, _) => Part::Doc(*id, text.clone(), Vec::new()),
            tree => tree.clone(),
        };

        let docs = by_id(vec![(t.a, a_part.clone()), (t.b, b_part.clone())]);
        let mut whole = vec![Part::Tree(tree.clone())];
        whole.extend(docs);
        let picked = by_id(vec![(t.a, a_part.clone()), (ghost, ghost_part.clone())]);
        // A chosen set has no tree part, and an empty one no part at all.
        let chosen = picked;
        let cases = [
            (Scope::Repository, whole),
            (docs_of(vec![t.a, ghost]), chosen),
            (docs_of(Vec::new()), Vec::new()),
            (Scope::Tree, vec![Part::Tree(tree.clone())]),
            (Scope::Doc(t.a), vec![a_part]),
            (Scope::Doc(t.b), vec![b_part]),
            (Scope::Doc(ghost), vec![ghost_part]),
        ];
        for (scope, want) in cases {
            let got = view(&mut other, Form::Get, At::Tip, &scope, None).await;
            assert_eq!(got.parts, want, "{scope:?}");
            assert!(got.next.is_none());
            let out = view(&mut other, Form::Checkout, At::Tip, &scope, None).await;
            assert_eq!(
                out.parts,
                want.iter().map(bare).collect::<Vec<_>>(),
                "{scope:?}"
            );
            assert_eq!(out.version.fingerprint, got.version.fingerprint);
        }
        // The tree at the tip is the version the listing reads, and the one
        // an empty set of documents answers with.
        let listed = tree_list(&mut other, At::Tip, NodeId::ROOT, None).await;
        let shot = view(&mut other, Form::Get, At::Tip, &Scope::Tree, None).await;
        assert_eq!(listed.version, shot.version);
        let none = view(&mut other, Form::Get, At::Tip, &docs_of(Vec::new()), None).await;
        assert_eq!(none.version, shot.version);
    });
}

#[test]
fn a_repository_snapshot_keeps_its_version_over_pages_while_commits_land() {
    run(async {
        let f = Fixture::initialized();
        // Three units a page: the tree fills the first, and text is cut.
        let host = f.start_with(|config, _| config.reads.units.view = 3);
        let (mut c, _) = host.client().await;
        let t = two_texts(&f, &mut c).await;
        let scope = Scope::Repository;

        let first = view(&mut c, Form::Get, At::Tip, &scope, None).await;
        assert!(matches!(&first.parts[..], [Part::Tree(nodes)] if nodes.len() == 3));
        let at = At::FrontierRef(first.version.frontier_ref);
        let version = first.version.clone();
        let mut tokens = vec![first.next.clone().expect("text is left")];
        let mut pages = Pages::new(MOST_PAGES);
        pages.follow(first.next.as_ref());
        let mut texts: std::collections::BTreeMap<NodeId, String> = Default::default();
        let mut next = first.next;
        let mut n = 7;
        let (mut a, mut b) = (t.hello, t.world);
        while let Some(token) = next.take() {
            // A commit between the pages: more text in both documents.
            a = splice(&f, &mut c, n, t.a, a, (0, 0), "+").await;
            b = splice(&f, &mut c, n + 1, t.b, b, (0, 0), "+").await;
            n += 2;
            assert!(n < 20, "the listing has a handful of pages");
            let page = view(&mut c, Form::Get, at.clone(), &scope, Some(token)).await;
            assert_eq!(page.version, version, "a continuation keeps its version");
            for part in &page.parts {
                let Part::Doc(id, text, runs) = part else {
                    panic!("the tree was the first page")
                };
                assert!(text.chars().count() <= 3);
                assert_eq!(
                    text.chars().count(),
                    runs.iter().map(|r| r.2 as usize).sum::<usize>(),
                    "the runs cover the text"
                );
                texts.entry(*id).or_default().push_str(text);
            }
            next = page.next;
            pages.follow(next.as_ref());
            tokens.extend(next.clone());
        }
        let want: std::collections::BTreeMap<_, _> =
            [(t.a, "héllo".to_string()), (t.b, "world".to_string())].into();
        assert_eq!(texts, want, "the text as it was at the first page");

        // A token is for its method, its scope and its heads, and for a place
        // that the version holds.
        let token = tokens[0].clone();
        let ours = deve_app::host::fingerprint(&version.heads.clone().unwrap());
        let place = |tag: u8, id: NodeId, offset: Option<u32>| {
            let mut p = vec![tag];
            p.extend_from_slice(&id.0);
            p.extend(offset.into_iter().flat_map(u32::to_be_bytes));
            p
        };
        let ghost = NodeId([0x09; 32]);
        let first_doc = t.a.min(t.b);
        let cases: [(Form, At, Scope, Token, Error<'_>); 8] = [
            (
                Form::Get,
                At::Tip,
                scope.clone(),
                token.clone(),
                invalid("at", ParamRule::Value),
            ),
            (
                Form::Checkout,
                at.clone(),
                scope.clone(),
                token.clone(),
                invalid("page", ParamRule::Token),
            ),
            (
                Form::Get,
                at.clone(),
                Scope::Tree,
                token.clone(),
                invalid("page", ParamRule::Token),
            ),
            (
                Form::Get,
                at.clone(),
                docs_of(vec![t.a, t.b]),
                token.clone(),
                invalid("page", ParamRule::Token),
            ),
            // No such node, no such scalar, no such document, and a place
            // of the tree in a scope that has none.
            (
                Form::Get,
                at.clone(),
                scope.clone(),
                forged(&token, ours, &place(0, ghost, None)),
                invalid("page", ParamRule::Token),
            ),
            (
                Form::Get,
                at.clone(),
                scope.clone(),
                forged(&token, ours, &place(1, first_doc, Some(99))),
                invalid("page", ParamRule::Token),
            ),
            (
                Form::Get,
                at.clone(),
                scope.clone(),
                forged(&token, ours, &place(1, ghost, Some(0))),
                invalid("page", ParamRule::Token),
            ),
            (
                Form::Get,
                at.clone(),
                scope.clone(),
                forged(&token, ours, &place(2, ghost, None)),
                invalid("page", ParamRule::Token),
            ),
        ];
        for (method, at, scope, token, error) in cases {
            refused(&mut c, &view_call(method, at, scope, Some(token)), error).await;
        }
        let other_branch = Call::ViewGet(ViewGet {
            branch: BranchId([0x42; 16]),
            at: at.clone(),
            scope: scope.clone(),
            page: Some(token.clone()),
        });
        refused(&mut c, &other_branch, invalid("page", ParamRule::Token)).await;
        // The same token serves once more.
        let again = view(&mut c, Form::Get, at, &scope, Some(token)).await;
        assert_eq!(again.version, version);
    });
}

#[test]
fn a_set_of_30_000_documents_is_read_over_pages_at_one_version() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let t = two_texts(&f, &mut c).await;
        // The documents that exist, and as many that do not as fill the bound.
        let mut ids = vec![t.a, t.b];
        for n in 0..30_000u32 - 2 {
            let mut id = [0x01; 32];
            id[..4].copy_from_slice(&n.to_be_bytes());
            ids.push(NodeId(id));
        }
        ids.sort();
        let scope = Scope::Docs(ids.clone());

        let first = view(&mut c, Form::Get, At::Tip, &scope, None).await;
        let at = At::FrontierRef(first.version.frontier_ref);
        let version = first.version.clone();
        assert!(first.next.is_some(), "the scope is more than a page");
        // A token is for its own set: one document swapped is another set.
        let mut other = ids.clone();
        other[5] = NodeId([0x02; 32]);
        let other = docs_of(other);
        refused(
            &mut c,
            &view_call(Form::Get, at.clone(), other, first.next.clone()),
            invalid("page", ParamRule::Token),
        )
        .await;
        let mut seen = Vec::new();
        let mut texts = Vec::new();
        let mut pages = Pages::new(MOST_PAGES);
        let mut count = 0;
        let mut page = first;
        loop {
            count += 1;
            for part in &page.parts {
                match part {
                    Part::Tree(_) => panic!("a chosen set has no tree part"),
                    Part::Doc(id, text, _) => {
                        seen.push(*id);
                        if !text.is_empty() {
                            texts.push((*id, text.clone()));
                        }
                    }
                }
            }
            pages.follow(page.next.as_ref());
            let Some(token) = page.next.take() else { break };
            if count == 1 {
                splice(&f, &mut c, 7, t.a, t.hello, (0, 0), "+").await;
            }
            page = view(&mut c, Form::Get, at.clone(), &scope, Some(token)).await;
            assert_eq!(page.version, version, "a continuation keeps its version");
        }
        assert!(count > 1, "{count} pages");
        assert_eq!(seen, ids, "every document once, in order");
        let mut want = vec![(t.a, "héllo".to_string()), (t.b, "world".to_string())];
        want.sort_by_key(|(id, _)| *id);
        assert_eq!(texts, want, "the text as it was at the first page");
    });
}

/// `n` scalars that no two tests share a literal of.
fn text_of(n: usize, c: char) -> &'static str {
    Box::leak(
        std::iter::repeat_n(c, n)
            .collect::<String>()
            .into_boxed_str(),
    )
}

#[test]
fn a_snapshot_of_more_than_a_message_is_asked_again_with_fewer_units() {
    run(async {
        let f = Fixture::initialized();
        // A page that asks for everything: only the message can cut it.
        let host = f.start_with(|config, _| {
            config.reads.units.view = 1 << 20;
            config.limits.wire.message_bytes = 256 << 10;
        });
        let (mut c, _) = host.client().await;
        let doc = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "big", &[]).await;
        let mut last = doc;
        let mut want = String::new();
        for (n, letter) in (3..).zip(['a', 'b', 'c', 'd', 'e']) {
            let add = text_of(60_000, letter);
            last = splice(&f, &mut c, n, node(doc), last, (want.len() as u32, 0), add).await;
            want.push_str(add);
        }
        for form in [Form::Get, Form::Checkout] {
            let scope = Scope::Doc(node(doc));
            let first = view(&mut c, form, At::Tip, &scope, None).await;
            let at = At::FrontierRef(first.version.frontier_ref);
            assert!(first.next.is_some(), "the text is more than a message");
            let mut pages = Pages::new(MOST_PAGES);
            let mut got = String::new();
            let mut page = first;
            loop {
                let [Part::Doc(id, text, _)] = &page.parts[..] else {
                    panic!("one part of one document")
                };
                assert_eq!(*id, node(doc));
                got.push_str(text);
                pages.follow(page.next.as_ref());
                let Some(token) = page.next.take() else { break };
                page = view(&mut c, form, at.clone(), &scope, Some(token)).await;
            }
            assert_eq!(got, want);
        }
    });
}

#[test]
fn a_token_that_names_a_tree_node_is_for_its_scope_alone() {
    run(async {
        let f = Fixture::initialized();
        // One unit a page: the tree is cut too.
        let host = f.start_with(|config, _| config.reads.units.view = 1);
        let (mut c, _) = host.client().await;
        let t = two_texts(&f, &mut c).await;
        let first = view(&mut c, Form::Get, At::Tip, &Scope::Repository, None).await;
        let token = first.next.clone().expect("the tree is three nodes");
        let at = At::FrontierRef(first.version.frontier_ref);
        // Every scope that lists the tree takes the same position.
        for scope in [Scope::Tree, docs_of(vec![t.a, t.b]), Scope::Doc(t.a)] {
            refused(
                &mut c,
                &view_call(Form::Get, at.clone(), scope, Some(token.clone())),
                invalid("page", ParamRule::Token),
            )
            .await;
        }
        let page = view(&mut c, Form::Get, at, &Scope::Repository, Some(token)).await;
        assert!(matches!(&page.parts[..], [Part::Tree(nodes)] if nodes.len() == 1));
    });
}
/// `count` more nodes of the template's name, admitted in one transaction
/// while no host runs: a resend of this size through the host would be a
/// test of the writes, not of the listing.
fn seed_namesakes(f: &Fixture, template: OpId, count: u32) {
    let mut store = f.open();
    let read = store.test_read().unwrap();
    let op = read.op(&template).unwrap().unwrap();
    drop(read);
    let key = DeviceKey::open(&f.device).unwrap();
    let frames: Vec<Vec<u8>> = (0..count)
        .map(|n| {
            let op = deve_model::Op {
                intent: IntentId((u128::from(n) + (1 << 64)).to_be_bytes()),
                ..op.clone()
            };
            let body = deve_ledger::encode(&op);
            let signature = key.sign(Domain::OpSig, &body).unwrap();
            deve_ledger::encode_frame(&body, &signature)
        })
        .collect();
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    for answer in store.test_ingest_history(&refs).unwrap() {
        let admitted = matches!(
            answer,
            deve_ledger::Response::New(deve_ledger::State::Admitted)
        );
        assert!(admitted, "{answer:?}");
    }
    store.close().unwrap();
}

/// Components of exactly `width` bytes as a JSON array, the first being `x`.
fn filled_components(width: usize) -> Vec<String> {
    // Brackets and `"x"`; then `,"…"` adds its name and three bytes.
    let mut out = vec!["x".to_string()];
    let mut left = width - 2 - 3;
    while left > 3 {
        // Never leave a rest too small to be a component of its own.
        let name = if left - 3 > 255 + 4 {
            255
        } else {
            (left - 3).min(255)
        };
        out.push("a".repeat(name));
        left -= name + 3;
    }
    assert_eq!(left, 0, "the array fills the width");
    out
}

/// Opening a store with this many heads takes over a minute in release.
#[test]
#[ignore = "release only: 33,000 candidates, about three minutes"]
fn a_path_of_33_000_candidates_is_listed_once_each_over_pages() {
    run_within(Duration::from_secs(900), async {
        const CANDIDATES: u32 = 33_000;
        const LIMIT: usize = MESSAGE_BYTES - 4096;
        let f = Fixture::initialized();
        let template;
        {
            let host = f.start();
            let (mut c, _) = host.client().await;
            template = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "x", &[]).await;
        }
        seed_namesakes(&f, template, CANDIDATES - 1);

        let wait = Duration::from_secs(600);
        let host = f.start_within(wait, |config, _| config.reads.units.nodes = 4096);
        let (mut c, _) = host.client().await;
        let components = filled_components(LIMIT);
        let names: Vec<&str> = components.iter().map(String::as_str).collect();
        let first = ambiguity(
            c.call(&resolve_call(TreeRoot::Root, &names, At::Tip, None))
                .await
                .unwrap(),
        );
        assert_eq!((first.component, first.name.as_str()), (0, "x"));
        assert_eq!(first.version.count, CANDIDATES);
        let at = At::FrontierRef(first.version.frontier_ref);
        let mut candidates = first.candidates;
        let mut next = first.next;
        let mut pages = Pages::new(MOST_PAGES);
        let mut count = 1;
        pages.follow(next.as_ref());
        while let Some(token) = next.take() {
            let call = resolve_call(TreeRoot::Root, &names, at.clone(), Some(token));
            let page = ambiguity(c.call(&call).await.unwrap());
            assert_eq!(page.version, first.version);
            candidates.extend(page.candidates);
            next = page.next;
            count += 1;
            pages.follow(next.as_ref());
        }
        assert!(count > 1, "more candidates than a page");
        assert_eq!(candidates.len(), CANDIDATES as usize);
        assert!(
            candidates.windows(2).all(|w| w[0].0 < w[1].0),
            "each once, in order"
        );
        assert!(candidates.iter().all(|&(_, kind)| kind == NodeKind::Doc));

        // One byte more, and the call still fits a message.
        let over = filled_components(LIMIT + 1);
        let names: Vec<&str> = over.iter().map(String::as_str).collect();
        refused(
            &mut c,
            &resolve_call(TreeRoot::Root, &names, At::Tip, None),
            invalid("components", ParamRule::Length),
        )
        .await;
    });
}
