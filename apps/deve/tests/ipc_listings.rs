//! `history.list`, `anchor.list` and the alias reads through the deployed host.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    host::{command, grant::AUTHOR, run},
    pages::{MOST_PAGES, Pages},
    reads::{Peer, forged, invalid, make, node, refused, resealed, splice},
    upload::short_messages,
};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, NodeKind, OpId,
    request::{Command, CommandBase, CommandV1, RequestForm, RequestV1},
    wire::*,
};
use deve_protocol::{client::Response, parts::UploadPlan};
use std::collections::BTreeSet;

const OTHER: BranchId = BranchId([0x42; 16]);

fn base(n: u16, branch: BranchId, heads: &[OpId]) -> CommandBase {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    CommandBase {
        branch,
        base: heads.iter().copied().collect(),
        intent: IntentId(id),
    }
}

/// Run a command as request `n`, and its committed receipt.
async fn write(f: &Fixture, peer: &mut Peer, n: u16, cmd: Command<'static>) -> Receipt {
    let mut call = command(f, 0, cmd);
    call.request_id[..2].copy_from_slice(&n.to_be_bytes());
    match peer.call(&Call::Command(call)).await.unwrap() {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(r),
            ..
        })) => {
            assert_eq!(r.state, ReceiptState::Committed, "{r:?}");
            *r
        }
        other => panic!("expected a receipt, got {other:?}"),
    }
}

// ---------------------------------------------------------------- history

/// A history row as a test compares it, fragments of one row joined.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: OpId,
    branch: BranchId,
    author: ActorId,
    intent: IntentId,
    grant: OpId,
    received: Option<u64>,
    parents: BTreeSet<OpId>,
    auth_deps: BTreeSet<OpId>,
    what: What,
}

#[derive(Clone, Debug, PartialEq)]
enum What {
    Insert(u32, String),
    Delete(u32, u32),
    Undo(ActorId, IntentId),
    Revert(BTreeSet<OpId>),
}

/// One fragment as it came: its row, and whether the row goes on.
fn fragment(f: &HistoryRow<'_>) -> (Row, bool) {
    let what = match &f.payload {
        HistoryPayload::Insert(i) => What::Insert(i.pos, i.text.to_string()),
        HistoryPayload::Delete(d) => What::Delete(d.pos, d.len),
        HistoryPayload::Undo(u) => What::Undo(u.target_author, u.target_intent),
        HistoryPayload::Revert(r) => What::Revert(r.targets.iter().copied().collect()),
    };
    let row = Row {
        id: f.op_id,
        branch: f.branch,
        author: f.author,
        intent: f.intent,
        grant: f.grant,
        received: f.received_ms_local,
        parents: f.parents.iter().copied().collect(),
        auth_deps: f.auth_deps.iter().copied().collect(),
        what,
    };
    assert_eq!(row.parents.len(), f.parents.len(), "a parent comes once");
    assert_eq!(row.auth_deps.len(), f.auth_deps.len(), "a dep comes once");
    if let (HistoryPayload::Revert(r), What::Revert(targets)) = (&f.payload, &row.what) {
        assert_eq!(targets.len(), r.targets.len(), "a target comes once");
    }
    (row, f.more)
}

/// Join each row's fragments: they are consecutive and repeat their envelope.
fn join(fragments: Vec<(Row, bool)>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut open = false;
    for (part, more) in fragments {
        if open {
            let whole = rows.last_mut().expect("a fragment continues a row");
            assert_eq!(
                (
                    whole.id,
                    whole.branch,
                    whole.author,
                    whole.intent,
                    whole.grant
                ),
                (part.id, part.branch, part.author, part.intent, part.grant),
                "a fragment repeats its envelope"
            );
            assert_eq!(whole.received, part.received);
            assert!(whole.parents.is_disjoint(&part.parents), "a parent again");
            assert!(whole.auth_deps.is_disjoint(&part.auth_deps), "a dep again");
            whole.parents.extend(part.parents);
            whole.auth_deps.extend(part.auth_deps);
            match (&mut whole.what, part.what) {
                (What::Insert(_, text), What::Insert(_, more)) => text.push_str(&more),
                (What::Revert(targets), What::Revert(more)) => {
                    assert!(targets.is_disjoint(&more), "a target again");
                    targets.extend(more);
                }
                (first, next) => assert_eq!(*first, next, "an unsliced payload repeats"),
            }
        } else {
            rows.push(part);
        }
        open = more;
    }
    assert!(!open, "the last row is whole");
    rows
}

fn history_call(
    at: At,
    doc: NodeId,
    filter: Option<HistoryFilter>,
    page: Option<Token>,
) -> Call<'static> {
    Call::HistoryList(HistoryList {
        branch: BranchId::MAIN,
        at,
        doc,
        filter,
        page,
    })
}

struct Page {
    version: Version,
    fragments: Vec<(Row, bool)>,
    next: Option<Token>,
}

async fn history(
    peer: &mut Peer,
    at: At,
    doc: NodeId,
    filter: Option<HistoryFilter>,
    page: Option<Token>,
) -> Page {
    match peer
        .call(&history_call(at, doc, filter, page))
        .await
        .unwrap()
    {
        Response::Result(Reply::HistoryList(r)) => Page {
            version: r.version,
            fragments: r.rows.iter().map(fragment).collect(),
            next: r.next,
        },
        other => panic!("expected a history, got {other:?}"),
    }
}

/// One listing's rows, joined across its pages, with the tokens it gave out.
async fn whole_history(
    peer: &mut Peer,
    at: At,
    doc: NodeId,
    filter: Option<HistoryFilter>,
) -> (Version, Vec<Row>, Vec<Token>) {
    let mut pages = Pages::new(MOST_PAGES);
    let first = history(peer, at, doc, filter.clone(), None).await;
    let version = first.version.clone();
    let at = At::FrontierRef(version.frontier_ref);
    let mut fragments = first.fragments;
    let mut next = first.next;
    let mut tokens = Vec::new();
    pages.follow(next.as_ref());
    while let Some(token) = next.take() {
        tokens.push(token.clone());
        let page = history(peer, at.clone(), doc, filter.clone(), Some(token)).await;
        assert_eq!(page.version, version, "a continuation keeps its version");
        fragments.extend(page.fragments);
        next = page.next;
        pages.follow(next.as_ref());
    }
    (version, join(fragments), tokens)
}

/// `n` letters, kept for the life of the test.
fn text_of(n: usize, c: char) -> &'static str {
    Box::leak(
        std::iter::repeat_n(c, n)
            .collect::<String>()
            .into_boxed_str(),
    )
}

/// A document with three text ops: an insert, a delete and the undo of it.
async fn three_edits(f: &Fixture, c: &mut Peer) -> (NodeId, [OpId; 3]) {
    let doc = make(f, c, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
    let typed = splice(f, c, 3, node(doc), doc, (0, 0), "héllo").await;
    let cut = splice(f, c, 4, node(doc), typed, (1, 2), "").await;
    let undo = Command::UndoIntent {
        base: base(5, BranchId::MAIN, &[cut]),
        target_author: AUTHOR,
        target_intent: base(4, BranchId::MAIN, &[]).intent,
    };
    let undone = write(f, c, 5, undo).await.ops[0].op;
    (node(doc), [typed, cut, undone])
}

#[test]
fn history_pages_resume_inside_a_row_and_every_token_is_checked() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let (doc, ops) = three_edits(&f, &mut c).await;
        let (version, rows, tokens) = whole_history(&mut c, At::Tip, doc, None).await;
        assert!(tokens.is_empty(), "one page at the default size");
        let ids: Vec<OpId> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, ops);
        let second = base(4, BranchId::MAIN, &[]).intent;
        assert_eq!(rows[0].what, What::Insert(0, "héllo".into()));
        assert_eq!(rows[1].what, What::Delete(1, 2));
        assert_eq!(rows[2].what, What::Undo(AUTHOR, second));
        for row in &rows {
            assert!(row.received.is_some(), "the host had a clock");
            assert_eq!(
                (row.author, row.branch, row.grant),
                (AUTHOR, BranchId::MAIN, f.genesis())
            );
        }
        drop(c);
        drop(host);

        // One unit a page: every element and scalar is a page of its own.
        let host = f.start_with(|config, _| config.reads.units.history = 1);
        let (mut c, _) = host.client().await;
        let (again, cut, tokens) = whole_history(&mut c, At::Tip, doc, None).await;
        assert_eq!(cut, rows, "the same rows, one unit at a time");
        assert_eq!(again.fingerprint, version.fingerprint);
        assert!(tokens.len() > rows.len(), "a row is cut: {}", tokens.len());

        // Filters narrow the listing, and an empty one is none.
        let only = |author: Option<ActorId>, intent: Option<IntentId>| {
            Some(HistoryFilter { author, intent })
        };
        let (_, one, _) = whole_history(&mut c, At::Tip, doc, only(None, Some(second))).await;
        assert_eq!(one, rows[1..2]);
        let (_, mine, _) = whole_history(&mut c, At::Tip, doc, only(Some(AUTHOR), None)).await;
        assert_eq!(mine, rows);
        let ghost = ActorId([0x55; 32]);
        let (_, none, _) = whole_history(&mut c, At::Tip, doc, only(Some(ghost), None)).await;
        assert!(none.is_empty());
        let nowhere = NodeId([0x66; 32]);
        let (_, gone, _) = whole_history(&mut c, At::Tip, nowhere, None).await;
        assert!(gone.is_empty());

        // A token is for its document, filter, branch, heads and method.
        let first = history(&mut c, At::Tip, doc, None, None).await;
        let token = first.next.clone().expect("a row is cut");
        let at = At::FrontierRef(first.version.frontier_ref);
        let empty = history(
            &mut c,
            at.clone(),
            doc,
            only(None, None),
            Some(token.clone()),
        )
        .await;
        assert_eq!(empty.version, first.version, "an empty filter is no filter");
        let ours = deve_app::host::fingerprint(&first.version.heads.clone().unwrap());
        let ghost_op = OpId([0xEE; 32]);
        let theirs = deve_app::host::fingerprint(&[ghost_op]);
        let place = |height: u64, op: OpId, field: u8| {
            let mut p = height.to_be_bytes().to_vec();
            p.extend_from_slice(&op.0);
            p.push(field);
            p.extend_from_slice(&0u32.to_be_bytes());
            p
        };
        let mut older = token.0[..token.0.len() - 16].to_vec();
        older[2 + 64] = 2;
        let older = resealed(older);
        let branch = Call::HistoryList(HistoryList {
            branch: OTHER,
            at: at.clone(),
            doc,
            filter: None,
            page: Some(token.clone()),
        });
        let listing =
            |doc, filter, token: &Token| history_call(at.clone(), doc, filter, Some(token.clone()));
        let cases: [(Call<'_>, Error<'_>); 11] = [
            (
                history_call(At::Tip, doc, None, Some(token.clone())),
                invalid("at", ParamRule::Value),
            ),
            (
                listing(nowhere, None, &token),
                invalid("page", ParamRule::Token),
            ),
            (
                listing(doc, only(Some(AUTHOR), None), &token),
                invalid("page", ParamRule::Token),
            ),
            (branch, invalid("page", ParamRule::Token)),
            // The same query at another version that it could have read.
            (
                history_call(
                    At::Frontier([ops[0]].into()),
                    doc,
                    None,
                    Some(token.clone()),
                ),
                invalid("page", ParamRule::Token),
            ),
            // The same token to the other listing of its shape.
            (
                Call::IdentityGrants(IdentityGrants {
                    at: at.clone(),
                    grantee: None,
                    page: Some(token.clone()),
                }),
                invalid("page", ParamRule::Token),
            ),
            // Another order version than this one.
            (
                listing(doc, None, &older),
                invalid("page", ParamRule::Token),
            ),
            // A position that is no place in this listing.
            (
                listing(doc, None, &forged(&token, ours, &place(9, ops[0], 0))),
                invalid("page", ParamRule::Token),
            ),
            (
                listing(doc, None, &forged(&token, ours, &place(0, ghost_op, 9))),
                invalid("page", ParamRule::Token),
            ),
            (
                history_call(
                    At::Frontier([ghost_op].into()),
                    doc,
                    None,
                    Some(forged(&token, theirs, &place(0, ghost_op, 0))),
                ),
                Error::PageCursorInvalidFrontierUnknown(Empty {}),
            ),
            (
                history_call(At::Frontier([ghost_op].into()), doc, None, None),
                Error::UnknownBase(Empty {}),
            ),
        ];
        for (call, error) in cases {
            refused(&mut c, &call, error).await;
        }
        // A position inside the filtered listing is still another query's.
        let (_, _, unfiltered) = whole_history(&mut c, at.clone(), doc, None).await;
        for token in &unfiltered {
            for filter in [only(None, Some(second)), only(Some(AUTHOR), None)] {
                let call = listing(doc, filter, token);
                refused(&mut c, &call, invalid("page", ParamRule::Token)).await;
            }
        }
        // The token serves once more.
        let again = history(&mut c, at, doc, None, Some(token)).await;
        assert_eq!(again.version, first.version);
    });
}

#[test]
fn a_history_page_larger_than_a_message_is_asked_again_with_fewer_units() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| {
            config.reads.units.history = 1 << 20;
            short_messages(&mut config.limits.wire);
        });
        let (mut c, _) = host.client().await;
        let doc = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "big", &[]).await;
        let (mut last, mut len) = (doc, 0);
        for (n, letter) in (3..).zip(['a', 'b', 'c', 'd', 'e']) {
            let add = text_of(60_000, letter);
            last = splice(&f, &mut c, n, node(doc), last, (len, 0), add).await;
            len += 60_000;
        }
        let (_, rows, tokens) = whole_history(&mut c, At::Tip, node(doc), None).await;
        assert!(!tokens.is_empty(), "the rows are more than a message");
        assert_eq!(rows.len(), 5);
        for (row, letter) in rows.iter().zip(['a', 'b', 'c', 'd', 'e']) {
            let What::Insert(_, text) = &row.what else {
                panic!("inserts")
            };
            assert_eq!(text, text_of(60_000, letter));
        }
    });
}
// ---------------------------------------------------------------- anchors

async fn anchor(
    f: &Fixture,
    peer: &mut Peer,
    n: u16,
    branch: BranchId,
    heads: OpId,
    (name, message): (&'static str, &'static str),
) -> OpId {
    let cmd = Command::AnchorCreate {
        base: base(n, branch, &[heads]),
        name,
        message,
    };
    write(f, peer, n, cmd).await.ops[0].op
}

fn anchors_call(
    branch: BranchId,
    at: At,
    name: Option<&str>,
    page: Option<Token>,
) -> Call<'static> {
    Call::AnchorList(AnchorList {
        branch,
        at,
        name: name.map(|n| n.to_string().into()),
        page,
    })
}

struct Listed {
    version: Version,
    /// `(id, name, message, the heads it names)`.
    rows: Vec<(OpId, String, String, Vec<OpId>)>,
    next: Option<Token>,
}

async fn anchors(
    peer: &mut Peer,
    branch: BranchId,
    at: At,
    name: Option<&str>,
    page: Option<Token>,
) -> Listed {
    match peer
        .call(&anchors_call(branch, at, name, page))
        .await
        .unwrap()
    {
        Response::Result(Reply::AnchorList(r)) => Listed {
            version: r.version,
            rows: r
                .anchors
                .iter()
                .map(|a| {
                    (
                        a.id,
                        a.name.to_string(),
                        a.message.to_string(),
                        a.frontier.heads.clone().expect("a small set"),
                    )
                })
                .collect(),
            next: r.next,
        },
        other => panic!("expected anchors, got {other:?}"),
    }
}

/// The text of one document at an anchor.
async fn checkout(peer: &mut Peer, at: At, doc: NodeId) -> String {
    let call = Call::ViewCheckout(ViewCheckout {
        branch: BranchId::MAIN,
        at,
        scope: Scope::Doc(doc),
        page: None,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::ViewCheckout(r)) => r
            .parts
            .iter()
            .map(|p| match p {
                ExportPart::Doc(d) => d.text.to_string(),
                ExportPart::Tree(_) => panic!("one document"),
            })
            .collect(),
        other => panic!("expected a checkout, got {other:?}"),
    }
}

/// A document at two versions, each anchored under one name, and an anchor of
/// another branch. Returns `(doc, [v1, v2], [a1, a2], b1)`.
struct Anchored {
    doc: NodeId,
    edits: [OpId; 2],
    named: [OpId; 2],
    elsewhere: OpId,
}

async fn two_anchored_versions(f: &Fixture, c: &mut Peer) -> Anchored {
    let doc = make(f, c, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
    let v1 = splice(f, c, 3, node(doc), doc, (0, 0), "one").await;
    let a1 = anchor(f, c, 4, BranchId::MAIN, v1, ("v", "first")).await;
    let v2 = splice(f, c, 5, node(doc), v1, (0, 0), "two ").await;
    let a2 = anchor(f, c, 6, BranchId::MAIN, v2, ("v", "second")).await;
    let elsewhere = anchor(f, c, 7, OTHER, v1, ("w", "elsewhere")).await;
    Anchored {
        doc: node(doc),
        edits: [v1, v2],
        named: [a1, a2],
        elsewhere,
    }
}

#[test]
fn anchors_of_two_versions_are_listed_and_check_out_their_text() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let w = two_anchored_versions(&f, &mut c).await;
        let (mut other, _) = host.client().await;

        let listed = anchors(&mut other, BranchId::MAIN, At::Tip, Some("v"), None).await;
        assert!(listed.next.is_none());
        let [first, second] = &listed.rows[..] else {
            panic!("two anchors of the name: {:?}", listed.rows)
        };
        assert_eq!((first.0, second.0), (w.named[0], w.named[1]));
        assert_eq!(
            (first.1.as_str(), first.2.as_str(), second.2.as_str()),
            ("v", "first", "second")
        );
        assert_eq!(
            (first.3.as_slice(), second.3.as_slice()),
            (&[w.edits[0]][..], &[w.edits[1]][..])
        );
        // The branch filters, and a name matches whole or not at all.
        let all = anchors(&mut other, BranchId::MAIN, At::Tip, None, None).await;
        assert_eq!(all.rows, listed.rows);
        let there = anchors(&mut other, OTHER, At::Tip, None, None).await;
        assert_eq!(there.rows.len(), 1);
        assert_eq!(there.rows[0].0, w.elsewhere);
        let long = "v".repeat(256);
        for name in ["", "zz", "V", long.as_str()] {
            let none = anchors(&mut other, BranchId::MAIN, At::Tip, Some(name), None).await;
            assert!(none.rows.is_empty(), "{name:?}");
        }

        // Each anchor names its own content, by ID.
        let [a1, a2] = w.named;
        assert_eq!(checkout(&mut other, At::Anchor(a1), w.doc).await, "one");
        assert_eq!(checkout(&mut other, At::Anchor(a2), w.doc).await, "two one");
        // What is no anchor, and one of another branch.
        let refusals = [
            (w.edits[0], Error::UnknownAnchor(Empty {})),
            (OpId([0xEE; 32]), Error::UnknownAnchor(Empty {})),
            (
                w.elsewhere,
                Error::AnchorBranchMismatch(AnchorBranch { branch: OTHER }),
            ),
        ];
        for (id, error) in refusals {
            let call = Call::ViewCheckout(ViewCheckout {
                branch: BranchId::MAIN,
                at: At::Anchor(id),
                scope: Scope::Doc(w.doc),
                page: None,
            });
            refused(&mut other, &call, error).await;
        }
        assert_eq!(checkout(&mut other, At::Anchor(a1), w.doc).await, "one");
    });
}

#[test]
fn an_anchor_listing_pages_by_rows_and_holds_its_refs_together() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| config.reads.units.anchors = 1);
        let (mut c, _) = host.client().await;
        let w = two_anchored_versions(&f, &mut c).await;
        let first = anchors(&mut c, BranchId::MAIN, At::Tip, Some("v"), None).await;
        assert_eq!(first.rows.len(), 1);
        let token = first.next.clone().expect("two anchors");
        let at = At::FrontierRef(first.version.frontier_ref);
        let mut pages = Pages::new(MOST_PAGES);
        pages.follow(Some(&token));
        let second = anchors(
            &mut c,
            BranchId::MAIN,
            at.clone(),
            Some("v"),
            Some(token.clone()),
        )
        .await;
        assert_eq!(second.version, first.version);
        assert_eq!(second.next, None);
        assert_eq!(
            [first.rows[0].0, second.rows[0].0],
            [w.named[0], w.named[1]]
        );
        // A token is for its name, its branch and its method.
        let ours = deve_app::host::fingerprint(&first.version.heads.clone().unwrap());
        let mut place = 0u64.to_be_bytes().to_vec();
        place.extend_from_slice(&[0x55; 32]);
        let cases: [(Call<'_>, Error<'_>); 4] = [
            (
                anchors_call(BranchId::MAIN, at.clone(), None, Some(token.clone())),
                invalid("page", ParamRule::Token),
            ),
            (
                anchors_call(OTHER, at.clone(), Some("v"), Some(token.clone())),
                invalid("page", ParamRule::Token),
            ),
            (
                anchors_call(BranchId::MAIN, At::Tip, Some("v"), Some(token.clone())),
                invalid("at", ParamRule::Value),
            ),
            (
                anchors_call(
                    BranchId::MAIN,
                    at.clone(),
                    Some("v"),
                    Some(forged(&token, ours, &place)),
                ),
                invalid("page", ParamRule::Token),
            ),
        ];
        for (call, error) in cases {
            refused(&mut c, &call, error).await;
        }
        drop(c);
        drop(host);

        // Room for the listing's version and one row's frontier: a page ends
        // before the row whose set does not fit beside them.
        let host = f.start_with(|config, _| config.reads.versions.entries = 2);
        let (mut c, _) = host.client().await;
        let first = anchors(&mut c, BranchId::MAIN, At::Tip, Some("v"), None).await;
        assert_eq!(first.rows.len(), 1, "the second frontier does not fit");
        let token = first.next.clone().expect("the listing goes on");
        let at = At::FrontierRef(first.version.frontier_ref);
        let second = anchors(&mut c, BranchId::MAIN, at, Some("v"), Some(token)).await;
        assert_eq!(second.rows.len(), 1);
        assert_eq!(second.rows[0].0, w.named[1]);
        drop(c);
        drop(host);

        // Room for the version alone: the first row cannot be held.
        let host = f.start_with(|config, _| config.reads.versions.entries = 1);
        let (mut c, _) = host.client().await;
        refused(
            &mut c,
            &anchors_call(BranchId::MAIN, At::Tip, Some("v"), None),
            Error::ResourceExhaustedVersions(Empty {}),
        )
        .await;
    });
}

#[test]
fn an_anchor_page_larger_than_a_message_is_asked_again_with_fewer_rows() {
    run(async {
        let f = Fixture::initialized();
        // Twenty messages of 16 KiB do not fit 256 KiB; eight rows do.
        let host = f.start_with(|config, _| short_messages(&mut config.limits.wire));
        let (mut c, _) = host.client().await;
        let doc = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let message = text_of(16 << 10, 'm');
        let mut made = Vec::new();
        for n in 3..23 {
            made.push(anchor(&f, &mut c, n, BranchId::MAIN, doc, ("v", message)).await);
        }
        let mut pages = Pages::new(MOST_PAGES);
        let first = anchors(&mut c, BranchId::MAIN, At::Tip, None, None).await;
        let at = At::FrontierRef(first.version.frontier_ref);
        let (mut rows, mut next) = (first.rows, first.next);
        pages.follow(next.as_ref());
        assert!(next.is_some(), "the rows are more than a message");
        while let Some(token) = next.take() {
            let page = anchors(&mut c, BranchId::MAIN, at.clone(), None, Some(token)).await;
            rows.extend(page.rows);
            next = page.next;
            pages.follow(next.as_ref());
        }
        let got: BTreeSet<OpId> = rows.iter().map(|r| r.0).collect();
        assert_eq!(rows.len(), made.len(), "each once");
        assert_eq!(got, made.into_iter().collect());
        assert!(rows.iter().all(|r| r.2 == message));
    });
}

#[test]
fn anchor_pages_count_the_listing_version_and_distinct_frontiers() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let doc = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        // Each anchor names a different state of the same document.
        // One more edit leaves the listing itself at a distinct cut.
        let mut previous = doc;
        let mut ids = Vec::new();
        for n in (3..259).step_by(2) {
            ids.push(anchor(&f, &mut c, n, BranchId::MAIN, previous, ("chain", "")).await);
            previous = splice(&f, &mut c, n + 1, node(doc), previous, (0, 0), "x").await;
        }
        for n in 259..323 {
            anchor(&f, &mut c, n, BranchId::MAIN, doc, ("same", "")).await;
        }
        drop(c);
        drop(host);

        for (slots, rows) in [(64, 63), (65, 64), (128, 64), (129, 64)] {
            let host = f.start_with(|config, _| config.reads.versions.entries = slots);
            let (mut c, _) = host.client().await;
            let call = anchors_call(BranchId::MAIN, At::Tip, Some("chain"), None);
            let Response::Result(Reply::AnchorList(first)) = c.call(&call).await.unwrap() else {
                panic!("expected anchors")
            };
            assert_eq!(first.anchors.len(), rows, "{slots} slots");
            let first_ids: Vec<_> = first.anchors.iter().map(|a| a.id).collect();
            assert_eq!(first_ids, ids[..rows]);
            let old = first.anchors[0].frontier.frontier_ref;
            let version = first.version;
            let next = first.next.expect("a second page");
            let at = At::FrontierRef(version.frontier_ref);
            let second = anchors(
                &mut c,
                BranchId::MAIN,
                at.clone(),
                Some("chain"),
                Some(next),
            )
            .await;
            assert_eq!(second.version, version);
            let listed = |page: &Listed| page.rows.iter().map(|r| r.0).collect::<Vec<_>>();
            assert_eq!(listed(&second), ids[rows..2 * rows]);
            assert_eq!(second.next.is_none(), rows == 64);
            if slots < 129 {
                let call = Call::FrontierHeads(FrontierHeads {
                    frontier_ref: old,
                    page: 0,
                });
                refused(&mut c, &call, Error::FrontierRefExpired(Empty {})).await;
            } else {
                assert_eq!(heads_of(&mut c, old).await, [doc]);
            }
            if let Some(page) = second.next {
                let tail = anchors(&mut c, BranchId::MAIN, at, Some("chain"), Some(page)).await;
                assert_eq!(tail.version, version);
                assert_eq!(listed(&tail), ids[2 * rows..]);
                assert!(tail.next.is_none());
            }
            // All 64 repeated sets share one slot beside the listing's.
            let same = anchors(&mut c, BranchId::MAIN, At::Tip, Some("same"), None).await;
            assert_eq!(same.rows.len(), 64);
            assert!(same.next.is_none());
            assert!(same.rows.iter().all(|row| row.3 == [doc]));
        }
    });
}

// ---------------------------------------------------------------- aliases

async fn resolve(peer: &mut Peer, name: &str) -> Option<BranchId> {
    let call = Call::BranchAliasResolve(BranchAliasResolve {
        name: name.to_string().into(),
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::BranchAliasResolve(r)) => r.branch,
        other => panic!("expected a resolution, got {other:?}"),
    }
}

fn aliases_call(page: Option<Token>) -> Call<'static> {
    Call::BranchAliasList(BranchAliasList { page })
}

struct Aliases {
    /// `(name fragment, branch, whether the name goes on)`.
    rows: Vec<(String, BranchId, bool)>,
    next: Option<Token>,
}

async fn alias_page(peer: &mut Peer, page: Option<Token>) -> Aliases {
    match peer.call(&aliases_call(page)).await.unwrap() {
        Response::Result(Reply::BranchAliasList(r)) => Aliases {
            rows: r
                .aliases
                .iter()
                .map(|a| (a.name.to_string(), a.branch, a.more))
                .collect(),
            next: r.next,
        },
        other => panic!("expected aliases, got {other:?}"),
    }
}

/// The rest of a listing from `first`, names joined, with the tokens given out.
async fn alias_listing(peer: &mut Peer, first: Aliases) -> (Vec<(String, BranchId)>, Vec<Token>) {
    let mut pages = Pages::new(MOST_PAGES);
    let mut fragments = first.rows;
    let mut next = first.next;
    let mut tokens = Vec::new();
    pages.follow(next.as_ref());
    while let Some(token) = next.take() {
        tokens.push(token.clone());
        let page = alias_page(peer, Some(token)).await;
        fragments.extend(page.rows);
        next = page.next;
        pages.follow(next.as_ref());
    }
    let mut rows: Vec<(String, BranchId)> = Vec::new();
    let mut open = false;
    for (name, branch, more) in fragments {
        if open {
            let whole = rows.last_mut().expect("a fragment continues a name");
            assert_eq!(whole.1, branch, "a fragment repeats its branch");
            whole.0.push_str(&name);
        } else {
            rows.push((name, branch));
        }
        open = more;
    }
    assert!(!open, "the last name is whole");
    (rows, tokens)
}

async fn all_aliases(peer: &mut Peer) -> Vec<(String, BranchId)> {
    let first = alias_page(peer, None).await;
    alias_listing(peer, first).await.0
}

async fn put(f: &Fixture, peer: &mut Peer, n: u16, name: &'static str, to: BranchId) {
    let cmd = Command::BranchAliasPut {
        name,
        expected: None,
        to,
        intent: base(n, BranchId::MAIN, &[]).intent,
    };
    write(f, peer, n, cmd).await;
}

async fn remove(f: &Fixture, peer: &mut Peer, n: u16, name: &'static str, expected: BranchId) {
    let cmd = Command::BranchAliasRemove {
        name,
        expected,
        intent: base(n, BranchId::MAIN, &[]).intent,
    };
    write(f, peer, n, cmd).await;
}

#[test]
fn an_alias_is_put_resolved_and_removed_across_connections_and_restarts() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let (mut other, _) = host.client().await;
        let main = ("main".to_string(), BranchId::MAIN);
        assert_eq!(all_aliases(&mut other).await, std::slice::from_ref(&main));
        assert_eq!(resolve(&mut other, "x").await, None);

        put(&f, &mut c, 2, "x", OTHER).await;
        assert_eq!(resolve(&mut other, "x").await, Some(OTHER));
        assert_eq!(resolve(&mut other, "main").await, Some(BranchId::MAIN));
        assert_eq!(resolve(&mut other, "nope").await, None);
        assert_eq!(
            all_aliases(&mut other).await,
            [main.clone(), ("x".to_string(), OTHER)]
        );

        remove(&f, &mut c, 3, "x", OTHER).await;
        assert_eq!(resolve(&mut other, "x").await, None);
        assert_eq!(all_aliases(&mut other).await, std::slice::from_ref(&main));
        drop((c, other));
        drop(host);
        let host = f.start();
        let (mut c, _) = host.client().await;
        assert_eq!(resolve(&mut c, "x").await, None);
        assert_eq!(all_aliases(&mut c).await, [main]);
    });
}

#[test]
fn an_alias_listing_restarts_when_the_table_changes_and_goes_on_when_it_does_not() {
    run(async {
        let f = Fixture::initialized();
        // Four scalars a page: "main" fills the first.
        let host = f.start_with(|config, _| config.reads.units.aliases = 4);
        let (mut c, _) = host.client().await;
        put(&f, &mut c, 2, "o1", OTHER).await;
        put(&f, &mut c, 3, "p2", BranchId([0x43; 16])).await;
        put(&f, &mut c, 6, "甲乙丙丁戊己", OTHER).await;
        let want = all_aliases(&mut c).await;
        let first = alias_page(&mut c, None).await;
        let token = first.next.clone().expect("two more names");

        // A new name between the pages changes the table.
        put(&f, &mut c, 4, "a0", OTHER).await;
        refused(
            &mut c,
            &aliases_call(Some(token.clone())),
            Error::PageCursorInvalidAliasesChanged(Empty {}),
        )
        .await;
        assert!(all_aliases(&mut c).await.len() > want.len(), "it restarts");

        // The change undone, the table is the one the token was made for.
        remove(&f, &mut c, 5, "a0", OTHER).await;
        let (rest, _) = alias_listing(
            &mut c,
            Aliases {
                rows: first.rows,
                next: Some(token.clone()),
            },
        )
        .await;
        assert_eq!(rest, want);
        // A token of another kind, or damaged, is refused.
        let damaged = Bytes(token.0[..token.0.len() - 1].to_vec());
        refused(
            &mut c,
            &aliases_call(Some(damaged)),
            invalid("page", ParamRule::Token),
        )
        .await;
        refused(
            &mut c,
            &aliases_call(Some(Bytes(vec![1, 2, 3]))),
            invalid("page", ParamRule::Token),
        )
        .await;
        assert_eq!(all_aliases(&mut c).await, want);
    });
}

#[test]
fn an_alias_name_longer_than_a_message_is_listed_in_fragments() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| {
            // A page that asks for everything: only the message can cut it.
            config.reads.units.aliases = 1 << 24;
            // The write of the name comes in parts, each inside a message.
            short_messages(&mut config.limits.wire);
        });
        let (mut c, _) = host.client().await;
        put(&f, &mut c, 2, "zz", OTHER).await;
        // The name is too long for one message, so the write comes in parts.
        let long: &'static str = text_of(300_000, 'n');
        let cmd = Command::BranchAliasPut {
            name: long,
            expected: None,
            to: OTHER,
            intent: base(3, BranchId::MAIN, &[]).intent,
        };
        let request = RequestV1 {
            repo: f.repo,
            form: RequestForm::Command(CommandV1::new(AUTHOR, cmd).unwrap()),
        };
        let plan = UploadPlan::write(f.key(), [9; 16], &request).unwrap();
        match c.upload(&plan).await.unwrap() {
            Response::Result(Reply::WriteFinish(answer)) => {
                assert!(
                    matches!(answer.outcome, WriteOutcome::Receipt(_)),
                    "{answer:?}"
                );
            }
            other => panic!("expected a receipt, got {other:?}"),
        }
        let (rows, tokens) = {
            let first = alias_page(&mut c, None).await;
            alias_listing(&mut c, first).await
        };
        assert!(!tokens.is_empty(), "the name is more than a message");
        assert_eq!(
            rows,
            [
                ("main".to_string(), BranchId::MAIN),
                (long.to_string(), OTHER),
                ("zz".to_string(), OTHER),
            ]
        );
    });
}
// ------------------------------------------------- versions and references

/// The answer to any read, and every version it names.
async fn versions_of(peer: &mut Peer, call: &Call<'_>) -> Vec<Version> {
    match peer.call(call).await.unwrap() {
        Response::Result(Reply::TreeList(r)) => vec![r.version],
        Response::Result(Reply::TreeResolve(r)) => vec![r.version],
        Response::Result(Reply::ViewGet(r)) => vec![r.version],
        Response::Result(Reply::ViewCheckout(r)) => vec![r.version],
        Response::Result(Reply::HistoryList(r)) => vec![r.version],
        Response::Result(Reply::AnchorList(r)) => std::iter::once(r.version)
            .chain(r.anchors.into_iter().map(|a| a.frontier))
            .collect(),
        Response::Result(Reply::IdentityGrants(r)) => vec![r.version, r.governance],
        Response::Result(Reply::ViewInclusion(r)) => vec![r.version],
        Response::Error(Error::PathNotFound(d) | Error::PathNotADirectory(d)) => vec![d.version],
        other => panic!("expected a version, got {other:?}"),
    }
}

/// One call of every read that fixes a cut, each at `at` on `branch`.
fn every_read(branch: BranchId, at: At, doc: NodeId) -> Vec<(&'static str, Call<'static>)> {
    let resolve = |name: &'static str| {
        Call::TreeResolve(TreeResolve {
            branch,
            at: at.clone(),
            root: TreeRoot::Root,
            components: [name].into_iter().collect(),
            page: None,
        })
    };
    let view = ViewGet {
        branch,
        at: at.clone(),
        scope: Scope::Tree,
        page: None,
    };
    let checkout = ViewCheckout {
        branch,
        at: at.clone(),
        scope: Scope::Doc(doc),
        page: None,
    };
    vec![
        (
            "tree.list",
            Call::TreeList(TreeList {
                branch,
                at: at.clone(),
                parent: NodeId::ROOT,
                page: None,
            }),
        ),
        ("tree.resolve", resolve("a")),
        ("a path that is not there", resolve("zz")),
        ("view.get", Call::ViewGet(view)),
        ("view.checkout", Call::ViewCheckout(checkout)),
        (
            "history.list",
            Call::HistoryList(HistoryList {
                branch,
                at: at.clone(),
                doc,
                filter: None,
                page: None,
            }),
        ),
        ("anchor.list", anchors_call(branch, at.clone(), None, None)),
        (
            "identity.grants",
            Call::IdentityGrants(IdentityGrants {
                at: at.clone(),
                grantee: None,
                page: None,
            }),
        ),
        (
            "view.inclusion",
            Call::ViewInclusion(ViewInclusion {
                branch,
                at: at.clone(),
                ops: Vec::new(),
            }),
        ),
    ]
}

/// `anchor.list` takes its branch as a filter and, like `identity.grants`,
/// asks only that the heads are admitted (`docs/work/2-s2.md`, errata after
/// D52, "Versions by read type").
fn checks_the_branch(read: &str) -> bool {
    !matches!(read, "anchor.list" | "identity.grants")
}

async fn heads_of(peer: &mut Peer, fref: FrontierRef) -> Vec<OpId> {
    let call = Call::FrontierHeads(FrontierHeads {
        frontier_ref: fref,
        page: 0,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::FrontierHeads(r)) => r.heads,
        other => panic!("expected heads, got {other:?}"),
    }
}

#[test]
fn every_read_at_a_fixed_cut_gives_a_reference_that_keeps_naming_it() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let w = two_anchored_versions(&f, &mut c).await;
        let (mut other, _) = host.client().await;
        let mut seen = Vec::new();
        for (read, call) in every_read(BranchId::MAIN, At::Tip, w.doc) {
            for (i, version) in versions_of(&mut other, &call).await.into_iter().enumerate() {
                // The ref names the very set the fingerprint is of.
                let heads = heads_of(&mut other, version.frontier_ref).await;
                assert_eq!(heads.len() as u32, version.count, "{read}");
                assert_eq!(
                    deve_app::host::fingerprint(&heads),
                    version.fingerprint,
                    "{read}"
                );
                seen.push((read, i, version, heads));
            }
        }
        // The tip moves; every ref still names its cut.
        make(&f, &mut c, 9, NodeKind::Dir, NodeId::ROOT, "later", &[]).await;
        let mut again = 0;
        for (read, i, version, heads) in seen {
            assert_eq!(
                heads_of(&mut other, version.frontier_ref).await,
                heads,
                "{read}"
            );
            // A read's own version, used again by the same read, is that
            // version (errata, "Reuse"). An anchor's set is not its own.
            if read == "anchor.list" && i > 0 {
                continue;
            }
            let at = At::FrontierRef(version.frontier_ref);
            let call = every_read(BranchId::MAIN, at, w.doc)
                .into_iter()
                .find(|(name, _)| *name == read)
                .expect("the same read")
                .1;
            let first = versions_of(&mut other, &call).await.remove(0);
            assert_eq!(
                (first.count, first.fingerprint, first.frontier_ref),
                (version.count, version.fingerprint, version.frontier_ref),
                "{read}"
            );
            again += 1;
        }
        assert_eq!(again, 10, "each read, and the governance set too");
    });
}

#[test]
fn a_reference_is_a_set_that_each_read_checks_for_its_own_branch() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut c, _) = host.client().await;
        let doc = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        // A proposal's own document: the main view has never seen it.
        let cmd = Command::DocCreate {
            parent: NodeId::ROOT,
            base: base(3, OTHER, &[doc]),
            name: "b",
        };
        let theirs = write(&f, &mut c, 3, cmd).await.ops[0].op;
        let (mut other, _) = host.client().await;
        let listing = every_read(OTHER, At::Tip, node(doc)).remove(0).1;
        let mine = versions_of(&mut other, &listing).await.remove(0);
        assert_eq!(heads_of(&mut other, mine.frontier_ref).await, [theirs]);
        // A ref from one read is the version of another, on the same branch.
        let at = At::FrontierRef(mine.frontier_ref);
        for (read, call) in every_read(OTHER, at.clone(), node(doc)) {
            let version = versions_of(&mut other, &call).await.remove(0);
            assert_eq!(version.fingerprint, mine.fingerprint, "{read}");
        }
        // A read on another branch checks the set as it checks heads.
        for (read, call) in every_read(BranchId::MAIN, at, node(doc)) {
            if checks_the_branch(read) {
                refused(&mut other, &call, Error::UnknownBase(Empty {})).await;
            } else {
                let version = versions_of(&mut other, &call).await.remove(0);
                assert_eq!(version.fingerprint, mine.fingerprint, "{read}");
            }
        }
    });
}

#[test]
fn a_redo_is_listed_as_a_revert_whose_targets_are_cut_between_them() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| config.reads.units.history = 1);
        let (mut c, _) = host.client().await;
        let (doc, ops) = three_edits(&f, &mut c).await;
        // Undo the typing too, then redo both undos at once.
        let undo = Command::UndoIntent {
            base: base(6, BranchId::MAIN, &[ops[2]]),
            target_author: AUTHOR,
            target_intent: base(3, BranchId::MAIN, &[]).intent,
        };
        let second = write(&f, &mut c, 6, undo).await.ops[0].op;
        let targets = BTreeSet::from([ops[2], second]);
        let redo = Command::RedoOps {
            base: base(7, BranchId::MAIN, &[second]),
            targets: targets.clone(),
        };
        let redone = write(&f, &mut c, 7, redo).await.ops[0].op;
        let (_, rows, _) = whole_history(&mut c, At::Tip, doc, None).await;
        assert_eq!(rows.len(), 5);
        let last = &rows[4];
        assert_eq!(last.id, redone);
        assert_eq!(last.what, What::Revert(targets));
        // Page by page, no fragment of the row holds both targets.
        let mut pages = Pages::new(MOST_PAGES);
        let mut page = history(&mut c, At::Tip, doc, None, None).await;
        let at = At::FrontierRef(page.version.frontier_ref);
        let mut held = Vec::new();
        loop {
            for (row, more) in &page.fragments {
                if let (true, What::Revert(t)) = (row.id == redone, &row.what) {
                    held.push((t.len(), *more));
                }
            }
            pages.follow(page.next.as_ref());
            let Some(token) = page.next else { break };
            page = history(&mut c, at.clone(), doc, None, Some(token)).await;
        }
        held.retain(|&(targets, _)| targets > 0);
        assert_eq!(held, [(1, true), (1, false)]);
    });
}

#[test]
fn a_history_cursor_over_a_store_put_back_is_refused_and_the_listing_starts_again() {
    run(async {
        let f = Fixture::initialized();
        let ledger = f.store.join("ledger.redb");
        let before = f.base.path().join("before");
        let host = f.start();
        let (mut c, _) = host.client().await;
        let doc = make(&f, &mut c, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let typed = splice(&f, &mut c, 3, node(doc), doc, (0, 0), "one").await;
        drop(c);
        drop(host);
        // Copy only closed stores.
        std::fs::copy(&ledger, &before).unwrap();

        let host = f.start_with(|config, _| config.reads.units.history = 1);
        let (mut c, _) = host.client().await;
        let more = splice(&f, &mut c, 4, node(doc), typed, (0, 0), "two ").await;
        let first = history(&mut c, At::Tip, node(doc), None, None).await;
        let token = first.next.clone().expect("two rows");
        let heads = first.version.heads.clone().expect("a small set");
        assert_eq!(heads, [more]);
        drop(c);
        drop(host);
        std::fs::copy(&before, &ledger).unwrap();

        let host = f.start();
        let (mut c, _) = host.client().await;
        let set: Frontier = heads.iter().copied().collect();
        refused(
            &mut c,
            &history_call(At::Frontier(set.clone()), node(doc), None, Some(token)),
            Error::PageCursorInvalidFrontierUnknown(Empty {}),
        )
        .await;
        refused(
            &mut c,
            &history_call(At::Frontier(set), node(doc), None, None),
            Error::UnknownBase(Empty {}),
        )
        .await;
        let (version, rows, _) = whole_history(&mut c, At::Tip, node(doc), None).await;
        assert_eq!(version.heads.as_deref(), Some(&[typed][..]));
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [typed]);
    });
}
