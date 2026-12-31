//! P7 part 3: the reads of the CLI, with the product binary and a host that a raw client
//! of the test asks too.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT,
    cli::{
        Untouched, ask, done, everything, failed_line, listed, refused_as, result, root, said,
        terminal,
    },
    deve,
    host::{
        Host, command,
        grant::{AUTHOR, grant_op, signed},
        run,
    },
    pages::{MOST_PAGES, Pages},
    reads::{Peer, committed, make, namesakes, node, splice},
    relay::{Fate, Seen, answered, behind},
    writes::Gate,
};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, NodeKind, OpId, Payload, Revocation,
    RevocationReason,
    json::Encode,
    request::{Command, CommandBase, EditInput, Splice},
    wire::*,
};
use deve_protocol::client::{Response, fingerprint};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::Read,
    os::fd::OwnedFd,
    process::{Command as Process, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

/// `run`, with the CLI built before its clock starts.
fn with_cli(test: impl Future<Output = ()>) {
    deve();
    run(test);
}

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

fn base(n: u16, heads: &[OpId]) -> CommandBase {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    CommandBase {
        branch: BranchId::MAIN,
        base: heads.iter().copied().collect(),
        intent: IntentId(id),
    }
}

/// Run a command as request `n`.
async fn write(f: &Fixture, peer: &mut Peer, n: u16, command_: Command<'static>) {
    let mut call = command(f, 0, command_);
    call.request_id[..2].copy_from_slice(&n.to_be_bytes());
    match peer.call(&Call::Command(call)).await.unwrap() {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(receipt),
            ..
        })) => assert_eq!(receipt.state, ReceiptState::Committed, "{receipt:?}"),
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// Run a command that makes one op as request `n`, and its op.
async fn op(f: &Fixture, peer: &mut Peer, n: u16, command_: Command<'static>) -> OpId {
    let mut call = command(f, 0, command_);
    call.request_id[..2].copy_from_slice(&n.to_be_bytes());
    committed(peer.call(&Call::Command(call)).await.unwrap())
}

const TEXT: &str = "one \u{1b}[31mline\nand\ta second, which is longer than a page";

const PROPOSALS: [BranchId; 2] = [BranchId([0x51; 16]), BranchId([0x52; 16])];

/// What the tests read: a directory, a document with every kind of history, two anchors of
/// one name, two aliases, three grants and a revocation.
struct Notebook {
    /// One for every proposal, one for two, that one's revocation, and one for every
    /// proposal with two authors.
    grants: [OpId; 4],
    notes: OpId,
    /// The document's ops: an insertion, a deletion, its undo and the undo's.
    ops: [OpId; 4],
    anchors: [OpId; 2],
}

async fn notebook(f: &Fixture, peer: &mut Peer) -> Notebook {
    let dir = make(f, peer, 2, NodeKind::Dir, NodeId::ROOT, "a\nb", &[]).await;
    let notes = make(f, peer, 3, NodeKind::Doc, NodeId::ROOT, "notes", &[dir]).await;
    let inserted = splice(f, peer, 4, node(notes), notes, (0, 0), TEXT).await;
    let deleted = splice(f, peer, 5, node(notes), inserted, (0, 4), "").await;
    let undo = Command::UndoIntent {
        base: base(6, &[deleted]),
        target_author: AUTHOR,
        target_intent: base(5, &[]).intent,
    };
    let undone = op(f, peer, 6, undo).await;
    let redo = Command::RedoOps {
        base: base(7, &[undone]),
        targets: [undone].into(),
    };
    let redone = op(f, peer, 7, redo).await;
    let mut anchors = Vec::new();
    for (n, at, message) in [(8, inserted, "first\nof two"), (9, redone, "")] {
        let anchor = Command::AnchorCreate {
            base: base(n, &[at]),
            name: "v\u{202e}1",
            message,
        };
        anchors.push(op(f, peer, n, anchor).await);
    }
    for (n, name) in [(10, "work"), (11, "a\nb")] {
        let put = Command::BranchAliasPut {
            name,
            expected: None,
            to: BranchId([n as u8; 16]),
            intent: base(n, &[]).intent,
        };
        write(f, peer, n, put).await;
    }
    let mut grant = grant_op(f.repo, f.key(), 20, [f.genesis()].into());
    if let Payload::Grant(grant) = &mut grant.payload {
        grant.label = "la\u{1b}ptop".into();
        grant.authors[0].label = "Al\nice".into();
        grant.proposals = deve_model::ProposalScope::List(PROPOSALS.into());
    }
    let grant = Call::EntrySubmit(f.entry(20, &signed(&grant)));
    let grant = committed(peer.call(&grant).await.unwrap());
    let mut revocation = grant_op(f.repo, f.key(), 21, [grant].into());
    revocation.payload = Payload::Revocation(Revocation {
        grant,
        reason: RevocationReason::Revoked,
    });
    let revocation = Call::EntrySubmit(f.entry(21, &signed(&revocation)));
    let revocation = committed(peer.call(&revocation).await.unwrap());
    let mut wide = grant_op(f.repo, f.key(), 22, [revocation].into());
    if let Payload::Grant(grant) = &mut wide.payload {
        let mut second = grant.authors[0].clone();
        second.actor = ActorId([4; 32]);
        grant.authors.push(second);
    }
    let wide = Call::EntrySubmit(f.entry(22, &signed(&wide)));
    let wide = committed(peer.call(&wide).await.unwrap());
    Notebook {
        grants: [f.genesis(), grant, revocation, wide],
        notes,
        ops: [inserted, deleted, undone, redone],
        anchors: anchors.try_into().unwrap(),
    }
}

type AnyCall = Box<dyn Fn(At, Option<Token>) -> Call<'static>>;

/// One listing: its command, the same call by hand, how many pages it has at least, and a
/// part of what people read.
struct Case<'a> {
    words: &'a [&'a str],
    args: Vec<&'a str>,
    call: AnyCall,
    pages: usize,
    part: &'a str,
}

/// Every page as the wire has it, read by the test's own client.
async fn raw(peer: &mut Peer, call: &AnyCall) -> Vec<Value> {
    let (mut at, mut page) = (At::Tip, None);
    let mut seen = Pages::new(MOST_PAGES);
    let mut found = Vec::new();
    loop {
        let (text, next, held) = match peer.call(&call(at.clone(), page.take())).await.unwrap() {
            Response::Result(reply) => {
                let (next, held) = match &reply {
                    Reply::TreeList(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::ViewGet(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::ViewCheckout(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::HistoryList(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::AnchorList(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::IdentityGrants(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::BranchAliasList(r) => (&r.next, None),
                    other => panic!("{other:?}"),
                };
                (reply.to_json(), next.clone(), held)
            }
            other => panic!("{other:?}"),
        };
        found.push(serde_json::from_str(&text).unwrap());
        seen.follow(next.as_ref());
        if next.is_none() {
            return found;
        }
        page = next;
        at = held.map_or(At::Tip, At::FrontierRef);
    }
}

/// Without the references, which are the host's own and differ from read to read.
fn without_refs(mut value: Value) -> Value {
    match &mut value {
        Value::Object(members) => {
            members.remove("frontier_ref");
            for member in members.values_mut() {
                *member = without_refs(member.take());
            }
        }
        Value::Array(items) => {
            for item in items {
                *item = without_refs(item.take());
            }
        }
        _ => {}
    }
    value
}

fn heads(at: &Frontier) -> String {
    let heads: Vec<_> = at.iter().map(id).collect();
    format!("heads:{}", heads.join(","))
}

#[test]
fn every_listing_is_what_a_raw_client_reads() {
    with_cli(async {
        let f = Fixture::initialized();
        // Every listing has several pages, and most rows several fragments.
        let host = f.start_with(|config, _| {
            let units = &mut config.reads.units;
            (units.grants, units.nodes, units.view) = (1, 1, 7);
            (units.history, units.anchors, units.aliases) = (3, 1, 2);
        });
        let (mut peer, _) = host.client().await;
        let book = notebook(&f, &mut peer).await;
        let doc = node(book.notes);
        let branch = BranchId::MAIN;
        let history = |author: Option<ActorId>, intent: Option<IntentId>| -> AnyCall {
            Box::new(move |at, page| {
                Call::HistoryList(HistoryList {
                    branch,
                    at,
                    doc,
                    filter: Some(HistoryFilter { author, intent }),
                    page,
                })
            })
        };
        let anchors = |name: Option<&'static str>| -> AnyCall {
            Box::new(move |at, page| {
                Call::AnchorList(AnchorList {
                    branch,
                    at,
                    name: name.map(Into::into),
                    page,
                })
            })
        };
        let view = |scope: Scope| -> AnyCall {
            Box::new(move |at, page| {
                Call::ViewGet(ViewGet {
                    branch,
                    at,
                    scope: scope.clone(),
                    page,
                })
            })
        };
        let grants = |grantee| -> AnyCall {
            Box::new(move |at, page| Call::IdentityGrants(IdentityGrants { at, grantee, page }))
        };
        let tree: AnyCall = Box::new(move |at, page| {
            Call::TreeList(TreeList {
                branch,
                at,
                parent: NodeId::ROOT,
                page,
            })
        });
        let aliases: AnyCall = Box::new(|_, page| Call::BranchAliasList(BranchAliasList { page }));
        let (key, nobody) = (f.key(), ActorId([0x77; 32]));
        let intent = base(5, &[]).intent;
        let (key_text, author, nobody_text, intent_text) =
            (id(key), id(AUTHOR), id(nobody), id(intent));
        let inserted = id(book.ops[0]);
        let whole = "  one \\u{1b}[31mline\\nand\\ta second, which is longer than a page\n";
        let on_notes = |more: &[&'static str]| [&["--path", "/notes"], more].concat();
        let case = |words, args, call, pages, part| Case {
            words,
            args,
            call,
            pages,
            part,
        };
        let cases = [
            case(&["tree", "list"], vec![], tree, 2, "/notes'"),
            case(
                &["view"],
                on_notes(&[]),
                view(Scope::Doc(doc)),
                5,
                "and\ta second, which is longer than a page",
            ),
            case(&["view"], vec!["--tree"], view(Scope::Tree), 1, "a%0Ab"),
            case(
                &["view"],
                vec!["--repository"],
                view(Scope::Repository),
                5,
                "which is longer than a page",
            ),
            case(&["history"], on_notes(&[]), history(None, None), 5, whole),
            case(
                &["history"],
                vec!["--path", "/notes", "--author", &author],
                history(Some(AUTHOR), None),
                5,
                &inserted,
            ),
            case(
                &["history"],
                vec!["--path", "/notes", "--author", &nobody_text],
                history(Some(nobody), None),
                1,
                "version: heads:",
            ),
            case(
                &["history"],
                vec!["--path", "/notes", "--intent", &intent_text],
                history(None, Some(intent)),
                1,
                "delete 4 at 0",
            ),
            case(&["anchor", "list"], vec![], anchors(None), 2, "v\\u{202e}1"),
            case(
                &["anchor", "list"],
                vec!["--name", "v\u{202e}1"],
                anchors(Some("v\u{202e}1")),
                2,
                "first\\nof two",
            ),
            case(
                &["anchor", "list"],
                vec!["--name", "v1"],
                anchors(Some("v1")),
                1,
                "version: heads:",
            ),
            case(&["branch", "list"], vec![], aliases, 3, " a\\nb\n"),
            case(
                &["identity", "grants"],
                vec![],
                grants(None),
                2,
                " Al\\nice\n",
            ),
            case(
                &["identity", "grants"],
                vec!["--grantee", &key_text],
                grants(Some(key)),
                2,
                " la\\u{1b}ptop\n",
            ),
        ];
        for case in cases {
            let Case {
                words,
                mut args,
                call,
                pages,
                part,
            } = case;
            let expected = raw(&mut peer, &call).await;
            // Read at that version, where there is one: the aliases have none.
            let at = expected[0]["version"]["heads"].as_array().map(|heads| {
                let heads: Vec<_> = heads.iter().map(|head| head.as_str().unwrap()).collect();
                format!("heads:{}", heads.join(","))
            });
            if let Some(at) = &at {
                args.extend(["--at", at]);
            }
            assert!(
                expected.len() >= pages,
                "{words:?}: {} pages",
                expected.len()
            );
            let given = listed(ask(&f, words, &args));
            // The references are the host's own, and each leads to the same version.
            let mut held = BTreeSet::new();
            for page in given.iter().filter(|_| at.is_some()) {
                held.insert(page["version"]["frontier_ref"].as_str().unwrap());
            }
            for held in &held {
                let held = format!("ref:{held}");
                let mut again = args.clone();
                *again.last_mut().unwrap() = &held;
                let again = listed(ask(&f, words, &again));
                assert_eq!(
                    again.into_iter().map(without_refs).collect::<Vec<_>>(),
                    given.iter().cloned().map(without_refs).collect::<Vec<_>>(),
                    "{words:?} {args:?}"
                );
            }
            assert_eq!(held.is_empty(), at.is_none());
            assert_eq!(
                given.into_iter().map(without_refs).collect::<Vec<_>>(),
                expected.into_iter().map(without_refs).collect::<Vec<_>>(),
                "{words:?} {args:?}"
            );
            let text = done(ask(&f, words, &args));
            assert!(text.contains(part), "{part:?} is not in {text}");
        }

        // People read each op once, however many fragments it came in.
        let text = done(ask(&f, &["history"], &["--path", "/notes"]));
        for op in book.ops {
            let row = format!("\n{} ", id(op));
            assert_eq!(text.matches(&row).count(), 1, "{text}");
        }
        assert!(text.contains(&format!("undo {intent_text} of {author}\n")));
        assert!(
            text.contains(&format!("  of {}\n", id(book.ops[2]))),
            "{text}"
        );
        // Each grant once too, with all that came in its fragments.
        let text = done(ask(&f, &["identity", "grants"], &[]));
        let [first, second, revocation, third] = book.grants.map(id);
        for part in [
            format!("\n{first} grants {key_text} "),
            format!("\n{second} grants {key_text} "),
            format!("\n{revocation} revokes {second} revoked\n"),
            format!("\n{third} grants {key_text} "),
            format!("  author {} person ", id(ActorId([4; 32]))),
            format!("  proposal branch {}\n", id(PROPOSALS[0])),
            format!("  proposal branch {}\n", id(PROPOSALS[1])),
        ] {
            assert_eq!(text.matches(&part).count(), 1, "{part:?}: {text}");
        }
        assert_eq!(
            text.matches("  every proposal branch\n").count(),
            2,
            "{text}"
        );
        // And an anchor is what `--at` takes.
        let text = done(ask(&f, &["anchor", "list"], &[]));
        let at_first = format!("anchor:{}", id(book.anchors[0]));
        assert!(text.contains(&at_first), "{text}");
        let old = done(ask(&f, &["view"], &["--path", "/notes", "--at", &at_first]));
        assert!(old.ends_with(&format!("\n\n{TEXT}")), "{old}");
        let new = done(ask(&f, &["view"], &["--path", "/notes"]));
        assert!(new.ends_with(&format!("\n\n{}", &TEXT[4..])), "{new}");
        assert!(new.starts_with(&format!("version: heads:{}\n", id(book.ops[3]))));
    });
}

/// `cli_path_inputs`.
#[test]
fn a_node_has_two_spellings_and_an_id() {
    with_cli(async {
        let f = Fixture::initialized();
        {
            // A refused path is found before anyone is asked.
            let endpoint = Untouched::new(&f);
            let before = everything(f.base.path());
            for (option, text) in [
                ("--path", "a"),
                ("--path", "/a//b"),
                ("--path", "/a/"),
                ("--path", "/./a"),
                ("--path-encoded", "/lit%2F"),
                ("--path-encoded", "/a%0"),
                ("--path-encoded", "/%FF"),
            ] {
                for words in [&["tree", "list"][..], &["tree", "resolve"], &["history"]] {
                    let mut json = ask(&f, words, &[option, text]);
                    json.arg("--json");
                    let (exit, line, message) = failed_line(json);
                    assert_eq!((exit, &line["error"]), (2, &json!({"code": "InvalidPath"})));
                    let (exit, out, err) = said(ask(&f, words, &[option, text]));
                    assert_eq!((exit, &out[..]), (2, ""));
                    let words = words.join(" ");
                    assert_eq!(err, format!("deve {words}: InvalidPath\n{message}\n"));
                }
            }
            assert_eq!(everything(f.base.path()), before);
            endpoint.check();
            std::fs::remove_file(f.socket()).unwrap();
        }
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let dir = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "lit%2F", &[]).await;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, node(dir), "100%25", &[dir]).await;
        for (option, text) in [
            ("--path", "/lit%2F/100%25"),
            ("--path-encoded", "/lit%252F/100%2525"),
        ] {
            let found = result(ask(&f, &["tree", "resolve"], &[option, text]));
            assert_eq!(found["id"], json!(id(doc)), "{text}");
            assert_eq!(found["kind"], json!("doc"));
            let version = format!("heads:{}", found["version"]["heads"][0].as_str().unwrap());
            assert_eq!(
                done(ask(&f, &["tree", "resolve"], &[option, text])),
                format!("version: {version}\nid: {}\nkind: doc\n", id(doc))
            );
        }

        // A name that is the text of an ID, and an ID that nothing has.
        let unknown = "ab".repeat(32);
        let named = make(
            &f,
            &mut peer,
            4,
            NodeKind::Dir,
            NodeId::ROOT,
            unknown.clone().leak(),
            &[dir],
        )
        .await;
        make(
            &f,
            &mut peer,
            5,
            NodeKind::Doc,
            node(named),
            "in it",
            &[named],
        )
        .await;
        let listing = |args: &[&str]| -> Vec<String> {
            let pages = listed(ask(&f, &["tree", "list"], args));
            let nodes = pages
                .iter()
                .flat_map(|page| page["nodes"].as_array().unwrap());
            nodes
                .map(|node| node["name"].as_str().unwrap().to_owned())
                .collect()
        };
        let path = format!("/{unknown}");
        assert_eq!(listing(&["--path", &path]), ["in it"]);
        assert_eq!(listing(&["--id", &id(named)]), ["in it"]);
        assert!(listing(&["--id", &unknown]).is_empty());
        assert_eq!(listing(&[]), [&unknown, "lit%2F"]);
        assert!(listing(&["--trash"]).is_empty());
        // Nor for a document: here is one with a text, whose name is the same ID.
        let named = make(
            &f,
            &mut peer,
            6,
            NodeKind::Doc,
            node(named),
            unknown.clone().leak(),
            &[named],
        )
        .await;
        splice(&f, &mut peer, 7, node(named), named, (0, 0), "its text").await;
        let path = format!("/{unknown}/{unknown}");
        for words in [["view"], ["checkout"], ["history"]] {
            let text = done(ask(&f, &words, &["--path", &path]));
            assert!(text.contains("its text"), "{text}");
            let text = done(ask(&f, &words, &["--id", &unknown]));
            assert!(!text.contains("its text"), "{text}");
        }

        // Where a path ends too early, and where it goes on below a document.
        for (path, code, component) in [
            ("/lit%2F/none", "PathNotFound", 1),
            ("/lit%2F/100%25/x", "PathNotADirectory", 2),
        ] {
            for words in [&["tree", "resolve"][..], &["tree", "list"], &["view"]] {
                let mut json = ask(&f, words, &["--path", path]);
                json.arg("--json");
                let (exit, line, _) = failed_line(json);
                assert_eq!((exit, &line["error"]["code"]), (1, &json!(code)));
                assert_eq!(line["error"]["detail"]["component"], json!(component));
                let said = refused_as(ask(&f, words, &["--path", path]), &words.join(" "), code);
                assert!(
                    said.starts_with(&format!("component {component} ")),
                    "{said}"
                );
            }
        }
        assert!(!root(&f).exists(), "a read creates nothing");
    });
}

/// A document is not listed, and a directory has no text.
#[test]
fn a_path_to_the_wrong_kind_of_node_is_refused() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let dir = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, NodeId::ROOT, "doc", &[dir]).await;
        for (words, path, code) in [
            (&["tree", "list"][..], "/doc", "PathNotADirectory"),
            (&["view"], "/dir", "PathNotADocument"),
            (&["view"], "/", "PathNotADocument"),
            (&["checkout"], "/dir", "PathNotADocument"),
            (&["history"], "/dir", "PathNotADocument"),
        ] {
            refused_as(ask(&f, words, &["--path", path]), &words.join(" "), code);
        }
        // An ID says nothing about its node, and nobody else does (D105).
        let pages = listed(ask(&f, &["tree", "list"], &["--id", &id(doc)]));
        assert_eq!(pages[0]["nodes"], json!([]));
        let pages = listed(ask(&f, &["view"], &["--id", &id(dir)]));
        assert_eq!(pages[0]["parts"][0]["doc"]["text"], json!(""));
    });
}

/// `cli_name_output`.
#[test]
fn a_name_is_printed_as_a_path_that_leads_back() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let names = [
            "a\nb",
            "a%0Ab",
            "\u{1b}[2J",
            "\u{202e}cod.exe",
            "\u{9b}31m",
            "it's; \"$HOME\" `x`",
            "plain",
        ];
        let dir = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "\r in", &[]).await;
        let mut nodes = Vec::new();
        let mut last = dir;
        for (n, name) in (3..).zip(names) {
            last = make(&f, &mut peer, n, NodeKind::Doc, node(dir), name, &[last]).await;
            nodes.push(id(last));
        }
        // One of each in the trash too.
        for (n, name) in (30..).zip(names) {
            last = make(&f, &mut peer, n, NodeKind::Doc, NodeId::ROOT, name, &[last]).await;
            nodes.push(id(last));
            let delete = Command::TreeDelete {
                node: node(last),
                base: base(n + 20, &[last]),
            };
            last = op(&f, &mut peer, n + 20, delete).await;
        }
        let mut found = BTreeSet::new();
        for args in [&["--path", "/\r in"][..], &["--id", &id(dir)], &["--trash"]] {
            let text = done(ask(&f, &["tree", "list"], args));
            let raw =
                |c: char| (c.is_control() && c != '\n') || ('\u{202a}'..='\u{202e}').contains(&c);
            assert!(!text.contains(raw), "{text:?}");
            let mut lines = text.lines();
            assert!(lines.next().unwrap().starts_with("version: heads:"));
            assert_eq!(lines.clone().count(), names.len(), "{text}");
            for line in lines {
                let [kind, node, named] = line.splitn(3, ' ').collect::<Vec<_>>()[..] else {
                    panic!("{line}")
                };
                assert_eq!(kind, "doc");
                // Below an ID there is no path, only the ID.
                if args[0] == "--id" {
                    assert!(!named.contains("--path"), "{line}");
                    continue;
                }
                // Pasted into a shell, it leads to the same node.
                let resolve = ask(&f, &["tree", "resolve"], &[]);
                let mut shell = Process::new("/bin/sh");
                shell
                    .env_clear()
                    .args(["-c", &format!("exec \"$0\" \"$@\" {named}")])
                    .arg(resolve.get_program())
                    .args(resolve.get_args());
                assert_eq!(result(shell)["id"], json!(node), "{line}");
                found.insert(node.to_owned());
            }
        }
        assert_eq!(found, nodes.into_iter().collect());

        // A view of the tree has the names alone.
        let text = done(ask(&f, &["view"], &["--tree"]));
        assert!(text.contains(&format!(
            "dir {} in {} %0D%20in\n",
            id(dir),
            id(NodeId::ROOT)
        )));
        assert!(
            !text.contains(['\r', '\u{1b}', '\u{202e}', '\u{9b}']),
            "{text:?}"
        );
    });
}

#[test]
fn an_ambiguous_path_names_every_node_it_found() {
    with_cli(async {
        let f = Fixture::initialized();
        let first = {
            let host = f.start();
            let (mut peer, _) = host.client().await;
            make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "same", &[]).await
        };
        let kinds = [NodeKind::Dir, NodeKind::Doc];
        let entries = namesakes(&f, first, &kinds, 20);
        // The host's answer has room for one of them.
        let host = f.start_with(|config, _| config.reads.units.nodes = 1);
        let (mut peer, _) = host.client().await;
        let mut found = vec![(id(first), "doc")];
        for (entry, kind) in entries.into_iter().zip(["dir", "doc"]) {
            let op = committed(peer.call(&Call::EntrySubmit(entry)).await.unwrap());
            found.push((id(op), kind));
        }
        found.sort();
        let resolve = |json: &[&str]| {
            let mut command = ask(&f, &["tree", "resolve"], &["--path", "/same"]);
            command.args(json);
            command
        };
        let list: Vec<_> = found
            .iter()
            .map(|(id, kind)| format!("{kind} {id}"))
            .collect();
        assert_eq!(
            refused_as(resolve(&[]), "tree resolve", "AmbiguousPath"),
            format!(
                "component 0 of the path names {}: go on with the ID of one of them\n",
                list.join(", ")
            )
        );
        let (exit, line, message) = failed_line(resolve(&["--json"]));
        let list: Vec<_> = found
            .iter()
            .map(|(id, kind)| json!({"id": id, "kind": kind}))
            .collect();
        assert_eq!(exit, 1);
        // Programs get the host's answer as it is, and in it where the next ones are.
        assert_eq!(line["error"]["detail"]["candidates"], json!(list[..1]));
        assert!(line["error"]["detail"]["next"].is_string(), "{line}");
        for (id, _) in &found {
            assert!(message.contains(id), "{message}");
        }

        // A name that leads to none of them is shown with the way to each, also where they
        // come on different pages.
        let other = make(
            &f,
            &mut peer,
            9,
            NodeKind::Doc,
            NodeId::ROOT,
            "single",
            &[first],
        )
        .await;
        let mut expected: Vec<_> = found
            .iter()
            .map(|(id, kind)| format!("{kind} {id} same --id {id}"))
            .collect();
        expected.push(format!("doc {} --path-encoded '/single'", id(other)));
        let text = done(ask(&f, &["tree", "list"], &[]));
        assert_eq!(text.lines().skip(1).collect::<Vec<_>>(), expected);
        for (id, kind) in &found {
            let words = match *kind {
                "dir" => &["tree", "list"][..],
                _ => &["view"],
            };
            done(ask(&f, words, &["--id", id]));
        }
    });
}

#[test]
fn a_branch_is_found_by_its_name() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let other = BranchId([0x42; 16]);
        let put = Command::BranchAliasPut {
            name: "work",
            expected: None,
            to: other,
            intent: IntentId([9; 16]),
        };
        write(&f, &mut peer, 9, put).await;
        let root = NodeId::ROOT;
        let doc = make(&f, &mut peer, 2, NodeKind::Doc, root, "on main", &[]).await;
        let text = splice(&f, &mut peer, 3, node(doc), doc, (0, 0), "main's").await;
        let edit = Command::DocEdit {
            doc: node(doc),
            base: CommandBase {
                branch: other,
                ..base(4, &[text])
            },
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 4,
                text: "work",
            }]),
        };
        op(&f, &mut peer, 4, edit).await;
        for (branch, text) in [("main", "main's"), ("work", "work's")] {
            let args = ["--path", "/on main", "--branch", branch];
            assert_eq!(done(ask(&f, &["checkout"], &args)), text);
            let history = done(ask(&f, &["history"], &args));
            assert_eq!(history.contains("  work\n"), branch == "work", "{history}");
        }
        for (name, branch) in [("work", other), ("main", BranchId::MAIN)] {
            assert_eq!(
                result(ask(&f, &["branch", "resolve"], &[name])),
                json!({"branch": id(branch)})
            );
            assert_eq!(
                done(ask(&f, &["branch", "resolve"], &[name])),
                format!("id: {}\n", id(branch))
            );
        }
        // The branch is part of every question about its nodes.
        let on = |args: &[&str]| {
            let mut json = ask(&f, &["tree", "resolve"], &["--path", "/on main"]);
            json.args(args).arg("--json");
            failed_line_or_done(json)
        };
        assert_eq!(on(&[]), "done");
        assert_eq!(on(&["--branch", "main"]), "done");
        assert_eq!(on(&["--branch-id", &id(BranchId::MAIN)]), "done");
        assert_eq!(on(&["--branch", "Work"]), "BranchNotFound");
        assert_eq!(on(&["--branch", &id(other)]), "BranchNotFound");
        let missing = ask(&f, &["branch", "resolve"], &["no\u{1b}ne"]);
        let said = refused_as(missing, "branch resolve", "BranchNotFound");
        assert!(!said.contains('\u{1b}') && said.contains("ne"), "{said:?}");
    });
}

/// `done`, or the code.
fn failed_line_or_done(command: Process) -> String {
    let (_, out, _) = said(command);
    let line: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    match line["error"]["code"].as_str() {
        Some(code) => code.to_owned(),
        None => line["outcome"].as_str().unwrap().to_owned(),
    }
}

/// The host's answer to `call`, made up.
fn replied(call: &Value, result: &Value) -> Fate {
    Fate::Say(json!({"jsonrpc": "2.0", "id": call["id"], "result": result}).to_string())
}

/// `behind`, and the host drops the version before each later page of a view for which the
/// plan says so.
fn dropping(f: &mut Fixture) -> (Fixture, Seen, Arc<Mutex<Vec<bool>>>) {
    let plan = Arc::new(Mutex::new(Vec::new()));
    let next = plan.clone();
    let (front, seen) = behind(f, move |text| {
        let later_page = text.contains("\"view.") && text.contains("\"page\"");
        match later_page && next.lock().unwrap().pop() == Some(true) {
            true => answered(text, &Error::FrontierRefExpired(Empty {})),
            false => Fate::Pass,
        }
    });
    (front, seen, plan)
}

/// A document's ID and its text.
type Doc = (String, String);

/// Seventy documents, each with a text of its own that is a head.
struct Seventy {
    heads: Vec<OpId>,
    /// The tree's one head, which is below one of the others.
    tree: OpId,
    /// In the order of their IDs, as a host sends them.
    docs: Vec<Doc>,
}

impl Seventy {
    async fn new(f: &Fixture, peer: &mut Peer) -> Self {
        let (mut heads, mut docs) = (Vec::new(), Vec::new());
        let mut last = Vec::new();
        for n in 2..72 {
            let [name, text] = [format!("{n}"), format!("text {n}")].map(|text| &*text.leak());
            let doc = make(f, peer, n, NodeKind::Doc, NodeId::ROOT, name, &last).await;
            heads.push(splice(f, peer, n + 100, node(doc), doc, (0, 0), text).await);
            docs.push((id(doc), text.to_owned()));
            last = vec![doc];
        }
        docs.sort();
        Self {
            heads,
            tree: last[0],
            docs,
        }
    }

    /// Its version, as `--at` takes it.
    fn version(&self) -> String {
        heads(&self.heads.iter().copied().collect())
    }

    /// Have a host that holds three versions hold three others.
    async fn evict(&self, peer: &mut Peer) {
        for &head in &self.heads[..3] {
            let list = Call::TreeList(TreeList {
                branch: BranchId::MAIN,
                at: At::Frontier([head].into()),
                parent: NodeId::ROOT,
                page: None,
            });
            let answer = peer.call(&list).await.unwrap();
            assert!(matches!(answer, Response::Result(_)), "{answer:?}");
        }
    }
}

/// A host that holds three versions, and has a page end soon.
fn forgetful(f: &Fixture) -> Host<'_> {
    f.start_with(|config, _| {
        config.reads.units.view = 30;
        config.reads.versions.entries = 3;
    })
}

/// The documents of a read, each put together from its slices.
fn docs(pages: &[Value]) -> Vec<Doc> {
    let mut docs: Vec<Doc> = Vec::new();
    let pages = pages.iter();
    for part in pages.flat_map(|page| page["parts"].as_array().unwrap()) {
        let doc = &part["doc"];
        let (Some(id), Some(text)) = (doc["doc"].as_str(), doc["text"].as_str()) else {
            continue;
        };
        match docs.last_mut() {
            Some((last, so_far)) if last == id => so_far.push_str(text),
            _ => docs.push((id.to_owned(), text.to_owned())),
        }
    }
    docs
}

/// The host has really dropped it here, and what it was called before is gone for good.
#[test]
fn a_version_that_the_host_forgot_is_given_to_it_once() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::nth(&mut f, "view.get", 2);
        let host = forgetful(&f);
        let (mut peer, _) = host.client().await;
        let all = Seventy::new(&f, &mut peer).await;
        let version = all.version();
        let line = ask(&gate.front, &["view", "--repository"], &["--at", &version]);
        let reading = thread::spawn(move || listed(line));
        gate.arrived();
        all.evict(&mut peer).await;
        gate.open();
        let pages = reading.join().unwrap();
        assert!(pages.len() > 5, "{}", pages.len());
        assert_eq!(docs(&pages), all.docs);
        let methods = gate.seen.methods();
        let given = methods.iter().filter(|m| *m == "frontier.finish").count();
        assert_eq!(given, 2, "at the start, and once after that");
    });
}

/// What a checkout says it wrote is what `--at` reads again. By the end the host may have
/// dropped the reference of the first page.
#[test]
fn a_file_is_named_by_the_last_reference_to_its_version() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::nth(&mut f, "view.checkout", 2);
        let host = forgetful(&f);
        let (mut peer, _) = host.client().await;
        let all = Seventy::new(&f, &mut peer).await;
        let file = f.base.path().join("file");
        let mut line = ask(&gate.front, &["checkout"], &["--repository"]);
        line.arg("--output").arg(&file);
        let writing = thread::spawn(move || done(line));
        gate.arrived();
        all.evict(&mut peer).await;
        gate.open();
        let said = writing.join().unwrap();
        let version = said.strip_prefix("version: ").unwrap().trim_end();
        assert!(version.starts_with("ref:"), "{version}");
        let again = done(ask(&f, &["checkout"], &["--repository", "--at", version]));
        assert_eq!(again, std::fs::read_to_string(&file).unwrap());
    });
}

/// The calls before the first page name the version too, and the host can have dropped it
/// before each of them.
#[test]
fn a_version_is_named_again_before_the_first_page() {
    with_cli(async {
        for (dropped_before, words, options) in [
            ("view.inclusion", &["checkout"][..], &["--repository"][..]),
            ("view.checkout", &["checkout"], &["--repository"]),
            ("tree.resolve", &["checkout"], &["--tree"]),
            ("tree.resolve", &["tree", "resolve"], &["--path", "/5"]),
            ("view.get", &["view"], &["--path", "/5"]),
            ("history.list", &["history"], &["--path", "/5"]),
        ] {
            let mut f = Fixture::initialized();
            let gate = Gate::new(&mut f, dropped_before);
            let host = forgetful(&f);
            let (mut peer, _) = host.client().await;
            let all = Seventy::new(&f, &mut peer).await;
            let version = all.version();
            let line = |front: &Fixture| {
                let mut line = ask(front, words, options);
                line.args(["--at", &version]);
                line
            };
            let through = line(&gate.front);
            let reading = thread::spawn(move || done(through));
            gate.arrived();
            all.evict(&mut peer).await;
            gate.open();
            // The references differ.
            let named = |text: &str| text.starts_with("version: ref:");
            let rest = |text: String| match named(&text) {
                true => text.split_once('\n').unwrap().1.to_owned(),
                false => text,
            };
            let through = rest(reading.join().unwrap());
            assert_eq!(through, rest(done(line(&f))), "{dropped_before} {words:?}");
            let methods = gate.seen.methods();
            assert!(
                !methods.contains(&"frontier.heads".to_owned()),
                "they are known"
            );
        }
    });
}

/// The version of a tree is most often narrow, also where the one that the user named is
/// not. Then nothing is lost with the user's reference.
#[test]
fn a_listing_goes_on_without_the_reference_that_led_to_it() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::new(&mut f, "tree.list");
        let host = forgetful(&f);
        let (mut peer, _) = host.client().await;
        let all = Seventy::new(&f, &mut peer).await;
        let dir = make(
            &f,
            &mut peer,
            80,
            NodeKind::Dir,
            NodeId::ROOT,
            "d",
            &[all.tree],
        )
        .await;
        make(&f, &mut peer, 81, NodeKind::Doc, node(dir), "in it", &[dir]).await;
        let line = ask(&f, &["view"], &["--repository"]);
        let said = done(line);
        let version = said.lines().next().unwrap().strip_prefix("version: ");
        let version = version.unwrap();
        assert!(version.starts_with("ref:"), "{version}");
        let list = ask(
            &gate.front,
            &["tree", "list"],
            &["--path", "/d", "--at", version],
        );
        let listing = thread::spawn(move || listed(list));
        gate.arrived();
        all.evict(&mut peer).await;
        gate.open();
        let pages = listing.join().unwrap();
        assert_eq!(pages[0]["nodes"][0]["name"], json!("in it"));
        let gone = ask(&f, &["tree", "list"], &["--path", "/d", "--at", version]);
        refused_as(gone, "tree list", "FrontierRefExpired");
    });
}

#[test]
fn a_dropped_version_is_registered_again_if_its_heads_are_known() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen, plan) = dropping(&mut f);
        let drop = |pages: &[bool]| *plan.lock().unwrap() = pages.to_vec();
        let host = f.start_with(|config, _| config.reads.units.view = 100);
        let (mut peer, _) = host.client().await;
        let all = Seventy::new(&f, &mut peer).await;
        let at = all.version();
        let given = || {
            let methods = seen.methods();
            methods.iter().filter(|m| *m == "frontier.begin").count()
        };

        let view = ["view", "--repository"];
        // Each page is asked for again once, and the next may be dropped too.
        for plan in [&[true][..], &[true, false, true]] {
            let before = given();
            drop(plan);
            let pages = listed(ask(&front, &view, &["--at", &at]));
            assert!(pages.len() > 3, "{}", pages.len());
            assert_eq!(docs(&pages), all.docs);
            assert!(pages[0]["version"].get("heads").is_none(), "too wide");
            let drops = plan.iter().filter(|dropped| **dropped).count();
            assert_eq!(given() - before, 1 + drops, "given, and after each drop");
        }
        // One document of them by its path, whose own version is narrow.
        let text = done(ask(&front, &["view"], &["--path", "/5"]));
        assert!(
            text.starts_with("version: heads:") && text.ends_with("\n\ntext 5"),
            "{text}"
        );
        let text = done(ask(&front, &["checkout"], &["--path", "/5"]));
        assert_eq!(text, "text 5");
        let text = done(ask(&front, &["history"], &["--path", "/5"]));
        assert!(text.ends_with("\n  text 5\n"), "{text}");

        // A host that drops it each time is asked once more, and no further.
        let before = given();
        drop(&[true; 9]);
        let expired = |command| {
            let (exit, _, err) = said(command);
            assert_eq!(exit, 1);
            assert!(err.starts_with("deve view: FrontierRefExpired\n"), "{err}");
        };
        expired(ask(&front, &view, &["--at", &at]));
        assert_eq!(given() - before, 2);
        // The version is not the heads as given if one is below another. They are not given
        // to the host again then: its answer to that would not help, whatever it is.
        let wider = format!("{at},{}", id(all.tree));
        let before = given();
        drop(&[true]);
        expired(ask(&front, &view, &["--at", &wider]));
        assert_eq!(given() - before, 1);

        // An export has all its heads, whoever named its version (D107).
        let export = ["checkout", "--repository"];
        drop(&[]);
        let bytes = done(ask(&front, &export, &[]));
        let before = given();
        drop(&[true]);
        assert_eq!(done(ask(&front, &export, &[])), bytes);
        assert_eq!(given() - before, 1);

        // People get the reference, which `--at` takes while the host holds it.
        let text = done(ask(&front, &view, &[]));
        let version = text.lines().next().unwrap().strip_prefix("version: ");
        let version = version.unwrap();
        assert!(version.starts_with("ref:"), "{version}");
        assert_eq!(done(ask(&front, &view, &["--at", version])), text);
    });
}

#[test]
fn a_dropped_version_whose_heads_are_not_known_ends_the_read() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::nth(&mut f, "view.get", 2);
        let host = forgetful(&f);
        let (mut peer, _) = host.client().await;
        let all = Seventy::new(&f, &mut peer).await;
        let mut json = ask(&gate.front, &["view"], &["--repository"]);
        json.arg("--json");
        let reading = thread::spawn(move || said(json));
        gate.arrived();
        // It has more heads than a message names, so the reference is all there is.
        let second = gate.seen.calls().pop().unwrap();
        assert!(
            second["params"]["at"]["frontier_ref"].is_string(),
            "{second}"
        );
        all.evict(&mut peer).await;
        gate.open();
        // The page that came is there, and the end says that it is not all.
        let (exit, out, err) = reading.join().unwrap();
        assert_eq!((exit, &err[..]), (1, ""));
        let lines: Vec<Value> = out
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert!(lines[0]["page"]["parts"][0]["tree"].is_array(), "{out}");
        assert_eq!(lines[1]["error"]["code"], json!("FrontierRefExpired"));
        assert_eq!(lines[1]["outcome"], json!("refused"));
        let asked = gate.seen.methods();
        assert!(!asked.contains(&"frontier.begin".to_owned()), "{asked:?}");
    });
}

/// S2 §7: a path is looked up at one cut, and what it leads to is read there. Somebody else
/// gives the path to another node before each of the command's calls, one at a time.
#[test]
fn a_path_and_what_is_read_are_of_one_version() {
    with_cli(async {
        for words in [
            &["tree", "list"][..],
            &["view"],
            &["checkout"],
            &["history"],
        ] {
            let mut read_old = Vec::new();
            for stop in 0.. {
                let mut f = Fixture::initialized();
                let (reached, at) = mpsc::channel();
                let (go, gone) = mpsc::channel::<()>();
                let calls = Mutex::new((0, gone));
                let (front, _) = behind(&mut f, move |_| {
                    let mut calls = calls.lock().unwrap();
                    calls.0 += 1;
                    if calls.0 == stop + 1 {
                        reached.send(()).unwrap();
                        // Nobody holds the other end once the command is over.
                        let _ = calls.1.recv();
                    }
                    Fate::Pass
                });
                let host = f.start();
                let (mut peer, _) = host.client().await;
                let kind = match words {
                    ["tree", _] => NodeKind::Dir,
                    _ => NodeKind::Doc,
                };
                let old = holding(&f, &mut peer, 2, (kind, "the old"), &[]).await;
                // So the version of a document has a head of the tree beside its own.
                let root = NodeId::ROOT;
                let last = make(&f, &mut peer, 9, NodeKind::Doc, root, "c", &[old]).await;
                let first = ask(&front, words, &["--path", "/a"]);
                let reading = tokio::task::spawn_blocking(move || listed(first));
                let stopped = loop {
                    // In this order: a command that is over has sent all its calls.
                    let over = reading.is_finished();
                    match at.try_recv() {
                        Ok(()) => break true,
                        Err(_) if over => break false,
                        Err(_) => tokio::time::sleep(Duration::from_millis(2)).await,
                    }
                };
                if stopped {
                    let rename = Command::TreeRename {
                        node: node(old),
                        base: base(4, &[last]),
                        name: "b",
                    };
                    let renamed = op(&f, &mut peer, 4, rename).await;
                    holding(&f, &mut peer, 5, (kind, "the new"), &[renamed]).await;
                    go.send(()).unwrap();
                }
                let read = reading.await.unwrap();
                drop(go);
                let all = json!(read).to_string();
                let is_old = all.contains("the old");
                assert_ne!(is_old, all.contains("the new"), "{all}");
                let version = read[0]["version"]["heads"].as_array().unwrap();
                let version: Vec<_> = version.iter().map(|head| head.as_str().unwrap()).collect();
                let version = format!("heads:{}", version.join(","));
                let again = listed(ask(&front, words, &["--path", "/a", "--at", &version]));
                assert_eq!(
                    again.into_iter().map(without_refs).collect::<Vec<_>>(),
                    read.into_iter().map(without_refs).collect::<Vec<_>>(),
                    "{words:?}, changed before call {stop}"
                );
                if !stopped {
                    break;
                }
                read_old.push(is_old);
            }
            // Before the first call there is only the new one, and before the last one the
            // version is fixed.
            assert_eq!(read_old.first(), Some(&false), "{words:?}");
            assert_eq!(read_old.last(), Some(&true), "{words:?}");
        }
    });
}

/// A node `/a` with `text` in it: a directory's one entry, or a document's text. It takes
/// the numbers `n` and `n + 1`.
async fn holding(
    f: &Fixture,
    peer: &mut Peer,
    n: u16,
    (kind, text): (NodeKind, &'static str),
    after: &[OpId],
) -> OpId {
    let a = make(f, peer, n, kind, NodeId::ROOT, "a", after).await;
    match kind {
        NodeKind::Dir => make(f, peer, n + 1, NodeKind::Doc, node(a), text, &[a]).await,
        NodeKind::Doc => splice(f, peer, n + 1, node(a), a, (0, 0), text).await,
    };
    a
}

type Lie = Box<dyn Fn(&Value) -> Fate + Send>;

/// This answer to one method, and the host's own to every other.
fn instead_of(method: &'static str, lie: impl Fn(&Value) -> Fate + Send + 'static) -> Lie {
    Box::new(move |call| match call["method"] == method {
        true => lie(call),
        false => Fate::Pass,
    })
}

fn scripted_host(f: &mut Fixture) -> (Fixture, Arc<Mutex<Option<Lie>>>) {
    let script: Arc<Mutex<Option<Lie>>> = Arc::default();
    let source = script.clone();
    let (front, _) = behind(f, move |text| {
        let call: Value = serde_json::from_str(text).unwrap();
        source
            .lock()
            .unwrap()
            .as_ref()
            .map_or(Fate::Pass, |reply| reply(&call))
    });
    (front, script)
}

/// Replay a real listing with one chosen fragment changed, keyed by the
/// actual continuation tokens. All other traffic still goes to the host.
fn replay(method: &'static str, pages: Vec<Value>) -> Lie {
    instead_of(method, move |call| {
        let i = match call["params"].get("page") {
            None => 0,
            Some(token) => {
                1 + pages
                    .iter()
                    .position(|p| p.get("next") == Some(token))
                    .unwrap()
            }
        };
        replied(call, &pages[i])
    })
}

#[test]
fn a_grant_listing_keeps_its_governance_heads_across_pages() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, script) = scripted_host(&mut f);
        let host = f.start_with(|config, _| config.reads.units.grants = 1);
        let (mut peer, _) = host.client().await;
        let call: AnyCall = Box::new(|at, page| {
            Call::IdentityGrants(IdentityGrants {
                at,
                page,
                grantee: None,
            })
        });
        let earlier = raw(&mut peer, &call).await;
        let grant = grant_op(f.repo, f.key(), 20, [f.genesis()].into());
        let entry = Call::EntrySubmit(f.entry(20, &signed(&grant)));
        committed(peer.call(&entry).await.unwrap());
        let mut pages = raw(&mut peer, &call).await;
        assert!(pages.len() >= 2);
        let read = || ask(&front, &["identity", "grants"], &[]);

        // Simulate a new reference to the same heads. The host normally
        // reuses the old one while the version is resident.
        let old = &earlier[0]["governance"];
        assert_ne!(pages[1]["governance"]["fingerprint"], old["fingerprint"]);
        assert_eq!(pages[1]["governance"]["count"], old["count"]);
        let reference = &mut pages[1]["governance"]["frontier_ref"];
        let byte = u8::from(*reference == id([0_u8; 16]));
        *reference = json!(id([byte; 16]));
        *script.lock().unwrap() = Some(replay("identity.grants", pages.clone()));
        assert_eq!(listed(read()), pages);

        // The second page alone is valid, but its governance heads are older.
        pages[1]["governance"] = old.clone();
        *script.lock().unwrap() = Some(replay("identity.grants", pages.clone()));
        let mut json_read = read();
        json_read.arg("--json");
        let (exit, out, err) = said(json_read);
        assert_eq!((exit, err.as_str()), (1, ""), "{out}");
        let lines = out
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 2, "{out}");
        assert_eq!(lines[0]["page"], pages[0]);
        assert_eq!(lines[1]["error"]["code"], "HostIo");
    });
}

#[test]
fn a_continuation_cannot_change_the_author_of_inserted_text() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, script) = scripted_host(&mut f);
        let host = f.start_with(|config, _| config.reads.units.history = 1);
        let (mut peer, _) = host.client().await;
        let made = make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let doc = node(made);
        splice(&f, &mut peer, 3, doc, made, (0, 0), "甲乙").await;
        let call: AnyCall = Box::new(move |at, page| {
            Call::HistoryList(HistoryList {
                branch: BranchId::MAIN,
                at,
                doc,
                filter: None,
                page,
            })
        });
        let mut pages = raw(&mut peer, &call).await;
        let last = pages.len() - 1;
        assert_eq!(
            pages[last - 1]["rows"][0]["payload"]["insert"]["text"],
            "甲"
        );
        assert_eq!(pages[last]["rows"][0]["payload"]["insert"]["text"], "乙");
        assert_eq!(pages[last - 1]["rows"][0]["more"], true);
        let read = || ask(&front, &["history"], &["--id", &id(doc)]);
        *script.lock().unwrap() = Some(replay("history.list", pages.clone()));
        let good = done(read());
        assert!(good.contains("甲乙"), "{good}");
        assert_eq!(listed(read()), pages);

        let other = id(ActorId([9; 32]));
        assert_ne!(pages[last]["rows"][0]["author"], other);
        pages[last]["rows"][0]["author"] = json!(other);
        *script.lock().unwrap() = Some(replay("history.list", pages.clone()));
        let (exit, out, err) = said(read());
        assert_eq!(exit, 1, "{out}");
        assert!(err.starts_with("deve history: HostIo\n"), "{err}");
        assert!(out.contains('甲') && !out.contains('乙'), "{out}");
        let mut json_read = read();
        json_read.arg("--json");
        let (exit, out, err) = said(json_read);
        assert_eq!((exit, err.as_str()), (1, ""), "{out}");
        let mut lines = out
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        for page in &pages[..last] {
            assert_eq!(lines.next().unwrap()["page"], *page);
        }
        assert_eq!(lines.next().unwrap()["error"]["code"], "HostIo");
        assert_eq!(lines.next(), None);
    });
}

/// A command's words and options, what the host makes up, how many lines of the answer come
/// before the page that is wrong, the code, and a part of what is said.
type Wrong<'a> = (&'a [&'a str], &'a [&'a str], Lie, usize, &'a str, &'a str);

/// The CLI takes no page of another version, none that names itself as the next, and none
/// that was asked for and has nothing in it.
#[test]
fn a_host_that_pages_wrongly_is_not_followed() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, lie) = scripted_host(&mut f);
        let host = f.start_with(|config, _| {
            (config.reads.units.nodes, config.reads.units.aliases) = (1, 1);
        });
        let (mut peer, _) = host.client().await;
        let tree: AnyCall = Box::new(move |at, page| {
            Call::TreeList(TreeList {
                branch: BranchId::MAIN,
                at,
                parent: NodeId::ROOT,
                page,
            })
        });
        let a = make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let b = make(&f, &mut peer, 3, NodeKind::Doc, NodeId::ROOT, "b", &[a]).await;
        splice(&f, &mut peer, 5, node(b), b, (0, 0), "of b").await;
        let [first, earlier] = raw(&mut peer, &tree).await.try_into().unwrap();
        let text_of_b: AnyCall = Box::new(move |at, page| {
            Call::ViewCheckout(ViewCheckout {
                branch: BranchId::MAIN,
                at,
                scope: Scope::Doc(node(b)),
                page,
            })
        });
        let text_of_b = raw(&mut peer, &text_of_b).await.remove(0);
        let export: AnyCall = Box::new(move |at, page| {
            Call::ViewCheckout(ViewCheckout {
                branch: BranchId::MAIN,
                at,
                scope: Scope::Tree,
                page,
            })
        });
        let exported = raw(&mut peer, &export).await.remove(0);
        make(&f, &mut peer, 4, NodeKind::Doc, NodeId::ROOT, "c", &[b]).await;
        let now = raw(&mut peer, &tree).await;
        // The first row once more, and then the end.
        let mut twice = now[0].clone();
        twice.as_object_mut().unwrap().remove("next");
        let now = now[1].clone();
        // An export of a document that says nothing of it, or has the tree in it.
        let mut nothing = text_of_b.clone();
        nothing["parts"] = json!([]);
        let mut of_the_tree = text_of_b.clone();
        of_the_tree["parts"] = json!([{"tree": first["nodes"]}]);
        let instead = |page: Value| instead_of("view.checkout", move |call| replied(call, &page));
        let a_text = ["--id", &id(a)];
        let changed = |_: &Value, call: &Value| {
            let error = Error::PageCursorInvalidAliasesChanged(Empty {});
            answered(&call.to_string(), &error)
        };
        // A lie for each later page.
        let later = |lie: fn(&Value, &Value) -> Fate, page: Value| -> Lie {
            Box::new(move |call| match call["params"].get("page") {
                Some(_) => lie(&page, call),
                None => Fate::Pass,
            })
        };
        // The next page: as many heads more, or no row.
        let mut wider = now.clone();
        wider["version"].as_object_mut().unwrap().remove("heads");
        wider["version"]["count"] = json!(70);
        let mut empty = now.clone();
        empty["nodes"] = json!([]);
        empty.as_object_mut().unwrap().remove("next");
        // A file whose first page is good, and which the second one ends.
        let mut start = text_of_b.clone();
        start["next"] = first["next"].clone();
        let mut end = text_of_b.clone();
        end["parts"] = json!([]);
        let two_pages = move |call: &Value| {
            let later = call["params"].get("page").is_some();
            replied(call, if later { &end } else { &start })
        };
        let file = f.base.path().join("file");
        *lie.lock().unwrap() = Some(instead_of("view.checkout", two_pages));
        let mut to_a_file = ask(&front, &["checkout"], &["--id", &id(b)]);
        to_a_file.arg("--output").arg(&file);
        let why = refused_as(to_a_file, "checkout", "HostIo");
        assert!(why.contains("pages that do not fit together"), "{why}");
        assert!(!file.exists());

        let cases: [Wrong<'_>; 10] = [
            (
                &["tree", "list"],
                &[],
                later(|page, call| replied(call, page), wider),
                1,
                "HostIo",
                "a page at another version",
            ),
            (
                &["tree", "list"],
                &[],
                later(|page, call| replied(call, page), empty),
                1,
                "HostIo",
                "pages that do not fit together",
            ),
            (
                &["checkout"],
                &["--tree"],
                instead(exported),
                1,
                "HostIo",
                "a page at another version",
            ),
            (
                &["checkout"],
                &a_text,
                instead(text_of_b),
                0,
                "HostIo",
                "pages that do not fit together",
            ),
            (
                &["checkout"],
                &a_text,
                instead(nothing),
                0,
                "HostIo",
                "pages that do not fit together",
            ),
            (
                &["checkout"],
                &a_text,
                instead(of_the_tree),
                0,
                "HostIo",
                "pages that do not fit together",
            ),
            (
                &["tree", "list"],
                &[],
                later(|page, call| replied(call, page), earlier),
                1,
                "HostIo",
                "a page at another version",
            ),
            (
                &["tree", "list"],
                &[],
                later(|page, call| replied(call, page), twice),
                1,
                "HostIo",
                "pages that do not fit together",
            ),
            (
                &["tree", "list"],
                &[],
                later(
                    |page, call| {
                        let mut page = page.clone();
                        page["next"] = call["params"]["page"].clone();
                        replied(call, &page)
                    },
                    now,
                ),
                1,
                "HostIo",
                "pages that do not fit together",
            ),
            (
                &["branch", "list"],
                &[],
                later(changed, Value::Null),
                1,
                "PageCursorInvalid:AliasesChanged",
                "run the command again",
            ),
        ];
        for (words, args, made_up, before, code, part) in cases {
            let honest = done(ask(&f, words, args));
            *lie.lock().unwrap() = Some(made_up);
            let (exit, out, err) = said(ask(&front, words, args));
            assert_eq!(exit, 1, "{words:?}: {out}");
            // Nothing of that page is shown, and all of those before it. In a tree the last
            // row waits for the one after it.
            let shown: String = honest.split_inclusive('\n').take(before).collect();
            let shown = if words == ["branch", "list"] {
                &honest[..out.len()]
            } else {
                &shown
            };
            assert_eq!(out, shown, "{words:?} {part}");
            let first = format!("deve {}: {code}\n", words.join(" "));
            assert!(err.starts_with(&first) && err.contains(part), "{err}");
        }
    });
}

/// The nodes that an ambiguous path can mean come in pages, and all of them are of one
/// version. Without that version what is known is said, and any other error is the answer.
#[test]
fn a_host_that_pages_an_ambiguous_path_wrongly_is_not_followed() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lie: Arc<Mutex<Option<Lie>>> = Arc::default();
        let told = lie.clone();
        let (front, _) = behind(&mut f, move |text| {
            let call: Value = serde_json::from_str(text).unwrap();
            match (&*told.lock().unwrap(), call["params"].get("page")) {
                (Some(lie), Some(_)) => lie(&call),
                _ => Fate::Pass,
            }
        });
        let first = {
            let host = f.start();
            let (mut peer, _) = host.client().await;
            make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "same", &[]).await
        };
        let entries = namesakes(&f, first, &[NodeKind::Doc, NodeKind::Doc], 20);
        let host = f.start_with(|config, _| config.reads.units.nodes = 1);
        let (mut peer, _) = host.client().await;
        let mut found = vec![id(first)];
        for entry in entries {
            found.push(id(committed(
                peer.call(&Call::EntrySubmit(entry)).await.unwrap(),
            )));
        }
        found.sort();
        // The second page as the host has it.
        let (mut at, mut page) = (At::Tip, None);
        let (mut honest, mut heads) = (String::new(), Vec::new());
        for _ in 0..2 {
            let call = Call::TreeResolve(TreeResolve {
                branch: BranchId::MAIN,
                at: at.clone(),
                root: TreeRoot::Root,
                components: ["same"].into_iter().collect(),
                page: page.clone(),
            });
            let Response::Error(Error::AmbiguousPath(answer)) = peer.call(&call).await.unwrap()
            else {
                panic!("three nodes have the name")
            };
            heads = answer.version.heads.clone().unwrap();
            at = At::Frontier(heads.iter().copied().collect());
            page = answer.next.clone();
            honest = Error::AmbiguousPath(answer).to_json();
        }
        let honest: Value = serde_json::from_str(&honest).unwrap();
        let says = |change: fn(&mut Value)| {
            let mut error = honest.clone();
            change(&mut error["data"]["detail"]);
            error.to_string()
        };
        // As many heads, and one of them is another.
        heads[0] = OpId([0; 32]);
        let count = heads.len() as u32;
        let mut other: Value = serde_json::from_str(&honest.to_string()).unwrap();
        let version = &mut other["data"]["detail"]["version"];
        version["heads"][0] = json!(id(heads[0]));
        version["fingerprint"] = json!(id(OpId(fingerprint(count, heads.iter()))));
        let gone = Error::FrontierRefExpired(Empty {}).to_json();
        let cursor = Error::PageCursorInvalidFrontierUnknown(Empty {}).to_json();
        // What the second page is, the code, what is said, and how many nodes are named.
        let cases = [
            (says(|_| ()), "AmbiguousPath", ": go on with the ID", 3),
            (gone, "AmbiguousPath", " and more: go on", 1),
            (cursor, "PageCursorInvalid:FrontierUnknown", "", 0),
            (
                says(|page| {
                    page["version"].as_object_mut().unwrap().remove("heads");
                    page["version"]["count"] = json!(70);
                }),
                "HostIo",
                "pages that do not fit together",
                0,
            ),
            (
                other.to_string(),
                "HostIo",
                "pages that do not fit together",
                0,
            ),
        ];
        for (n, (error, code, part, named)) in cases.into_iter().enumerate() {
            let second = Mutex::new(Some(error));
            *lie.lock().unwrap() = Some(Box::new(move |call| {
                // Whatever comes after it is the host's own.
                match second.lock().unwrap().take() {
                    Some(error) => Fate::Say(format!(
                        r#"{{"jsonrpc":"2.0","id":{},"error":{error}}}"#,
                        call["id"]
                    )),
                    None => Fate::Pass,
                }
            }));
            let resolve = ask(&front, &["tree", "resolve"], &["--path", "/same"]);
            let said = refused_as(resolve, "tree resolve", code);
            assert!(said.contains(part), "{n}: {said}");
            let known = found.iter().filter(|id| said.contains(&id[..])).count();
            assert_eq!(known, named, "{n}: {said}");
        }
    });
}

/// The heads of a wide version come apart from it. They are those of its fingerprint, or
/// the file would name another version than its own.
#[test]
fn a_host_that_names_other_heads_is_not_believed() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lie: Arc<Mutex<Option<Lie>>> = Arc::default();
        let told = lie.clone();
        let (front, _) = behind(&mut f, move |text| {
            let call: Value = serde_json::from_str(text).unwrap();
            match &*told.lock().unwrap() {
                Some(lie) => lie(&call),
                None => Fate::Pass,
            }
        });
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let all = Seventy::new(&f, &mut peer).await;
        let mut heads: Vec<_> = all.heads.iter().map(id).collect();
        heads.sort();
        let other = "00".repeat(32);
        let mut replaced = heads.clone();
        replaced[0] = other.clone();
        let mut one_more = heads.clone();
        one_more.insert(0, other);
        let mut twice = heads.clone();
        twice[1] = twice[0].clone();
        let answer = |method: &'static str, result: Value| {
            instead_of(method, move |call| replied(call, &result))
        };
        let count = |count: u32| {
            let version = json!({
                "count": count,
                "fingerprint": "00".repeat(32),
                "frontier_ref": "00".repeat(16),
            });
            json!({"version": version})
        };
        let file = f.base.path().join("file");
        let mut honest = ask(&front, &["checkout"], &["--repository"]);
        honest.arg("--output").arg(f.base.path().join("honest"));
        done(honest);
        for (made_up, args) in [
            (
                answer("frontier.heads", json!({"heads": replaced})),
                &[][..],
            ),
            (answer("frontier.heads", json!({"heads": one_more})), &[]),
            (answer("frontier.heads", json!({"heads": twice})), &[]),
            (
                answer("frontier.finish", count(70)),
                &["--at", &all.version()],
            ),
            (
                answer("frontier.finish", count(71)),
                &["--at", &all.version()],
            ),
        ] {
            *lie.lock().unwrap() = Some(made_up);
            let mut line = ask(&front, &["checkout"], &["--repository"]);
            line.args(args).arg("--output").arg(&file);
            refused_as(line, "checkout", "HostIo");
            assert!(!file.exists());
        }
    });
}

/// What a terminal gets.
fn shown(mut command: Process) -> String {
    let (mut user, program) = terminal();
    let program: OwnedFd = program.into();
    command
        .stdin(Stdio::null())
        .stdout(program)
        .stderr(Stdio::piped());
    let reading = thread::spawn(move || {
        let mut all = Vec::new();
        let mut bytes = [0; 1024];
        while let Ok(count @ 1..) = user.read(&mut bytes) {
            all.extend_from_slice(&bytes[..count]);
        }
        String::from_utf8(all).unwrap()
    });
    let mut child = command.spawn().unwrap();
    // It holds the terminal's other end.
    drop(command);
    assert!(child.wait().unwrap().success());
    reading.join().unwrap().replace("\r\n", "\n")
}

/// S2 §7: control characters never reach the terminal raw. A file gets the text as it is.
#[test]
fn a_terminal_gets_no_raw_control_character() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let doc = make(
            &f,
            &mut peer,
            2,
            NodeKind::Doc,
            NodeId::ROOT,
            "n\u{1b}m\u{202e}",
            &[],
        )
        .await;
        // The last three are characters that JSON lets through.
        let text = "a\u{1b}[2J\n\tb\u{202e}c\u{7f}\u{9b}31m\u{61c}";
        splice(&f, &mut peer, 3, node(doc), doc, (0, 0), text).await;
        let path = ["--path", "/n\u{1b}m\u{202e}"];
        for (words, args) in [(&["checkout"][..], &path[..]), (&["view"], &path)] {
            let piped = done(ask(&f, words, args));
            assert!(piped.contains(text), "{piped:?}");
            let shown = shown(ask(&f, words, args));
            assert!(shown.contains("\\u{202e}c"), "{shown:?}");
            let raw = |c: char| {
                (c.is_control() && c != '\n' && c != '\t') || "\u{202e}\u{61c}".contains(c)
            };
            assert!(!shown.contains(raw), "{shown:?}");
        }
        // The lines of an export are JSON there too, with the same values.
        let lines = |text: &str| -> Vec<Value> {
            let lines = text.lines();
            lines
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        };
        for scope in ["--tree", "--repository"] {
            let piped = done(ask(&f, &["checkout"], &[scope]));
            let shown = shown(ask(&f, &["checkout"], &[scope]));
            let raw = |c: char| (c.is_control() && c != '\n') || "\u{202e}\u{61c}".contains(c);
            assert!(!shown.contains(raw), "{shown:?}");
            assert_eq!(lines(&shown), lines(&piped));
            assert_ne!(shown, piped, "it has something to spell out");
        }
        // Programs get the same values there, spelled as JSON has it.
        let json = || {
            let mut command = ask(&f, &["checkout"], &["--repository"]);
            command.arg("--json");
            command
        };
        let shown = shown(json());
        let raw = |c: char| (c.is_control() && c != '\n') || "\u{202e}\u{61c}".contains(c);
        assert!(!shown.contains(raw), "{shown:?}");
        let values = |text: &str| -> Vec<Value> {
            let lines = text.lines();
            lines
                .map(|line| serde_json::from_str(line).unwrap())
                .map(without_refs)
                .collect()
        };
        assert_eq!(values(&shown), values(&said(json()).1));
    });
}

/// `deve … | head -1`: the reader is gone, and the command ends as a failure.
#[test]
fn a_listing_that_nobody_reads_ends() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        for json in [false, true] {
            let mut command = ask(&f, &["tree", "list"], &[]);
            if json {
                command.arg("--json");
            }
            let mut running = Running::spawn(command);
            drop(running.child().stdout.take());
            let out = running.output(Instant::now() + WAIT);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let said = String::from_utf8(out.stderr).unwrap();
            assert_eq!(said.contains("could not be written"), !json, "{said}");
            assert!(!said.contains("panic"), "{said}");
        }
    });
}
